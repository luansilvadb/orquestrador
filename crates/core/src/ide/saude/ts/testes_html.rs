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
    /// (como está escrito, o nome): o recurso de cujo nome o projeto não tem arquivo.
    recursos: Vec<(String, String)>,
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
        // `a url` ou `s url` de um atributo, ou `m t caminho` de um import embutido.
        let e = &import.especificador;
        let escrito = e.strip_prefix("a ").or_else(|| e.strip_prefix("s ")).or_else(|| e.get(4..)).unwrap_or("").to_string();
        match Ts.resolver(pagina, &import, &projeto) {
            Resolucao::Interna(alvo) => citado.internos.push(alvo),
            Resolucao::Externa => citado.externos.push(escrito),
            Resolucao::Pacote(raiz) => citado.pacotes.push(raiz),
            Resolucao::NaoResolvida(motivo) => citado.duvidas.push((escrito, motivo.into_owned())),
            Resolucao::RecursoAusente(nome) => citado.recursos.push((escrito, nome)),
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
<LINK REL=StyleSheet HREF='estilo.css?v=1#x' />
<!-- <script src="comentado.js"></script> <link rel=stylesheet href="comentado.css"> -->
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
<script type="text/template"><link rel=stylesheet href="modelo.css"></script>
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
    let html = r##"<link rel=stylesheet href="https://x.dev/a.css"><link rel=stylesheet href="//x.dev/b.css"><link rel=stylesheet href="data:,"><link rel=stylesheet href="#topo">
<link rel=stylesheet href="?q"><link rel=stylesheet href=""><a href="mailto:x@y.z">x</a><script src="HTTP://x.dev/c.js"></script>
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
    let html = r#"<script src="/src/main.js"></script><link rel=stylesheet href="/raiz.css">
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
    let html = "<link rel=stylesheet href=\"  ./com%20espa%C3%A7o.css \"><script src=\".\\sub\\a.js\"></script><link rel=stylesheet href=\"./%E3%83%86.png\">";
    let c = citado("p/index.html", html, &vazios(&["p/com espaço.css", "p/sub/a.js", "p/テ.png"]));
    assert_eq!(c.internos, ["p/com espaço.css", "p/sub/a.js", "p/テ.png"]);
}

#[test]
fn marcador_de_template_codigo_que_falta_e_import_nao_literal_sao_duvida() {
    let html = r#"<script src="{{cdn}}/z.js"></script>
<link rel=stylesheet href="<%= BASE_URL %>favicon.ico">
<link rel=stylesheet href="%PUBLIC_URL%/favicon.ico">
<script src="${raiz}/b.js"></script>
<link rel=stylesheet href="{% static 'c.css' %}">
<script src="./falta.js"></script>
<link rel=stylesheet href="/falta.css">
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
    // `./pasta` é uma pasta sem `index`: não cita arquivo.
    assert_eq!((c.internos.len(), &c.externos[..]), (0, &["./pasta".to_string()][..]));
    let motivos: Vec<(&str, &str)> = c.duvidas.iter().map(|(e, m)| (e.as_str(), m.as_str())).collect();
    let marcador = "o caminho tem um marcador de template, que o servidor ou o empacotador troca";
    let falta = "o arquivo citado não existe";
    let esperados = [
        ("{{cdn}}/z.js", marcador),
        // Há um `favicon.ico` no projeto, que pode ser o que o servidor põe no lugar do marcador.
        ("<%= BASE_URL %>favicon.ico", marcador),
        ("%PUBLIC_URL%/favicon.ico", marcador),
        ("${raiz}/b.js", marcador),
        ("{% static 'c.css' %}", marcador),
        ("./falta.js", falta),
        ("../../fora.js", falta),
        ("a", falta),
        ("./falta2", "o arquivo importado não está entre os analisados"),
    ];
    assert_eq!(motivos[..esperados.len()], esperados);
    let resto: Vec<&str> = motivos[esperados.len()..].iter().map(|m| m.0).collect();
    assert_eq!(resto, ["nome", "`./${x}.js`", "@/apelido", "nome", "'./*.js'", "{{ modulo }}"]);
    // O que não é código e de cujo nome não há arquivo não é dúvida.
    let recursos: Vec<(&str, &str)> = c.recursos.iter().map(|(e, f)| (e.as_str(), f.as_str())).collect();
    assert_eq!(recursos, [("/falta.css", "falta.css"), ("./falta.png", "falta.png")]);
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
        "<% if (x) { %><link rel=stylesheet href=a.js><% } %>",
        "<template><script src=a.js></script></template>",
        "<a href='x'><div></a><link rel=stylesheet href=a.js></body></p>",
    ] {
        let c = citado("p/index.html", html, &vazios(&["p/a.js"]));
        assert_eq!((c.internos, c.duvidas), (vec!["p/a.js".to_string()], vec![]), "{html}");
    }
}

#[test]
fn outro_html_e_o_pacote_do_proprio_html() {
    // Outro HTML não é item: citá-lo não une nem é dúvida.
    let c = citado("p/index.html", r#"<link rel="prefetch" href="b.html"><script type="module">import './b.html?raw';</script>"#, &vazios(&["p/b.html"]));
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

#[test]
fn o_absoluto_que_nao_se_acha_nas_pastas_vale_na_public_delas() {
    let html = r#"<link rel=stylesheet href="/vite.svg"><script src="/raw.js"></script><link rel=stylesheet href="/perto.css"><link rel=stylesheet href="vite.svg">
<script type="module">import '/outro'; new URL('/y.png', import.meta.url);</script>"#;
    // Toda pasta vem antes de qualquer `public/`: o `raw.js` da raiz ganha do `a/b/public`.
    let arquivos = vazios(&[
        "a/b/public/vite.svg", "public/vite.svg", "a/b/public/raw.js", "raw.js", "a/public/perto.css", "public/perto.css",
        "public/outro.ts", "a/b/public/y.png",
    ]);
    let c = citado("a/b/index.html", html, &arquivos);
    assert_eq!(c.internos, ["a/b/public/vite.svg", "raw.js", "a/public/perto.css", "public/outro.ts", "a/b/public/y.png"]);
    // O relativo que não se acha também vale nas `public/`, mas aqui há duas.
    assert_eq!((c.duvidas, c.recursos), (vec![("vite.svg".to_string(), "mais de um arquivo pode ser o citado".to_string())], vec![]));
}

#[test]
fn a_pasta_nao_e_citacao_e_o_src_de_uma_com_entrada_e_duvida() {
    let html = r#"<link rel=stylesheet href="/"><link rel=stylesheet href="./"><link rel=stylesheet href=".."><link rel=stylesheet href="/sub?v=1"><link rel=stylesheet href="com-index">
<script src="sub"></script><script src="./com-index"></script><script src="pacote/"></script>"#;
    let arquivos = [("p/sub/x.js", ""), ("p/com-index/index.ts", ""), ("p/pacote/package.json", "{}")];
    let c = citado("p/index.html", html, &arquivos);
    assert_eq!(c.externos, ["/", "./", "..", "/sub?v=1", "com-index", "sub"]);
    let falta = "o arquivo citado não existe".to_string();
    assert_eq!(c.duvidas, [("./com-index".to_string(), falta.clone()), ("pacote/".to_string(), falta)]);
    assert_eq!((c.internos.len(), c.recursos), (0, vec![]));
}

// O que isso muda nas medidas.

/// Os grupos de `caminho`, ou nenhum quando a coesão dele não viola.
fn grupos(r: &Resultado, caminho: &str) -> Vec<Vec<String>> {
    let dele = r.violacoes.iter().find(|m| m.caminho == caminho && m.coesao.viola);
    dele.map_or(Vec::new(), |m| m.coesao.componentes.iter().map(|g| nomes(g)).collect())
}

/// Dois grupos soltos em `app`, cada um com três scripts e um estilo, que não conta.
const DOIS_GRUPOS: [(&str, &str); 8] = [
    ("app/a-nota.js", "import './a-nota.css';\nimport './c-nota.js';\nimport './i-nota.js';\n"),
    ("app/a-nota.css", ""),
    ("app/c-nota.js", ""),
    ("app/i-nota.js", ""),
    ("app/b-frete.js", "import './b-frete.css';\nimport './d-frete.js';\nimport './j-frete.js';\n"),
    ("app/b-frete.css", ""),
    ("app/d-frete.js", ""),
    ("app/j-frete.js", ""),
];

#[test]
fn dois_grupos_ligados_so_pelo_html_viram_um_e_o_html_nao_entra_nas_contas() {
    let t = projeto("une", &DOIS_GRUPOS);
    let antes = tudo(&t);
    let dos_dois = [["app/c-nota.js", "app/a-nota.css", "app/a-nota.js", "app/i-nota.js"], ["app/d-frete.js", "app/b-frete.css", "app/b-frete.js", "app/j-frete.js"]];
    assert_eq!(grupos(&antes, "app"), dos_dois);
    // Numa pasta de fora, citando pelo caminho absoluto: nada se conta nela.
    write(&t.0, "web/index.html", "<script src=\"/app/a-nota.js\"></script>\n<script type=\"module\">\n  import '../app/b-frete.js';\n</script>\n");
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
    // Um grupo (`c`, `d`, `f`) e um par (`e`, que usa algo de fora, e `g`). Um HTML que contasse como o terceiro do par
    // faria um segundo grupo.
    let arquivos = [
        ("app/c-nota.js", "import './d-nota.js';\n"), ("app/d-nota.js", ""), ("app/f-nota.js", "import './d-nota.js';\n"),
        ("app/e-frete.js", "import '../base/x.js';\n"), ("app/g-frete.js", "import './e-frete.js';\n"), ("base/x.js", ""),
    ];
    let t = projeto("um-so", &arquivos);
    write(&t.0, "app/index.html", "<script src=\"e-frete.js\"></script>\n");
    let r = tudo(&t);
    assert_eq!(grupos(&r, "app"), Vec::<Vec<String>>::new());
    let app = modulo(&r, "app");
    assert_eq!((app.coesao.valor, nomes(&app.coesao.isolados)), (1, vec!["app/e-frete.js".to_string(), "app/g-frete.js".to_string()]));
}

#[test]
fn o_html_so_une_e_nunca_cria_uma_acusacao() {
    // Um grupo e três soltos que o HTML cita juntos: se formassem um grupo, a pasta passaria a ser acusada.
    let arquivos = [
        ("app/c-nota.js", "import './d-nota.js';\n"),
        ("app/d-nota.js", ""),
        ("app/e.js", "import '../base/x.js';\n"),
        ("app/f.js", "import '../base/x.js';\n"),
        ("app/i.js", "import '../base/x.js';\n"),
        ("app/j-nota.js", "import './d-nota.js';\n"),
        ("app/estilo.css", ""),
        ("base/x.js", ""),
        ("app/index.html", "<script src=\"e.js\"></script><script src=\"f.js\"></script><script src=\"i.js\"></script><link rel=stylesheet href=\"estilo.css\">\n"),
    ];
    let t = projeto("nunca-acusa", &arquivos);
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // Com dois grupos de antes, os soltos continuam soltos e o que só o HTML cita não aparece.
    write(&t.0, "app/g-frete.js", "import './h-frete.js';\n");
    write(&t.0, "app/h-frete.js", "");
    write(&t.0, "app/k-frete.js", "import './h-frete.js';\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!(grupos(&r, "app"), [["app/d-nota.js", "app/c-nota.js", "app/j-nota.js"], ["app/h-frete.js", "app/g-frete.js", "app/k-frete.js"]]);
    assert_eq!(nomes(&modulo(&r, "app").coesao.isolados), ["app/e.js", "app/f.js", "app/i.js"]);
    // Citando um de um grupo, os soltos entram nele; o número de grupos não muda.
    write(&t.0, "app/index.html", "<script src=\"e.js\"></script><script src=\"c-nota.js\"></script><link rel=stylesheet href=\"estilo.css\">\n");
    let r = analisar(&t.0, &Config::default());
    let com_os_soltos = vec!["app/d-nota.js", "app/c-nota.js", "app/e.js", "app/estilo.css", "app/j-nota.js"];
    assert_eq!(grupos(&r, "app"), [com_os_soltos, vec!["app/h-frete.js", "app/g-frete.js", "app/k-frete.js"]]);
    assert_eq!(nomes(&modulo(&r, "app").coesao.isolados), ["app/f.js", "app/i.js"]);
}

#[test]
fn o_que_so_o_html_cita_serve_de_ponte_entre_dois_grupos() {
    let t = projeto("ponte", &DOIS_GRUPOS);
    write(&t.0, "app/comum.css", "");
    write(&t.0, "app/a.html", "<script src=\"a-nota.js\"></script><link rel=stylesheet href=\"comum.css\">\n");
    write(&t.0, "app/b.html", "<link rel=stylesheet href=\"comum.css\"><script src=\"b-frete.js\"></script>\n");
    assert_eq!(analisar(&t.0, &Config::default()).violacoes, Vec::new());
}

#[test]
fn o_html_de_uma_subpasta_une_os_filhos_das_pastas_de_cima() {
    // O `playground/fs-serve` do vite: `root/src/index.html` importa o que está dois níveis acima.
    let arquivos = [
        ("fs/entry-frete.js", "import './nested/foo.js';\n"),
        ("fs/nested/foo.js", ""),
        ("fs/root/vite.config.js", "import '../safe.json';\nimport '../utils-nota.js';\nimport '../via-nota.js';\n"),
        ("fs/safe.json", "{}"),
        ("fs/utils-nota.js", ""),
        ("fs/via-nota.js", ""),
        ("fs/outro-frete.js", "import './entry-frete.js';\n"),
        ("fs/root/src/code.js", ""),
    ];
    let t = projeto("fs-serve", &arquivos);
    let sem = analisar(&t.0, &Config::default());
    let da_raiz = vec!["fs/utils-nota.js", "fs/root/", "fs/safe.json", "fs/via-nota.js"];
    assert_eq!(grupos(&sem, "fs"), [da_raiz, vec!["fs/entry-frete.js", "fs/nested/", "fs/outro-frete.js"]]);
    let html = "<script type=\"module\">\n  import '../../entry-frete'\n  import '../../safe.json'\n  import './code.js'\n  import 'virtual:foo.svg'\n</script>\n";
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
        ("app/index.js", "import './async-nota.js';\n"),
        ("app/async-nota.js", ""),
        ("app/util-nota.js", "import './async-nota.js';\n"),
        ("app/linked.css", ""),
        ("app/index.html", "<link rel=stylesheet href=\"./linked.css\"><script src=\"./index.js\"></script>\n"),
        ("app/sub.html", "<link rel=stylesheet href=\"./linked.css\">\n"),
    ];
    let t = projeto("citado", &arquivos);
    let r = tudo(&t);
    assert_eq!((grupos(&r, "app"), r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // Um grupo à parte continua à parte, e nele e no outro não há página.
    write(&t.0, "app/x-frete.js", "import './y-frete.js';\n");
    write(&t.0, "app/y-frete.js", "");
    write(&t.0, "app/w-frete.js", "import './y-frete.js';\n");
    let principal = ["app/index.js", "app/async-nota.js", "app/util-nota.js", "app/linked.css", "app/vite.config.js"];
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
        ("app/a-nota.js", "import './modelo.html?raw';\n"),
        ("app/modelo.html", "<p>{{ x }}</p>\n"),
        ("app/c-frete.js", "import './d-frete.js';\nimport '../base/x.js';\n"),
        ("app/d-frete.js", ""),
        ("app/e-frete.js", "import './d-frete.js';\n"),
        ("base/x.js", ""),
    ];
    let t = projeto("sem-nada", &arquivos);
    let r = tudo(&t);
    assert_eq!(grupos(&r, "app"), Vec::<Vec<String>>::new());
    let app = modulo(&r, "app");
    assert_eq!((app.coesao.valor, nomes(&app.coesao.isolados)), (1, vec!["app/a-nota.js".to_string()]));
    // Citada por três, é o que eles têm em comum.
    write(&t.0, "app/b-nota.js", "import './modelo.html?raw';\n");
    write(&t.0, "app/f-nota.js", "import './modelo.html?raw';\n");
    assert_eq!(grupos(&tudo(&t), "app"), [["app/a-nota.js", "app/b-nota.js", "app/f-nota.js"], ["app/d-frete.js", "app/c-frete.js", "app/e-frete.js"]]);
}

#[test]
fn a_subpasta_da_pagina_que_ja_e_item_entra_no_grupo_do_que_ela_carrega() {
    let arquivos = [
        ("app/main-nota.js", "import './x-nota.js';\n"),
        ("app/x-nota.js", ""),
        ("app/demo-frete/a.js", "import '../helper.js';\n"),
        ("app/helper.js", ""),
        ("app/w-nota.js", "import './x-nota.js';\n"),
        ("app/outro-frete.js", "import './helper.js';\n"),
    ];
    let t = projeto("subpasta", &arquivos);
    assert_eq!(grupos(&analisar(&t.0, &Config::default()), "app").len(), 2);
    // A `demo/` carrega o `main.js`: acusá-los de não se falarem seria falso.
    write(&t.0, "app/demo-frete/index.html", "<script src=\"../main-nota.js\"></script>\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // A que só tem a página não é item, e não passa a ser.
    write(&t.0, "app/vazia/index.html", "<script src=\"../main-nota.js\"></script>\n");
    write(&t.0, "app/y-cupom.js", "import './z-cupom.js';\n");
    write(&t.0, "app/z-cupom.js", "");
    write(&t.0, "app/v-cupom.js", "import './z-cupom.js';\n");
    let r = tudo(&t);
    let tudo_de_app = format!("{:?}", modulo(&r, "app").coesao);
    assert!(!tudo_de_app.contains("app/vazia"), "{tudo_de_app}");
}

#[test]
fn o_que_nao_se_sabe_do_html_tira_a_coesao_da_pasta_dele_e_das_de_cima() {
    let mut arquivos = DOIS_GRUPOS.to_vec();
    arquivos.extend([("web/ui/x-nota.js", "import './y-nota.js';\n"), ("web/ui/y-nota.js", ""), ("web/ui/z-frete.js", "import './w-frete.js';\n"), ("web/ui/w-frete.js", "")]);
    arquivos.extend([("web/ui/v-nota.js", "import './y-nota.js';\n"), ("web/ui/u-frete.js", "import './w-frete.js';\n")]);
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
    write(&t.0, "app/index.html", "<script src=\"../gerado/x.js\"></script><script src=\"a-nota.js\"></script>\n");
    let excluida = Config { excluidas: vec!["gerado".into()], ..Config::default() };
    let r = analisar(&t.0, &excluida);
    assert_eq!((caminhos(&r), r.diagnostico.paginas_em_duvida.len()), (vec!["app"], 0));
}

/// Dois grupos soltos na raiz: a violação dela só aparece se a coesão dela for avaliada.
const NA_RAIZ: [(&str, &str); 6] =
    [("a-nota.js", "import './b-nota';\n"), ("b-nota.js", ""), ("e-nota.js", "import './b-nota';\n"), ("c-frete.js", "import './d-frete';\n"), ("d-frete.js", ""), ("f-frete.js", "import './d-frete';\n")];

/// As pastas sem coesão avaliada e os HTML em dúvida.
fn duvidas(r: &Resultado) -> (Vec<&str>, usize) {
    let d = &r.diagnostico;
    (d.coesao_nao_avaliada.iter().map(String::as_str).collect(), d.paginas_em_duvida.len())
}

#[test]
fn o_index_html_padrao_do_vite_nao_deixa_a_raiz_em_duvida() {
    let pagina = "<link rel=\"icon\" type=\"image/svg+xml\" href=\"/vite.svg\" />\n<script type=\"module\" src=\"/src/main.tsx\"></script>\n";
    let mut arquivos = NA_RAIZ.to_vec();
    arquivos.extend([("index.html", pagina), ("src/main.tsx", "import './App';\n"), ("src/App.tsx", "")]);
    let t = projeto("vite", &arquivos);
    let sem = analisar(&t.0, &Config::default());
    assert_eq!((duvidas(&sem), caminhos(&sem)), ((vec![], 0), vec![""]));
    write(&t.0, "public/vite.svg", "<svg/>");
    let com = analisar(&t.0, &Config::default());
    assert_eq!((duvidas(&com), caminhos(&com)), ((vec![], 0), vec![""]));
    // O `/raw.js` é o `public/raw.js`: o HTML o une ao resto.
    write(&t.0, "public/raw.js", "");
    write(&t.0, "index.html", "<script src=\"/raw.js\"></script>\n<script src=\"/a-nota.js\"></script>\n");
    assert_eq!(duvidas(&analisar(&t.0, &Config::default())), (vec![], 0));
}

#[test]
fn o_recurso_que_nao_se_acha_so_e_duvida_se_ha_um_arquivo_com_o_nome() {
    let t = projeto("recurso", &DOIS_GRUPOS);
    // Instalado, mesmo listado pelo Git (sem `.gitignore`), não é arquivo que o projeto sirva.
    git(&t.0, &["init", "-q"]);
    write(&t.0, "node_modules/x/falta.svg", "");
    let citar = |resto: &str| write(&t.0, "app/index.html", format!("<script src=\"a-nota.js\"></script>\n{resto}\n"));
    for resto in [
        "<link rel=stylesheet href=\"/favicon.ico\"><link rel=stylesheet href=\"/site.webmanifest\"><link rel=stylesheet href=\"/manifest.json\"><link rel=stylesheet href=\"falta.svg\">",
        "<link rel=stylesheet href=\"%PUBLIC_URL%/favicon.ico\"><link rel=stylesheet href=\"<%= BASE_URL %>favicon.ico\">",
        "<link rel=stylesheet href=\"/estilo.css\"><script type=\"module\">import './falta.css'; new URL('./falta.png', import.meta.url);</script>",
    ] {
        citar(resto);
        let r = analisar(&t.0, &Config::default());
        assert_eq!((duvidas(&r), caminhos(&r)), ((vec![], 0), vec!["app"]), "{resto}");
    }
    // O `b.css` existe: de outra raiz do servidor, ou por um apelido, o HTML pode estar juntando os grupos.
    for resto in [
        "<link rel=stylesheet href=\"/tema/b-frete.css\">",
        "<link rel=stylesheet href=\"%PUBLIC_URL%/tema/b-frete.css\">",
        "<script type=\"module\">import '@/b-frete.css';</script>",
    ] {
        citar(resto);
        let r = analisar(&t.0, &Config::default());
        assert_eq!((duvidas(&r), caminhos(&r)), ((vec!["", "app"], 1), vec![]), "{resto}");
    }
    // O que pode ser código continua dúvida, haja o que houver.
    for resto in [
        "<script src=\"/falta.js\"></script>",
        "<script src=\"/falta.vue\"></script>",
        "<link rel=stylesheet href=\"/falta\">",
        "<link rel=stylesheet href=\"/app.module\">",
        "<link rel=stylesheet href=\"{% static 'x.css' %}\">",
        "<link rel=stylesheet href=\"/x.{{ formato }}\">",
    ] {
        citar(resto);
        assert_eq!(duvidas(&analisar(&t.0, &Config::default())), (vec!["", "app"], 1), "{resto}");
    }
}

#[test]
fn o_endereco_que_e_uma_pasta_nao_e_duvida() {
    let t = projeto("pasta", &DOIS_GRUPOS);
    write(&t.0, "docs/leia.md", "");
    write(&t.0, "app/index.html", "<link rel=stylesheet href=\"/\"><link rel=stylesheet href=\"./\"><link rel=stylesheet href=\"..\"><link rel=stylesheet href=\"/docs\"><a href=\"x\">x</a><link rel=stylesheet href=\"/docs/?v=1\">\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!((duvidas(&r), caminhos(&r)), ((vec![], 0), vec!["app"]));
    // O `<script src>` para uma pasta com `index` é o caso em que há código do outro lado: o empacotador o carrega.
    write(&t.0, "lib/index.js", "");
    write(&t.0, "app/index.html", "<script src=\"/lib\"></script>\n");
    assert_eq!(duvidas(&analisar(&t.0, &Config::default())), (vec!["", "app"], 1));
}

#[test]
fn o_recurso_com_o_nome_em_outro_lugar_e_duvida_mesmo_sem_ninguem_o_importar() {
    // O servidor pode montar `/estilos` em `app/temas`: é o HTML que liga os dois grupos, e não se sabe.
    let arquivos = [
        ("app/index.html", "<link rel=stylesheet href=\"/estilos/tema.css\"><script src=\"main-nota.js\"></script>\n"),
        ("app/temas/tema.css", ""),
        ("app/main-nota.js", "import './util.js';\n"),
        ("app/util.js", ""),
        ("app/outro-frete.js", "import './temas/cores.js';\n"),
        ("app/temas/cores.js", ""),
        ("app/mais-nota.js", "import './util.js';\n"),
        ("app/menos-frete.js", "import './temas/cores.js';\n"),
    ];
    let t = projeto("sem-importar", &arquivos);
    let r = analisar(&t.0, &Config::default());
    assert_eq!((caminhos(&r), duvidas(&r)), (vec![], (vec!["", "app"], 1)));
    // Sem nenhum arquivo com o nome, não há o que esconder, e a pasta é avaliada.
    std::fs::remove_file(t.0.join("app/temas/tema.css")).unwrap();
    let r = analisar(&t.0, &Config::default());
    assert_eq!((grupos(&r, "app").len(), duvidas(&r)), (2, (vec![], 0)));
}

#[test]
fn duas_paginas_que_citam_o_mesmo_nome_que_nao_ha_ficam_ligadas() {
    let t = projeto("duas", &DOIS_GRUPOS);
    let citar = |um: &str, dois: &str| {
        write(&t.0, "app/um.html", format!("<script src=\"a-nota.js\"></script>{um}\n"));
        write(&t.0, "app/dois.html", format!("<script src=\"b-frete.js\"></script>{dois}\n"));
        analisar(&t.0, &Config::default())
    };
    // Os dois caminhos podem levar ao mesmo arquivo, que o build escreve ou o servidor tem de fora do projeto.
    for (um, dois) in [
        ("<link rel=stylesheet href=\"tema.css\">", "<link rel=stylesheet href=\"/static/tema.css\">"),
        ("<link rel=stylesheet href=\"<%= BASE_URL %>tema.css\">", "<link rel=stylesheet href=\"/tema.css\">"),
        ("<script type=\"module\">import './tema.css';</script>", "<link rel=stylesheet href=\"tema.css\">"),
    ] {
        let r = citar(um, dois);
        assert_eq!((r.violacoes.clone(), duvidas(&r)), (vec![], (vec![], 0)), "{um} {dois}");
    }
    // Com nomes diferentes não há o que as ligue.
    let r = citar("<link rel=stylesheet href=\"um.css\">", "<link rel=stylesheet href=\"dois.css\">");
    assert_eq!((grupos(&r, "app").len(), duvidas(&r)), (2, (vec![], 0)));
    // Havendo um arquivo com o nome, em qualquer pasta, é dúvida.
    write(&t.0, "estilos/tema.css", "");
    let r = citar("<link rel=stylesheet href=\"tema.css\">", "<link rel=stylesheet href=\"/static/tema.css\">");
    assert_eq!((grupos(&r, "app"), duvidas(&r)), (Vec::<Vec<String>>::new(), (vec!["", "app"], 2)));
}

#[test]
fn o_src_de_uma_pasta_com_codigo_de_mesmo_nome_ao_lado_e_duvida() {
    // `./main` é a pasta `main/` para o servidor e o `main.js` para o empacotador.
    let mut arquivos = DOIS_GRUPOS.to_vec();
    arquivos.extend([("app/main.js", "import './x';\n"), ("app/x.js", ""), ("app/main/z.js", "")]);
    let t = projeto("irmao", &arquivos);
    for pagina in [
        "<script src=\"./main\"></script><script src=\"b-frete.js\"></script>",
        "<script src=\"main/\"></script><script src=\"b-frete.js\"></script>",
        "<script type=\"module\">new URL('./main', import.meta.url); import './b-frete.js';</script>",
    ] {
        write(&t.0, "app/index.html", pagina);
        let r = analisar(&t.0, &Config::default());
        assert_eq!((grupos(&r, "app"), duvidas(&r)), (Vec::<Vec<String>>::new(), (vec!["", "app"], 1)), "{pagina}");
    }
    // O `href` não carrega código, e `.` é a própria pasta.
    for pagina in ["<link rel=stylesheet href=\"./main\">", "<script type=\"module\">new URL('.', import.meta.url);</script>"] {
        write(&t.0, "app/index.html", pagina);
        assert_eq!(duvidas(&analisar(&t.0, &Config::default())), (vec![], 0), "{pagina}");
    }
    // O `new URL` de um módulo vale o mesmo.
    std::fs::remove_file(t.0.join("app/index.html")).unwrap();
    write(&t.0, "app/b-frete.js", "import './b-frete.css';\nimport './d-frete.js';\nimport './j-frete.js';\nnew Worker(new URL('./main', import.meta.url));\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!((grupos(&r, "app"), r.diagnostico.nao_resolvidos.len()), (Vec::<Vec<String>>::new(), 1));
}

/// As dependências do módulo, pelo nome do de fora; com limite 0 todas aparecem.
fn de_que_depende<'a>(r: &'a Resultado, caminho: &str) -> Vec<&'a str> {
    let dele = r.violacoes.iter().find(|m| m.caminho == caminho);
    dele.map_or(Vec::new(), |m| m.acoplamento.dependencias().map(|d| d.modulo.as_str()).collect())
}

#[test]
fn o_import_absoluto_vale_na_pasta_do_pacote_e_na_public_dele() {
    let arquivos = [
        ("app/package.json", r#"{"name":"app"}"#),
        // Sem `name` não é pacote: a busca passa por ele.
        ("app/src/package.json", r#"{"type":"module"}"#),
        ("app/public/vite.svg", ""),
        ("app/img/logo.svg", ""),
        ("app/lib/util.js", ""),
        ("raiz/x.css", ""),
        ("app/src/ui/App.js", "import a from '/vite.svg';\nimport b from '/img/logo.svg?url';\nimport '/raiz/x.css';\n"),
        ("app/src/ui/outro.js", "import '/lib/util.js';\n"),
    ];
    let t = projeto("absoluto", &arquivos);
    let r = tudo(&t);
    // O de outro pacote vem antes.
    assert_eq!(de_que_depende(&r, "app/src/ui"), ["raiz", "app/img", "app/lib", "app/public"]);
    assert_eq!((r.diagnostico.nao_resolvidos, r.diagnostico.coesao_nao_avaliada), (vec![], vec![]));
    // O que não se acha é dúvida, código ou recurso, haja ou não um arquivo com o nome.
    write(&t.0, "app/src/ui/falta.js", "import '/falta';\nimport '/src/falta.ts';\nimport '/lib/util';\nimport('/sumiu.png');\n");
    let d = tudo(&t).diagnostico;
    let quem: Vec<&str> = d.nao_resolvidos.iter().map(|n| n.citacao.trecho.as_str()).collect();
    assert_eq!(quem, ["import '/falta';", "import '/src/falta.ts';", "import '/lib/util';", "import('/sumiu.png');"]);
}

#[test]
fn no_modelo_antigo_do_create_vite_o_import_do_icone_se_acha_na_public() {
    let pagina = "<link rel=\"icon\" href=\"/vite.svg\" />\n<script type=\"module\" src=\"/src/main.tsx\"></script>\n";
    let app = "import reactLogo from './assets/react.svg'\nimport viteLogo from '/vite.svg'\n";
    let arquivos = [
        ("package.json", r#"{"name":"vite-project"}"#),
        ("index.html", pagina),
        ("src/main.tsx", "import App from './App.tsx'\n"),
        ("src/App.tsx", app),
        ("src/assets/react.svg", ""),
        ("public/vite.svg", ""),
    ];
    let t = projeto("modelo-antigo", &arquivos);
    let r = tudo(&t);
    assert_eq!((de_que_depende(&r, "src"), &r.diagnostico.coesao_nao_avaliada), (vec!["public"], &vec![]));
    // Sem o ícone, o import não se acha e é dúvida, como o de um código; o do HTML só liga entre si as páginas.
    std::fs::remove_file(t.0.join("public/vite.svg")).unwrap();
    let d = tudo(&t).diagnostico;
    assert_eq!((d.nao_resolvidos.len(), d.paginas_em_duvida.len()), (1, 0));
    assert_eq!(d.coesao_nao_avaliada, ["", "src"]);
}

#[test]
fn o_import_absoluto_que_nao_se_acha_e_duvida_seja_qual_for_a_extensao() {
    // O `button.css.ts` do vanilla-extract é o `button.css` de quem o importa, e o `user.map.ts`, o `user.map`.
    for (tag, arquivo, escrito) in [("extract", "src/temas/button.css.ts", "temas/button.css"), ("map", "src/temas/user.map.ts", "temas/user.map")] {
        let tela = format!("import * as t from '/src/{escrito}';\nimport './u-nota';\n");
        let outro = format!("import './{escrito}';\n");
        let arquivos = [
            ("src/tela.ts", tela.as_str()), ("src/u-nota.ts", ""), ("src/v-nota.ts", "import './u-nota';\n"),
            (arquivo, ""), ("src/outro-frete.ts", outro.as_str()), ("src/w-frete.ts", "import './outro-frete';\n"),
        ];
        let t = projeto(tag, &arquivos);
        let r = analisar(&t.0, &Config::default());
        assert_eq!((grupos(&r, "src"), duvidas(&r)), (Vec::<Vec<String>>::new(), (vec!["", "src"], 0)), "{escrito}");
        assert_eq!(r.diagnostico.nao_resolvidos.len(), 1, "{escrito}");
    }
}

#[test]
fn o_nome_codificado_e_decodificado_antes_de_se_procurar() {
    // O `meu tema.css` pode ser o que a página cita em qualquer destas formas. O `%BA` de `%BASE_URL%` não é um código.
    let arquivos = vazios(&["app/temas/meu tema.css"]);
    for html in [
        "<link rel=stylesheet href=\"{{ cdn }}/meu%20tema.css\">",
        "<link rel=stylesheet href=\"%BASE_URL%/meu%20tema.css\">",
        "<link rel=stylesheet href=\"<%= BASE_URL %>meu%20tema.css\">",
        "<link rel=stylesheet href=\"/estilos/meu%20tema.css?v=1\">",
        "<script type=\"module\">import '{{ cdn }}/meu%20tema.css';</script>",
        "<script type=\"module\">import '/meu%20tema.css';</script>",
        "<script type=\"module\">import './meu%20tema.css';</script>",
        "<script type=\"module\">new URL('./meu%20tema.css', import.meta.url);</script>",
    ] {
        let c = citado("app/index.html", html, &arquivos);
        assert_eq!((c.duvidas.len(), c.recursos, c.internos.len()), (1, vec![], 0), "{html}");
    }
    // Sem arquivo nenhum, o nome que liga as páginas é o decodificado, e o `%23` não vira um fragmento.
    let html = "<link rel=stylesheet href=\"{{ cdn }}/meu%20tema.css\"><link rel=stylesheet href=\"./meu%20tema.css\"><link rel=stylesheet href=\"/a%23b.css\">\n\
        <script type=\"module\">import '/x/meu%20tema.css';</script>";
    let c = citado("app/index.html", html, &[]);
    assert_eq!(c.recursos.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["meu tema.css", "meu tema.css", "a#b.css", "meu tema.css"]);
    let mut arquivos = DOIS_GRUPOS.to_vec();
    arquivos.extend([("app/temas/meu tema.css", ""), ("app/index.html", "<script src=\"a-nota.js\"></script><link rel=stylesheet href=\"{{ cdn }}/meu%20tema.css\">\n")]);
    let r = analisar(&projeto("codificado", &arquivos).0, &Config::default());
    assert_eq!((caminhos(&r), duvidas(&r)), (vec![], (vec!["", "app"], 1)));
}

#[test]
fn o_icone_dos_projetos_padrao_se_acha_na_public_e_a_raiz_e_avaliada() {
    let cra = "<link rel=\"icon\" href=\"%PUBLIC_URL%/favicon.ico\" />\n<link rel=\"manifest\" href=\"%PUBLIC_URL%/manifest.json\" />\n";
    let vue = "<link rel=\"icon\" href=\"<%= BASE_URL %>favicon.ico\">\n";
    let angular = "<base href=\"/\">\n<link rel=\"icon\" type=\"image/x-icon\" href=\"favicon.ico\">\n";
    for (tag, pagina, html) in [("cra", "public/index.html", cra), ("vue", "public/index.html", vue), ("angular", "src/index.html", angular)] {
        let mut arquivos = NA_RAIZ.to_vec();
        arquivos.extend([(pagina, html), ("public/favicon.ico", ""), ("public/manifest.json", "{}")]);
        let r = analisar(&projeto(tag, &arquivos).0, &Config::default());
        assert_eq!((duvidas(&r), caminhos(&r)), ((vec![], 0), vec![""]), "{tag}");
    }
}

#[test]
fn depois_do_marcador_do_comeco_e_no_relativo_que_falta_vale_o_que_so_ha_num_lugar() {
    let html = r#"<link rel=stylesheet href="%PUBLIC_URL%/favicon.ico"><link rel=stylesheet href="<%= BASE_URL %>logo.png?v=%VERSAO%"><script src="${base}/env.js"></script>
<link rel=stylesheet href="favicon.ico"><link rel=stylesheet href="./img/a%20b.svg"><link rel=stylesheet href="{{ x }}/perto.css"><link rel=stylesheet href="{% static %}img/a%20b.svg">
<link rel=stylesheet href="{{ x }}/dois.css"><link rel=stylesheet href="dois.ico">
<link rel=stylesheet href="{{ x }}/{{ y }}/favicon.ico"><link rel=stylesheet href="/{{ x }}/favicon.ico"><link rel=stylesheet href="img/{{ x }}.svg"><link rel=stylesheet href="{{ x }}/favicon.ico{{ v }}">
<link rel=stylesheet href="{{ x }}/../favicon.ico"><link rel=stylesheet href="../favicon.ico">"#;
    let arquivos = vazios(&[
        "public/favicon.ico", "public/logo.png", "public/env.js", "public/img/a b.svg", "a/src/perto.css", "a/src/dois.css",
        "public/dois.css", "a/public/dois.ico", "public/dois.ico",
    ]);
    let c = citado("a/src/index.html", html, &arquivos);
    let achados = [
        "public/favicon.ico", "public/logo.png", "public/env.js", "public/favicon.ico", "public/img/a b.svg", "a/src/perto.css",
        "public/img/a b.svg",
    ];
    assert_eq!(c.internos, achados);
    let em_duvida: Vec<&str> = c.duvidas.iter().map(|d| d.0.as_str()).collect();
    let esperados = [
        "{{ x }}/dois.css", "dois.ico", "{{ x }}/{{ y }}/favicon.ico", "/{{ x }}/favicon.ico", "img/{{ x }}.svg", "{{ x }}/favicon.ico{{ v }}",
        // Com `..` não se sabe de onde se parte.
        "{{ x }}/../favicon.ico", "../favicon.ico",
    ];
    assert_eq!((em_duvida, c.recursos), (esperados.to_vec(), vec![]));
    // No Create React App a pasta do HTML é a `public/` da raiz: um candidato só.
    let c = citado("public/index.html", "<link rel=stylesheet href=\"%PUBLIC_URL%/favicon.ico\">", &arquivos);
    assert_eq!((c.internos, c.duvidas), (vec!["public/favicon.ico".to_string()], vec![]));
}

#[test]
fn o_marcador_de_porcento_tem_qualquer_nome_e_o_codigo_de_url_nao_e_um() {
    let mut arquivos = DOIS_GRUPOS.to_vec();
    arquivos.extend([("app/temas/claroescuro.css", ""), ("public/favicon.ico", "")]);
    let t = projeto("porcento", &arquivos);
    // O que o Vite troca (`/%(\S+?)%/g`), seja o nome como for, até o que começa por dois hexadecimais (`%base%`).
    for caminho in ["temas/%VITE_THEME%.css", "temas/%VITE_theme%.css", "temas/%skin%.css", "%base%escuro.css", "temas/%sveltekit.theme%.css"] {
        write(&t.0, "app/index.html", format!("<script src=\"a-nota.js\"></script><link rel=stylesheet href=\"{caminho}\">\n"));
        let r = analisar(&t.0, &Config::default());
        assert_eq!((duvidas(&r), caminhos(&r)), ((vec!["", "app"], 1), vec![]), "{caminho}");
    }
    // Os códigos de URL não formam marcador: o nome se procura inteiro, e sem arquivo com ele não há dúvida.
    let vazio = vazios(&["app/a-nota.css"]);
    // Um `%` só, ou com espaço entre os dois, também não é marcador.
    for (caminho, nome) in [
        ("meu%20tema.css", "meu tema.css"),
        ("meu%20tema%20claro.css", "meu tema claro.css"),
        ("%C3%A9t%C3%A9.css", "été.css"),
        ("100%.css", "100%.css"),
        ("50% e 60%.css", "50% e 60%.css"),
    ] {
        let c = citado("app/index.html", &format!("<link rel=stylesheet href=\"{caminho}\">"), &vazio);
        let recursos: Vec<&str> = c.recursos.iter().map(|r| r.1.as_str()).collect();
        assert_eq!((recursos, c.duvidas), (vec![nome], vec![]), "{caminho}");
    }
    // No começo do endereço, o que vem depois do marcador se acha como depois do `%PUBLIC_URL%`.
    for marcador in ["%skin%", "%sveltekit.assets%", "%BASE_URL%"] {
        let c = citado("app/index.html", &format!("<link rel=stylesheet href=\"{marcador}/favicon.ico\">"), &vazios(&["public/favicon.ico"]));
        assert_eq!((c.internos, c.duvidas), (vec!["public/favicon.ico".to_string()], vec![]), "{marcador}");
    }
}

/// O `browse.html` do `caddy`: o `canonical` é o endereço da própria página, com um marcador, e não um arquivo.
#[test]
fn o_link_so_cita_quando_o_rel_carrega_o_que_aponta() {
    let html = r#"<link rel="canonical" href="{{.Path}}/">
<link rel="alternate" type="application/rss+xml" href="/feed.xml"><link rel="next" href="./dois"><link rel="prev" href="{{ x }}">
<link rel="author" href="humans.txt"><link rel="preconnect dns-prefetch" href="/api"><link href="sem-rel.css"><link rel="" href="vazio.css">
<link rel="stylesheet" href="a.css"><link REL="Alternate StyleSheet" href="b.css"><link rel="shortcut icon" href="c.ico">
<link rel="apple-touch-icon-precomposed" href="d.png"><link rel="mask-icon" href="e.svg"><link rel="manifest" href="f.webmanifest">
<link rel="modulepreload" href="g.js"><link rel="preload" href="h.woff2"><link href="i.js" rel=prefetch>"#;
    let carregados = ["p/a.css", "p/b.css", "p/c.ico", "p/d.png", "p/e.svg", "p/f.webmanifest", "p/g.js", "p/h.woff2", "p/i.js"];
    let mut arquivos = vazios(&carregados);
    arquivos.extend(vazios(&["p/sem-rel.css", "p/vazio.css", "p/dois", "p/humans.txt"]));
    let c = citado("p/index.html", html, &arquivos);
    assert_eq!(c.internos, carregados);
    // Os outros não são citação: nem dúvida, nem externo, nem recurso que falta.
    assert_eq!((c.duvidas, c.externos, c.recursos), (vec![], vec![], vec![]));
}

/// A página em `testdata` do `caddy` cita de propósito scripts que não há.
#[test]
fn o_html_de_testdata_nao_se_le_nem_deixa_duvida() {
    let pagina = "<script src=\"nao-ha.js\"></script><script src=\"../a-nota.js\"></script><script src=\"../b-frete.js\"></script>\n";
    let t = projeto(
        "testdata",
        &[
            ("app/a-nota.js", "import './x-nota';\n"), ("app/x-nota.js", ""), ("app/c-nota.js", "import './x-nota';\n"),
            ("app/b-frete.js", "import './y-frete';\n"), ("app/y-frete.js", ""), ("app/d-frete.js", "import './y-frete';\n"),
            ("app/testdata/index.html", pagina),
        ],
    );
    // Nem une os dois grupos nem os deixa em dúvida.
    let r = analisar(&t.0, &Config::default());
    assert_eq!(caminhos(&r), ["app"]);
    let d = &r.diagnostico;
    assert_eq!((d.paginas_lidas, d.paginas_em_duvida.len(), d.coesao_nao_avaliada.len()), (0, 0, 0));
    // Só `testdata`: numa pasta de outro nome, a mesma página se lê.
    write(&t.0, "app/testdata2/index.html", pagina);
    let d = analisar(&t.0, &Config::default()).diagnostico;
    assert_eq!((d.paginas_lidas, d.paginas_em_duvida.len(), d.coesao_nao_avaliada.len()), (1, 1, 3));
}
