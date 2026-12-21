//! A análise incremental: depois de cada mudança, o resultado tem de ser o de uma análise do zero, e só se julga de novo
//! o que a mudança pode ter alterado.
use super::leitor::{Extraido, ImportBruto, Leitor, Ligacao, Preparado, Projeto, Resolucao};
use super::*;
use crate::testutil::{write, Tmp};
use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

type Anotados = Arc<Mutex<BTreeSet<String>>>;

/// Um leitor de verdade que anota quem passou por `ligacoes`, que roda uma vez por arquivo julgado. Passa adiante todos
/// os métodos: o que caísse no padrão do trait testaria outra coisa.
struct Espiao<L>(L, Anotados);

impl<L: Leitor> Leitor for Espiao<L> {
    fn extensoes(&self) -> &'static [&'static str] {
        self.0.extensoes()
    }

    fn manifestos(&self) -> &'static [&'static str] {
        self.0.manifestos()
    }

    fn preparar(&self, caminho: &str, texto: &str) -> Option<Preparado> {
        self.0.preparar(caminho, texto)
    }

    fn extrair(&self, texto: &str) -> Extraido {
        self.0.extrair(texto)
    }

    fn indexar(&self, arquivos: &[(&str, &Preparado)], projeto: &Projeto) -> Option<Preparado> {
        self.0.indexar(arquivos, projeto)
    }

    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao {
        self.0.resolver(arquivo, import, projeto)
    }

    fn ligacoes(&self, arquivo: &str, lido: &Extraido, resolvidos: &[Resolucao], projeto: &Projeto) -> Vec<Ligacao> {
        self.1.lock().unwrap().insert(arquivo.to_string());
        self.0.ligacoes(arquivo, lido, resolvidos, projeto)
    }

    fn consultas(&self) -> Vec<u32> {
        self.0.consultas()
    }

    fn vencidas(&self, antes: Option<&Preparado>, depois: Option<&Preparado>, mudados: &[&str]) -> Option<HashSet<u32>> {
        self.0.vencidas(antes, depois, mudados)
    }

    fn define_pacote(&self, manifesto: &Preparado) -> bool {
        self.0.define_pacote(manifesto)
    }

    fn pacote_implicito(&self) -> bool {
        self.0.pacote_implicito()
    }
}

/// Um projeto e o analisador que o acompanha de uma mudança à outra.
struct Cenario {
    tmp: Tmp,
    analisador: Analisador,
    anotados: Anotados,
    config: Config,
}

/// Uma rodada: o resultado, sem o que só diz respeito à rodada, e quem foi julgado nela.
struct Rodada {
    resultado: Resultado,
    julgados: Vec<String>,
}

fn sem_a_rodada(mut r: Resultado) -> Resultado {
    r.diagnostico.arquivos_lidos = 0;
    r.diagnostico.tempos.clear();
    r
}

impl Cenario {
    fn novo(tag: &str, arquivos: &[(&str, &str)]) -> Cenario {
        let tmp = Tmp::new("orq-saude-incremental", tag);
        for (caminho, texto) in arquivos {
            write(&tmp.0, caminho, texto);
        }
        let anotados = Anotados::default();
        let leitores: Vec<Box<dyn Leitor>> = vec![Box::new(Espiao(go::Go, anotados.clone())), Box::new(Espiao(rust::Rust, anotados.clone()))];
        let analisador = Analisador::com_leitores(&tmp.0, leitores);
        // Com limite 0, todo módulo com dependência de fora aparece, e com ele a conascência.
        Cenario { tmp, analisador, anotados, config: Config { limite: 0, excluidas: Vec::new() } }
    }

    fn escrever(&self, caminho: &str, texto: &str) {
        write(&self.tmp.0, caminho, texto);
    }

    fn apagar(&self, caminho: &str) {
        std::fs::remove_file(self.tmp.0.join(caminho)).unwrap();
    }

    /// Analisa incrementalmente e confere com uma análise do zero do mesmo projeto.
    fn rodar(&mut self) -> Rodada {
        self.anotados.lock().unwrap().clear();
        let incremental = self.analisador.analisar(&self.config, |_, _| {}).unwrap();
        let julgados = self.anotados.lock().unwrap().iter().cloned().collect();
        let do_zero = Analisador::novo(&self.tmp.0).analisar(&self.config, |_, _| {}).unwrap();
        let resultado = sem_a_rodada(incremental);
        assert_eq!(resultado, sem_a_rodada(do_zero));
        Rodada { resultado, julgados }
    }
}

/// `b` chama `f` por um `use *` de `ponte`, que o repassa de `a`; `c` usa a crate `util`.
fn base(tag: &str) -> Cenario {
    Cenario::novo(
        tag,
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\n\n[dependencies]\nutil = { path = \"util\" }\n"),
            ("src/lib.rs", "pub mod a;\npub mod b;\npub mod c;\npub mod ponte;\n"),
            ("src/a/mod.rs", "pub fn f(a: u8, b: u8, c: u8, d: u8) {}\npub struct T;\n"),
            ("src/b/mod.rs", "use crate::ponte::*;\n\npub fn g() {\n    f(1, 2, 3, 4);\n}\n"),
            ("src/c/mod.rs", "pub fn h() {\n    util::u();\n}\n\n#[cfg(test)]\nmod tests {\n    use super::h;\n}\n"),
            ("src/ponte/mod.rs", "pub use crate::a::f;\n"),
            ("util/Cargo.toml", "[package]\nname = \"util\"\n"),
            ("util/src/lib.rs", "pub fn u() {}\n"),
        ],
    )
}

const TODOS: [&str; 6] = ["src/a/mod.rs", "src/b/mod.rs", "src/c/mod.rs", "src/lib.rs", "src/ponte/mod.rs", "util/src/lib.rs"];

#[test]
fn sem_mudanca_nada_e_julgado() {
    let mut c = base("parado");
    let primeira = c.rodar();
    assert_eq!(primeira.julgados, TODOS);
    let segunda = c.rodar();
    assert!(segunda.julgados.is_empty(), "{:?}", segunda.julgados);
    assert_eq!(segunda.resultado, primeira.resultado);
}

#[test]
fn mudar_um_arquivo_julga_so_ele_e_quem_o_consultou() {
    let mut c = base("um-arquivo");
    let antes = c.rodar();
    // Um bloco a mais antes de um `mod tests` renumera os blocos de dentro dele, e isso não é mudar a árvore.
    c.escrever("src/c/mod.rs", "pub fn h() {\n    if true {\n        util::u();\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::h;\n}\n");
    let r = c.rodar();
    assert_eq!(r.julgados, ["src/c/mod.rs"]);

    // `b` passa por `a` para saber de onde vem o `f`; `ponte` só o repassa, sem ler `a`.
    c.escrever("src/a/mod.rs", "pub fn f(a: u8, b: u8, c: u8, d: u8) {\n    crate::c::h();\n}\npub struct T;\n");
    let r = c.rodar();
    assert_eq!(r.julgados, ["src/a/mod.rs", "src/b/mod.rs"]);
    assert_ne!(r.resultado, antes.resultado);
}

#[test]
fn mudar_um_use_muda_a_resolucao_de_outro_arquivo() {
    let mut c = base("use");
    let antes = c.rodar();
    assert_eq!(antes.resultado.diagnostico.chamadas_incertas, 1, "o `f` de `b` vem de fora, por um `use *`");
    c.escrever("src/ponte/mod.rs", "// sem repasse\n");
    let r = c.rodar();
    assert_eq!(r.resultado.diagnostico.chamadas_incertas, 0);
    assert_eq!(r.julgados, ["src/b/mod.rs", "src/ponte/mod.rs"]);
}

#[test]
fn um_apelido_novo_muda_o_que_se_sabe_do_projeto_e_julga_tudo() {
    let mut c = base("apelido");
    c.rodar();
    c.escrever("src/ponte/mod.rs", "pub use crate::a::f;\npub use crate::a as apelido;\n");
    assert_eq!(c.rodar().julgados, TODOS);
}

#[test]
fn mudar_um_mod_muda_a_arvore_e_julga_tudo() {
    let mut c = base("mod");
    let antes = c.rodar();
    c.escrever("src/lib.rs", "pub mod b;\npub mod c;\npub mod ponte;\n");
    let r = c.rodar();
    assert_eq!(r.julgados, TODOS);
    assert_ne!(r.resultado, antes.resultado);
    c.escrever("src/lib.rs", "pub mod a;\npub mod b;\npub mod c;\npub mod ponte;\n");
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn um_mod_que_fecha_um_ciclo_ganha_e_perde_o_arquivo_sem_a_arvore_mudar() {
    let mut c = Cenario::novo("ciclo", &[("Cargo.toml", "[package]\nname = \"app\"\n"), ("src/lib.rs", "mod a;\n"), ("src/a.rs", "mod lib;\n")]);
    let antes = c.rodar();
    assert_eq!(antes.resultado.diagnostico.nao_resolvidos.len(), 1, "o `mod lib;` procura em `src/a/`");
    // Com o `#[path]`, `a.rs` passa a procurar ao lado dele e acha `lib.rs`, que é um ciclo: nenhum módulo novo.
    c.escrever("src/lib.rs", "#[path = \"a.rs\"]\nmod a;\n");
    let r = c.rodar();
    assert!(r.resultado.diagnostico.nao_resolvidos.is_empty());
    assert_eq!(r.julgados, ["src/a.rs", "src/lib.rs"]);
    c.escrever("src/lib.rs", "mod a;\n");
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn um_trait_de_outro_modulo_alcanca_a_chamada_generica() {
    let mut c = base("trait");
    c.escrever("src/b/mod.rs", "pub trait X {\n    fn f(a: u8, b: u8, c: u8, d: u8);\n}\n\npub fn g<T: X>() {\n    T::f(1, 2, 3, 4);\n}\n");
    assert_eq!(c.rodar().resultado.diagnostico.chamadas_incertas, 0);
    // `b` não muda nem lê `c`: quem o alcança é a lista dos traits do projeto inteiro.
    c.escrever("src/c/mod.rs", "pub fn h() {\n    util::u();\n}\n\npub trait Y {\n    fn f();\n}\n\n#[cfg(test)]\nmod tests {\n    use super::h;\n}\n");
    let r = c.rodar();
    assert_eq!(r.resultado.diagnostico.chamadas_incertas, 1);
    assert_eq!(r.julgados, ["src/b/mod.rs", "src/c/mod.rs"]);
}

#[test]
fn acrescentar_apagar_e_renomear() {
    let mut c = base("arquivos");
    let antes = c.rodar();
    c.escrever("src/d/mod.rs", "use crate::a::T;\n");
    c.rodar();
    c.escrever("src/lib.rs", "pub mod a;\npub mod b;\npub mod c;\npub mod d;\npub mod ponte;\n");
    let com_d = c.rodar();
    assert_ne!(com_d.resultado, antes.resultado);

    // O mesmo módulo noutro arquivo.
    c.apagar("src/a/mod.rs");
    c.escrever("src/a.rs", "pub fn f(a: u8, b: u8, c: u8, d: u8) {}\npub struct T;\n");
    let renomeado = c.rodar();
    assert_ne!(renomeado.resultado, com_d.resultado);

    c.apagar("src/a.rs");
    let sem_a = c.rodar();
    assert_ne!(sem_a.resultado, renomeado.resultado);
    assert!(!sem_a.resultado.diagnostico.nao_resolvidos.is_empty());
}

#[test]
fn arquivo_que_deixa_de_ser_texto_e_volta() {
    let mut c = base("binario");
    let antes = c.rodar();
    c.escrever("src/a/mod.rs", "binário\0");
    let r = c.rodar();
    assert_eq!(r.resultado.diagnostico.pulados.len(), 1);
    c.escrever("src/a/mod.rs", "pub fn f(a: u8, b: u8, c: u8, d: u8) {}\npub struct T;\n");
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn mudar_um_manifesto_julga_o_leitor_inteiro() {
    let mut c = base("manifesto");
    let antes = c.rodar();
    c.escrever("util/Cargo.toml", "[package]\nname = \"util\"\n\n[lib]\nname = \"outro_nome\"\n");
    let r = c.rodar();
    assert_eq!(r.julgados, TODOS);
    assert_ne!(r.resultado, antes.resultado);
}

#[test]
fn mudar_o_limite_so_refaz_as_medidas() {
    let mut c = base("limite");
    let antes = c.rodar();
    c.config.limite = 1;
    let r = c.rodar();
    assert!(r.julgados.is_empty(), "{:?}", r.julgados);
    assert_ne!(r.resultado, antes.resultado);
    c.config.limite = 0;
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn mudar_as_pastas_excluidas_julga_tudo() {
    let mut c = base("excluidas");
    let antes = c.rodar();
    c.config.excluidas = vec!["src/a/".into()];
    let r = c.rodar();
    assert_eq!(r.julgados, TODOS[1..]);
    assert_ne!(r.resultado, antes.resultado);
    c.config.excluidas.clear();
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn em_go_so_o_que_o_pacote_oferece_alcanca_os_outros_arquivos() {
    let mut c = Cenario::novo(
        "go",
        &[
            ("go.mod", "module ex.com/app\n"),
            ("a/a.go", "package a\n\nimport \"ex.com/app/b\"\n\nfunc A() { b.B(1, 2, 3, 4) }\n"),
            ("b/b.go", "package b\n\nfunc B(a, b, c, d int) {}\n"),
        ],
    );
    let antes = c.rodar();
    c.escrever("b/b.go", "package b\n\nfunc B(a, b, c, d int) { _ = a + b }\n");
    assert_eq!(c.rodar().julgados, ["b/b.go"]);
    c.escrever("b/b.go", "package outro\n\nfunc B(a, b, c, d int) {}\n");
    let r = c.rodar();
    assert_eq!(r.julgados, ["a/a.go", "b/b.go"]);
    assert_ne!(r.resultado, antes.resultado);
    c.escrever("go.mod", "module ex.com/outro-nome\n");
    let r = c.rodar();
    assert_eq!(r.julgados, ["a/a.go", "b/b.go"]);
    assert!(r.resultado.violacoes.is_empty());
}
