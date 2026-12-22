//! Testes do leitor de HTML (`html`): o que se cita e o que fica em dúvida, num projeto em memória, e o que isso muda
//! nas medidas, pelo motor inteiro, no disco. O incremental está em `testes_incremental`.
use super::*;
use crate::ide::saude::testes::{analisar, caminhos, modulo, nomes};
use crate::ide::saude::testes_conascencia::tudo;
use crate::ide::saude::{Analisador, Config, Contagem, Resultado};
use crate::testutil::{git, write, Tmp};

fn projeto(tag: &str, arquivos: &[(&str, &str)]) -> Tmp {
    let tmp = Tmp::new("orq-saude-html", tag);
    for (caminho, texto) in arquivos {
        write(&tmp.0, caminho, texto);
    }
    tmp
}

/// O que as citações de um HTML viram.
#[derive(Debug, Default)]
struct Citado {
    internos: Vec<String>,
    /// (como está escrito, motivo).
    duvidas: Vec<(String, String)>,
    externos: Vec<String>,
    pacotes: Vec<String>,
}

/// Resolve o que `html`, em `pagina`, cita num projeto que só existe na memória.
fn citado(pagina: &str, html: &str, arquivos: &[(&str, &str)]) -> Citado {
    let manifestos = arquivos
        .iter()
        .filter(|(c, _)| Ts.e_manifesto(c))
        .map(|&(c, t)| (c.to_string(), Ts.preparar(c, t).into_iter().collect()))
        .collect();
    let mut projeto = Projeto::novo(arquivos.iter().map(|&(c, _)| c).chain([pagina]), manifestos);
    let indice = Ts.indexar(&[], &projeto).unwrap();
    projeto.guardar_indice(indice);
    let mut citado = Citado::default();
    for import in Ts.extrair(pagina, html).imports {
        // `a url` de um atributo, ou `m t caminho` de um import embutido.
        let escrito = import.especificador.strip_prefix("a ").or_else(|| import.especificador.get(4..)).unwrap_or("").to_string();
        match Ts.resolver(pagina, &import, &projeto) {
            Resolucao::Interna(alvo) => citado.internos.push(alvo),
            Resolucao::Externa => citado.externos.push(escrito),
            Resolucao::Pacote(raiz) => citado.pacotes.push(raiz),
            Resolucao::NaoResolvida(motivo) => citado.duvidas.push((escrito, motivo.into_owned())),
            Resolucao::CitadaDeDentro(pasta) => panic!("um HTML não cita pasta de dentro: {pasta}"),
        }
    }
    citado
}

fn vazios(caminhos: &[&'static str]) -> Vec<(&'static str, &'static str)> {
    caminhos.iter().map(|&c| (c, "")).collect()
}

#[test]
fn src_href_e_os_imports_do_script_embutido_sao_citacoes() {
    let html = r#"<!doctype html>
<html><head>
<link rel="icon" href="./icone.svg">
<LINK HREF='estilo.css?v=1#x' />
<!-- <script src="comentado.js"></script> <link href="comentado.css"> -->
<script SRC=main.js defer>import './ignorado-por-ter-src.js'</script>
<script type="module">
  import a from './a';
  export * from './b.js';
  const c = await import('./c.js');
  new URL('./d.png', import.meta.url);
  import 'react';
  // import './comentado.js'
  const s = "import './string.js'";
  const d = require('./requerido.js');
</script>
<script type="text/typescript">import { e } from './e.js'; const n: number = e;</script>
<script type="text/template"><link href="modelo.css"></script>
<script type="application/ld+json">{"x": "import './json.js'"}</script>
<script type="importmap">{"imports": {"x": "./mapa.js"}}</script>
</head><body><a href="ancora.js">x</a><img src="foto.png"><iframe src="quadro.html"></iframe></body></html>"#;
    let mut arquivos = vazios(&["p/icone.svg", "p/estilo.css", "p/main.js", "p/a.ts", "p/b.js", "p/c.js", "p/d.png", "p/e.ts", "p/requerido.js"]);
    arquivos.push(("package.json", r#"{"dependencies":{"react":"19"}}"#));
    let c = citado("p/index.html", html, &arquivos);
    assert_eq!(c.internos, ["p/icone.svg", "p/estilo.css", "p/main.js", "p/a.ts", "p/b.js", "p/c.js", "p/d.png", "p/e.ts"]);
    // O `require` não existe no navegador: não é citação nem dúvida.
    assert_eq!(c.externos, ["react", "./requerido.js"]);
    assert_eq!(c.duvidas, []);
}

#[test]
fn endereco_com_esquema_ou_de_outro_host_e_externo() {
    let html = r##"<link href="https://x.dev/a.css"><link href="//x.dev/b.css"><link href="data:,"><link href="#topo">
<link href="?q"><link href=""><a href="mailto:x@y.z">x</a><script src="HTTP://x.dev/c.js"></script>
<script src="/node_modules/x/d.js"></script><script src="../node_modules/x/e.js"></script>
<script type="module">
  import 'https://x.dev/f.js';
  import '//x.dev/g.js';
  import 'data:text/javascript,1';
  import 'virtual:h';
  import 'node:fs';
  import('/node_modules/x/i.js');
  new URL('.', import.meta.url); new URL('..', import.meta.url); new URL('https://x.dev/', import.meta.url);
</script>"##;
    let c = citado("p/index.html", html, &vazios(&["p/x.js"]));
    assert_eq!((c.internos.len(), c.duvidas), (0, vec![]));
    // O `href` vazio não é citação, e o `<a>` não se vê. Se o `new URL('.')` chega a ser citação é com `fonte`.
    let esperados = [
        "https://x.dev/a.css", "//x.dev/b.css", "data:,", "#topo", "?q", "HTTP://x.dev/c.js", "/node_modules/x/d.js",
        "../node_modules/x/e.js", "https://x.dev/f.js", "//x.dev/g.js", "data:text/javascript,1", "virtual:h", "node:fs",
        "/node_modules/x/i.js", "..", "https://x.dev/",
    ];
    assert_eq!(c.externos.iter().filter(|e| *e != ".").collect::<Vec<_>>(), esperados);
}

#[test]
fn o_caminho_absoluto_vale_na_primeira_pasta_acima_em_que_o_arquivo_existe() {
    let html = r#"<script src="/src/main.js"></script><link href="/raiz.css">
<script type="module">import '/src/outro'; import '/src/pasta'; new URL('/raiz.css', import.meta.url);</script>"#;
    // `a/b/src` não existe: o `main.js` de `a` vem antes do da raiz do projeto.
    let c = citado("a/b/index.html", html, &vazios(&["a/src/main.js", "src/main.js", "raiz.css", "a/src/outro.ts", "src/pasta/index.js"]));
    assert_eq!(c.internos, ["a/src/main.js", "raiz.css", "a/src/outro.ts", "src/pasta/index.js", "raiz.css"]);
    assert_eq!(c.duvidas, []);
    // O relativo é só o da pasta do HTML: não sobe procurando.
    let c = citado("a/b/index.html", r#"<script src="src/main.js"></script>"#, &vazios(&["src/main.js"]));
    assert_eq!((c.internos.len(), c.duvidas), (0, vec![("src/main.js".to_string(), "o arquivo citado não existe".to_string())]));
}

#[test]
fn caminho_codificado_espacos_e_barra_invertida_chegam_ao_arquivo() {
    let html = "<link href=\"  ./com%20espa%C3%A7o.css \"><script src=\".\\sub\\a.js\"></script><link href=\"./%E3%83%86.png\">";
    let c = citado("p/index.html", html, &vazios(&["p/com espaço.css", "p/sub/a.js", "p/テ.png"]));
    assert_eq!(c.internos, ["p/com espaço.css", "p/sub/a.js", "p/テ.png"]);
}

#[test]
fn marcador_de_template_caminho_que_falta_e_import_nao_literal_sao_duvida() {
    let html = r#"<script src="{{cdn}}/a.js"></script>
<link href="<%= BASE_URL %>favicon.ico">
<link href="%PUBLIC_URL%/favicon.ico">
<script src="${raiz}/b.js"></script>
<link href="{% static 'c.css' %}">
<script src="./falta.js"></script>
<link href="/falta.css">
<script src="../../fora.js"></script>
<script src="./pasta"></script>
<script src="a"></script>
<script type="module">
  import './falta2';
  import(nome);
  import(`./${x}.js`);
  import '@/apelido';
  new URL('./falta.png', import.meta.url);
  new URL(nome, import.meta.url);
  import.meta.glob('./*.js');
  import '{{ modulo }}';
</script>"#;
    let c = citado("p/index.html", html, &vazios(&["p/a.js", "p/pasta/x.js", "favicon.ico"]));
    assert_eq!(c.internos, [""; 0]);
    let motivos: Vec<(&str, &str)> = c.duvidas.iter().map(|(e, m)| (e.as_str(), m.as_str())).collect();
    let marcador = "o caminho tem um marcador de template, que o servidor ou o empacotador troca";
    let falta = "o arquivo citado não existe";
    let esperados = [
        ("{{cdn}}/a.js", marcador),
        ("<%= BASE_URL %>favicon.ico", marcador),
        ("%PUBLIC_URL%/favicon.ico", marcador),
        ("${raiz}/b.js", marcador),
        ("{% static 'c.css' %}", marcador),
        ("./falta.js", falta),
        ("/falta.css", falta),
        ("../../fora.js", falta),
        ("./pasta", falta),
        ("a", falta),
        ("./falta2", "o arquivo importado não existe"),
    ];
    assert_eq!(motivos[..esperados.len()], esperados);
    let resto: Vec<&str> = motivos[esperados.len()..].iter().map(|m| m.0).collect();
    assert_eq!(resto, ["nome", "`./${x}.js`", "@/apelido", "./falta.png", "nome", "'./*.js'", "{{ modulo }}"]);
}

#[test]
fn a_tag_que_a_gramatica_nao_entendeu_e_duvida_e_o_resto_do_html_nao() {
    let motivo = "a gramática não entendeu um `<script>` ou `<link>`";
    // Sem fechar, ou "fechada em si mesma", o que o `<script>` citava pode ter se perdido.
    for html in ["<script src=a.js />\n<p>x</p>", "<script type=module>import './a.js'", "<p>x</p><script src=a.js>"] {
        let c = citado("p/index.html", html, &vazios(&["p/a.js"]));
        assert_eq!(c.duvidas.iter().map(|d| d.1.as_str()).collect::<Vec<_>>(), [motivo], "{html}");
    }
    // Um `<` solto, uma etiqueta que sobra ou um bloco de template em volta não escondem a citação.
    for html in [
        "<p>a < b</p><script src=a.js></script>",
        "<div></span><script src=a.js></script>",
        "<% if (x) { %><link href=a.js><% } %>",
        "<template><script src=a.js></script></template>",
        "<a href='x'><div></a><link href=a.js></body></p>",
    ] {
        let c = citado("p/index.html", html, &vazios(&["p/a.js"]));
        assert_eq!((c.internos, c.duvidas), (vec!["p/a.js".to_string()], vec![]), "{html}");
    }
}

#[test]
fn outro_html_e_o_pacote_do_proprio_html() {
    // Outro HTML não é item: citá-lo não une nem é dúvida.
    let c = citado("p/index.html", r#"<link rel="prerender" href="b.html"><script type="module">import './b.html?raw';</script>"#, &vazios(&["p/b.html"]));
    assert_eq!((c.internos.len(), c.externos.len(), c.duvidas), (0, 2, vec![]));
    // Um pacote do projeto sem build: de fora dele, vale a pasta do pacote; de dentro, o alvo pode ser qualquer coisa.
    let arquivos = [
        ("package.json", r#"{"workspaces":["p/*"]}"#),
        ("p/lib/package.json", r#"{"name":"lib","exports":"./dist/index.js"}"#),
        ("p/app/package.json", r#"{"name":"app","dependencies":{"lib":"workspace:*"}}"#),
    ];
    let html = "<script type=\"module\">import 'lib';</script>";
    assert_eq!(citado("p/app/index.html", html, &arquivos).pacotes, ["p/lib"]);
    let c = citado("p/lib/demo/index.html", html, &arquivos);
    assert_eq!(c.duvidas, [("lib".to_string(), "o pacote em que o HTML está não leva a um arquivo".to_string())]);
}

// O que isso muda nas medidas.

/// Os grupos de `caminho`, ou nenhum quando a coesão dele não viola.
fn grupos(r: &Resultado, caminho: &str) -> Vec<Vec<String>> {
    let dele = r.violacoes.iter().find(|m| m.caminho == caminho && m.coesao.viola);
    dele.map_or(Vec::new(), |m| m.coesao.componentes.iter().map(|g| nomes(g)).collect())
}

/// Dois grupos soltos em `app`, cada script com o seu estilo.
const DOIS_GRUPOS: [(&str, &str); 4] =
    [("app/a.js", "import './a.css';\n"), ("app/a.css", ""), ("app/b.js", "import './b.css';\n"), ("app/b.css", "")];

#[test]
fn dois_grupos_ligados_so_pelo_html_viram_um_e_o_html_nao_entra_nas_contas() {
    let t = projeto("une", &DOIS_GRUPOS);
    let antes = tudo(&t);
    assert_eq!(grupos(&antes, "app"), [["app/a.css", "app/a.js"], ["app/b.css", "app/b.js"]]);
    // Numa pasta de fora, citando pelo caminho absoluto: nada se conta nela.
    write(&t.0, "web/index.html", "<script src=\"/app/a.js\"></script>\n<script type=\"module\">\n  import '../app/b.js';\n</script>\n");
    let mut analisador = Analisador::novo(&t.0);
    let r = analisador.analisar(&Config { limite: 0, ..Config::default() }, |_, _| {}).unwrap();
    assert_eq!(r.violacoes, Vec::new());
    let (a, d) = (&antes.diagnostico, &r.diagnostico);
    assert_eq!((d.arquivos_analisados, d.dependencias_resolvidas), (a.arquivos_analisados, a.dependencias_resolvidas));
    assert_eq!((d.conascencia_de_nome, d.conascencia_de_posicao), (Contagem::default(), Contagem::default()));
    // Nem como arquivo de código, que é o que a partida conta.
    assert!(analisador.codigo.keys().all(|rel| !rel.ends_with(".html")));
    assert_eq!((d.paginas_lidas, d.paginas_em_duvida.len(), d.nao_resolvidos.len()), (1, 0, 0));
    assert!(d.coesao_nao_avaliada.is_empty(), "{:?}", d.coesao_nao_avaliada);
    assert!(d.sem_leitor.iter().all(|(e, _)| e != "html"), "{:?}", d.sem_leitor);
    assert!(d.texto().contains("\nHTML lidos: 1\nHTML em dúvida (a pasta de cada um e as de cima ficam sem coesão): 0\n"), "{}", d.texto());
}

#[test]
fn o_html_que_cita_um_arquivo_so_nao_cria_grupo() {
    // Um grupo (`c`, `d`) e um solto (`e`, que usa algo de fora). Um HTML que se contasse como item faria um segundo.
    let t = projeto("um-so", &[("app/c.js", "import './d.js';\n"), ("app/d.js", ""), ("app/e.js", "import '../base/x.js';\n"), ("base/x.js", "")]);
    write(&t.0, "app/index.html", "<script src=\"e.js\"></script>\n");
    let r = tudo(&t);
    assert_eq!(grupos(&r, "app"), Vec::<Vec<String>>::new());
    let app = modulo(&r, "app");
    assert_eq!((app.coesao.valor, nomes(&app.coesao.isolados)), (1, vec!["app/e.js".to_string()]));
}

#[test]
fn o_html_so_une_e_nunca_cria_uma_acusacao() {
    // Um grupo e dois soltos que o HTML cita juntos: se formassem um grupo, a pasta passaria a ser acusada.
    let arquivos = [
        ("app/c.js", "import './d.js';\n"),
        ("app/d.js", ""),
        ("app/e.js", "import '../base/x.js';\n"),
        ("app/f.js", "import '../base/x.js';\n"),
        ("app/estilo.css", ""),
        ("base/x.js", ""),
        ("app/index.html", "<script src=\"e.js\"></script><script src=\"f.js\"></script><link href=\"estilo.css\">\n"),
    ];
    let t = projeto("nunca-acusa", &arquivos);
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // Com dois grupos de antes, os soltos continuam soltos e o que só o HTML cita não aparece.
    write(&t.0, "app/g.js", "import './h.js';\n");
    write(&t.0, "app/h.js", "");
    let r = analisar(&t.0, &Config::default());
    assert_eq!(grupos(&r, "app"), [["app/d.js", "app/c.js"], ["app/h.js", "app/g.js"]]);
    assert_eq!(nomes(&modulo(&r, "app").coesao.isolados), ["app/e.js", "app/f.js"]);
    // Citando um de um grupo, os soltos entram nele; o número de grupos não muda.
    write(&t.0, "app/index.html", "<script src=\"e.js\"></script><script src=\"c.js\"></script><link href=\"estilo.css\">\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!(grupos(&r, "app"), [vec!["app/d.js", "app/c.js", "app/e.js", "app/estilo.css"], vec!["app/h.js", "app/g.js"]]);
    assert_eq!(nomes(&modulo(&r, "app").coesao.isolados), ["app/f.js"]);
}

#[test]
fn o_que_so_o_html_cita_serve_de_ponte_entre_dois_grupos() {
    let t = projeto("ponte", &DOIS_GRUPOS);
    write(&t.0, "app/comum.css", "");
    write(&t.0, "app/a.html", "<script src=\"a.js\"></script><link href=\"comum.css\">\n");
    write(&t.0, "app/b.html", "<link href=\"comum.css\"><script src=\"b.js\"></script>\n");
    assert_eq!(analisar(&t.0, &Config::default()).violacoes, Vec::new());
}

#[test]
fn o_html_de_uma_subpasta_une_os_filhos_das_pastas_de_cima() {
    // O `playground/fs-serve` do vite: `root/src/index.html` importa o que está dois níveis acima.
    let arquivos = [
        ("fs/entry.js", "import './nested/foo.js';\n"),
        ("fs/nested/foo.js", ""),
        ("fs/root/vite.config.js", "import '../safe.json';\n"),
        ("fs/safe.json", "{}"),
        ("fs/root/src/code.js", ""),
    ];
    let t = projeto("fs-serve", &arquivos);
    let sem = analisar(&t.0, &Config::default());
    assert_eq!(grupos(&sem, "fs"), [["fs/nested/", "fs/entry.js"], ["fs/safe.json", "fs/root/"]]);
    let html = "<script type=\"module\">\n  import '../../entry'\n  import '../../safe.json'\n  import './code.js'\n  import 'virtual:foo.svg'\n</script>\n";
    write(&t.0, "fs/root/src/index.html", html);
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
}

#[test]
fn o_html_que_o_codigo_cita_leva_ao_que_carrega_e_nao_e_item_de_grupo() {
    // O `playground/css-no-codesplit` do vite: a configuração cita as páginas, e as páginas carregam o app.
    let config = "import { resolve } from 'node:path';\n\
        export default { input: [resolve(import.meta.dirname, './index.html'), resolve(import.meta.dirname, './sub.html')] };\n";
    let arquivos = [
        ("app/vite.config.js", config),
        ("app/index.js", "import './async.js';\n"),
        ("app/async.js", ""),
        ("app/linked.css", ""),
        ("app/index.html", "<link href=\"./linked.css\"><script src=\"./index.js\"></script>\n"),
        ("app/sub.html", "<link href=\"./linked.css\">\n"),
    ];
    let t = projeto("citado", &arquivos);
    let r = tudo(&t);
    assert_eq!((grupos(&r, "app"), r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // Um grupo à parte continua à parte, e nele e no outro não há página.
    write(&t.0, "app/x.js", "import './y.js';\n");
    write(&t.0, "app/y.js", "");
    let principal = ["app/index.js", "app/async.js", "app/linked.css", "app/vite.config.js"];
    let r = tudo(&t);
    assert_eq!(grupos(&r, "app").len(), 2);
    let mut primeiro = grupos(&r, "app").remove(0);
    primeiro.sort();
    let mut esperado = principal.to_vec();
    esperado.sort_unstable();
    assert_eq!(primeiro, esperado);
    assert_eq!(modulo(&r, "app").coesao.isolados, []);
}

#[test]
fn a_pagina_citada_que_nao_carrega_nada_nao_faz_grupo_com_quem_a_cita() {
    let arquivos = [
        ("app/a.js", "import './modelo.html?raw';\n"),
        ("app/modelo.html", "<p>{{ x }}</p>\n"),
        ("app/c.js", "import './d.js';\nimport '../base/x.js';\n"),
        ("app/d.js", ""),
        ("base/x.js", ""),
    ];
    let t = projeto("sem-nada", &arquivos);
    let r = tudo(&t);
    assert_eq!(grupos(&r, "app"), Vec::<Vec<String>>::new());
    let app = modulo(&r, "app");
    assert_eq!((app.coesao.valor, nomes(&app.coesao.isolados)), (1, vec!["app/a.js".to_string()]));
    // Citada por dois, é o que eles têm em comum.
    write(&t.0, "app/b.js", "import './modelo.html?raw';\n");
    assert_eq!(grupos(&tudo(&t), "app"), [["app/a.js", "app/b.js"], ["app/d.js", "app/c.js"]]);
}

#[test]
fn a_subpasta_da_pagina_que_ja_e_item_entra_no_grupo_do_que_ela_carrega() {
    let arquivos = [
        ("app/main.js", "import './x.js';\n"),
        ("app/x.js", ""),
        ("app/demo/a.js", "import '../helper.js';\n"),
        ("app/helper.js", ""),
    ];
    let t = projeto("subpasta", &arquivos);
    assert_eq!(grupos(&analisar(&t.0, &Config::default()), "app").len(), 2);
    // A `demo/` carrega o `main.js`: acusá-los de não se falarem seria falso.
    write(&t.0, "app/demo/index.html", "<script src=\"../main.js\"></script>\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // A que só tem a página não é item, e não passa a ser.
    write(&t.0, "app/vazia/index.html", "<script src=\"../main.js\"></script>\n");
    write(&t.0, "app/y.js", "import './z.js';\n");
    write(&t.0, "app/z.js", "");
    let r = tudo(&t);
    let tudo_de_app = format!("{:?}", modulo(&r, "app").coesao);
    assert!(!tudo_de_app.contains("app/vazia"), "{tudo_de_app}");
}

#[test]
fn o_que_nao_se_sabe_do_html_tira_a_coesao_da_pasta_dele_e_das_de_cima() {
    let mut arquivos = DOIS_GRUPOS.to_vec();
    arquivos.extend([("web/ui/x.js", "import './y.js';\n"), ("web/ui/y.js", ""), ("web/ui/z.js", "import './w.js';\n"), ("web/ui/w.js", "")]);
    let t = projeto("duvida", &arquivos);
    assert_eq!(caminhos(&analisar(&t.0, &Config::default())), ["app", "web/ui"]);
    write(&t.0, "web/ui/index.html", "<p>x</p>\n<script src=\"falta.js\"></script>\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!(caminhos(&r), ["app"]);
    assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "web", "web/ui"]);
    let texto = r.diagnostico.texto();
    let linhas = "HTML em dúvida (a pasta de cada um e as de cima ficam sem coesão): 1\n  web/ui/index.html:2  <script src=\"falta.js\"></script>  (o arquivo citado não existe)\n";
    assert!(texto.contains(linhas), "{texto}");
    // Não é um import do código: não conta como tal.
    assert_eq!(r.diagnostico.nao_resolvidos, Vec::new());
    // O que não se leu também, com o motivo.
    for (conteudo, motivo) in [(vec![b'a'; 1_048_577], "grande"), (vec![0u8, 1, 2], "binário"), (vec![0xff, 0xfe, 0x41], "UTF-8")] {
        write(&t.0, "web/ui/index.html", conteudo);
        let r = analisar(&t.0, &Config::default());
        assert_eq!((caminhos(&r), r.diagnostico.paginas_lidas), (vec!["app"], 0), "{motivo}");
        let texto = r.diagnostico.texto();
        assert!(texto.contains("\n  web/ui/index.html  (o HTML não se leu: "), "{motivo}: {texto}");
    }
}

#[test]
fn o_html_so_e_lido_com_codigo_javascript_e_dentro_da_analise() {
    let pagina = "<script src=\"falta.js\"></script>\n";
    // Só Go: o HTML não diz nada do código dele.
    let go = [("go.mod", "module m\n"), ("p/a/a.go", "package a\n"), ("p/index.html", pagina)];
    let t = projeto("so-go", &go);
    let d = analisar(&t.0, &Config::default()).diagnostico;
    assert_eq!((d.paginas_lidas, d.paginas_em_duvida.len(), d.sem_leitor), (0, 0, vec![("html".to_string(), 1)]));
    // Instalado ou em pasta excluída, fica de fora; `.htm` e `.HTML` são HTML.
    let t = projeto(
        "fora",
        &[("a.js", ""), ("node_modules/x/index.html", pagina), ("gerado/index.html", pagina), ("b.htm", pagina), ("c.HTML", pagina)],
    );
    git(&t.0, &["init", "-q"]);
    let excluida = Config { excluidas: vec!["gerado".into()], ..Config::default() };
    let d = analisar(&t.0, &excluida).diagnostico;
    assert_eq!(d.paginas_lidas, 2);
    let arquivos: Vec<&str> = d.paginas_em_duvida.iter().map(|n| n.citacao.arquivo.as_str()).collect();
    assert_eq!(arquivos, ["b.htm", "c.HTML"]);
}

#[test]
fn o_que_o_html_cita_em_pasta_excluida_some_sem_virar_duvida() {
    let t = projeto("excluida", &DOIS_GRUPOS);
    write(&t.0, "gerado/x.js", "");
    write(&t.0, "app/index.html", "<script src=\"../gerado/x.js\"></script><script src=\"a.js\"></script>\n");
    let excluida = Config { excluidas: vec!["gerado".into()], ..Config::default() };
    let r = analisar(&t.0, &excluida);
    assert_eq!((caminhos(&r), r.diagnostico.paginas_em_duvida.len()), (vec!["app"], 0));
}
