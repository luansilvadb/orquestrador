//! Nenhuma chamada candidata (cruza a fronteira do módulo e tem 4 ou mais argumentos) some: ela está na Posição, com o
//! destino certo, ou nas descartadas. Cada projeto diz quantas candidatas tem, e o último teste confere a soma em todos.
use super::testes::analisar;
use super::testes_conascencia::*;
use super::{Config, Resultado};
use crate::testutil::Tmp;

/// As funções de Posição de todo o projeto, como (função, arquivo, linha), em ordem de arquivo e linha.
fn certas(r: &Resultado) -> Vec<(&str, &str, u32)> {
    let dependencias = r.violacoes.iter().flat_map(|m| m.acoplamento.dependencias());
    let mut certas: Vec<_> = dependencias.flat_map(|d| &d.posicoes).map(|p| (p.funcao.as_str(), p.arquivo.as_str(), p.linha)).collect();
    certas.sort_by_key(|&(_, arquivo, linha)| (arquivo, linha));
    certas.dedup();
    certas
}

/// (chamadas na Posição, chamadas descartadas).
fn contagens(r: &Resultado) -> (usize, usize) {
    (r.diagnostico.conascencia_de_posicao.total, r.diagnostico.chamadas_incertas)
}

const LIB: (&str, &str) = ("src/lib.rs", "pub mod base;\npub mod ui;\n");
const BASE: (&str, &str) = ("src/base/mod.rs", "pub mod widgets;\n");
const WIDGETS: (&str, &str) = ("src/base/widgets.rs", "pub fn alca(a: u8, b: u8, c: u8, d: u8) {}\n");

/// Caso 1: o módulo pai importou a função de outro, e o filho (no mesmo arquivo ou noutro) a chama pelo pai.
fn pelo_pai(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            BASE,
            WIDGETS,
            (
                "src/ui/mod.rs",
                "use crate::base::widgets::alca;\n\
                 pub fn daqui(a: u8, b: u8, c: u8, d: u8) {}\n\
                 mod testes;\n\
                 mod junto {\n\
                     use super::*;\n\
                     fn t() {\n\
                         alca(1, 2, 3, 4);\n\
                         daqui(1, 2, 3, 4);\n\
                     }\n\
                 }\n\
                 pub fn f() {\n\
                     alca(1, 2, 3, 4);\n\
                     daqui(1, 2, 3, 4);\n\
                 }\n",
            ),
            (
                "src/ui/testes.rs",
                "use super::*;\n\
                 fn t() {\n\
                     alca(1, 2, 3, 4);\n\
                     super::alca(1, 2, 3, 4);\n\
                     daqui(1, 2, 3, 4);\n\
                     super::daqui(1, 2, 3, 4);\n\
                 }\n",
            ),
        ],
    )
}

#[test]
fn chamada_pelo_import_do_modulo_pai_nao_some() {
    let t = pelo_pai("pelo-pai");
    let r = tudo(&t);
    // Certa só a do próprio `use`; as três pelo pai são descartadas, e a função do próprio módulo não conta.
    assert_eq!(certas(&r), [("widgets::alca", "src/ui/mod.rs", 12)]);
    assert_eq!(contagens(&r), (1, 3));
}

/// Caso 2: um `use *` que repassa o que outro `use *` traz.
fn glob_de_glob(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            ("src/base/mod.rs", "mod widgets;\npub use widgets::*;\n"),
            ("src/base/widgets.rs", "mod fundo;\npub use fundo::*;\npub fn alca(a: u8, b: u8, c: u8, d: u8) {}\n"),
            ("src/base/widgets/fundo.rs", "pub fn la_no_fundo(a: u8, b: u8, c: u8, d: u8) {}\n"),
            (
                "src/ui/mod.rs",
                "use crate::base::*;\n\
                 mod filho;\n\
                 pub fn f() {\n\
                     alca(1, 2, 3, 4);\n\
                     la_no_fundo(1, 2, 3, 4);\n\
                     crate::base::la_no_fundo(1, 2, 3, 4);\n\
                 }\n",
            ),
            // O `use *` do pai, que é privado, o filho vê.
            ("src/ui/filho.rs", "use super::*;\nfn g() {\n    alca(1, 2, 3, 4);\n}\n"),
        ],
    )
}

/// O mesmo, com quem chama e quem repassa na mesma pasta: só a função está noutra.
fn glob_na_mesma_pasta(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            ("src/base.rs", "mod widgets;\npub use widgets::*;\n"),
            ("src/base/widgets.rs", "pub fn alca(a: u8, b: u8, c: u8, d: u8) {}\n"),
            ("src/ui.rs", "use crate::base::*;\npub fn f() {\n    alca(1, 2, 3, 4);\n    crate::base::alca(1, 2, 3, 4);\n}\n"),
        ],
    )
}

#[test]
fn chamada_por_glob_de_glob_nao_some() {
    let r = tudo(&glob_de_glob("glob-de-glob"));
    assert_eq!(contagens(&r), (0, 4));
    let r = tudo(&glob_na_mesma_pasta("glob-na-mesma-pasta"));
    assert_eq!(contagens(&r), (0, 2));
}

/// Caso 3: o módulo e a função têm o mesmo nome.
fn homonimos(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            ("src/base/mod.rs", "pub mod desenho;\n"),
            ("src/base/desenho.rs", "pub fn desenho(a: u8, b: u8, c: u8, d: u8) {}\n"),
            ("src/ui/mod.rs", "mod desenho;\nuse desenho::desenho;\nmod outro;\npub fn f() {\n    desenho(1, 2, 3, 4);\n}\n"),
            ("src/ui/desenho/mod.rs", "pub fn desenho(a: u8, b: u8, c: u8, d: u8) {}\n"),
            // O módulo trazido por um `use` e a função por outro.
            ("src/ui/outro.rs", "use crate::base::desenho;\nuse desenho::desenho;\nfn g() {\n    desenho(1, 2, 3, 4);\n}\n"),
        ],
    )
}

/// O mesmo, com o módulo sendo outra crate do projeto.
fn homonimos_de_outra_crate(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"desenho\"]\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n[dependencies]\ndesenho = { path = \"../desenho\" }\n"),
            ("app/src/lib.rs", "use desenho::desenho;\npub fn f() {\n    desenho(1, 2, 3, 4);\n}\n"),
            ("desenho/Cargo.toml", "[package]\nname = \"desenho\"\n"),
            ("desenho/src/lib.rs", "pub fn desenho(a: u8, b: u8, c: u8, d: u8) {}\n"),
        ],
    )
}

#[test]
fn funcao_com_o_nome_do_modulo_nao_some() {
    // A do submódulo tem destino certo; nenhuma violação a mostra, porque a subpasta é de dentro de `src/ui`.
    let r = tudo(&homonimos("homonimos"));
    assert_eq!(contagens(&r), (1, 1));
    assert_eq!(r.diagnostico.conascencia_de_posicao.fora_das_violacoes, 1);
    let r = tudo(&homonimos_de_outra_crate("homonimos-de-outra-crate"));
    assert_eq!(certas(&r), [("desenho::desenho", "app/src/lib.rs", 3)]);
    assert_eq!(contagens(&r), (1, 0));
}

/// Caso 4 em Rust: um arquivo com erro de sintaxe e chaves no lugar, um sem elas e um com uma string sem fim, depois da
/// qual nada se reconhece.
fn com_erro(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            BASE,
            ("src/base/widgets.rs", "pub fn alca(a: u8, b: u8, c: u8, d: u8) {}\npub enum Forma { Quadro(u8, u8, u8, u8) }\n"),
            (
                "src/ui/mod.rs",
                // O que só parece chamada (atributo, declaração, padrão, método) não conta.
                "use crate::base::widgets::{self, alca, Forma::Quadro};\n\
                 mod aberta;\n\
                 mod sem_fim;\n\
                 pub fn daqui(a: u8, b: u8, c: u8, d: u8) {}\n\
                 #[derive(Clone, Copy, Debug, PartialEq)]\n\
                 struct Par(u8, u8, u8, u8);\n\
                 enum Local { Quadro(u8, u8, u8, u8) }\n\
                 pub fn f(x: widgets::Forma) {\n\
                     alca(1, 2, 3, 4);\n\
                     widgets::alca(1, 2, 3, 4);\n\
                     let _ = Quadro(1, 2, 3, 4);\n\
                     daqui(1, 2, 3, 4);\n\
                     x.metodo(1, 2, 3, 4);\n\
                     match x {\n\
                         Quadro(a, b, c, d) if a > 0 => (),\n\
                         Quadro(a, b, c, d) | Quadro(d, c, b, a) => (),\n\
                     }\n\
                     let Quadro(a, b, c, d) = x;\n\
                     let y = ;\n\
                 }\n",
            ),
            ("src/ui/aberta.rs", "use crate::base::widgets::alca;\npub fn f() {\n    alca(1, 2, 3, 4);\n}\npub fn g( {\n"),
            ("src/ui/sem_fim.rs", "use crate::base::widgets::alca;\npub fn f() {\n    let s = \"sem fim;\n    alca(1, 2, 3, 4);\n}\n"),
        ],
    )
}

/// Caso 4 em Go.
fn com_erro_go(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            ("base/b.go", "package base\nfunc F(a, b, c, d int) {}\n"),
            (
                "ui/ui.go",
                "package ui\nimport \"ex.com/app/base\"\nfunc f() {\n\tbase.F(1, 2, 3, 4)\n\tx := \n}\nfunc g( {\n\tbase.F(1, 2, 3, 4)\n}\n",
            ),
        ],
    )
}

#[test]
fn chamada_em_arquivo_com_erro_de_sintaxe_nao_some() {
    let r = tudo(&com_erro("com-erro"));
    assert_eq!(contagens(&r), (0, 4));
    // O de que nada se reconhece aparece na lista, para se saber que há o que não se avaliou.
    assert_eq!(r.diagnostico.com_erro_de_sintaxe, ["src/ui/aberta.rs", "src/ui/mod.rs", "src/ui/sem_fim.rs"]);
    let texto = r.diagnostico.texto();
    assert!(texto.contains("\nArquivos que a gramática não reconheceu por inteiro: 3\n  src/ui/aberta.rs\n  src/ui/mod.rs\n  src/ui/sem_fim.rs\n"), "{texto}");

    let r = tudo(&com_erro_go("com-erro-go"));
    assert_eq!(contagens(&r), (0, 2));
    assert_eq!(r.diagnostico.com_erro_de_sintaxe, ["ui/ui.go"]);
    assert_eq!(r.diagnostico.conascencia_de_nome.total, 0, "o nome continua não saindo de arquivo com erro");
}

/// Caso 5: genéricos escritos na chamada, dentro e fora de macro.
fn turbofish(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            BASE,
            (
                "src/base/widgets.rs",
                "pub fn alca<T>(a: u8, b: u8, c: u8, d: u8) {}\n\
                 pub struct Caixa<T>(T);\n\
                 impl<T> Caixa<T> { pub fn new(a: u8, b: u8, c: u8, d: u8) -> u8 { 0 } }\n",
            ),
            (
                "src/ui/mod.rs",
                "use crate::base::widgets::{alca, Caixa};\n\
                 macro_rules! molde { () => { $crate::base::widgets::alca::<u8>(1, 2, 3, 4) } }\n\
                 pub fn f() {\n\
                     assert_eq!(alca::<u8>(1, 2, 3, 4), ());\n\
                     assert_eq!(crate::base::widgets::alca::<Vec<Vec<u8>>>(1, 2, 3, 4), ());\n\
                     assert!(Caixa::<u8>::new(1, 2, 3, 4) == 0);\n\
                     outra!(alca::<u8>(1, 2, 3, 4));\n\
                     outra!(<Caixa<u8>>::new(1, 2, 3, 4));\n\
                     assert!(matches!(alca(1, 2, 3, 4), ()));\n\
                     let _ = <Caixa<u8>>::new(1, 2, 3, 4);\n\
                     let _ = matches!(alca::<u8>(1, 2, 3, 4), ());\n\
                     (alca::<u8>)(1, 2, 3, 4);\n\
                 }\n",
            ),
        ],
    )
}

#[test]
fn chamada_com_genericos_dentro_de_macro_nao_some() {
    let r = tudo(&turbofish("turbofish"));
    let esperadas = [
        ("widgets::alca", "src/ui/mod.rs", 4),
        ("widgets::alca", "src/ui/mod.rs", 5),
        ("widgets::Caixa::new", "src/ui/mod.rs", 6),
        ("widgets::alca", "src/ui/mod.rs", 9),
        ("widgets::alca", "src/ui/mod.rs", 11),
        ("widgets::alca", "src/ui/mod.rs", 12),
    ];
    assert_eq!(certas(&r), esperadas);
    // O molde, a macro desconhecida (duas) e o `<T>::f`.
    assert_eq!(contagens(&r), (6, 4));
}

/// Funções com nome de tipo primitivo ou de palavra que só vale em alguns lugares, chamadas dentro de macro.
fn nomes_de_palavra(tag: &str) -> Tmp {
    let funcoes: String = ["bool", "default", "gen", "str", "u8", "union"].map(|f| format!("pub fn {f}(a: u8, b: u8, c: u8, d: u8) {{}}\n")).concat();
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            BASE,
            ("src/base/widgets.rs", &funcoes),
            (
                "src/ui/mod.rs",
                "use crate::base::widgets::{self, bool, default, gen, str, union};\n\
                 pub fn f() {\n\
                     assert_eq!(default(1, 2, 3, 4), ());\n\
                     assert_eq!(union(1, 2, 3, 4), ());\n\
                     assert_eq!(gen(1, 2, 3, 4), ());\n\
                     assert_eq!(str(1, 2, 3, 4), ());\n\
                     assert_eq!(bool(1, 2, 3, 4), ());\n\
                     assert_eq!(widgets::u8(1, 2, 3, 4), ());\n\
                     assert_eq!(widgets::default::<u8>(1, 2, 3, 4), ());\n\
                     outra!(default(1, 2, 3, 4));\n\
                 }\n",
            ),
        ],
    )
}

#[test]
fn chamada_de_funcao_com_nome_de_palavra_dentro_de_macro_nao_some() {
    let r = tudo(&nomes_de_palavra("nomes-de-palavra"));
    let esperadas = [
        ("widgets::default", "src/ui/mod.rs", 3),
        ("widgets::union", "src/ui/mod.rs", 4),
        ("widgets::gen", "src/ui/mod.rs", 5),
        ("widgets::str", "src/ui/mod.rs", 6),
        ("widgets::bool", "src/ui/mod.rs", 7),
        ("widgets::u8", "src/ui/mod.rs", 8),
        ("widgets::default", "src/ui/mod.rs", 9),
    ];
    assert_eq!(certas(&r), esperadas);
    assert_eq!(contagens(&r), (7, 1));
}

/// O que mais dependia do alvo provisório: `Self` de outro módulo, genérico, `<T as X>`, o molde que chama um nome solto e
/// um arquivo fora de toda árvore.
fn sem_destino(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            LIB,
            BASE,
            (
                "src/base/widgets.rs",
                "pub struct Longe;\n\
                 impl Longe { pub fn new(a: u8, b: u8, c: u8, d: u8) {} }\n\
                 pub trait Desenha { fn desenha(a: u8, b: u8, c: u8, d: u8); }\n\
                 pub struct Par(pub u8, pub u8, pub u8, pub u8);\n",
            ),
            (
                "src/ui/mod.rs",
                "use crate::base::widgets::{Desenha, Longe, Par};\n\
                 impl Par { fn zero() -> Self { Self(0, 0, 0, 0) } }\n\
                 impl Longe {\n\
                     pub fn daqui(a: u8, b: u8, c: u8, d: u8) {}\n\
                     pub fn g() {\n\
                         Self::new(1, 2, 3, 4);\n\
                         Self::daqui(1, 2, 3, 4);\n\
                     }\n\
                 }\n\
                 pub fn f<T: Desenha>() {\n\
                     T::desenha(1, 2, 3, 4);\n\
                     <Longe as Desenha>::desenha(1, 2, 3, 4);\n\
                     let local = |a, b, c, d| ();\n\
                     local(1, 2, 3, 4);\n\
                     std::iter::de_fora(1, 2, 3, 4);\n\
                 }\n\
                 macro_rules! chama { () => { solta(1, 2, 3, 4) }; }\n",
            ),
            ("src/fora.rs", "use super::*;\nfn f() {\n    alca(1, 2, 3, 4);\n}\n"),
        ],
    )
}

/// Um `.` sem pacote que o traga: a chamada solta que não é daqui nem da linguagem pode ser dele.
fn ponto_sem_pacote(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            (
                "ui/p.go",
                "package ui\nimport . \"ex.com/app/nada\"\nfunc local(a, b, c, d int) {}\nfunc f(s []int) {\n\tSolta(1, 2, 3, 4)\n\tlocal(1, 2, 3, 4)\n\t_ = append(s, 1, 2, 3)\n}\n",
            ),
        ],
    )
}

#[test]
fn chamada_de_destino_que_nao_se_sabe_nao_some() {
    let r = tudo(&sem_destino("sem-destino"));
    // `Self(…)` e `Self::new`, `T::desenha`, `<Longe as Desenha>::desenha`, o `solta` do molde e o do arquivo fora da árvore.
    assert_eq!(contagens(&r), (0, 6));
    let r = tudo(&ponto_sem_pacote("ponto-sem-pacote"));
    assert_eq!(contagens(&r), (0, 1));
}

/// Padrões comuns que o rastro tem de acertar: o módulo com o nome de uma função repassada, um `use *` que não se segue ao
/// lado de outro que traz o nome, genérico de um trait daqui, apelido de tipo, apelido de crate de fora, `impl` num
/// arquivo com erro e função sem corpo num `impl`.
fn comuns(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("Cargo.toml", CRATE),
            (
                "src/lib.rs",
                "mod codifica;\n\
                 pub use crate::codifica::codifica;\n\
                 pub mod motor;\n\
                 mod tipos;\n\
                 #[cfg(windows)]\n\
                 mod so_la;\n\
                 pub use so_la::*;\n\
                 pub use tipos::*;\n\
                 use std as fora;\n\
                 pub mod local;\n",
            ),
            // `Ponto` é da mesma pasta: o `use *` que não se segue não o põe em dúvida, que o outro o traz.
            ("src/codifica.rs", "pub fn codifica() {}\npub fn longa(a: u8, b: u8, c: u8, d: u8) {}\nfn g() {\n    crate::Ponto::new(1, 2, 3, 4);\n}\n"),
            // Outra pasta: a função está na de cima, por um caminho cujo meio é módulo e função.
            ("src/motor/mod.rs", "use crate::codifica::longa;\npub fn f() {\n    longa(1, 2, 3, 4);\n}\n"),
            ("src/so_la.rs", "pub fn outra() {}\n"),
            // O apelido de crate de fora, chamado da própria pasta, não é nada do projeto.
            (
                "src/tipos.rs",
                "pub struct Ponto;\nimpl Ponto {\n    pub fn new(a: u8, b: u8, c: u8, d: u8) {}\n}\nfn g() {\n    crate::fora::de_fora(1, 2, 3, 4);\n}\n",
            ),
            // Nada disto sai de `src/local`.
            (
                "src/local/mod.rs",
                "mod usa;\n\
                 mod torto;\n\
                 pub struct Sinal;\n\
                 impl Sinal {\n\
                     #[sinal]\n\
                     async fn mudou(a: u8, b: u8, c: u8, d: u8);\n\
                 }\n\
                 fn h() {\n\
                     torto::Torto::new(1, 2, 3, 4);\n\
                     Sinal::mudou(1, 2, 3, 4);\n\
                 }\n\
                 pub trait Pinta { fn pinta(a: u8, b: u8, c: u8, d: u8); }\n\
                 pub struct Base<T>(T);\n\
                 impl<T> Base<T> { pub fn new(a: u8, b: u8, c: u8, d: u8) {} }\n\
                 pub type Curto = Base<u8>;\n\
                 pub fn f<P: Pinta>() {\n\
                     P::pinta(1, 2, 3, 4);\n\
                     Curto::new(1, 2, 3, 4);\n\
                 }\n",
            ),
            ("src/local/torto.rs", "pub struct Torto<T>(T);\nimpl<T> Torto<T> {\n    pub fn new(a: u8, b: u8, c: u8, d: u8) {}\n}\nfn g( {\n"),
            ("src/local/usa.rs", "use crate::Ponto;\nfn g() {\n    Ponto::new(1, 2, 3, 4);\n}\n"),
        ],
    )
}

#[test]
fn padroes_comuns_nao_somem_nem_contam_a_mais() {
    // Contam `longa` e `Ponto::new`, este por `use *` ao lado de outro, sob `cfg`, que não se segue.
    let r = tudo(&comuns("comuns"));
    assert_eq!(contagens(&r), (0, 2), "{:?}", certas(&r));
    assert_eq!(r.diagnostico.com_erro_de_sintaxe, ["src/local/torto.rs"]);
}

/// Expressões de método sobre tipos de outro pacote, em cada grafia, ao lado do que tem a mesma cara e não é candidata: o
/// método de uma variável do pacote, o de um campo de um nome local com o nome do pacote e a de três argumentos.
fn expressao_de_metodo_go(tag: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            (
                "base/b.go",
                "package base\ntype T struct{}\nfunc (T) M(a, b, c int) {}\nfunc (*T) P(a, b, c int) {}\ntype (\n\tG[A any] struct{}\n\tH[A, B any] struct{}\n\tA = T\n)\nvar V = T{}\n",
            ),
            (
                "ui/ui.go",
                "package ui\nimport \"ex.com/app/base\"\n\
                 func f(x base.T) {\n\
                 \tbase.T.M(x, 1, 2, 3)\n\
                 \t(*base.T).P(&x, 1, 2, 3)\n\
                 \t(base.T).M(x, 1, 2, 3)\n\
                 \tbase.G[int].M(y, 1, 2, 3)\n\
                 \tbase.H[int, int].M(y, 1, 2, 3)\n\
                 \tbase.A.M(x, 1, 2, 3)\n\
                 \tbase.V.M(1, 2, 3, 4)\n\
                 \tbase.T.M(x, 1, 2)\n\
                 }\n\
                 func g(base Config) {\n\tbase.Servidor.Abrir(1, 2, 3, 4)\n}\n",
            ),
            ("ponto/p.go", "package ponto\nimport . \"ex.com/app/base\"\nfunc f(x T) {\n\tT.M(x, 1, 2, 3)\n}\n"),
            ("nada/n.go", "package nada\nimport \"ex.com/app/sumido\"\nfunc f() {\n\tsumido.T.M(x, 1, 2, 3)\n}\n"),
        ],
    )
}

#[test]
fn expressao_de_metodo_de_tipo_de_outro_pacote_nao_some() {
    let r = tudo(&expressao_de_metodo_go("expressao-de-metodo"));
    // As seis de `ui`, a do import com ponto e a do pacote que não se acha.
    assert_eq!(contagens(&r), (0, 8));
    // O tipo continua sendo o nome usado.
    let nomes: Vec<&str> = dependencia(&r, "ui", "base").nomes.iter().map(|n| n.nome.as_str()).collect();
    assert_eq!(nomes, ["T", "A", "G", "H", "V"]);
}

#[test]
fn chamada_para_pasta_excluida_nao_conta() {
    let t = projeto(
        "excluida",
        &[
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "mod gerado;\npub fn f() {\n    crate::gerado::alca(1, 2, 3, 4);\n    gerado::alca(1, 2, 3, 4);\n}\n"),
            ("src/gerado/mod.rs", "pub fn alca(a: u8, b: u8, c: u8, d: u8) {}\n"),
        ],
    );
    let config = Config { limite: 0, excluidas: vec!["src/gerado/".into()], ..Config::default() };
    assert_eq!(contagens(&analisar(&t.0, &config)), (0, 0));
}

#[test]
fn posicao_mais_descartadas_e_o_numero_de_chamadas_candidatas() {
    let projetos = [
        (widgets("soma-posicao", POSICAO), 6),
        (widgets("soma-nao-conta", NAO_CONTA), 0),
        (widgets("soma-incertas", INCERTAS), 3),
        (reexport("soma-reexport"), 3),
        (posicao_go("soma-posicao-go"), 3),
        (ordem("soma-ordem"), 2),
        (invariante("soma-invariante"), 2),
        (chat("soma-chat"), 1),
        (pelo_pai("soma-pelo-pai"), 4),
        (glob_de_glob("soma-glob-de-glob"), 4),
        (glob_na_mesma_pasta("soma-glob-na-mesma-pasta"), 2),
        (homonimos("soma-homonimos"), 2),
        (homonimos_de_outra_crate("soma-homonimos-de-outra-crate"), 1),
        (com_erro("soma-com-erro"), 4),
        (com_erro_go("soma-com-erro-go"), 2),
        (turbofish("soma-turbofish"), 10),
        (sem_destino("soma-sem-destino"), 6),
        (ponto_sem_pacote("soma-ponto-sem-pacote"), 1),
        (comuns("soma-comuns"), 2),
        (nomes_de_palavra("soma-nomes-de-palavra"), 8),
        (expressao_de_metodo_go("soma-expressao-de-metodo"), 8),
    ];
    // Todos de uma vez, para se ver quais erram.
    let erradas: Vec<String> = (projetos.iter())
        .filter_map(|(t, candidatas)| {
            let (certas, descartadas) = contagens(&tudo(t));
            let pasta = t.0.file_name()?.to_string_lossy();
            (certas + descartadas != *candidatas).then(|| format!("{pasta}: {certas} na Posição e {descartadas} descartadas de {candidatas}"))
        })
        .collect();
    assert!(erradas.is_empty(), "{erradas:#?}");
}
