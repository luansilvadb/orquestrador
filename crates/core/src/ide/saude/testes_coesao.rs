//! O que conta para formar um grupo de coesão (`medidas`): o que acompanha o código, o nome-base e a subpasta, pelo motor
//! inteiro no disco, e a comparação com a regra de antes em grafos aleatórios.
use super::medidas::{self, e_de_teste, nome_base, Alvo, Aresta, Pagina};
use super::testes::{analisar, caminhos, modulo, nomes};
use super::testes_assunto::fechar;
use super::{texto_para_chat, Citacao, Coesao, Config, Diagnostico, Resultado};
use crate::testutil::{write, Tmp};
use std::collections::{BTreeMap, BTreeSet, HashSet};

fn medir(tag: &str, arquivos: &[(&str, &str)]) -> Resultado {
    let tmp = Tmp::new("orq-saude-coesao", tag);
    for (caminho, texto) in arquivos {
        write(&tmp.0, caminho, texto);
    }
    analisar(&tmp.0, &Config::default())
}

/// Sem violação e sem dúvida que a explique: a pasta foi mesmo avaliada.
fn nada_acusado(r: &Resultado) {
    let d = &r.diagnostico;
    assert_eq!((caminhos(r), &d.coesao_nao_avaliada, &d.nao_resolvidos), (Vec::new(), &Vec::new(), &Vec::new()));
    assert!(d.dependencias_resolvidas > 0);
}

fn grupos(r: &Resultado, caminho: &str) -> Vec<Vec<String>> {
    modulo(r, caminho).coesao.componentes.iter().map(|g| nomes(g)).collect()
}

const APP: &str = "import './components/Button';\nimport './components/Input';\nimport './components/Modal';\n";
const COMPONENTES: [&str; 3] = ["Button", "Input", "Modal"];

#[test]
fn componentes_independentes_com_o_que_os_acompanha_nao_sao_acusados() {
    // Cada variante é o que acompanha cada componente, como (fim do nome, conteúdo), e o que o componente importa.
    const TESTE: (&str, &str) = (".test.tsx", "import './X';\n");
    const CSS: (&str, &str) = (".module.css", "");
    const STORY: (&str, &str) = (".stories.tsx", "import './X';\n");
    let com_css = "import './X.module.css';\n";
    type Variante<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let variantes: [Variante; 5] =
        [("nada", &[], ""), ("teste", &[TESTE], ""), ("css", &[CSS], com_css), ("story", &[STORY], ""), ("tudo", &[TESTE, CSS, STORY], com_css)];
    for (tag, acompanhantes, do_componente) in variantes {
        let mut arquivos = vec![("src/App.tsx".to_string(), APP.to_string())];
        for c in COMPONENTES {
            arquivos.push((format!("src/components/{c}.tsx"), do_componente.replace('X', c)));
            for (fim, conteudo) in acompanhantes {
                arquivos.push((format!("src/components/{c}{fim}"), conteudo.replace('X', c)));
            }
        }
        let arquivos: Vec<(&str, &str)> = arquivos.iter().map(|(c, t)| (c.as_str(), t.as_str())).collect();
        let r = medir(tag, &arquivos);
        nada_acusado(&r);
        assert_eq!(r.diagnostico.dependencias_resolvidas, 3 * (1 + acompanhantes.len()), "{tag}");
    }
}

#[test]
fn o_app_padrao_do_angular_nao_e_acusado() {
    // Os imports do que o `ng new` escreve: quem junta `app.config.ts` e `app.ts` é o `main.ts`, de fora da pasta.
    let r = medir(
        "angular",
        &[
            ("package.json", "{\"dependencies\": {\"@angular/core\": \"21\", \"@angular/router\": \"21\"}}"),
            ("src/main.ts", "import { appConfig } from './app/app.config';\nimport { App } from './app/app';\n"),
            ("src/app/app.config.ts", "import { routes } from './app.routes';\n"),
            ("src/app/app.routes.ts", "import { Routes } from '@angular/router';\n"),
            ("src/app/app.ts", "import { Component } from '@angular/core';\n@Component({ templateUrl: './app.html', styleUrl: './app.css' })\nexport class App {}\n"),
            ("src/app/app.spec.ts", "import { App } from './app';\n"),
            ("src/app/app.html", "<router-outlet />\n"),
            ("src/app/app.css", ""),
        ],
    );
    nada_acusado(&r);
}

/// Dois assuntos em `m`, cada um com três arquivos de código, que não se conversam.
const DOIS_ASSUNTOS: [(&str, &str); 6] = [
    ("m/pedido.ts", "import './pedidoItem';\nimport './pedidoTotal';\n"),
    ("m/pedidoItem.ts", ""),
    ("m/pedidoTotal.ts", ""),
    ("m/usuario.ts", "import './usuarioPerfil';\nimport './usuarioSessao';\n"),
    ("m/usuarioPerfil.ts", ""),
    ("m/usuarioSessao.ts", ""),
];

#[test]
fn dois_assuntos_de_verdade_continuam_acusados_com_e_sem_o_que_os_acompanha() {
    let r = medir("dois", &DOIS_ASSUNTOS);
    assert_eq!(caminhos(&r), ["m"]);
    assert_eq!(
        grupos(&r, "m"),
        [["m/pedidoItem.ts", "m/pedido.ts", "m/pedidoTotal.ts"], ["m/usuarioPerfil.ts", "m/usuario.ts", "m/usuarioSessao.ts"]]
    );

    let mut arquivos = DOIS_ASSUNTOS.to_vec();
    arquivos.extend([
        ("m/pedido.test.ts", "import './pedido';\nimport './pedido.css';\n"),
        ("m/pedido.css", ""),
        ("m/usuario.spec.ts", "import './usuario';\n"),
    ]);
    let r = medir("dois-acompanhados", &arquivos);
    assert_eq!((caminhos(&r), modulo(&r, "m").coesao.valor), (vec!["m"], 2));
    // Os acompanhantes continuam no grupo.
    assert_eq!(
        grupos(&r, "m"),
        [
            vec!["m/pedido.ts", "m/pedido.css", "m/pedido.test.ts", "m/pedidoItem.ts", "m/pedidoTotal.ts"],
            vec!["m/usuario.ts", "m/usuario.spec.ts", "m/usuarioPerfil.ts", "m/usuarioSessao.ts"],
        ]
    );
}

#[test]
fn grupo_so_de_testes_ou_de_um_codigo_com_os_testes_dele_nao_acusa() {
    let r = medir(
        "so-testes",
        &[
            ("m/a.test.ts", "import './b.test';\nimport './e.test';\n"),
            ("m/b.test.ts", ""),
            ("m/e.test.ts", ""),
            ("m/c.spec.ts", "import './d.cy';\nimport './f.cy';\n"),
            ("m/d.cy.ts", ""),
            ("m/f.cy.ts", ""),
            // Um código só, com os testes que o usam, de outros nomes.
            ("n/fumaca.test.ts", "import './soma';\n"),
            ("n/carga.test.ts", "import './soma';\n"),
            ("n/soma.ts", ""),
            ("n/limites.spec.ts", "import './texto';\n"),
            ("n/bordas.spec.ts", "import './texto';\n"),
            ("n/texto.ts", ""),
            // Nada do que está numa pasta de teste conta, nem a pasta para as de cima.
            ("o/__tests__/um.ts", "import './dois';\nimport './cinco';\n"),
            ("o/__tests__/dois.ts", ""),
            ("o/__tests__/cinco.ts", ""),
            ("o/__tests__/tres.ts", "import './quatro';\nimport './seis';\n"),
            ("o/__tests__/quatro.ts", ""),
            ("o/__tests__/seis.ts", ""),
            ("o/__mocks__/api.ts", ""),
            ("o/x.ts", "import './__tests__/um';\nimport './v';\n"),
            ("o/v.ts", ""),
            ("o/y.ts", "import './__mocks__/api';\nimport './w';\n"),
            ("o/w.ts", ""),
        ],
    );
    nada_acusado(&r);
}

#[test]
fn o_que_deixa_de_ser_grupo_vai_para_os_isolados() {
    let tmp = Tmp::new("orq-saude-coesao", "isolados");
    for (caminho, texto) in DOIS_ASSUNTOS.into_iter().chain([("m/botao.ts", "import './botao.css';\n"), ("m/botao.css", "")]) {
        write(&tmp.0, caminho, texto);
    }
    let r = analisar(&tmp.0, &Config::default());
    let c = &modulo(&r, "m").coesao;
    assert_eq!((c.valor, nomes(&c.isolados)), (2, vec!["m/botao.css".to_string(), "m/botao.ts".to_string()]));
    // A partida diz o mesmo número.
    let texto = texto_para_chat(&tmp.0, &Config::default(), &r.violacoes);
    assert!(texto.contains("; arquivos 7; grupos por import 2\n"), "{texto}");
}

#[test]
fn a_subpasta_so_conta_se_tem_codigo_que_conta() {
    let r = medir(
        "sem-codigo",
        &[
            ("m/cartao.ts", "import './estilos/cartao.css';\nimport './cartaoItem';\n"),
            ("m/cartaoItem.ts", ""),
            ("m/estilos/cartao.css", ""),
            ("m/menu.ts", "import './imagens/menu.svg';\nimport './menuItem';\n"),
            ("m/menuItem.ts", ""),
            ("m/imagens/menu.svg", ""),
            ("m/lista.ts", "import './amostras/lista';\nimport './listaItem';\n"),
            ("m/listaItem.ts", ""),
            ("m/amostras/__snapshots__/lista.js", ""),
            ("m/amostras/lista.stories.ts", ""),
            ("m/amostras/lista.ts", ""),
        ],
    );
    // `estilos/` e `imagens/` não são o terceiro item. `amostras/` tem um arquivo que conta, e faz um grupo só.
    nada_acusado(&r);

    // Fundo que seja, o arquivo de código faz a subpasta contar.
    let r = medir(
        "com-codigo",
        &[
            ("m/cartao.ts", "import './topo/a/b/c';\nimport './cartaoItem';\n"),
            ("m/cartaoItem.ts", "import './topo/a/b/c';\n"),
            ("m/topo/a/b/c.ts", ""),
            ("m/menu.ts", "import './rodape/d';\nimport './menuItem';\n"),
            ("m/menuItem.ts", "import './rodape/d';\n"),
            ("m/rodape/d.ts", ""),
        ],
    );
    assert_eq!(grupos(&r, "m"), [["m/rodape/", "m/menu.ts", "m/menuItem.ts"], ["m/topo/", "m/cartao.ts", "m/cartaoItem.ts"]]);
}

#[test]
fn o_mesmo_nome_base_e_um_item_so_mesmo_sem_import() {
    // `Foo.ts` e a pasta `foo/` são um item: os dois lados viram um grupo, e não há o que acusar.
    let r = medir(
        "nome",
        &[
            ("m/Foo.ts", "import './util';\nimport './aux';\n"),
            ("m/util.ts", ""),
            ("m/aux.ts", ""),
            ("m/foo/a.ts", ""),
            ("m/outro.ts", "import './foo/a';\nimport './extra';\n"),
            ("m/extra.ts", ""),
        ],
    );
    nada_acusado(&r);
    // E três arquivos de um nome só não são grupo.
    let r = medir(
        "um-nome",
        &[
            ("m/pedido.ts", "import './pedido.types';\nimport './pedido.utils';\n"),
            ("m/pedido.types.ts", ""),
            ("m/pedido.utils.ts", ""),
            ("m/Usuario.ts", "import './usuario.hooks';\nimport './usuario.api';\n"),
            ("m/usuario.hooks.ts", ""),
            ("m/usuario.api.ts", ""),
        ],
    );
    nada_acusado(&r);
}

/// Como `medir`, com as páginas na raiz, cada uma citando os seus scripts; confere que todas foram lidas.
fn medir_com_paginas(tag: &str, arquivos: &[(&str, &str)], paginas: &[&[&str]]) -> Resultado {
    let paginas: Vec<(String, String)> = paginas
        .iter()
        .enumerate()
        .map(|(i, citados)| (format!("{i}.html"), citados.iter().map(|c| format!("<script src=\"{c}\"></script>\n")).collect()))
        .collect();
    let mut todos = arquivos.to_vec();
    todos.extend(paginas.iter().map(|(c, t)| (c.as_str(), t.as_str())));
    let r = medir(tag, &todos);
    assert_eq!(r.diagnostico.paginas_lidas, paginas.len());
    r
}

#[test]
fn a_pagina_nao_completa_o_grupo_que_o_par_nao_forma() {
    // `a.js`, `h.js` e o estilo não são grupo: sem a página só há o de `c.js`.
    let arquivos = [
        ("m/a.js", "import './a.css';\nimport './h.js';\n"),
        ("m/a.css", ""),
        ("m/h.js", ""),
        ("m/b.js", ""),
        ("m/c.js", "import './d.js';\nimport './f.js';\n"),
        ("m/d.js", ""),
        ("m/f.js", ""),
    ];
    nada_acusado(&medir("sem-pagina", &arquivos));
    nada_acusado(&medir_com_paginas("com-pagina", &arquivos, &[&["m/a.js", "m/b.js"]]));
}

#[test]
fn o_nome_base_do_que_so_a_pagina_traz_nao_completa_um_grupo() {
    // `foo.js` só está ali pela página: com o estilo de mesmo nome, não soma um nome ao grupo de `bar.js`.
    let arquivos = [
        ("m/bar.js", "import './foo.css';\nimport './qux.js';\n"),
        ("m/qux.js", ""),
        ("m/foo.css", ""),
        ("m/foo.js", ""),
        ("m/baz.js", ""),
        ("m/c.js", "import './d.js';\nimport './e.js';\n"),
        ("m/d.js", ""),
        ("m/e.js", ""),
    ];
    nada_acusado(&medir_com_paginas("nome-da-pagina", &arquivos, &[&["m/foo.js", "m/baz.js"]]));
}

#[test]
fn pares_de_script_e_estilo_citados_por_paginas_nao_viram_grupos() {
    let arquivos = [
        ("m/a.js", "import './a.css';\n"),
        ("m/a.css", ""),
        ("m/b.js", "import './b.css';\n"),
        ("m/b.css", ""),
        ("m/c.js", "import './c.css';\n"),
        ("m/c.css", ""),
        ("m/d.js", "import './d.css';\n"),
        ("m/d.css", ""),
        ("m/e.js", "import './e.css';\n"),
        ("m/e.css", ""),
        ("m/f.js", "import './f.css';\n"),
        ("m/f.css", ""),
    ];
    let paginas: [&[&str]; 2] = [&["m/a.js", "m/b.js", "m/e.js"], &["m/c.js", "m/d.js", "m/f.js"]];
    nada_acusado(&medir_com_paginas("seis-pares", &arquivos, &paginas));
}

#[test]
fn o_item_principal_e_o_mais_citado_dos_que_contam() {
    let r = medir(
        "principal",
        &[
            ("m/a-nota.ts", "import './b-nota';\nimport './tema.scss';\n"),
            ("m/b-nota.ts", "import './tema.scss';\n"),
            ("m/c-nota.ts", "import './tema.scss';\n"),
            ("m/tema.scss", ""),
            ("m/x-frete.ts", "import './y-frete';\n"),
            ("m/y-frete.ts", ""),
            ("m/w-frete.ts", "import './y-frete';\n"),
        ],
    );
    assert_eq!(grupos(&r, "m"), [vec!["m/b-nota.ts", "m/a-nota.ts", "m/c-nota.ts", "m/tema.scss"], vec!["m/y-frete.ts", "m/w-frete.ts", "m/x-frete.ts"]]);
}

/// Um grupo de três e um par.
const GRUPO_E_PAR: [(&str, &str); 5] = [
    ("m/pedido.ts", "import './pedidoItem';\nimport './pedidoTotal';\n"),
    ("m/pedidoItem.ts", ""),
    ("m/pedidoTotal.ts", ""),
    ("m/radio.ts", "import './radioSelecao';\n"),
    ("m/radioSelecao.ts", ""),
];

#[test]
fn um_par_ao_lado_de_um_grupo_de_tres_nao_e_outro_assunto() {
    nada_acusado(&medir("grupo-e-par", &GRUPO_E_PAR));
}

#[test]
fn dois_grupos_de_tres_sao_acusados_e_o_par_vai_para_os_isolados() {
    let mut arquivos = GRUPO_E_PAR.to_vec();
    arquivos.extend([
        ("m/usuario.ts", "import './usuarioPerfil';\nimport './usuarioSessao';\n"),
        ("m/usuarioPerfil.ts", ""),
        ("m/usuarioSessao.ts", ""),
    ]);
    let r = medir("dois-de-tres", &arquivos);
    assert_eq!((caminhos(&r), modulo(&r, "m").coesao.valor), (vec!["m"], 2));
    assert_eq!(nomes(&modulo(&r, "m").coesao.isolados), ["m/radio.ts", "m/radioSelecao.ts"]);
}

#[test]
fn tres_itens_em_que_um_e_so_teste_ou_estilo_nao_formam_grupo() {
    // Ao lado de um grupo de três, um par ganha um terceiro: (arquivo, o que ele tem, o que o `usuario.ts` importa a
    // mais, grupos acusados). Com o mesmo terceiro em código, a pasta é acusada.
    for (tag, terceiro, dele, a_mais, grupos_dela) in [
        ("terceiro-teste", "m/sessao.test.ts", "import './usuario';\n", "", 0),
        ("terceiro-no-lugar-do-teste", "m/sessao.ts", "import './usuario';\n", "", 2),
        ("terceiro-estilo", "m/tema.css", "", "import './tema.css';\n", 0),
        ("terceiro-no-lugar-do-estilo", "m/tema.ts", "", "import './tema';\n", 2),
    ] {
        let usuario = format!("import './usuarioPerfil';\n{a_mais}");
        let mut arquivos = GRUPO_E_PAR[..3].to_vec();
        arquivos.extend([("m/usuario.ts", usuario.as_str()), ("m/usuarioPerfil.ts", ""), (terceiro, dele)]);
        let r = medir(tag, &arquivos);
        let achados = r.violacoes.iter().find(|m| m.caminho == "m").map_or(0, |m| m.coesao.valor);
        assert_eq!((achados, r.diagnostico.dependencias_resolvidas), (grupos_dela, 4), "{tag}");
    }
}

#[test]
fn o_nome_em_comum_pode_completar_os_tres() {
    // Nenhum par de imports chega a três: o estilo de mesmo nome do `pedido.ts` junta os dois, e são três nomes.
    let mut arquivos = vec![
        ("m/pedido.ts", "import './pedidoItem';\n"),
        ("m/pedidoItem.ts", ""),
        ("m/tela.ts", "import './pedido.css';\n"),
        ("m/pedido.css", ""),
    ];
    arquivos.extend([("m/a-nota.ts", "import './b-nota';\nimport './c-nota';\n"), ("m/b-nota.ts", ""), ("m/c-nota.ts", "")]);
    let r = medir("nome-completa", &arquivos);
    let principais: Vec<usize> = modulo(&r, "m").coesao.componentes.iter().map(Vec::len).collect();
    assert_eq!((caminhos(&r), principais), (vec!["m"], vec![4, 3]));
}

#[test]
fn sem_violacao_o_texto_do_chat_e_so_a_primeira_linha() {
    let tmp = Tmp::new("orq-saude-coesao", "vazio");
    assert_eq!(texto_para_chat(&tmp.0, &Config::default(), []), "Saúde do código: nenhum módulo para mostrar.\n");
}

#[test]
fn teste_e_story_pelo_nome_ou_pela_pasta() {
    let de_teste = [
        "a.test.ts", "m/a.spec.tsx", "a.cy.js", "Botao.stories.tsx", "Botao.story.jsx", "p/soma_test.go", "src/soma_test.rs",
        "src/m/tests.rs", "A.Test.TS", "__tests__/a.ts", "x/__mocks__/api.ts", "x/__snapshots__/a.js", "tests/e2e/a.ts", "Test/a.go",
    ];
    for arquivo in de_teste {
        assert!(e_de_teste(arquivo), "{arquivo}");
    }
    // O nome que só se parece, e a pasta que só contém a palavra.
    for arquivo in ["test.ts", "a.tests.ts", "contest.ts", "latest/a.ts", "testes/a.ts", "a_test.ts", "stories/a.ts", "testutil.rs"] {
        assert!(!e_de_teste(arquivo), "{arquivo}");
    }
}

#[test]
fn o_nome_base_vai_ate_o_primeiro_ponto() {
    let bases = [
        ("m/Button.tsx", "button"), ("m/Button.module.css", "button"), ("button", "button"), ("app.config.ts", "app"),
        ("m.x/foo", "foo"), (".eslintrc.js", ".eslintrc.js"), ("m/.storybook", ".storybook"), ("LICENSE", "license"),
    ];
    for (caminho, base) in bases {
        assert_eq!(nome_base(caminho), base, "{caminho}");
    }
}

// A comparação com a regra só dos imports.

/// Os arquivos que um caso aleatório pode ter, todos sob `m/`. A palavra antes do traço é o assunto do nome: com ela há
/// grupos com marca, grupos que o nome junta e grupos sem marca.
const POOL: [&str; 24] = [
    "m/pedido-a.ts", "m/pedido-a.test.ts", "m/pedido-a.css", "m/pedido-b.ts", "m/pedido-B.spec.tsx", "m/pedido-b.scss", "m/pedido-c.ts", "m/pedido-c.stories.tsx", "m/frete-d.ts", "m/frete-d.svg",
    "m/.rc.js", "m/frete-e.ts", "m/frete-f.ts", "m/cupom-foo.ts", "m/cupom-foo/w.ts", "m/sub/x.ts", "m/__tests__/y.ts", "m/estilos/z.css", "m/g.html",
    "m/cupom-h.ts", "m/cupom-i.ts", "m/frete-j.ts", "m/pedido-k.ts", "m/cupom-l.ts",
];

/// Um sorteio reproduzível (xorshift), sem dependência nova.
pub(super) struct Sorteio(pub(super) u64);

impl Sorteio {
    pub(super) fn ate(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Um grafo de uma pasta: dependências, pares juntos sem import (o pacote implícito) e o que cada página cita.
#[derive(Clone)]
struct Caso {
    arestas: Vec<(&'static str, &'static str)>,
    juntos: Vec<[&'static str; 2]>,
    paginas: Vec<Vec<&'static str>>,
}

fn sortear(s: &mut Sorteio, pool: &[&'static str]) -> Caso {
    let arquivos: Vec<&str> = (0..2 + s.ate(24)).map(|_| pool[s.ate(pool.len())]).collect();
    let um = |s: &mut Sorteio| arquivos[s.ate(arquivos.len())];
    // As dependências ficam dentro de bairros: num grafo uniforme quase tudo vira um grupo só, e dois de três são raros.
    let bairros = 1 + s.ate(3);
    let arestas = (0..s.ate(20))
        .map(|_| {
            let primeiro = s.ate(bairros.min(arquivos.len()));
            let bairro: Vec<&str> = arquivos.iter().skip(primeiro).step_by(bairros).copied().collect();
            (bairro[s.ate(bairro.len())], bairro[s.ate(bairro.len())])
        })
        .filter(|(de, para)| de != para)
        .collect();
    let juntos = (0..s.ate(3).saturating_sub(1)).map(|_| [um(s), um(s)]).filter(|[de, para]| direto(de) && direto(para)).collect();
    let paginas = (0..s.ate(4).saturating_sub(1)).map(|_| (0..1 + s.ate(4)).map(|_| um(s)).collect()).collect();
    Caso { arestas, juntos, paginas }
}

/// A página de fora de `m` que cita o que `Caso::paginas[i]` diz.
const PAGINAS: [&str; 3] = ["p/um.html", "p/dois.html", "p/tres.html"];

fn direto(arquivo: &str) -> bool {
    arquivo.matches('/').count() == 1
}

/// O filho de `m` em que o arquivo está.
fn filho(arquivo: &'static str) -> &'static str {
    let fim = arquivo[2..].find('/').map_or(arquivo.len(), |i| i + 2);
    &arquivo[..fim]
}

/// A coesão de `m` pela regra nova, pela porta do módulo. A aresta para fora, com limite 0, a traz violando ou não.
fn nova(caso: &Caso) -> Coesao {
    nova_com(caso, |_| {})
}

/// `nova`, que também entrega os grupos só por import de `m`, os da medida crua.
fn nova_com(caso: &Caso, mut por_import: impl FnMut(usize)) -> Coesao {
    let fora = ("m/cupom-h.ts", "fora/y.ts");
    let arestas: Vec<Aresta> = caso
        .arestas
        .iter()
        .chain([&fora])
        .map(|&(de, para)| {
            let citacao = Citacao { arquivo: de.into(), linha: 1, coluna: 1, trecho: String::new() };
            Aresta { alvo: Alvo::Arquivos(vec![para.into()]), citacao, de_teste: false }
        })
        .collect();
    let arquivos: Vec<&str> = POOL.iter().copied().chain(["fora/y.ts"]).collect();
    let codigo: Vec<&str> = arquivos.iter().copied().filter(|a| a.ends_with(".ts") || a.ends_with(".tsx") || a.ends_with(".js")).collect();
    let implicitos: Vec<&[&str]> = caso.juntos.iter().map(|par| par.as_slice()).collect();
    let paginas: Vec<Pagina> =
        caso.paginas.iter().zip(PAGINAS).map(|(citados, caminho)| Pagina { caminho, citados: citados.clone(), ausentes: &[] }).collect();
    let refs: Vec<&Aresta> = arestas.iter().collect();
    let em_duvida = HashSet::new();
    let grafo = medidas::grafo(&arquivos, &codigo, &Default::default(), &refs, &implicitos, &paginas, &em_duvida);
    por_import(grafo.grupos_por_import("m").expect("sem dúvida"));
    let modulos = medidas::violacoes(&grafo, &[], Some(0), &mut Diagnostico::default()).0;
    modulos.into_iter().find(|m| m.caminho == "m").expect("`m` depende de fora").coesao
}

/// A regra sem o que acompanha nem o nome-base, escrita de novo e do jeito mais direto: os grupos de `minimo` ou mais
/// itens ligados por import, cada um com os itens que as páginas lhe puxam. Devolve-os e os itens que participam.
fn so_imports(caso: &Caso, minimo: usize) -> (Vec<BTreeSet<&'static str>>, BTreeSet<&'static str>) {
    let pares: Vec<(&str, &str)> = caso
        .arestas
        .iter()
        .map(|&(de, para)| (filho(de), filho(para)))
        .chain(caso.juntos.iter().map(|&[a, b]| (a, b)))
        .collect();
    let das_paginas: Vec<(&str, &str)> = caso.paginas.iter().flat_map(|p| p.windows(2).map(|w| (filho(w[0]), filho(w[1])))).collect();
    let mut participa: BTreeSet<&str> = pares.iter().flat_map(|&(a, b)| [a, b]).collect();
    participa.insert("m/cupom-h.ts");
    let citados = caso.paginas.iter().flatten().map(|&c| filho(c));
    let itens: BTreeSet<&str> = participa.iter().copied().chain(citados).collect();
    let componentes = |pares: &[(&str, &str)]| {
        let mut grupos: Vec<BTreeSet<&'static str>> = itens.iter().map(|&i| BTreeSet::from([i])).collect();
        for &(a, b) in pares {
            let (x, y) = (grupos.iter().position(|g| g.contains(a)).unwrap(), grupos.iter().position(|g| g.contains(b)).unwrap());
            if x != y {
                let dele = grupos.swap_remove(x.max(y));
                grupos[x.min(y)].extend(dele);
            }
        }
        grupos
    };
    let agrupados: BTreeSet<&str> = componentes(&pares).into_iter().filter(|g| g.len() >= minimo).flatten().collect();
    let todos: Vec<(&str, &str)> = pares.iter().chain(&das_paginas).copied().collect();
    let grupos = componentes(&todos).into_iter().filter(|g| g.iter().any(|i| agrupados.contains(i))).collect();
    (grupos, participa)
}

fn como_conjuntos(c: &Coesao) -> BTreeSet<BTreeSet<&str>> {
    c.componentes.iter().map(|g| g.iter().map(|i| i.caminho.as_str()).collect()).collect()
}

/// Se o filho de `m` conta: arquivo de código que não é teste, ou subpasta com um assim.
fn conta(item: &str) -> bool {
    POOL.iter().any(|&a| filho(a) == item && !a.ends_with("css") && !a.ends_with(".svg") && !a.ends_with(".html") && !e_de_teste(a))
}

#[test]
fn nunca_ha_mais_grupos_do_que_os_imports_dao() {
    let mut s = Sorteio(0x5a0de);
    let mut caiu = [0usize; 2];
    let mut uniram = 0usize;
    for caso_n in 0..20_000 {
        let caso = sortear(&mut s, &POOL);
        // Os de dois ou mais, que é o mais que os imports dão.
        let (antes, participa) = so_imports(&caso, 2);
        let c = nova(&caso);
        let depois = como_conjuntos(&c);
        assert!(depois.len() <= antes.len(), "caso {caso_n}: {antes:?} -> {depois:?}");
        // As páginas só unem: cada grupo contém um que já havia sem elas, e nunca há mais.
        let sem = nova(&Caso { paginas: Vec::new(), ..caso.clone() });
        let sem = como_conjuntos(&sem);
        assert!(depois.len() <= sem.len(), "caso {caso_n}: sem as páginas {sem:?}, com elas {depois:?}");
        assert!(depois.iter().all(|g| sem.iter().any(|s| s.is_subset(g))), "caso {caso_n}: sem {sem:?}, com {depois:?}");
        uniram += usize::from(depois.len() < sem.len());
        for grupo in &c.componentes {
            let dele: BTreeSet<&str> = grupo.iter().map(|i| i.caminho.as_str()).collect();
            assert!(antes.iter().any(|a| a.is_subset(&dele)), "caso {caso_n}: {dele:?} não contém grupo de antes: {antes:?}");
            let bases: BTreeSet<String> = dele.iter().copied().filter(|i| conta(i)).map(nome_base).collect();
            assert!(bases.len() >= medidas::MINIMO_DE_ITENS, "caso {caso_n}: {dele:?}");
            assert!(conta(&grupo[0].caminho), "caso {caso_n}: o principal não conta em {dele:?}");
        }
        // Nada some: o que participa está num grupo ou nos isolados.
        let vistos: BTreeSet<&str> = c.componentes.iter().flatten().chain(&c.isolados).map(|i| i.caminho.as_str()).collect();
        assert!(participa.is_subset(&vistos), "caso {caso_n}: {participa:?} em {vistos:?}");
        caiu[usize::from(depois.len() < antes.len())] += 1;
    }
    // O sorteio exercita os dois lados: casos em que a regra tira grupos e casos em que não, e páginas que juntam dois.
    assert!(caiu[0] > 1000 && caiu[1] > 1000 && uniram > 30, "{caiu:?}, {uniram}");
}

/// O assunto do jeito mais direto, para os nomes deste arquivo (`tema-letra`, em que a letra é curta demais para ser
/// palavra): a marca é o tema de dois ou mais itens e de um terço deles; junta quem tem a marca do outro em dois itens; o
/// que fica sem marca sai. Só os grupos que já havia sem as páginas emprestam palavras aos que elas formam.
fn pelo_assunto(caso: &Caso) -> BTreeSet<BTreeSet<&'static str>> {
    let (formados, _) = so_imports(&Caso { paginas: Vec::new(), ..caso.clone() }, medidas::MINIMO_DE_ITENS);
    let (grupos, _) = so_imports(caso, medidas::MINIMO_DE_ITENS);
    let tema = |item: &'static str| item[2..].split_once('-').map_or("sub", |(tema, _)| tema);
    let quantos = |grupo: &BTreeSet<&'static str>, t: &str| grupo.iter().filter(|&&i| tema(i) == t).count();
    let marcado = |grupo: &BTreeSet<&'static str>, t: &str| quantos(grupo, t) >= 2 && quantos(grupo, t) * 3 >= grupo.len();
    let dentro = |g: usize| formados.iter().filter(|f| f.is_subset(&grupos[g])).collect::<Vec<_>>();
    let marcas = |g: usize| -> BTreeSet<&str> {
        dentro(g).into_iter().flat_map(|f| f.iter().map(|&i| tema(i)).filter(|t| marcado(f, t))).collect()
    };
    let junta = |a: usize, b: usize| marcas(a).iter().any(|m| dentro(b).iter().map(|f| quantos(f, m)).sum::<usize>() >= 2);
    let classes = fechar((0..grupos.len()).map(|g| vec![g]).collect(), |a: &[usize], b| a.iter().any(|&x| b.iter().any(|&y| junta(x, y))));
    let com_marca = classes.into_iter().filter(|classe| classe.iter().any(|&g| !marcas(g).is_empty()));
    com_marca.map(|classe| classe.into_iter().flat_map(|g| grupos[g].iter().copied()).collect()).collect()
}

#[test]
fn sem_acompanhante_nem_nome_repetido_a_regra_e_a_dos_imports_com_o_minimo() {
    let so_codigo = [
        "m/pedido-a.ts", "m/pedido-b.ts", "m/pedido-c.ts", "m/frete-d.ts", "m/frete-e.ts", "m/frete-f.ts", "m/cupom-foo/w.ts", "m/sub/x.ts", "m/cupom-h.ts", "m/cupom-i.ts", "m/frete-j.ts",
        "m/pedido-k.ts", "m/cupom-l.ts",
    ];
    let mut s = Sorteio(0xc0de);
    let mut por_tamanho = BTreeMap::new();
    for caso_n in 0..5_000 {
        let caso = sortear(&mut s, &so_codigo);
        let esperado = pelo_assunto(&caso);
        let coesao = nova(&caso);
        assert_eq!(como_conjuntos(&coesao), esperado, "caso {caso_n}");
        *por_tamanho.entry(esperado.len()).or_insert(0usize) += 1;
    }
    assert!(por_tamanho.len() > 2, "{por_tamanho:?}");
}

/// Os grupos da medida crua contra a conta direta: três ou mais itens que contam ligados por import, sem olhar nome nenhum.
#[test]
fn os_grupos_por_import_sao_so_os_dos_imports() {
    let mut s = Sorteio(0xc4u64);
    let mut por_quantos = BTreeMap::new();
    let mut diferem = 0usize;
    for caso_n in 0..20_000 {
        let caso = sortear(&mut s, &POOL);
        let mut achados = None;
        let da_tela = nova_com(&caso, |n| achados = Some(n)).valor;
        let (formados, _) = so_imports(&Caso { paginas: Vec::new(), ..caso.clone() }, 2);
        let formados: Vec<_> = formados.into_iter().filter(|g| g.iter().filter(|i| conta(i)).count() >= medidas::MINIMO_DE_ITENS).collect();
        let (grupos, _) = so_imports(&caso, 2);
        let esperado = grupos.iter().filter(|g| formados.iter().any(|f| f.is_subset(g))).count();
        assert_eq!(achados, Some(esperado), "caso {caso_n}: {formados:?} em {grupos:?}");
        *por_quantos.entry(esperado).or_insert(0usize) += 1;
        diferem += usize::from(da_tela != esperado);
    }
    // O sorteio tem de passar por zero, um e vários grupos, e pelos casos em que o nome muda a conta da tela.
    assert!(por_quantos.len() > 2 && diferem > 100, "{por_quantos:?}, {diferem}");
}
