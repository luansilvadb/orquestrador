//! Testes da conascência, com os leitores de verdade. Os projetos não precisam compilar: basta que o leitor os entenda.
use super::conascencia::Registro;
use super::testes::{analisar, caminhos, modulo};
use super::*;
use crate::testutil::{write, Tmp};

pub(super) fn projeto(tag: &str, arquivos: &[(&str, &str)]) -> Tmp {
    let tmp = Tmp::new("orq-saude-conascencia", tag);
    for (caminho, texto) in arquivos {
        write(&tmp.0, caminho, texto);
    }
    tmp
}

pub(super) const CRATE: &str = "[package]\nname = \"p\"\n";
pub(super) const GO_MOD: &str = "module ex.com/app\n";

fn limite(limite: usize) -> Config {
    Config { limite, ..Config::default() }
}

/// Com limite 0 todo módulo que depende de outro viola, e a conascência dele aparece.
pub(super) fn tudo(t: &Tmp) -> Resultado {
    analisar(&t.0, &Config { limite: 0, ..Config::default() })
}

pub(super) fn dependencia<'a>(r: &'a Resultado, de: &str, para: &str) -> &'a Dependencia {
    let areas = &modulo(r, de).acoplamento.areas;
    let achada = modulo(r, de).acoplamento.dependencias().find(|d| d.modulo == para);
    achada.unwrap_or_else(|| panic!("{de} não depende de {para}: {areas:?}"))
}

fn externos<'a>(r: &'a Resultado, de: &str) -> Vec<&'a str> {
    modulo(r, de).acoplamento.dependencias().map(|d| d.modulo.as_str()).collect()
}

fn usos(d: &Dependencia) -> Vec<(&str, usize)> {
    d.nomes.iter().map(|n| (n.nome.as_str(), n.usos)).collect()
}

pub(super) fn posicoes(d: &Dependencia) -> Vec<(&str, usize, &str, u32)> {
    d.posicoes.iter().map(|p| (p.funcao.as_str(), p.argumentos, p.arquivo.as_str(), p.linha)).collect()
}

/// Uma crate com `ui/tela.rs`, que é o que o teste der, sobre `base/` com um `tema` e um `git`.
fn tela(tag: &str, texto: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "pub mod base;\npub mod ui;\n"),
            ("src/base/mod.rs", "pub mod git;\npub mod tema;\n"),
            (
                "src/base/tema.rs",
                "pub const LINHA: u8 = 1;\npub fn cor() -> u8 { 0 }\npub struct Borda;\nimpl Borda { pub fn nova() -> Borda { Borda } }\n\
                 pub enum Modo { Claro, Escuro }\n",
            ),
            ("src/base/git.rs", "pub fn status() {}\npub fn branch() {}\n"),
            ("src/ui/mod.rs", "pub mod tela;\n"),
            ("src/ui/tela.rs", texto),
        ],
    )
}

#[test]
fn nome_em_rust_tem_grau_e_vai_do_mais_usado_ao_menos_usado() {
    let t = tela(
        "nome-rust",
        "use crate::base::git;\n\
         use crate::base::tema::{self, cor, Borda, LINHA as ALTURA};\n\
         pub fn f() {\n\
             git::status();\n\
             git::status();\n\
             git::status();\n\
             git::branch();\n\
             cor();\n\
             cor();\n\
             let _ = Borda::nova();\n\
             let _: Borda;\n\
             let _ = ALTURA + tema::LINHA;\n\
         }\n",
    );
    let r = tudo(&t);
    let d = dependencia(&r, "src/ui", "src/base");
    // `Borda::nova` e `Borda` são dois usos, não três; o apelido conta no nome de verdade; `git` e `tema`, citados com item,
    // não são nomes. Empate: ordem alfabética.
    assert_eq!(usos(d), [("status", 3), ("Borda", 2), ("cor", 2), ("LINHA", 2), ("branch", 1)]);
    assert_eq!(r.diagnostico.conascencia_de_nome, Contagem { total: 5, fora_das_violacoes: 0 });
}

#[test]
fn nome_em_go_tem_grau_e_vai_do_mais_usado_ao_menos_usado() {
    let t = projeto(
        "nome-go",
        &[
            ("go.mod", GO_MOD),
            ("base/base.go", "package base\nfunc Cor() {}\nfunc Alca() {}\ntype Borda struct{}\n"),
            ("ui/ui.go", "package ui\nimport \"ex.com/app/base\"\nfunc f() {\n\tbase.Cor()\n\tbase.Cor()\n\tvar _ base.Borda\n\tbase.Alca()\n\tbase.Cor()\n}\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!(usos(dependencia(&r, "ui", "base")), [("Cor", 3), ("Alca", 1), ("Borda", 1)]);
}

#[test]
fn modulo_citado_sem_item_e_o_proprio_nome() {
    let t = tela("so-modulo", "use crate::base::git;\nuse crate::base::tema::{self};\n");
    assert_eq!(usos(dependencia(&tudo(&t), "src/ui", "src/base")), [("git", 1), ("tema", 1)]);

    // Em Go o nome é o do `package`, que não precisa ser o da pasta.
    let t = projeto(
        "so-pacote",
        &[("go.mod", GO_MOD), ("base2/b.go", "package base\n"), ("ui/ui.go", "package ui\nimport \"ex.com/app/base2\"\n")],
    );
    assert_eq!(usos(dependencia(&tudo(&t), "ui", "base2")), [("base", 1)]);
}

#[test]
fn go_que_nao_se_le_por_inteiro_nao_diz_que_so_o_pacote_e_citado() {
    // Arquivo com erro, uso encoberto por um nome local e pacote de nome indeterminado: nos três há o que não se leu.
    let t = projeto(
        "go-em-duvida",
        &[
            ("go.mod", GO_MOD),
            ("base/b.go", "package base\nfunc F() {}\n"),
            ("dois/a.go", "package um\n"),
            ("dois/b.go", "package outro\n"),
            ("erro/e.go", "package erro\nimport \"ex.com/app/base\"\nfunc f() { base.F( }\n"),
            ("local/l.go", "package local\nimport \"ex.com/app/base\"\nfunc f(base T) { base.F() }\n"),
            ("solto/s.go", "package solto\nimport \"ex.com/app/dois\"\nfunc f() { dois.F() }\n"),
        ],
    );
    let r = tudo(&t);
    for (de, para) in [("erro", "base"), ("local", "base"), ("solto", "dois")] {
        assert!(dependencia(&r, de, para).nomes.is_empty(), "{de}");
    }
    assert_eq!(r.diagnostico.conascencia_de_nome, Contagem::default());
}

#[test]
fn curinga_nao_inventa_nome_e_entra_na_contagem() {
    let t = tela("curinga", "use crate::base::tema::*;\npub fn f() {\n    cor();\n    cor();\n}\n");
    let r = tudo(&t);
    let d = dependencia(&r, "src/ui", "src/base");
    assert!(d.nomes.is_empty() && d.citacoes.len() == 1, "a dependência continua contando: {d:?}");
    assert_eq!(r.diagnostico.curingas_sem_nomes, 1);
    assert_eq!(r.diagnostico.conascencia_de_nome, Contagem::default());

    // O módulo trazido para se abrir com `*` não é "só o módulo": o que se usa dele não se sabe.
    let t = tela("curinga-do-modulo", "use crate::base::tema;\nuse tema::*;\npub fn f() {\n    cor();\n}\n");
    let r = tudo(&t);
    assert!(dependencia(&r, "src/ui", "src/base").nomes.is_empty());
    assert_eq!(r.diagnostico.curingas_sem_nomes, 1);

    // O de um enum só traz variantes: o nome usado é o enum, que está escrito.
    let t = tela("curinga-enum", "use crate::base::tema::Modo::*;\npub fn f() {\n    let _ = Claro;\n}\n");
    let r = tudo(&t);
    assert_eq!(usos(dependencia(&r, "src/ui", "src/base")), [("Modo", 1)]);
    assert_eq!(r.diagnostico.curingas_sem_nomes, 0);

    let t = projeto(
        "ponto",
        &[("go.mod", GO_MOD), ("base/b.go", "package base\nfunc Cor() {}\n"), ("ui/ui.go", "package ui\nimport . \"ex.com/app/base\"\nfunc f() { Cor() }\n")],
    );
    let r = tudo(&t);
    assert!(dependencia(&r, "ui", "base").nomes.is_empty());
    assert_eq!((r.diagnostico.curingas_sem_nomes, r.diagnostico.chamadas_incertas), (1, 0));
}

#[test]
fn o_que_o_use_nao_traz_de_certo_nao_vira_nome() {
    // `Borda` chega pelo `use *`: nem o tipo nem a função associada viram nome.
    let t = tela("glob-tipo", "use crate::base::tema::*;\npub fn f() {\n    let _ = Borda::nova();\n}\n");
    let r = tudo(&t);
    assert!(dependencia(&r, "src/ui", "src/base").nomes.is_empty());
    assert_eq!(r.diagnostico.curingas_sem_nomes, 1);

    // O tipo de `use` escrito é o nome, por onde quer que o caminho siga.
    let t = tela("associada", "use crate::base::tema::Modo;\npub fn f() {\n    let _ = Modo::Claro;\n    let _ = Modo::Escuro;\n}\n");
    assert_eq!(usos(dependencia(&tudo(&t), "src/ui", "src/base")), [("Modo", 2)]);

    // Um nome local encobre o do `use`, que então conta só por si.
    let t = tela("local", "use crate::base::tema::cor;\npub fn f() {\n    let cor = 1;\n    let _ = cor + cor;\n}\npub fn g(cor: u8) -> u8 {\n    cor\n}\n");
    assert_eq!(usos(dependencia(&tudo(&t), "src/ui", "src/base")), [("cor", 1)]);
}

/// Widgets com de tudo um pouco em `base/`, o `impl` de `Longe` noutro arquivo e quem os chama em `ui/`.
pub(super) fn widgets(tag: &str, chamadas: &str) -> Tmp {
    let tela = format!("use crate::base::widgets::{{self, alca, Caixa, Forma, Lit, Longe, Par}};\npub fn f(x: Caixa) {{\n{chamadas}}}\n");
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "pub mod base;\npub mod ui;\n"),
            ("src/base/mod.rs", "pub mod longe;\npub mod widgets;\n"),
            (
                "src/base/widgets.rs",
                "pub fn alca(a: u8, b: u8, c: u8, d: u8, e: u8) {}\n\
                 pub fn tres(a: u8, b: u8, c: u8) {}\n\
                 pub struct Par(pub u8, pub u8, pub u8, pub u8);\n\
                 pub struct Lit { pub a: u8, pub b: u8, pub c: u8, pub d: u8 }\n\
                 pub struct Caixa;\n\
                 impl Caixa {\n\
                     pub fn new(a: u8, b: u8, c: u8, d: u8) -> Caixa { Caixa }\n\
                     pub fn m(&self, a: u8, b: u8, c: u8, d: u8) {}\n\
                 }\n\
                 pub struct Longe;\n\
                 pub enum Forma { Quadro(u8, u8, u8, u8) }\n",
            ),
            ("src/base/longe.rs", "use super::widgets::Longe;\nimpl Longe {\n    pub fn new(a: u8, b: u8, c: u8, d: u8) -> Longe { Longe }\n}\n"),
            ("src/ui/mod.rs", "pub mod tela;\n"),
            ("src/ui/tela.rs", &tela),
        ],
    )
}

/// As chamadas de Posição de `ui` para `base`, sem o arquivo, e quantas foram descartadas.
fn chamadas_de(tag: &str, chamadas: &str) -> (Vec<(String, usize, u32)>, usize) {
    let r = tudo(&widgets(tag, chamadas));
    let d = dependencia(&r, "src/ui", "src/base");
    let achadas = posicoes(d).into_iter().map(|(funcao, argumentos, _, linha)| (funcao.to_string(), argumentos, linha)).collect();
    (achadas, r.diagnostico.chamadas_incertas)
}

fn chamada(funcao: &str, argumentos: usize, linha: u32) -> (String, usize, u32) {
    (funcao.to_string(), argumentos, linha)
}

/// Seis chamadas com destino certo, em `widgets`.
pub(super) const POSICAO: &str =
    "    widgets::alca(1, 2, 3, 4, 5);\n\
     alca(1, 2, 3, 4, 5);\n\
     let _ = Par(1, 2, 3, 4);\n\
     let _ = Caixa::new(1, 2, 3, 4);\n\
     let _ = Forma::Quadro(1, 2, 3, 4);\n\
     assert!(widgets::alca(1, 2, 3, 4, 5) == ());\n";

#[test]
fn posicao_conta_com_quatro_argumentos_ou_mais_e_destino_certo() {
    // Funções livres, por caminho e por `use`, construtores de tupla e função associada do próprio arquivo do tipo.
    let (achadas, incertas) = chamadas_de("posicao", POSICAO);
    let esperadas = [
        chamada("widgets::alca", 5, 3),
        chamada("widgets::alca", 5, 4),
        chamada("widgets::alca", 5, 8),
        chamada("widgets::Caixa::new", 4, 6),
        chamada("widgets::Forma::Quadro", 4, 7),
        chamada("widgets::Par", 4, 5),
    ];
    assert_eq!((achadas, incertas), (esperadas.to_vec(), 0));
}

/// Nenhuma chamada candidata.
pub(super) const NAO_CONTA: &str =
    "    widgets::tres(1, 2, 3);\n\
     x.m(1, 2, 3, 4);\n\
     let _ = Lit { a: 1, b: 2, c: 3, d: 4 };\n\
     let _ = format!(\"{}{}{}{}\", 1, 2, 3, 4);\n";

#[test]
fn posicao_nao_conta_tres_argumentos_metodo_nem_struct_literal() {
    let (achadas, incertas) = chamadas_de("nao-conta", NAO_CONTA);
    assert_eq!((achadas, incertas), (Vec::new(), 0));
}

/// Três chamadas sem destino certo.
pub(super) const INCERTAS: &str =
    "    let _ = Longe::new(1, 2, 3, 4);\n\
     outra!(widgets::alca(1, 2, 3, 4, 5));\n\
     let alca = |a, b, c, d, e| ();\n\
     alca(1, 2, 3, 4, 5);\n";

#[test]
fn chamada_sem_destino_certo_e_descartada_e_contada() {
    // O `impl` está noutro arquivo; a macro desconhecida pode reescrever o que recebe; a variável encobre a função.
    let (achadas, incertas) = chamadas_de("incertas", INCERTAS);
    assert_eq!((achadas, incertas), (Vec::new(), 3));
}

pub(super) fn reexport(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "pub mod base;\npub mod ui;\n"),
            // O tipo chega por um `pub use` em cadeia e com apelido; as funções livres, por um `use *`.
            ("src/base/mod.rs", "mod meio;\nmod fundo;\nmod so;\npub use meio::Lista;\npub use fundo::*;\npub use so::Outro;\n"),
            ("src/base/meio.rs", "pub use super::fundo::Itens as Lista;\n"),
            (
                "src/base/fundo.rs",
                "pub struct Itens;\nimpl Itens {\n    pub fn new(a: u8, b: u8, c: u8, d: u8) -> Itens { Itens }\n}\npub fn mover(a: u8, b: u8, c: u8, d: u8) {}\n",
            ),
            // O `impl` deste está noutro arquivo: seguir o reexport não muda a regra.
            ("src/base/so.rs", "pub struct Outro;\n"),
            (
                "src/ui/mod.rs",
                "use crate::base::{Lista, Outro};\npub fn f() {\n    Lista::new(1, 2, 3, 4);\n    crate::base::mover(1, 2, 3, 4);\n    Outro::new(1, 2, 3, 4);\n}\n",
            ),
        ],
    )
}

#[test]
fn posicao_segue_o_reexport_ate_onde_o_tipo_e_a_funcao_estao() {
    let t = reexport("reexport");
    let r = tudo(&t);
    let achadas = posicoes(dependencia(&r, "src/ui", "src/base"));
    assert_eq!(achadas, [("base::Lista::new", 4, "src/ui/mod.rs", 3), ("base::mover", 4, "src/ui/mod.rs", 4)]);
    assert_eq!(r.diagnostico.chamadas_incertas, 1);
}

pub(super) fn posicao_go(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            ("base/base.go", "package base\ntype T struct{}\nfunc F(a, b, c, d int) {}\nfunc V(a int, b ...int) {}\nfunc (T) M(a, b, c, d int) {}\nfunc G[X any](a, b, c, d X) {}\n"),
            (
                "ui/ui.go",
                "package ui\nimport \"ex.com/app/base\"\nfunc f(x base.T, r []int) {\n\tbase.F(1, 2, 3, 4)\n\tbase.V(1, 2, 3, r...)\n\tbase.V(1, 2, r...)\n\tx.M(1, 2, 3, 4)\n\tbase.G[int](1, 2, 3, 4)\n}\n",
            ),
        ],
    )
}

#[test]
fn posicao_em_go_conta_o_variadic_como_um_argumento() {
    let t = posicao_go("posicao-go");
    let r = tudo(&t);
    let achadas = posicoes(dependencia(&r, "ui", "base"));
    assert_eq!(achadas, [("base.F", 4, "ui/ui.go", 4), ("base.G", 4, "ui/ui.go", 8), ("base.V", 4, "ui/ui.go", 5)]);
    assert_eq!(r.diagnostico.chamadas_incertas, 0);
}

#[test]
fn localidade_e_o_pacote_do_manifesto_mais_proximo() {
    let rust = projeto(
        "duas-crates",
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n"),
            ("a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nb = { path = \"../b\" }\n"),
            ("a/src/lib.rs", "pub mod base;\npub mod ui;\n"),
            ("a/src/base/mod.rs", "pub fn f() {}\n"),
            ("a/src/ui/mod.rs", "pub fn h() {\n    crate::base::f();\n    b::g();\n}\n"),
            ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
            ("b/src/lib.rs", "pub fn g() {}\n"),
        ],
    );
    let go = projeto(
        "dois-go-mod",
        &[
            ("go.mod", GO_MOD),
            ("base/base.go", "package base\n"),
            ("lib/go.mod", "module ex.com/lib\n"),
            ("lib/x/x.go", "package x\n"),
            ("ui/ui.go", "package ui\nimport (\n\t\"ex.com/app/base\"\n\t\"ex.com/lib/x\"\n)\n"),
        ],
    );
    let localidades = |t: &Tmp, de: &str| {
        let r = tudo(t);
        modulo(&r, de).acoplamento.dependencias().map(|d| (d.modulo.clone(), d.localidade)).collect::<Vec<_>>()
    };
    use Localidade::{MesmoPacote, OutroPacote};
    assert_eq!(localidades(&rust, "a/src/ui"), [("b/src".to_string(), OutroPacote), ("a/src/base".to_string(), MesmoPacote)]);
    assert_eq!(localidades(&go, "ui"), [("lib/x".to_string(), OutroPacote), ("base".to_string(), MesmoPacote)]);
}

pub(super) fn ordem(tag: &str) -> Tmp {
    let uma = "pub fn a() {}\npub fn b() {}\npub fn c() {}\npub fn p(a: u8, b: u8, c: u8, d: u8) {}\n";
    projeto(
        tag,
        &[
            ("app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n"),
            ("app/src/lib.rs", "pub mod ui;\npub mod perto_a;\npub mod perto_b;\npub mod perto_grau;\npub mod perto_posicao;\n"),
            (
                "app/src/ui/mod.rs",
                "pub fn f() {\n\
                     crate::perto_b::a();\n\
                     crate::perto_a::a();\n\
                     crate::perto_grau::a();\n\
                     crate::perto_grau::b();\n\
                     crate::perto_posicao::p(1, 2, 3, 4);\n\
                     lib::longe_nome::a();\n\
                     lib::longe_grau::a();\n\
                     lib::longe_grau::b();\n\
                     lib::longe_grau::c();\n\
                     lib::longe_posicao::p(1, 2, 3, 4);\n\
                 }\n",
            ),
            ("app/src/perto_a/mod.rs", uma),
            ("app/src/perto_b/mod.rs", uma),
            ("app/src/perto_grau/mod.rs", uma),
            ("app/src/perto_posicao/mod.rs", uma),
            ("lib/Cargo.toml", "[package]\nname = \"lib\"\n"),
            ("lib/src/lib.rs", "pub mod longe_grau;\npub mod longe_nome;\npub mod longe_posicao;\n"),
            ("lib/src/longe_grau/mod.rs", uma),
            ("lib/src/longe_nome/mod.rs", uma),
            ("lib/src/longe_posicao/mod.rs", uma),
        ],
    )
}

#[test]
fn outro_pacote_antes_depois_posicao_grau_e_caminho() {
    let t = ordem("ordem");
    let r = tudo(&t);
    assert_eq!(
        externos(&r, "app/src/ui"),
        [
            "lib/src/longe_posicao",
            "lib/src/longe_grau",
            "lib/src/longe_nome",
            "app/src/perto_posicao",
            "app/src/perto_grau",
            "app/src/perto_a",
            "app/src/perto_b",
        ]
    );
    // Em cada módulo externo, as linhas de Posição vêm antes da de Nome.
    let texto = texto_para_chat(&t.0, &limite(0), [modulo(&r, "app/src/ui")]);
    assert!(
        texto.contains(
            "- lib:\n  \
             - lib/src/longe_posicao (outro pacote): mod.rs:11\n    \
             Posição: longe_posicao::p com 4 argumentos posicionais, em mod.rs:11\n    \
             Nome, grau 1: p\n"
        ),
        "{texto}"
    );
}

pub(super) fn invariante(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "pub mod a;\npub mod b;\npub mod c;\npub mod x;\npub mod y;\n"),
            ("src/x/mod.rs", "pub fn fx() {}\npub fn q(a: u8, b: u8, c: u8, d: u8) {}\n"),
            ("src/y/mod.rs", "pub fn fy() {}\n"),
            // Viola o acoplamento: o que é dela aparece.
            ("src/a/mod.rs", "pub fn f() {\n    crate::x::fx();\n    crate::x::q(1, 2, 3, 4);\n    crate::y::fy();\n}\n"),
            // Só viola a coesão: não aparece.
            ("src/b/mod.rs", "pub mod cinco_nota;\npub mod dois_nota;\npub mod quatro_frete;\npub mod seis_frete;\npub mod tres_frete;\npub mod um_nota;\n"),
            ("src/b/cinco_nota.rs", "use super::dois_nota;\n"),
            ("src/b/seis_frete.rs", "use super::quatro_frete;\n"),
            ("src/b/um_nota.rs", "use super::dois_nota;\npub fn f() {\n    dois_nota::g();\n    crate::x::q(1, 2, 3, 4);\n}\n"),
            ("src/b/dois_nota.rs", "pub fn g() {}\n"),
            ("src/b/tres_frete.rs", "use super::quatro_frete;\npub fn f() {\n    quatro_frete::g();\n}\n"),
            ("src/b/quatro_frete.rs", "pub fn g() {}\n"),
            // Sem violação: também não.
            ("src/c/mod.rs", "pub fn f() {\n    crate::y::fy();\n}\n"),
        ],
    )
}

#[test]
fn total_e_o_que_se_mostra_mais_o_que_fica_fora_das_violacoes() {
    let t = invariante("invariante");
    let r = analisar(&t.0, &Config { limite: 1, ..Config::default() });
    assert_eq!(caminhos(&r), ["src/a", "src/b"]);
    let b = modulo(&r, "src/b");
    assert!(b.coesao.viola && !b.acoplamento.viola);
    assert!(b.acoplamento.dependencias().all(|d| d.nomes.is_empty() && d.posicoes.is_empty()));
    let exibidos = |forma: fn(&Dependencia) -> usize| modulo(&r, "src/a").acoplamento.dependencias().map(forma).sum::<usize>();
    let (nome, posicao) = (r.diagnostico.conascencia_de_nome, r.diagnostico.conascencia_de_posicao);
    assert_eq!(nome, Contagem { total: 5, fora_das_violacoes: 2 });
    assert_eq!(posicao, Contagem { total: 2, fora_das_violacoes: 1 });
    assert_eq!(exibidos(|d| d.nomes.len()) + nome.fora_das_violacoes, nome.total);
    assert_eq!(exibidos(|d| d.posicoes.len()) + posicao.fora_das_violacoes, posicao.total);
}

#[test]
fn par_sem_direcao_nao_tem_ordem_e_nao_se_confunde_com_o_orientado() {
    let achado = |par| Conascencia { par, localidade: Localidade::MesmoPacote, forma: Forma::Nome(Nome { nome: "n".into(), usos: 1 }) };
    let mut registro = Registro::default();
    registro.anotar(achado(Par::sem_direcao("a", "b")));
    registro.anotar(achado(Par::sem_direcao("b", "a")));
    assert_eq!(registro.achados().count(), 1, "{{a, b}} e {{b, a}} são o mesmo registro");
    assert_eq!(registro.achados().next().map(|a| &a.forma), Some(&Forma::Nome(Nome { nome: "n".into(), usos: 2 })));

    registro.anotar(achado(Par::orientado("a", "b")));
    registro.anotar(achado(Par::orientado("b", "a")));
    assert_eq!(registro.achados().count(), 3, "os orientados têm direção, e não são o sem direção");
    let Par::SemDirecao(dupla) = Par::sem_direcao("b", "a") else { panic!("é sem direção") };
    assert_eq!(dupla.modulos(), ("a", "b"));
}

pub(super) fn chat(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/app\", \"crates/ui\"]\n"),
            ("crates/app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\nui = { path = \"../ui\" }\n"),
            ("crates/app/src/lib.rs", "pub mod loja;\npub mod painel;\npub mod terminal;\n"),
            (
                "crates/app/src/painel/mod.rs",
                "pub mod exportar_nota;\npub mod imprimir_nota;\npub mod itens_pedido;\npub mod paineis;\npub mod pedido;\npub mod relatorio_nota;\npub mod sub;\npub mod total_pedido;\n",
            ),
            (
                "crates/app/src/painel/paineis.rs",
                "use crate::terminal;\n\
                 use ui::widgets;\n\
                 use ui::widgets::{cor, tema};\n\
                 \n\
                 pub fn f() {\n\
                     tema();\n\
                     tema();\n\
                     cor();\n\
                     widgets::alca(1, 2, 3, 4, 5);\n\
                     terminal::abrir();\n\
                     terminal::fechar();\n\
                 }\n",
            ),
            ("crates/app/src/painel/sub/mod.rs", "pub mod telas;\n"),
            ("crates/app/src/painel/sub/telas.rs", "pub fn g() {\n    ui::widgets::icone();\n}\n"),
            ("crates/app/src/painel/total_pedido.rs", "pub fn t() {}\n"),
            ("crates/app/src/painel/itens_pedido.rs", "use super::total_pedido;\npub fn f() {\n    total_pedido::t();\n}\n"),
            ("crates/app/src/painel/pedido.rs", "use super::total_pedido;\npub fn f() {\n    total_pedido::t();\n}\n"),
            ("crates/app/src/painel/exportar_nota.rs", "pub fn e() {}\n"),
            ("crates/app/src/painel/relatorio_nota.rs", "use super::exportar_nota;\npub fn f() {\n    exportar_nota::e();\n}\n"),
            ("crates/app/src/painel/imprimir_nota.rs", "use super::exportar_nota;\npub fn f() {\n    exportar_nota::e();\n}\n"),
            ("crates/app/src/loja/mod.rs", "pub mod a_nota;\npub mod b_nota;\npub mod c_frete;\npub mod d_frete;\npub mod e_nota;\npub mod f_frete;\n"),
            ("crates/app/src/loja/e_nota.rs", "use super::b_nota;\n"),
            ("crates/app/src/loja/f_frete.rs", "use super::d_frete;\n"),
            ("crates/app/src/loja/a_nota.rs", "use super::b_nota;\n"),
            ("crates/app/src/loja/b_nota.rs", "pub fn f() {}\n"),
            ("crates/app/src/loja/c_frete.rs", "use super::d_frete;\n"),
            ("crates/app/src/loja/d_frete.rs", "pub fn f() {}\n"),
            ("crates/app/src/terminal/mod.rs", "pub fn abrir() {}\npub fn fechar() {}\n"),
            ("crates/ui/Cargo.toml", "[package]\nname = \"ui\"\n"),
            ("crates/ui/src/lib.rs", "pub mod widgets;\n"),
            (
                "crates/ui/src/widgets.rs",
                "pub fn tema() {}\npub fn cor() {}\npub fn icone() {}\npub fn alca(a: u8, b: u8, c: u8, d: u8, e: u8) {}\n",
            ),
        ],
    )
}

#[test]
fn texto_para_o_chat_no_formato_exato() {
    let t = chat("chat");
    let r = analisar(&t.0, &limite(1));
    let esperado = "Saúde do código: medidas de 2 módulos. São números, não problemas apontados.\n\
                    Partida: o que a seção SAÚDE compara no fim do lote. Conta também o que é comum ao projeto e o que só os testes usam, cada nome pelo lugar onde está definido e os grupos só pelos imports. O que vem por um import curinga não entra nos nomes.\n\
                    Decisões: os if, os laços, os braços e as condições, fora dos testes. Dividir uma função não muda a soma. Trocar um if por um método que faz o mesmo, como .then() ou .filter(), diminui a soma sem simplificar nada, e isso ela não mostra.\n\
                    Decisões do projeto: 0.\n\
                    \n\
                    crates/app/src/painel\n\
                    Partida: pastas externas 2; nomes externos 6; imports curinga 0; arquivos 10; grupos por import 2\n\
                    Partida das funções: maior função 1 (e); decisões da pasta 0; decisões em macros 0\n\
                    Acoplamento eferente (Ce): 2 áreas.\n\
                    - crates/ui:\n\
                    \x20 - crates/ui/src (outro pacote): paineis.rs:2, sub/telas.rs:2\n\
                    \x20   Posição: widgets::alca com 5 argumentos posicionais, em paineis.rs:9\n\
                    \x20   Nome, grau 4: tema, alca, cor, icone\n\
                    - crates/app/src/terminal (mesmo pacote): paineis.rs:1\n\
                    \x20 Nome, grau 2: abrir, fechar\n\
                    Coesão (LCOM4): 2 componentes.\n\
                    - nota: exportar_nota.rs, imprimir_nota.rs, relatorio_nota.rs\n\
                    - pedido: total_pedido.rs, itens_pedido.rs, pedido.rs\n\
                    \n\
                    crates/app/src/loja\n\
                    Partida: pastas externas 0; nomes externos 0; imports curinga 0; arquivos 7; grupos por import 2\n\
                    Partida das funções: maior função 1 (f); decisões da pasta 0; decisões em macros 0\n\
                    Coesão (LCOM4): 2 componentes.\n\
                    - nota: b_nota.rs, a_nota.rs, e_nota.rs\n\
                    - frete: d_frete.rs, c_frete.rs, f_frete.rs\n";
    assert_eq!(texto_para_chat(&t.0, &limite(1), &r.violacoes), esperado);

    // Uma violação escolhida sozinha.
    let uma = texto_para_chat(&t.0, &limite(1), [modulo(&r, "crates/app/src/loja")]);
    assert!(uma.starts_with("Saúde do código: medidas de 1 módulo. São números, não problemas apontados.\nPartida: ") && uma.contains("\n\ncrates/app/src/loja\n"), "{uma}");
}

/// `m` com dois níveis de pastas violadas dentro dela. `fora` e `longe` são de fora das três; `m/irmao`, só das duas de
/// dentro; `m/sub/perto`, só da última. Os grupos `sub`/`irmao`/`vizinho` e `g1`/`g2`/`g3` violam a coesão de `m`.
fn aninhadas(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            ("m/m.go", "package m\nimport \"ex.com/app/fora\"\n"),
            ("m/sub/s.go", "package sub\nimport (\n\t\"ex.com/app/fora\"\n\t\"ex.com/app/longe\"\n\t\"ex.com/app/m/irmao\"\n)\n"),
            ("m/sub/fundo/f.go", "package fundo\nimport (\n\t\"ex.com/app/fora\"\n\t\"ex.com/app/m/irmao\"\n\t\"ex.com/app/m/sub/perto\"\n)\n"),
            ("m/sub/perto/p.go", "package perto\n"),
            ("m/irmao/i.go", "package irmao\n"),
            ("m/g1_nota/g.go", "package g1\nimport \"ex.com/app/m/g2\"\n"),
            ("m/g2/g.go", "package g2\n"),
            ("m/g3_nota/g.go", "package g3\nimport \"ex.com/app/m/g2\"\n"),
            ("m/irmao_vizinho/v.go", "package vizinho\nimport \"ex.com/app/m/irmao\"\n"),
            ("fora/f.go", "package fora\n"),
            ("longe/l.go", "package longe\n"),
        ],
    )
}

#[test]
fn pasta_aninhada_nao_repete_o_que_a_de_cima_detalha() {
    let t = aninhadas("aninhadas");
    let r = analisar(&t.0, &Config { limite: 1, ..Config::default() });
    // As de 3 áreas antes de `m`, que tem 2.
    assert_eq!(caminhos(&r), ["m/sub", "m/sub/fundo", "m"]);
    let de_m = "m\n\
                Partida: pastas externas 2; nomes externos 2; imports curinga 0; arquivos 9; grupos por import 2\n\
                Acoplamento eferente (Ce): 2 áreas.\n\
                - fora (mesmo pacote): m.go:2, sub/fundo/f.go:3, sub/s.go:3\n\
                \x20 Nome, grau 1: fora\n\
                - longe (mesmo pacote): sub/s.go:4\n\
                \x20 Nome, grau 1: longe\n\
                Coesão (LCOM4): 2 componentes.\n\
                - nota: g2/, g1_nota/, g3_nota/\n\
                - irmao: irmao/, irmao_vizinho/, sub/\n";
    // O Ce continua o da própria pasta; `m/irmao`, que `m` não detalha por ser de dentro dela, sai por extenso.
    let de_sub = "m/sub\n\
                  Partida: pastas externas 3; nomes externos 3; imports curinga 0; arquivos 3\n\
                  Acoplamento eferente (Ce): 3 áreas.\n\
                  Ligações detalhadas em m: fora, longe (2)\n\
                  - m/irmao (mesmo pacote): fundo/f.go:4, s.go:5\n\
                  \x20 Nome, grau 1: irmao\n";
    // Dois níveis: o que `m/sub` detalha se cita nela, a mais próxima; `fora`, que ela só cita, continua sendo de `m`.
    let de_fundo = "m/sub/fundo\n\
                    Partida: pastas externas 3; nomes externos 3; imports curinga 0; arquivos 1\n\
                    Acoplamento eferente (Ce): 3 áreas.\n\
                    Ligações detalhadas em m/sub: m/irmao (1)\n\
                    Ligações detalhadas em m: fora (1)\n\
                    - m/sub/perto (mesmo pacote): f.go:5\n\
                    \x20 Nome, grau 1: perto\n";
    let cabecalho = "Saúde do código: medidas de 3 módulos. São números, não problemas apontados.\n\
                     Partida: o que a seção SAÚDE compara no fim do lote. Conta também o que é comum ao projeto e o que só os testes usam, cada nome pelo lugar onde está definido e os grupos só pelos imports. O que vem por um import curinga não entra nos nomes.\n";
    assert_eq!(texto_para_chat(&t.0, &limite(1), &r.violacoes), format!("{cabecalho}\n{de_sub}\n{de_fundo}\n{de_m}"));
    // A ordem das violações no texto não muda o que cada uma diz.
    let invertidas = texto_para_chat(&t.0, &limite(1), r.violacoes.iter().rev());
    assert_eq!(invertidas, format!("{cabecalho}\n{de_m}\n{de_fundo}\n{de_sub}"));

    // Sozinha, a aninhada sai completa.
    let sozinha = "Saúde do código: medidas de 1 módulo. São números, não problemas apontados.\n\
                   Partida: o que a seção SAÚDE compara no fim do lote. Conta também o que é comum ao projeto e o que só os testes usam, cada nome pelo lugar onde está definido e os grupos só pelos imports. O que vem por um import curinga não entra nos nomes.\n\
                   \n\
                   m/sub\n\
                   Partida: pastas externas 3; nomes externos 3; imports curinga 0; arquivos 3\n\
                   Acoplamento eferente (Ce): 3 áreas.\n\
                   - fora (mesmo pacote): fundo/f.go:3, s.go:3\n\
                   \x20 Nome, grau 1: fora\n\
                   - longe (mesmo pacote): s.go:4\n\
                   \x20 Nome, grau 1: longe\n\
                   - m/irmao (mesmo pacote): fundo/f.go:4, s.go:5\n\
                   \x20 Nome, grau 1: irmao\n";
    assert_eq!(texto_para_chat(&t.0, &limite(1), [modulo(&r, "m/sub")]), sozinha);
}

#[test]
fn pasta_de_cima_que_so_viola_a_coesao_nao_e_citada() {
    let t = aninhadas("aninhadas-coesao");
    let r = analisar(&t.0, &Config { limite: 2, ..Config::default() });
    assert!(!modulo(&r, "m").acoplamento.viola);
    let texto = texto_para_chat(&t.0, &limite(2), &r.violacoes);
    // `m` não detalha ligação nenhuma: `m/sub` sai completa, e a de dentro dela cita só `m/sub`.
    assert!(texto.contains("\nm/sub\nPartida: pastas externas 3; nomes externos 3; imports curinga 0; arquivos 3\nAcoplamento eferente (Ce): 3 áreas.\n- fora (mesmo pacote)"), "{texto}");
    assert!(texto.contains("áreas.\nLigações detalhadas em m/sub: fora, m/irmao (2)\n- m/sub/perto ("), "{texto}");
    assert!(!texto.contains("detalhadas em m:"), "{texto}");
}

#[test]
fn a_raiz_aparece_com_o_nome_da_pasta_do_projeto() {
    let t = projeto("raiz", &[("go.mod", GO_MOD), ("app.go", "package app\nfunc F() {}\n"), ("cmd/c.go", "package main\nimport \"ex.com/app\"\nfunc main() { app.F() }\n")]);
    let r = tudo(&t);
    let pasta = t.0.file_name().unwrap().to_string_lossy().into_owned();
    let texto = texto_para_chat(&t.0, &limite(0), [modulo(&r, "cmd")]);
    assert!(texto.contains(&format!("- {pasta} (mesmo pacote): c.go:2\n  Nome, grau 1: F\n")), "{texto}");
}
