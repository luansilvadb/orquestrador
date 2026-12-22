use super::*;
use crate::ide::saude::testes::{analisar, caminhos, modulo, nomes};
use crate::ide::saude::{texto_para_chat, Analisador, Config};
use crate::testutil::{write, Tmp};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

/// Os imports de um projeto dado em memória, resolvidos pelo leitor sem passar pelo motor.
struct Resolvidos(Vec<(String, ImportBruto, Resolucao)>);

impl Resolvidos {
    /// De que outros arquivos `arquivo` depende, em ordem e sem repetição.
    fn alvos(&self, arquivo: &str) -> Vec<&str> {
        let alvos: BTreeSet<&str> = self
            .0
            .iter()
            .filter(|(de, ..)| de == arquivo)
            .filter_map(|(_, _, r)| match r {
                Resolucao::Interna(alvo) if alvo != arquivo => Some(alvo.as_str()),
                _ => None,
            })
            .collect();
        alvos.into_iter().collect()
    }

    /// Os não resolvidos, como (arquivo, linha, motivo).
    fn duvidas(&self) -> Vec<(&str, u32, &str)> {
        self.0
            .iter()
            .filter_map(|(de, import, r)| match r {
                Resolucao::NaoResolvida(motivo) => Some((de.as_str(), import.linha, motivo.as_ref())),
                _ => None,
            })
            .collect()
    }
}

fn resolver(arquivos: &[(&str, &str)]) -> Resolvidos {
    let manifestos: BTreeMap<String, Vec<Preparado>> =
        arquivos.iter().filter(|(c, _)| c.ends_with("Cargo.toml")).map(|(c, t)| (c.to_string(), vec![Rust.preparar(c, t).unwrap()])).collect();
    let extraidos: Vec<(&str, Extraido)> = arquivos.iter().filter(|(c, _)| c.ends_with(".rs")).map(|&(c, t)| (c, Rust.extrair(c, t))).collect();
    let mut projeto = Projeto::novo(arquivos.iter().map(|&(c, _)| c), manifestos);
    let dados: Vec<(&str, &Preparado)> = extraidos.iter().filter_map(|(c, e)| Some((*c, e.dados.as_ref()?))).collect();
    let indice = Rust.indexar(&dados, &projeto).unwrap();
    projeto.guardar_indice(indice);
    Resolvidos(
        extraidos
            .iter()
            .flat_map(|(c, e)| e.imports.iter().map(|i| (c.to_string(), i.clone(), Rust.resolver(c, i, &projeto))))
            .collect(),
    )
}

/// Os caminhos extraídos, sem o bloco nem as marcas de `Citado`.
fn especificadores(texto: &str) -> Vec<String> {
    Rust.extrair("lib.rs", texto).imports.iter().map(|i| Citado::de(i.especificador.split_once(' ').unwrap().1).caminho.to_string()).collect()
}

const BASE: &str = "[package]\nname = \"meu-base\"\n";
/// Depende da base com outro nome.
const APP: &str = "[package]\nname = \"app\"\n\n[dependencies]\nnucleo = { path = \"../base\", package = \"meu-base\" }\nserde = \"1\"\n";

/// As duas crates do projeto pequeno: a `base`, com `ide/git.rs`, `ide/files.rs` e `util.rs`, e o que o teste der.
fn duas_crates<'a>(extras: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut arquivos = vec![
        ("base/Cargo.toml", BASE),
        ("base/src/lib.rs", "pub mod ide;\npub mod util;\npub struct Resources;\n"),
        ("base/src/util.rs", "pub fn aviso() {}\n"),
        ("base/src/ide/mod.rs", "pub mod files;\npub mod git;\n"),
        ("base/src/ide/files.rs", "pub fn ler() {}\n"),
        ("base/src/ide/git.rs", "pub fn estado() {}\npub enum Estado { Repo }\n"),
        ("app/Cargo.toml", APP),
    ];
    arquivos.extend_from_slice(extras);
    arquivos
}

#[test]
fn use_com_grupo_apelido_self_e_glob_e_o_caminho_no_meio_do_codigo() {
    let r = resolver(&duas_crates(&[
        ("app/src/main.rs", "mod grupo;\nmod solto;\nmod apelido;\nfn main() {}\n"),
        ("app/src/grupo.rs", "use nucleo::{\n    ide::{self, files as arquivos},\n    util::*,\n};\n"),
        ("app/src/solto.rs", "fn f() {\n    nucleo::util::aviso();\n    let x: ::nucleo::ide::git::Estado;\n    Vec::<nucleo::ide::files::X>::new();\n}\n"),
        (
            "app/src/apelido.rs",
            "use nucleo::ide::git;\nuse nucleo as n;\nuse nucleo::ide::{files as arquivos};\nfn f() {\n    git::estado();\n    arquivos::ler();\n    n::util::aviso();\n}\n",
        ),
    ]));
    assert_eq!(r.alvos("app/src/grupo.rs"), ["base/src/ide/files.rs", "base/src/ide/mod.rs", "base/src/util.rs"]);
    assert_eq!(r.alvos("app/src/solto.rs"), ["base/src/ide/files.rs", "base/src/ide/git.rs", "base/src/util.rs"]);
    // O nome que o `use` trouxe vale no código: `git::estado` é o arquivo do projeto, não outra coisa chamada `git`.
    let linhas: Vec<(u32, &str)> = r
        .0
        .iter()
        .filter(|(de, ..)| de == "app/src/apelido.rs")
        .filter_map(|(_, i, r)| match r {
            Resolucao::Interna(alvo) => Some((i.linha, alvo.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        linhas,
        [
            (1, "base/src/ide/git.rs"),
            (2, "base/src/lib.rs"),
            (3, "base/src/ide/files.rs"),
            (5, "base/src/ide/git.rs"),
            (6, "base/src/ide/files.rs"),
            (7, "base/src/util.rs"),
        ]
    );
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn mod_rs_arquivo_com_subpasta_path_e_inline() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        (
            "src/lib.rs",
            "mod pasta;\nmod arquivo;\n#[path = \"outro/real.rs\"]\npub(crate) mod apelido;\nmod dentro {\n    pub mod fundo;\n}\n\
             fn f() {\n    pasta::x::f();\n    arquivo::sub::f();\n    apelido::f();\n    dentro::fundo::f();\n}\n",
        ),
        ("src/pasta/mod.rs", "pub mod x;\npub fn y() {}\n"),
        ("src/pasta/x.rs", "pub fn f() {\n    super::y();\n    super::super::arquivo::g();\n}\n"),
        ("src/arquivo.rs", "pub mod sub;\npub fn g() {\n    self::sub::f();\n}\n"),
        ("src/arquivo/sub.rs", "pub fn f() {\n    super::super::pasta::x::f();\n}\n"),
        // Carregado por `#[path]`, procura os filhos na própria pasta, como um `mod.rs`.
        ("src/outro/real.rs", "mod filho;\npub fn f() {\n    filho::f();\n}\n"),
        ("src/outro/filho.rs", "pub fn f() {}\n"),
        ("src/dentro/fundo.rs", "use super::super::arquivo;\npub fn f() {}\n"),
    ]);
    assert_eq!(r.alvos("src/lib.rs"), ["src/arquivo/sub.rs", "src/dentro/fundo.rs", "src/outro/real.rs", "src/pasta/x.rs"]);
    assert_eq!(r.alvos("src/pasta/x.rs"), ["src/arquivo.rs", "src/pasta/mod.rs"]);
    assert_eq!(r.alvos("src/arquivo.rs"), ["src/arquivo/sub.rs"]);
    assert_eq!(r.alvos("src/arquivo/sub.rs"), ["src/pasta/x.rs"]);
    assert_eq!(r.alvos("src/outro/real.rs"), ["src/outro/filho.rs"]);
    assert_eq!(r.alvos("src/dentro/fundo.rs"), ["src/arquivo.rs"]);
    // `mod` só monta a árvore: `mod.rs` não depende do filho que não usa.
    assert!(r.alvos("src/pasta/mod.rs").is_empty());
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn o_que_parece_arquivo_do_projeto_e_nao_e() {
    let tela = concat!(
        "use nucleo::ide::git::Estado;\n",
        "use nucleo::Resources;\n",
        "// crate::real::f() cores::numero\n",
        "/// [`crate::cores::x`]\n",
        "/* /* crate::platform::windows */ crate::estado::f() */\n",
        "fn f(estado: u8) {\n",
        "    let _ = (\"crate::estado::f()\", '\"', \"\\\" crate::real::f\");\n",
        "    let _ = r#\"crate::real::f() \"aspas\" crate::cores::x\"#;\n",
        "    let _ = (b\"crate::estado::f()\", br\"crate::real::f\", b'\"');\n",
        "    Resources::real();\n",
        "    std::os::windows::fs::symlink_file();\n",
        "    Estado::Repo;\n",
        "    platform::windows::abrir();\n",
        "    estado.estado::<u8>();\n",
        "    T::estado();\n",
        "    <u8 as Cores>::cores::numero();\n",
        "    serde::de::real::X;\n",
        "}\n",
    );
    let r = resolver(&duas_crates(&[
        ("app/src/lib.rs", "mod estado;\nmod real;\nmod cores;\nmod platform;\nmod comparador;\nmod tela;\nmod vida;\n"),
        ("app/src/estado.rs", ""),
        ("app/src/real.rs", "pub fn f<'a>(x: &'a str) {}\n"),
        ("app/src/cores.rs", ""),
        ("app/src/platform/mod.rs", "pub mod windows;\n"),
        ("app/src/platform/windows.rs", ""),
        // O módulo escrito ali mesmo ganha do arquivo de mesmo nome que está ao lado.
        ("app/src/comparador.rs", "pub mod cores {\n    pub fn numero() {}\n}\npub fn f() {\n    cores::numero();\n}\n"),
        ("app/src/tela.rs", tela),
        // Lifetime e rótulo não abrem literal.
        ("app/src/vida.rs", "fn g<'a>(x: &'a str) -> &'a str {\n    'fora: loop { crate::real::f(x); break 'fora }\n    x\n}\n"),
    ]));
    assert_eq!(r.alvos("app/src/tela.rs"), ["base/src/ide/git.rs", "base/src/lib.rs"]);
    assert!(r.alvos("app/src/comparador.rs").is_empty());
    assert_eq!(r.alvos("app/src/vida.rs"), ["app/src/real.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn glob_leva_os_nomes_do_modulo_de_cima() {
    let r = resolver(&duas_crates(&[
        (
            "app/src/lib.rs",
            "use nucleo::ide::git;\nmod testes;\nmod glob;\nmod usa;\n#[cfg(test)]\nmod junto {\n    use super::*;\n    fn t() {\n        git::estado();\n        testes::t();\n    }\n}\n",
        ),
        ("app/src/testes.rs", "use super::*;\npub fn t() {\n    git::estado();\n}\n"),
        // O `pub use` é seguido só até o módulo que reexporta: o glob dele não traz o `use` privado de outro ramo.
        ("app/src/glob.rs", "pub use nucleo::util;\nuse nucleo::ide::files;\n"),
        ("app/src/usa.rs", "use crate::glob::*;\nfn f() {\n    util::aviso();\n    files::ler();\n    crate::glob::util::aviso();\n}\n"),
    ]));
    assert_eq!(r.alvos("app/src/lib.rs"), ["app/src/testes.rs", "base/src/ide/git.rs"]);
    assert_eq!(r.alvos("app/src/testes.rs"), ["app/src/lib.rs", "base/src/ide/git.rs"]);
    assert_eq!(r.alvos("app/src/usa.rs"), ["app/src/glob.rs", "base/src/util.rs"]);
}

#[test]
fn macro_include_e_os_alvos_que_enxergam_a_lib() {
    let r = resolver(&[
        ("base/Cargo.toml", BASE),
        ("base/src/lib.rs", "pub mod util;\nmod macros;\nmod dados;\n"),
        ("base/src/util.rs", "pub fn aviso() {}\n"),
        // Na macro, só o que quer dizer o mesmo onde quer que ela seja usada.
        (
            "base/src/macros.rs",
            "#[macro_export]\nmacro_rules! avisar {\n    ($t:ty) => {{\n        use self::util as u;\n        $crate::util::aviso();\n        util::outra();\n        super::util::outra();\n        $t::default();\n        include_str!(\"sumido\");\n    }};\n}\n",
        ),
        (
            "base/src/dados.rs",
            "const A: &str = include_str!(\"../dados/a.txt\");\nconst B: &[u8] = include_bytes!(\"sumido.bin\");\n\
             const C: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/c\"));\nconst D: &str = include_str!(\"../../../fora\");\n\
             include!(\"tabela.rs\",);\n",
        ),
        ("base/src/tabela.rs", "(1, 2)\n"),
        ("base/dados/a.txt", "a"),
        ("base/src/main.rs", "fn main() {\n    meu_base::util::aviso();\n}\n"),
        ("base/src/bin/outro.rs", "fn main() {\n    meu_base::util::aviso();\n}\n"),
        ("base/tests/integra.rs", "use meu_base::util;\nmod apoio;\nfn t() {\n    util::aviso();\n    meu_base::avisar!(u8);\n}\n"),
        ("base/tests/apoio/mod.rs", "pub fn f() {\n    meu_base::util::aviso();\n}\n"),
        ("base/examples/ex.rs", "extern crate meu_base as base;\nfn main() {\n    base::util::aviso();\n}\n"),
        ("base/benches/b/main.rs", "fn main() {\n    ::meu_base::util::aviso();\n}\n"),
        // O script de build não enxerga a lib.
        ("base/build.rs", "fn main() {\n    meu_base::util::aviso();\n}\n"),
    ]);
    assert_eq!(r.alvos("base/src/macros.rs"), ["base/src/util.rs"]);
    assert_eq!(r.alvos("base/src/dados.rs"), ["base/dados/a.txt", "base/src/tabela.rs"]);
    for alvo in ["base/src/main.rs", "base/src/bin/outro.rs", "base/tests/apoio/mod.rs", "base/benches/b/main.rs"] {
        assert_eq!(r.alvos(alvo), ["base/src/util.rs"], "{alvo}");
    }
    assert_eq!(r.alvos("base/tests/integra.rs"), ["base/src/lib.rs", "base/src/util.rs"]);
    assert_eq!(r.alvos("base/examples/ex.rs"), ["base/src/lib.rs", "base/src/util.rs"]);
    assert!(r.alvos("base/build.rs").is_empty());
    assert_eq!(r.duvidas(), [("base/src/dados.rs", 2, "o arquivo incluído não existe")]);
}

#[test]
fn o_que_nao_se_sabe_fica_como_nao_resolvido() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nsumida = { path = \"sumida\" }\nfora = { path = \"../fora\" }\n"),
        ("src/lib.rs", "mod falta;\nmod x;\nfn f() {\n    sumida::f();\n    fora::f();\n    super::nada();\n}\n"),
        ("src/x.rs", ""),
        ("sumida/leia.txt", ""),
        // Ninguém declara este: não há como saber o que são `crate` e o `super` que sai dele.
        (
            "src/solto.rs",
            "use crate::x;\nuse super::x as y;\nmod dentro {\n    use super::*;\n    pub fn f() {\n        super::g();\n        self::h();\n    }\n}\nmod outro;\nfn g() {\n    dentro::f();\n    outro::f();\n    std::mem::drop(x::y);\n}\n",
        ),
    ]);
    let fora = "o arquivo não está em nenhuma árvore de módulos";
    assert_eq!(
        r.duvidas(),
        [
            ("src/lib.rs", 1, "o `mod` não tem arquivo"),
            ("src/lib.rs", 4, "dependência por caminho sem Cargo.toml"),
            ("src/lib.rs", 6, "`super` acima da raiz da crate"),
            ("src/solto.rs", 1, fora),
            ("src/solto.rs", 2, fora),
            ("src/solto.rs", 13, fora),
        ]
    );
}

#[test]
fn arquivo_em_varias_arvores_so_vale_o_alvo_que_nao_muda() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "pub mod util;\n"),
        ("src/util.rs", ""),
        ("tests/um.rs", "mod comum;\npub fn f() {}\n"),
        ("tests/dois.rs", "mod comum;\npub fn f() {}\n"),
        ("tests/comum/mod.rs", "pub fn g() {\n    a::util::f();\n    super::f();\n}\n"),
    ]);
    assert_eq!(r.alvos("tests/comum/mod.rs"), ["src/util.rs"]);
    assert_eq!(r.duvidas(), [("tests/comum/mod.rs", 3, "o arquivo está em mais de uma árvore de módulos, com alvos diferentes")]);
}

#[test]
fn variantes_de_cfg_so_sao_duvida_quando_mudam_a_pasta() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        (
            "src/lib.rs",
            "#[cfg(windows)]\nmod junto {}\n#[cfg(unix)]\nmod junto {}\n\
             #[cfg(windows)]\n#[path = \"w.rs\"]\nmod sistema;\n#[cfg(unix)]\n#[path = \"u.rs\"]\nmod sistema;\n\
             #[cfg(windows)]\n#[path = \"w/longe.rs\"]\nmod longe;\n#[cfg(unix)]\n#[path = \"u/longe.rs\"]\nmod longe;\n\
             mod usa;\n",
        ),
        ("src/w.rs", ""),
        ("src/u.rs", ""),
        ("src/w/longe.rs", ""),
        ("src/u/longe.rs", ""),
        ("src/usa.rs", "fn f() {\n    crate::junto::f();\n    crate::sistema::f();\n    crate::longe::f();\n}\n"),
    ]);
    assert_eq!(r.alvos("src/usa.rs"), ["src/", "src/lib.rs"]);
    // Quem declara diz cada arquivo por extenso, e carrega os dois.
    assert_eq!(r.alvos("src/lib.rs"), ["src/u.rs", "src/u/longe.rs", "src/w.rs", "src/w/longe.rs"]);
    assert_eq!(r.duvidas(), [("src/usa.rs", 4, "mais de um módulo com este nome")]);
}

/// O `platform::os` do zellij: um arquivo por sistema, os dois na mesma pasta. A dependência sumia, e o `session` dele
/// mostrava 7 áreas em vez de 8.
#[test]
fn modulo_com_um_arquivo_por_sistema_conta_para_a_pasta_deles() {
    let sessao = "use crate::plataforma::so;\npub fn f() {\n    crate::plataforma::so::solta(1);\n    so::fundo::g();\n    crate::longe::f();\n}\n";
    let arquivos = [
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        (
            "src/lib.rs",
            "mod plataforma;\nmod sessao;\n#[cfg_attr(windows, path = \"w/longe.rs\")]\n#[cfg_attr(not(windows), path = \"u/longe.rs\")]\nmod longe;\n",
        ),
        ("src/w/longe.rs", ""),
        ("src/u/longe.rs", ""),
        (
            "src/plataforma/mod.rs",
            "#[cfg_attr(windows, path = \"so/windows.rs\")]\n#[cfg_attr(not(windows), path = \"so/unix.rs\")]\npub mod so;\n",
        ),
        ("src/plataforma/so/windows.rs", "pub fn solta(_: u8) {}\npub mod fundo;\nmod dentro {\n    use super::*;\n    fn f() {\n        crate::plataforma::so::solta(1);\n    }\n}\n"),
        ("src/plataforma/so/unix.rs", "pub fn solta(_: u8) {}\npub mod fundo;\n"),
        ("src/plataforma/so/fundo.rs", ""),
        ("src/sessao/mod.rs", sessao),
    ];
    let r = resolver(&arquivos);
    assert_eq!(r.alvos("src/sessao/mod.rs"), ["src/plataforma/so/", "src/plataforma/so/fundo.rs"]);
    assert_eq!(r.alvos("src/plataforma/mod.rs"), ["src/plataforma/so/"]);
    // De dentro de uma das variantes é ela que está em uso, e não a pasta toda.
    assert!(r.alvos("src/plataforma/so/windows.rs").is_empty(), "{:?}", r.alvos("src/plataforma/so/windows.rs"));
    // Em pastas diferentes não se sabe qual conta, nem para quem cita nem para quem declara.
    assert_eq!(
        r.duvidas(),
        [("src/lib.rs", 5, "o módulo tem um arquivo por `cfg`, em pastas diferentes"), ("src/sessao/mod.rs", 5, "mais de um módulo com este nome")]
    );

    let t = Tmp::new("orq-saude-rust", "por-sistema");
    for (caminho, texto) in arquivos {
        write(&t.0, caminho, texto);
    }
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    let area = &modulo(&r, "src/sessao").acoplamento.areas[0];
    assert_eq!((area.caminho.as_str(), area.dependencias[0].modulo.as_str()), ("src/plataforma", "src/plataforma/so"));
    let nomes: Vec<&str> = area.dependencias[0].nomes.iter().map(|n| n.nome.as_str()).collect();
    assert_eq!(nomes, ["g", "solta"]);
}

/// O `#[path] mod` do `xtask` do zellij e do `milo` do undici: o arquivo é código carregado de onde o caminho disser, e só
/// aparecia se algo dele também fosse citado.
#[test]
fn path_escrito_e_codigo_carregado_da_pasta_do_arquivo() {
    let arquivos = [
        ("a/Cargo.toml", "[package]\nname = \"a\"\n"),
        ("a/src/main.rs", "mod comum;\nmod pasta;\n#[path = \"../../b/codegen/gera.rs\"]\nmod gera;\nfn main() {}\n"),
        // Num arquivo comum, o `#[path]` parte da pasta dele; dentro de um `mod` escrito ali, da pasta com o nome dos dois.
        ("a/src/comum.rs", "#[path = \"ao_lado/x.rs\"]\nmod x;\nmod dentro {\n    #[path = \"y.rs\"]\n    mod y;\n}\n"),
        ("a/src/ao_lado/x.rs", ""),
        ("a/src/comum/dentro/y.rs", ""),
        // Num `mod.rs`, a pasta dele já é a do módulo.
        ("a/src/pasta/mod.rs", "#[path = \"../irma/x.rs\"]\nmod x;\nmod dentro {\n    #[path = \"y.rs\"]\n    mod y;\n    mod z;\n}\n"),
        ("a/src/irma/x.rs", ""),
        ("a/src/pasta/dentro/y.rs", ""),
        ("a/src/pasta/dentro/z.rs", ""),
        ("b/codegen/gera.rs", ""),
        // Nenhuma crate o alcança, mas o `#[path]` do topo do arquivo parte sempre da pasta dele.
        ("solto/x.rs", "#[path = \"../b/codegen/gera.rs\"]\nmod gera;\nmod sumido;\n"),
    ];
    let r = resolver(&arquivos);
    assert_eq!(r.alvos("a/src/main.rs"), ["b/codegen/gera.rs"]);
    assert_eq!(r.alvos("a/src/comum.rs"), ["a/src/ao_lado/x.rs", "a/src/comum/dentro/y.rs"]);
    assert_eq!(r.alvos("a/src/pasta/mod.rs"), ["a/src/irma/x.rs", "a/src/pasta/dentro/y.rs"]);
    assert_eq!(r.alvos("solto/x.rs"), ["b/codegen/gera.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());

    let t = Tmp::new("orq-saude-rust", "path-escrito");
    for (caminho, texto) in arquivos {
        write(&t.0, caminho, texto);
    }
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    let areas = |pasta: &str| modulo(&r, pasta).acoplamento.areas.iter().map(|a| a.caminho.clone()).collect::<Vec<_>>();
    assert_eq!(areas("a/src"), ["b"]);
    assert_eq!(areas("a/src/pasta"), ["a/src/irma"]);
}

/// Os testes do zellij-server: com o `#[cfg(test)]` e o `#[path]` juntos, o `use super::*` de dentro deles não se seguia, e
/// toda crate do projeto citada ali era dúvida.
#[test]
fn modulo_sob_cfg_com_path_e_um_arquivo_so() {
    let r = resolver(&[
        ("a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nb = { path = \"../b\" }\n"),
        ("a/src/lib.rs", "#[cfg(test)]\n#[path = \"u/t.rs\"]\nmod t;\n"),
        ("a/src/u/t.rs", "mod n {\n    use super::*;\n    fn f() {\n        b::channels::unbounded();\n    }\n}\n"),
        ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
        ("b/src/lib.rs", "pub mod channels;\n"),
        ("b/src/channels.rs", "pub fn unbounded() {}\n"),
    ]);
    assert_eq!(r.alvos("a/src/u/t.rs"), ["b/src/channels.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

/// O `render_tests` dos plugins do zellij: o `use *` de fora ao lado do `mod` fazia o caminho contar para a pasta de cima.
#[test]
fn modulo_sob_cfg_ao_lado_de_um_glob_de_fora_e_o_modulo() {
    let usa = "#[cfg(test)]\nfn y() {\n    crate::apoio::letra();\n}\n#[cfg(test)]\nmod testes {\n    use crate::apoio;\n    fn z() {\n        apoio::letra();\n    }\n}\n";
    for glob in ["use anyhow::*;", "use azulejo::prelude::*;"] {
        let main = format!("mod barra;\n#[cfg(test)]\nmod apoio;\n{glob}\n#[cfg(test)]\nfn x() {{\n    apoio::letra();\n}}\nfn main() {{}}\n");
        let r = resolver(&[
            ("a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nanyhow = \"1\"\nazulejo = { path = \"../azulejo\" }\n"),
            ("a/src/main.rs", &main),
            ("a/src/apoio/mod.rs", "pub fn letra() {}\n"),
            ("a/src/barra/mod.rs", usa),
            ("azulejo/Cargo.toml", "[package]\nname = \"azulejo\"\n[dependencies]\nserde = \"1\"\n"),
            ("azulejo/src/lib.rs", "pub mod prelude;\n"),
            ("azulejo/src/prelude.rs", "pub use serde::*;\n"),
        ]);
        assert_eq!(r.alvos("a/src/barra/mod.rs"), ["a/src/apoio/mod.rs"], "{glob}");
        assert!(r.alvos("a/src/main.rs").contains(&"a/src/apoio/mod.rs"), "{glob}");
        assert!(r.duvidas().is_empty(), "{glob}: {:?}", r.duvidas());
    }
}

#[test]
fn manifesto_com_workspace_nome_da_lib_e_alvos_declarados() {
    let r = resolver(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n[workspace.dependencies]\nbeta = { path = \"b\" }\n"),
        // O nome no código é o da lib da dependência, não a chave.
        ("b/Cargo.toml", "[package]\nname = \"beta\"\n[lib]\nname = \"gama\"\npath = \"fontes/raiz.rs\"\n"),
        ("b/fontes/raiz.rs", "pub mod parte;\n"),
        ("b/fontes/parte.rs", ""),
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nautotests = false\nbuild = false\n[[bin]]\nname = \"x\"\npath = \"ferramenta/x.rs\"\n\
             [target.'cfg(windows)'.dependencies]\nbeta.workspace = true\n",
        ),
        ("a/ferramenta/x.rs", "fn main() {\n    gama::parte::f();\n}\n"),
        ("a/tests/t.rs", "use crate::x;\n"),
    ]);
    assert_eq!(r.alvos("a/ferramenta/x.rs"), ["b/fontes/parte.rs"]);
    assert_eq!(r.duvidas(), [("a/tests/t.rs", 1, "o arquivo não está em nenhuma árvore de módulos")]);
}

#[test]
fn funcao_ou_tipo_com_o_nome_do_submodulo_nao_vira_o_arquivo_dele() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "mod a;\nmod b;\nmod c;\nmod d;\nmod e;\n"),
        (
            "src/a/mod.rs",
            "mod ler;\npub fn ler() {}\npub mod so;\nmod soma;\npub use soma::soma;\n#[cfg(windows)]\npub mod forma;\n#[cfg(unix)]\npub struct forma;\n",
        ),
        ("src/a/ler.rs", ""),
        ("src/a/so.rs", ""),
        ("src/a/soma.rs", "pub fn soma() {}\n"),
        ("src/a/forma.rs", ""),
        // O último segmento de um caminho no código é item, seja o que for que venha depois.
        (
            "src/b.rs",
            "fn f() {\n    crate::a::ler();\n    crate::a::ler!();\n    let _ = crate::a::ler { x: 1 };\n    let g = crate::a::ler;\n    \
             h(crate::a::ler, crate::a::so);\n    crate::a::so::<u8>();\n    crate::a::soma(1);\n}\n",
        ),
        ("src/c.rs", "use crate::a::ler;\nuse crate::a::soma;\n"),
        // Um tipo com o nome: nem o que continua o caminho se sabe se é do submódulo.
        ("src/d.rs", "fn f() {\n    crate::a::forma::g();\n}\n"),
        // Sem homônimo, o `use` e o caminho que continua chegam ao submódulo.
        ("src/e.rs", "use crate::a::so;\nfn f() {\n    crate::a::so::g();\n}\n"),
    ]);
    assert_eq!(r.alvos("src/b.rs"), ["src/a/mod.rs"]);
    assert_eq!(r.alvos("src/c.rs"), ["src/a/mod.rs"]);
    assert_eq!(r.alvos("src/d.rs"), ["src/a/mod.rs"]);
    assert_eq!(r.alvos("src/e.rs"), ["src/a/so.rs"]);
    // Reexportar de dentro do próprio submódulo não esconde o submódulo.
    assert_eq!(r.alvos("src/a/mod.rs"), ["src/a/soma.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn glob_e_use_so_trazem_o_que_e_visivel() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nlog = \"1\"\nfora = { path = \"fora\" }\n"),
        ("fora/Cargo.toml", "[package]\nname = \"fora\"\n"),
        ("fora/src/lib.rs", "mod log;\npub(crate) mod interno;\npub mod aberto;\n"),
        ("fora/src/log.rs", ""),
        ("fora/src/interno.rs", ""),
        ("fora/src/aberto.rs", ""),
        ("src/lib.rs", "mod a;\nmod b;\nmod c;\nmod d;\nmod m;\n"),
        (
            "src/a/mod.rs",
            "mod log;\npub mod publico;\npub(crate) mod da_crate;\npub(super) mod do_pai;\npub(in crate::a) mod so_de_a;\n\
             pub(self) mod proprio;\nmod fora;\nmod filho;\n",
        ),
        ("src/a/log.rs", ""),
        ("src/a/publico.rs", ""),
        ("src/a/da_crate.rs", ""),
        ("src/a/do_pai.rs", ""),
        ("src/a/so_de_a.rs", ""),
        ("src/a/proprio.rs", ""),
        ("src/a/fora.rs", ""),
        // De dentro de `a`, o glob traz tudo.
        ("src/a/filho.rs", "use super::*;\nfn f() {\n    log::f();\n    so_de_a::f();\n    proprio::f();\n}\n"),
        // De fora, só o que alcança: `log` é a biblioteca e `fora`, que `a` esconde, é a crate.
        (
            "src/b.rs",
            "use crate::a::*;\nfn f() {\n    log::info!(\"\");\n    publico::f();\n    da_crate::f();\n    do_pai::f();\n    so_de_a::f();\n    \
             proprio::f();\n    fora::f();\n}\n",
        ),
        // O `use` pelo nome também não traz o que não se vê: o certo é só o módulo por onde ele passa.
        ("src/c.rs", "use crate::a::log;\nfn f() {\n    log::info!(\"\");\n}\n"),
        ("src/d.rs", "use fora::*;\nfn f() {\n    log::info!(\"\");\n    interno::f();\n    aberto::f();\n}\n"),
        // Quem repassa o glob precisa ver o nome: `m` não vê o `log` de `a`, e não o entrega nem a quem veria.
        ("src/m.rs", "pub use crate::a::*;\n"),
        ("src/a/so_de_a.rs", "use crate::m::*;\nfn f() {\n    log::info!(\"\");\n}\n"),
    ]);
    assert_eq!(r.alvos("src/a/filho.rs"), ["src/a/log.rs", "src/a/mod.rs", "src/a/proprio.rs", "src/a/so_de_a.rs"]);
    assert_eq!(r.alvos("src/b.rs"), ["fora/src/lib.rs", "src/a/da_crate.rs", "src/a/do_pai.rs", "src/a/mod.rs", "src/a/publico.rs"]);
    assert_eq!(r.alvos("src/c.rs"), ["src/a/mod.rs"]);
    assert_eq!(r.alvos("src/d.rs"), ["fora/src/aberto.rs", "fora/src/lib.rs"]);
    assert_eq!(r.alvos("src/a/so_de_a.rs"), ["src/m.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn o_pub_de_um_campo_nao_passa_para_o_item_seguinte() {
    let itens = concat!(
        "pub struct A { pub x: u8 }\nuse crate::log;\n",
        "union B { pub x: u8 }\nuse crate::log as um;\n",
        "struct C<T> where T: Copy { pub x: T }\nuse crate::log as dois;\n",
        "struct D(pub [u8; 4]);\nuse crate::log as tres;\n",
        "impl A { pub const N: u8 = 0; pub fn f() {} }\nuse crate::log as quatro;\n",
        "trait E { fn f(); }\nuse crate::log as cinco;\n",
        "mod dentro { pub struct F { pub x: u8 } }\nuse crate::log as seis;\n",
        "gerar! { pub x }\nuse crate::log as sete;\n",
    );
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "mod a;\nmod b;\nmod log;\n"),
        ("src/log.rs", ""),
        ("src/a.rs", itens),
        (
            "src/b.rs",
            "use crate::a::*;\nfn f() {\n    log::f();\n    um::f();\n    dois::f();\n    tres::f();\n    quatro::f();\n    cinco::f();\n    \
             seis::f();\n    sete::f();\n}\n",
        ),
    ]);
    assert_eq!(r.alvos("src/b.rs"), ["src/a.rs"]);
}

#[test]
fn fora_da_arvore_nome_de_crate_do_projeto_e_duvida() {
    let r = resolver(&[
        ("a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\napelido = { path = \"../b\", package = \"b\" }\nserde = \"1\"\n"),
        ("a/src/lib.rs", ""),
        ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
        ("b/src/lib.rs", "pub mod u;\n"),
        ("b/src/u.rs", ""),
        ("solto.rs", "use b::u;\nfn f() {\n    ::a::g();\n    apelido::u::g();\n    serde::g();\n    std::g();\n    self::b::g();\n}\n"),
        // Um módulo escrito no próprio arquivo é dele, mesmo com nome de crate.
        ("outro.rs", "mod b {}\nfn f() {\n    b::g();\n}\n"),
    ]);
    let fora = "o arquivo não está em nenhuma árvore de módulos";
    assert_eq!(r.duvidas(), [("solto.rs", 1, fora), ("solto.rs", 3, fora), ("solto.rs", 4, fora)]);
}

#[test]
fn so_o_que_e_do_modulo_disputa_o_nome_com_o_submodulo() {
    // Método, associado de trait e função local não são do módulo; o de um `extern` ou de uma macro é.
    let modulo = concat!(
        "pub mod metodo;\npub mod local;\npub mod externa;\npub mod macro_;\npub mod apontada;\n",
        "pub struct S;\nimpl S { pub fn metodo(&self) {} }\ntrait T { const metodo: u8; }\n",
        "fn f(x: *const local, y: impl Fn()) -> u8 {\n    fn local() {}\n    0\n}\n",
        "unsafe extern \"C\" { pub fn externa(); }\n",
        "gerar! { pub fn macro_() {} }\n",
        "static apontada: fn() = f;\n",
    );
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/lib.rs", "mod a;\nmod b;\n"),
        ("src/a/mod.rs", modulo),
        ("src/a/metodo.rs", ""),
        ("src/a/local.rs", ""),
        ("src/a/externa.rs", ""),
        ("src/a/macro_.rs", ""),
        ("src/a/apontada.rs", ""),
        ("src/b.rs", "use crate::a::metodo;\nuse crate::a::local;\nuse crate::a::externa;\nuse crate::a::macro_;\nuse crate::a::apontada;\n"),
    ]);
    assert_eq!(r.alvos("src/b.rs"), ["src/a/local.rs", "src/a/metodo.rs", "src/a/mod.rs"]);
}

#[test]
fn nome_que_pode_ser_mais_de_uma_coisa_nao_aponta_para_nenhuma() {
    let r = resolver(&[
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\n[dependencies]\nutil = { path = \"../util\" }\nextra = { path = \"../extra\" }\n",
        ),
        ("util/Cargo.toml", "[package]\nname = \"util\"\n"),
        ("util/src/lib.rs", ""),
        ("extra/Cargo.toml", "[package]\nname = \"extra\"\n"),
        ("extra/src/lib.rs", ""),
        ("a/src/lib.rs", "mod tipo;\nmod de_tipos;\nmod glob;\nmod w;\nmod u;\nmod usa;\nmod globs;\nmod mesmo;\nmod macros;\nmod pasta;\nmod dentro;\nmod de_dentro;\n"),
        // Um tipo do bloco, ou que o `use *` traz, esconde a crate de mesmo nome.
        ("a/src/tipo.rs", "struct util;\nfn f() {\n    util::g();\n}\n"),
        ("a/src/de_tipos.rs", "pub enum util {}\n"),
        ("a/src/glob.rs", "use crate::de_tipos::*;\nfn f() {\n    util::g();\n}\n"),
        ("a/src/w.rs", "pub mod sys;\n"),
        ("a/src/w/sys.rs", ""),
        ("a/src/u.rs", "pub mod sys;\n"),
        ("a/src/u/sys.rs", ""),
        ("a/src/usa.rs", "#[cfg(windows)]\nuse crate::w::sys;\n#[cfg(unix)]\nuse crate::u::sys;\nfn f() {\n    sys::g();\n}\n"),
        ("a/src/globs.rs", "#[cfg(windows)]\nuse crate::w::*;\n#[cfg(unix)]\nuse crate::u::*;\nfn f() {\n    sys::g();\n}\n"),
        ("a/src/mesmo.rs", "#[cfg(windows)]\nuse crate::w::sys;\n#[cfg(unix)]\nuse crate::w::sys;\nfn f() {\n    sys::g();\n}\n"),
        // O `use` dentro de uma macro pode valer ou não: `extra` aqui não se sabe se é a crate, e fica sem resposta.
        ("a/src/dentro.rs", "talvez! {\n    use crate::w::sys as extra;\n}\nfn f() {\n    extra::g();\n}\n"),
        // O código dentro de uma macro continua vendo o `use` comum do módulo.
        ("a/src/de_dentro.rs", "use crate::w::sys;\ntalvez! {\n    fn f() {\n        sys::g();\n    }\n    sys::h();\n}\n"),
        // Onde a macro for usada, `util` pode ser o módulo de lá; `extra` só pode ser a crate.
        ("a/src/macros.rs", "macro_rules! m {\n    () => {\n        util::g();\n        extra::g();\n    };\n}\n"),
        (
            "a/src/pasta/mod.rs",
            "mod util;\n#[cfg_attr(windows, path = \"w/sys.rs\")]\nmod sys;\n#[cfg(windows)]\nmod junto {\n    pub mod x;\n}\n#[cfg(unix)]\n\
             mod junto {\n    pub use crate::w as x;\n}\nfn f() {\n    sys::g();\n    junto::x::g();\n}\n",
        ),
        ("a/src/pasta/util.rs", ""),
        ("a/src/pasta/sys.rs", ""),
        ("a/src/pasta/w/sys.rs", ""),
        ("a/src/pasta/junto/x.rs", ""),
    ]);
    assert!(r.alvos("a/src/tipo.rs").is_empty());
    assert_eq!(r.alvos("a/src/glob.rs"), ["a/src/de_tipos.rs"]);
    assert_eq!(r.alvos("a/src/mesmo.rs"), ["a/src/w/sys.rs"]);
    assert_eq!(r.alvos("a/src/dentro.rs"), ["a/src/w/sys.rs"]);
    let de_dentro = r.0.iter().filter(|(de, ..)| de == "a/src/de_dentro.rs");
    let sys = de_dentro.filter(|(.., r)| *r == Resolucao::Interna("a/src/w/sys.rs".into())).count();
    assert_eq!(sys, 3, "o `use` e as duas chamadas");
    assert_eq!(r.alvos("a/src/macros.rs"), ["extra/src/lib.rs"]);
    // Só o `use crate::w as x` conta: `junto::x` é o submódulo numa variante e a reexportação na outra.
    assert_eq!(r.alvos("a/src/pasta/mod.rs"), ["a/src/w.rs"]);
    assert_eq!(
        r.duvidas(),
        [
            ("a/src/usa.rs", 6, "mais de um `use` com este nome"),
            ("a/src/globs.rs", 6, "mais de um `use` com este nome"),
            ("a/src/dentro.rs", 5, "um `use` dentro de macro pode trazer este nome"),
            ("a/src/pasta/mod.rs", 3, "o módulo tem um arquivo por `cfg`, em pastas diferentes"),
            ("a/src/pasta/mod.rs", 13, "mais de um módulo com este nome"),
        ]
    );
}

#[test]
fn funcao_trazida_por_use_nao_disputa_o_nome_do_modulo() {
    let r = resolver(&[
        ("a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nextra = { path = \"../extra\" }\n"),
        ("extra/Cargo.toml", "[package]\nname = \"extra\"\n"),
        ("extra/src/lib.rs", ""),
        ("a/src/lib.rs", "mod ide;\nmod apoio;\nmod usa;\nmod so_a_funcao;\n"),
        ("a/src/ide/mod.rs", "pub mod git;\n"),
        ("a/src/ide/git.rs", ""),
        ("a/src/apoio.rs", "pub fn git() {}\npub fn extra() {}\n"),
        ("a/src/usa.rs", "use crate::ide::git;\nuse crate::apoio::git;\nfn f() {\n    git::pull();\n    git();\n}\n"),
        // Uma função não é caminho: `extra::g` é a crate.
        ("a/src/so_a_funcao.rs", "use crate::apoio::extra;\nfn f() {\n    extra::g();\n}\n"),
    ]);
    assert_eq!(r.alvos("a/src/usa.rs"), ["a/src/apoio.rs", "a/src/ide/git.rs"]);
    assert_eq!(r.alvos("a/src/so_a_funcao.rs"), ["a/src/apoio.rs", "extra/src/lib.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn extern_crate_e_macro_exportada_na_raiz_tambem_disputam_o_nome() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nutil = { path = \"util\" }\noutra = { path = \"outra\" }\n"),
        ("util/Cargo.toml", "[package]\nname = \"util\"\n"),
        ("util/src/lib.rs", ""),
        ("outra/Cargo.toml", "[package]\nname = \"outra\"\n"),
        ("outra/src/lib.rs", ""),
        ("src/lib.rs", "extern crate outra as util;\nmod macros;\npub mod log;\nmod b;\nmod c;\n"),
        ("src/macros.rs", "#[macro_export]\nmacro_rules! log {\n    () => {};\n}\n"),
        ("src/log.rs", ""),
        ("src/b.rs", "fn f() {\n    util::g();\n    ::util::g();\n    crate::log::g();\n}\n"),
        // O `use` traria o módulo e a macro: certo é só a raiz.
        ("src/c.rs", "use crate::log;\n"),
    ]);
    assert_eq!(r.alvos("src/b.rs"), ["outra/src/lib.rs", "src/log.rs"]);
    assert_eq!(r.alvos("src/c.rs"), ["src/lib.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn arquivo_em_varias_arvores_em_que_so_uma_tem_o_modulo() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n[dev-dependencies]\nutil = \"1\"\n"),
        ("tests/um.rs", "mod comum;\nmod util;\n"),
        ("tests/util.rs", ""),
        ("tests/dois.rs", "mod comum;\n"),
        // Num teste é o módulo, no outro a biblioteca de fora.
        ("tests/comum/mod.rs", "use super::*;\nfn g() {\n    util::f();\n}\n"),
    ]);
    let varias = "o arquivo está em mais de uma árvore de módulos, com alvos diferentes";
    assert!(r.alvos("tests/comum/mod.rs").is_empty());
    assert_eq!(r.duvidas(), [("tests/comum/mod.rs", 1, varias), ("tests/comum/mod.rs", 3, varias)]);
}

#[test]
fn extrair_situa_cada_caminho_e_pula_comentarios() {
    let texto = "fn f() {\n\tlet é = crate::a::b(c::d, <E as f::G>::H, i::<j::K>::l);\n}\n/* sem fim crate::z::w";
    // O que vem depois de um genérico (`>::H`, `::<…>::l`) é item do que veio antes.
    assert_eq!(especificadores(texto), ["crate::a::b", "c::d", "f::G", "j::K"]);
    let imports = Rust.extrair("lib.rs", texto).imports;
    assert_eq!((imports[0].linha, imports[0].coluna, imports[0].trecho.as_str()), (2, 10, "let é = crate::a::b(c::d, <E as f::G>::H, i::<j::K>::l);"));
    // Visibilidade e captura de genéricos não são caminhos; `r#` é só o nome.
    assert_eq!(especificadores("pub(in crate::a) fn f() -> impl Sized + use<'static> { r#mod::x() }"), ["mod::x"]);
    assert_eq!(especificadores("use {a::b, ::c::d as _};\nuse e::{self, f::{self as g, *}};\nuse h;"), ["a::b", "::c::d", "e", "e::f", "e::f", "h"]);
    // Código por terminar não prende a leitura.
    assert_eq!(especificadores("use a::{b, ; fn f() { c::d() }"), ["a::b", "c::d"]);
}

#[test]
fn caminho_global_depois_de_um_generico_e_o_que_a_macro_recebe() {
    // O `::` depois de um `>` começa um caminho quando não é o de um genérico.
    assert_eq!(especificadores("impl<T> ::a::B for C<T> {}\nfn f() -> Vec<u8> where u8: ::c::D {}"), ["::a::B", "::c::D"]);
    // O `token_tree` de macro e de atributo, que a gramática não interpreta, continua lido.
    assert_eq!(especificadores("#[x(a::b)]\nfn f() { m!(c::d, \"e::f\", 'a: &'static g::H); }"), ["a::b", "c::d", "g::H"]);
}

#[test]
fn arquivo_com_erro_de_sintaxe_nao_tira_caminho_de_literal_nem_de_comentario_sem_fim() {
    for aberto in ["\"", "r#\"", "/*", "b\""] {
        let texto = format!("fn a() {{ x::y(); }}\nfn b() {{ let s = {aberto} crate::z::w();\n");
        assert_eq!(especificadores(&texto), ["x::y"], "{aberto}");
    }
}

/// A gramática não aceita um atributo num campo de padrão, que é Rust válido: o arquivo todo é lido por fichas.
#[test]
fn arquivo_valido_que_a_gramatica_nao_entende_nao_perde_caminho() {
    let texto = "fn f(c: C) {\n    match c {\n        C::A { #[cfg(x)] a } => a::b(\"c::d \\u{4_e}\", '\"'),\n    }\n    m!(~ e::f);\n}\n";
    assert_eq!(especificadores(texto), ["C::A", "a::b", "e::f"]);
}

/// O que o leitor léxico perdia: a `{` do padrão no parâmetro passava por corpo da função, e o que ela declara sumia.
#[test]
fn padrao_de_struct_no_parametro_nao_toma_o_lugar_do_corpo() {
    let usa = "pub struct P {\n    pub x: u8,\n}\nimpl P {\n    pub fn f(P { x }: P) {\n        struct util;\n        \
               impl util {\n            fn g() {}\n        }\n        util::g();\n    }\n}\n";
    let r = resolver(&com_a_crate_util(&[("a/src/lib.rs", "mod usa;\n"), ("a/src/usa.rs", usa)]));
    assert!(r.alvos("a/src/usa.rs").is_empty(), "o `util` é o tipo da função: {:?}", r.alvos("a/src/usa.rs"));
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn metavariavel_num_grupo_de_use_nao_desalinha_os_blocos() {
    // O `fn quebrado(` faz o arquivo inteiro ser lido por fichas.
    for fim in ["", "fn quebrado( {\n"] {
        let lib = format!(
            "mod dentro {{\n    macro_rules! m {{\n        ($x:ident) => {{\n            use crate::{{$x, y}};\n        }};\n    }}\n    \
             pub mod sub;\n    pub fn f() {{\n        sub::g();\n    }}\n}}\n{fim}"
        );
        let r = resolver(&[("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/lib.rs", &lib), ("src/dentro/sub.rs", "pub fn g() {}\n")]);
        assert_eq!(r.alvos("src/lib.rs"), ["src/dentro/sub.rs"], "{fim:?}");
        assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
    }
}

/// O `struct X` que uma macro recebe num campo ou variante (em `#[doc = …]`, por exemplo) não declara nada no módulo.
#[test]
fn macro_escrita_num_campo_nao_declara_no_modulo() {
    let usa = "pub enum E {\n    #[doc = liga!(struct util)]\n    A,\n}\npub struct S {\n    #[doc = liga!(struct util)]\n    \
               pub x: u8,\n}\npub fn f() {\n    let _: u8 = util::g();\n}\n";
    let r = resolver(&com_a_crate_util(&[("a/src/lib.rs", "mod usa;\n"), ("a/src/usa.rs", usa)]));
    assert_eq!(r.alvos("a/src/usa.rs"), ["util/src/lib.rs"]);
}

/// A leitura roda nas threads do motor: código gerado aninha muito mais do que a pilha delas aguentaria em recursão.
#[test]
fn aninhamento_fundo_nao_estoura_a_pilha() {
    let soma = format!("fn f() {{ let x = 1{}; a::b(); }}", " + 1".repeat(50_000));
    let blocos = format!("fn f() {{ {} c::d(); {} }}", "{".repeat(5_000), "}".repeat(5_000));
    let macros = format!("m!{}e::f{};", "(".repeat(5_000), ")".repeat(5_000));
    let thread = std::thread::Builder::new().stack_size(256 * 1024);
    let lidos = thread.spawn(move || [soma, blocos, macros].map(|texto| especificadores(&texto))).unwrap().join().unwrap();
    assert_eq!(lidos, [["a::b"], ["c::d"], ["e::f"]]);
}

#[test]
fn acoplamento_e_coesao_de_ponta_a_ponta() {
    let t = Tmp::new("orq-saude-rust", "ponta");
    for (caminho, texto) in duas_crates(&[
        ("app/src/lib.rs", "pub mod m;\n"),
        ("app/src/m/mod.rs", "pub mod a_nota;\npub mod b_nota;\npub mod c_frete;\npub mod d_frete;\npub mod e_nota;\npub mod f_frete;\n"),
        ("app/src/m/e_nota.rs", "use super::b_nota;\n"),
        ("app/src/m/f_frete.rs", "fn f() {\n    crate::m::d_frete::f();\n}\n"),
        ("app/src/m/a_nota.rs", "use super::b_nota;\nuse nucleo::ide::git;\n"),
        ("app/src/m/b_nota.rs", "pub fn f() {\n    nucleo::util::aviso();\n}\n"),
        ("app/src/m/c_frete.rs", "fn f() {\n    crate::m::d_frete::f();\n}\n"),
        ("app/src/m/d_frete.rs", "pub fn f() {}\n"),
    ]) {
        write(&t.0, caminho, texto);
    }
    write(&t.0, "Cargo.toml", "[workspace]\nmembers = [\"base\", \"app\"]\n");
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert!(r.linguagem_suportada);
    assert!(r.diagnostico.nao_resolvidos.is_empty());
    // `mod.rs` declara os seis sem usar nenhum: há dois grupos.
    let m = modulo(&r, "app/src/m");
    assert!(m.coesao.viola);
    let componentes = [["app/src/m/b_nota.rs", "app/src/m/a_nota.rs", "app/src/m/e_nota.rs"], ["app/src/m/d_frete.rs", "app/src/m/c_frete.rs", "app/src/m/f_frete.rs"]];
    assert_eq!(m.coesao.componentes.iter().map(|c| nomes(c)).collect::<Vec<_>>(), componentes);
    // `base/src` e `base/src/ide` são uma área só, `base`.
    assert_eq!((m.acoplamento.valor, m.acoplamento.viola, m.acoplamento.areas[0].caminho.as_str()), (1, true, "base"));
    let alvos: Vec<&str> = m.acoplamento.dependencias().map(|d| d.modulo.as_str()).collect();
    assert_eq!(alvos, ["base/src", "base/src/ide"]);
    let citacao = &m.acoplamento.areas[0].dependencias[0].citacoes[0];
    assert_eq!((citacao.arquivo.as_str(), citacao.linha, citacao.coluna, citacao.trecho.as_str()), ("app/src/m/b_nota.rs", 2, 5, "nucleo::util::aviso();"));
    assert_eq!(caminhos(&r), ["app", "app/src", "app/src/m"]);

    // Com a base fora da análise, depender dela não conta nem vira dúvida.
    let config = Config { limite: 0, excluidas: vec!["base/".into()], ..Config::default() };
    let r = analisar(&t.0, &config);
    assert!(r.diagnostico.nao_resolvidos.is_empty());
    assert_eq!(modulo(&r, "app/src/m").acoplamento.valor, 0);

    // A segunda análise não relê nada, e mudar um `mod` refaz a árvore.
    let mut analisador = Analisador::novo(&t.0);
    let config = Config { limite: 1, ..Config::default() };
    analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(analisador.analisar(&config, |_, _| {}).unwrap().diagnostico.arquivos_lidos, 0);
    write(&t.0, "app/src/m/mod.rs", "pub mod a_nota;\npub mod b_nota;\npub mod c_frete;\npub mod e_nota;\npub mod f_frete;\n");
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(r.diagnostico.arquivos_lidos, 1);
    // Sem o `mod d_frete;`, `crate::m::d` vira item do `mod.rs`.
    assert!(r.diagnostico.nao_resolvidos.is_empty());
    let componentes = [["app/src/m/b_nota.rs", "app/src/m/a_nota.rs", "app/src/m/e_nota.rs"], ["app/src/m/mod.rs", "app/src/m/c_frete.rs", "app/src/m/f_frete.rs"]];
    assert_eq!(modulo(&r, "app/src/m").coesao.componentes.iter().map(|c| nomes(c)).collect::<Vec<_>>(), componentes);
}

/// O workspace dos casos em que o nome tem de ser o módulo local: a crate `util` devolve `u8` no `g`, e o
/// `let _: &str = util::g();` deles só compila com o `util` do projeto, que devolve `&str`. Cada caso é um projeto que o
/// `cargo check` aceita.
fn com_a_crate_util<'a>(extras: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut arquivos = vec![
        ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"a\", \"util\"]\n"),
        ("util/Cargo.toml", "[package]\nname = \"util\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("util/src/lib.rs", "pub fn g() -> u8 {\n    0\n}\n"),
        ("a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nutil = { path = \"../util\" }\n"),
    ];
    arquivos.extend_from_slice(extras);
    arquivos
}

const LOCAL: &str = "pub fn g() -> &'static str {\n    \"\"\n}\n";
const USA_O_LOCAL: &str = "pub fn f() {\n    let _: &str = util::g();\n}\n";
const OPACO: &str = "um `use *` que não se segue por inteiro pode trazer este nome";
const DE_MACRO: &str = "um `use` dentro de macro pode trazer este nome";

#[test]
fn glob_reexportado_se_ve_de_onde_o_use_esta_e_a_ordem_nao_muda_nada() {
    let um = format!("use crate::m::*;\nuse super::*;\n{USA_O_LOCAL}");
    let outro = format!("use super::*;\nuse crate::m::*;\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        ("a/src/lib.rs", "mod a;\nmod m;\n"),
        // O `util` é privado: `m` não o vê e não o repassa; os filhos de `a` veem.
        ("a/src/a/mod.rs", "mod util;\nmod um;\nmod outro;\n"),
        ("a/src/a/util.rs", LOCAL),
        ("a/src/a/um.rs", &um),
        ("a/src/a/outro.rs", &outro),
        ("a/src/m.rs", "pub use crate::a::*;\n"),
    ]));
    for filho in ["a/src/a/um.rs", "a/src/a/outro.rs"] {
        assert_eq!(r.alvos(filho), ["a/src/a/mod.rs", "a/src/a/util.rs", "a/src/m.rs"], "{filho}");
    }
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn visibilidade_que_muda_com_o_cfg_fica_no_modulo_pai() {
    let fora = format!("use crate::a::util;\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        ("a/src/lib.rs", "mod a;\nmod fora;\n"),
        ("a/src/a/mod.rs", "#[cfg(all())]\npub mod util;\n#[cfg(any())]\nmod util;\n"),
        ("a/src/a/util.rs", LOCAL),
        ("a/src/fora.rs", &fora),
    ]));
    assert_eq!(r.alvos("a/src/fora.rs"), ["a/src/a/mod.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn use_de_submodulo_que_pode_trazer_tambem_um_item_aponta_para_o_pai() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("src/lib.rs", "mod glob;\nmod proprio;\nmod b;\nmod usa;\n"),
        // A função de `b` vem pelo glob e tem o nome do submódulo.
        ("src/glob/mod.rs", "pub mod x;\npub use crate::b::*;\n"),
        ("src/glob/x.rs", "pub fn g() {}\n"),
        // A função vem do próprio submódulo.
        ("src/proprio/mod.rs", "pub mod soma;\npub use soma::soma;\n"),
        ("src/proprio/soma.rs", "pub fn soma() {}\n"),
        ("src/b.rs", "pub fn x() {}\n"),
        ("src/usa.rs", "use crate::glob::x;\nuse crate::proprio::soma;\npub fn f() {\n    x();\n    soma();\n}\n"),
    ]);
    assert_eq!(r.alvos("src/usa.rs"), ["src/glob/mod.rs", "src/proprio/mod.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn glob_de_modulo_que_varia_com_o_cfg_nao_deixa_o_nome_cair_na_crate() {
    let sys = format!("use crate::sys::*;\n{USA_O_LOCAL}");
    let um_so = format!("use crate::um_so::*;\n{USA_O_LOCAL}");
    let atributo = format!("use crate::atributo::*;\n{USA_O_LOCAL}");
    let junto = format!("use crate::junto::*;\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        (
            "a/src/lib.rs",
            "#[cfg(all())]\n#[path = \"w/sys.rs\"]\nmod sys;\n#[cfg(any())]\n#[path = \"u/sys.rs\"]\nmod sys;\n\
             #[cfg(all())]\n#[path = \"um/real.rs\"]\nmod um_so;\n\
             #[cfg_attr(all(), path = \"atr/real.rs\")]\nmod atributo;\n\
             #[cfg(all())]\nmod junto {\n    pub mod util;\n}\n#[cfg(any())]\nmod junto {}\n\
             mod usa_sys;\nmod usa_um_so;\nmod usa_atributo;\nmod usa_junto;\n",
        ),
        ("a/src/w/sys.rs", "pub mod util;\n"),
        ("a/src/w/util.rs", LOCAL),
        ("a/src/u/sys.rs", ""),
        ("a/src/um/real.rs", "pub mod util;\n"),
        ("a/src/um/util.rs", LOCAL),
        ("a/src/atr/real.rs", "pub mod util;\n"),
        ("a/src/atr/util.rs", LOCAL),
        ("a/src/junto/util.rs", LOCAL),
        ("a/src/usa_sys.rs", &sys),
        ("a/src/usa_um_so.rs", &um_so),
        ("a/src/usa_atributo.rs", &atributo),
        ("a/src/usa_junto.rs", &junto),
    ]));
    assert!(r.alvos("a/src/usa_sys.rs").is_empty());
    // Sob `cfg`, mas com um arquivo só: o `use *` dele se segue.
    assert_eq!(r.alvos("a/src/usa_um_so.rs"), ["a/src/um/real.rs", "a/src/um/util.rs"]);
    assert_eq!(r.alvos("a/src/usa_atributo.rs"), ["a/src/atr/real.rs"]);
    assert_eq!(r.alvos("a/src/usa_junto.rs"), ["a/src/lib.rs"]);
    assert_eq!(
        r.duvidas(),
        [
            ("a/src/usa_sys.rs", 1, "mais de um módulo com este nome"),
            ("a/src/usa_sys.rs", 3, OPACO),
            ("a/src/usa_atributo.rs", 3, OPACO),
            ("a/src/usa_junto.rs", 3, OPACO),
        ]
    );
}

#[test]
fn glob_por_reexportacao_ou_em_cadeia_nao_deixa_o_nome_cair_na_crate() {
    let reexportado = format!("use crate::a::b::*;\n{USA_O_LOCAL}");
    let de_outra = format!("use outra::b::*;\n{USA_O_LOCAL}");
    let cadeia = format!("use crate::c::*;\nuse d::*;\n{USA_O_LOCAL}");
    let do_pai = format!("use super::*;\nuse dentro::*;\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"a\", \"util\", \"outra\"]\n"),
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nutil = { path = \"../util\" }\noutra = { path = \"../outra\" }\n",
        ),
        ("outra/Cargo.toml", "[package]\nname = \"outra\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("outra/src/lib.rs", "pub mod w;\npub use w as b;\n"),
        ("outra/src/w/mod.rs", "pub mod util;\n"),
        ("outra/src/w/util.rs", LOCAL),
        ("a/src/lib.rs", "mod a;\npub mod w;\nmod c;\nmod e;\nmod reexportado;\nmod de_outra;\nmod cadeia;\n"),
        ("a/src/a.rs", "pub use crate::w as b;\n"),
        ("a/src/w/mod.rs", "pub mod util;\n"),
        ("a/src/w/util.rs", LOCAL),
        ("a/src/c/mod.rs", "pub mod d;\n"),
        ("a/src/c/d/mod.rs", "pub mod util;\n"),
        ("a/src/c/d/util.rs", LOCAL),
        ("a/src/e/mod.rs", "mod dentro;\nmod do_pai;\n"),
        ("a/src/e/dentro/mod.rs", "pub mod util;\n"),
        ("a/src/e/dentro/util.rs", LOCAL),
        ("a/src/e/do_pai.rs", &do_pai),
        ("a/src/reexportado.rs", &reexportado),
        ("a/src/de_outra.rs", &de_outra),
        ("a/src/cadeia.rs", &cadeia),
    ]));
    assert_eq!(r.alvos("a/src/reexportado.rs"), ["a/src/a.rs"]);
    // O da `outra` não alcança o pacote `a`: não há dúvida, e o `util` dela não vira a crate `util`.
    assert_eq!(r.alvos("a/src/de_outra.rs"), ["outra/src/lib.rs"]);
    // O caminho do segundo `use *` se resolve pelo primeiro; o que ele traz é que fica sem certeza.
    assert_eq!(r.alvos("a/src/cadeia.rs"), ["a/src/c/d/mod.rs", "a/src/c/mod.rs"]);
    assert_eq!(r.alvos("a/src/e/do_pai.rs"), ["a/src/e/dentro/mod.rs", "a/src/e/mod.rs"]);
    assert_eq!(
        r.duvidas(),
        [("a/src/e/do_pai.rs", 4, OPACO), ("a/src/reexportado.rs", 3, OPACO), ("a/src/cadeia.rs", 4, OPACO)]
    );
}

#[test]
fn glob_dentro_de_macro_nao_deixa_o_nome_cair_na_crate() {
    const REPETIR: &str = "macro_rules! repetir {\n    ($($t:tt)*) => { $($t)* };\n}\n";
    let chaves = format!("{REPETIR}repetir! {{\n    use crate::w::*;\n}}\n{USA_O_LOCAL}");
    let parenteses = format!("{REPETIR}repetir!(use crate::w::*;);\n{USA_O_LOCAL}");
    let da_regra = format!("macro_rules! trazer {{\n    () => {{ use crate::w::*; }};\n}}\ntrazer!();\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        ("a/src/lib.rs", "mod w;\nmod chaves;\nmod parenteses;\nmod da_regra;\n"),
        ("a/src/w/mod.rs", "pub mod util;\n"),
        ("a/src/w/util.rs", LOCAL),
        ("a/src/chaves.rs", &chaves),
        ("a/src/parenteses.rs", &parenteses),
        ("a/src/da_regra.rs", &da_regra),
    ]));
    assert_eq!(r.duvidas(), [("a/src/chaves.rs", 8, DE_MACRO), ("a/src/parenteses.rs", 6, DE_MACRO), ("a/src/da_regra.rs", 6, DE_MACRO)]);
    for arquivo in ["a/src/chaves.rs", "a/src/parenteses.rs", "a/src/da_regra.rs"] {
        assert_eq!(r.alvos(arquivo), ["a/src/w/mod.rs"], "{arquivo}");
    }
}

#[test]
fn declaracao_sob_cfg_e_include_tambem_sao_duvida() {
    let incluido = format!("include!(\"gerado.rs\");\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        ("a/src/lib.rs", "mod sob_cfg;\nmod incluido;\n"),
        // O `mod` some com o `cfg`, e o `util` é a crate: nem o arquivo dele nem a crate são certos.
        ("a/src/sob_cfg/mod.rs", "#[cfg(any())]\nmod util;\npub fn f() {\n    let _: u8 = util::g();\n}\n"),
        ("a/src/sob_cfg/util.rs", LOCAL),
        ("a/src/incluido.rs", &incluido),
        ("a/src/gerado.rs", "mod util {\n    pub fn g() -> &'static str {\n        \"\"\n    }\n}\n"),
    ]));
    assert!(r.alvos("a/src/sob_cfg/mod.rs").is_empty());
    assert_eq!(r.alvos("a/src/incluido.rs"), ["a/src/gerado.rs"]);
    assert_eq!(
        r.duvidas(),
        [("a/src/sob_cfg/mod.rs", 4, "o nome só é declarado sob `cfg` e pode ser outra coisa"), ("a/src/incluido.rs", 3, "um `include!` pode declarar este nome")]
    );
}

#[test]
fn glob_de_fora_nao_poe_em_duvida_a_crate_nem_o_modulo_do_projeto() {
    let r = resolver(&com_a_crate_util(&[
        ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"a\", \"util\", \"fmt\"]\n"),
        (
            "a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nutil = { path = \"../util\" }\nfmt = { path = \"../fmt\" }\n",
        ),
        ("fmt/Cargo.toml", "[package]\nname = \"fmt\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("fmt/src/lib.rs", "pub fn format() -> u8 {\n    0\n}\n"),
        ("a/src/lib.rs", "mod escondida;\nmod provada;\nmod prova;\nmod local;\nmod no_bloco;\n"),
        // Limite conhecido (ver `nomes`): aqui o `fmt` é o `std::fmt`, que o leitor não enumera.
        ("a/src/escondida.rs", "use std::*;\npub fn f() {\n    let _: String = fmt::format(format_args!(\"\"));\n}\n"),
        ("a/src/provada.rs", "use std::ops::*;\npub fn f() {\n    let _: u8 = util::g();\n}\n"),
        // O `use util::g` escrito prova que `util` é a crate: se o glob o trouxesse, seria ambíguo.
        ("a/src/prova.rs", "use std::ops::*;\nuse util::g;\npub fn f() {\n    let _: u8 = g();\n}\n"),
        ("a/src/local.rs", "pub fn g() {}\n"),
        // Num bloco de dentro também: o glob de fora não esconde a crate nem o módulo que o arquivo usa.
        (
            "a/src/no_bloco.rs",
            "use crate::local;\npub fn f() {\n    use std::str::*;\n    let _: u8 = util::g();\n    local::g();\n}\n",
        ),
    ]));
    assert_eq!(r.alvos("a/src/escondida.rs"), ["fmt/src/lib.rs"]);
    assert_eq!(r.alvos("a/src/provada.rs"), ["util/src/lib.rs"]);
    assert_eq!(r.alvos("a/src/prova.rs"), ["util/src/lib.rs"]);
    assert_eq!(r.alvos("a/src/no_bloco.rs"), ["a/src/local.rs", "util/src/lib.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

const SOB_CFG: &str = "o nome só é declarado sob `cfg` e pode ser outra coisa";

#[test]
fn o_que_so_existe_conforme_o_cfg_ou_o_lugar_nao_e_certo() {
    let glob = "#[cfg(any())]\nuse crate::w::*;\npub fn f() {\n    let _: u8 = util::g();\n}\n";
    let na_funcao = "pub fn f() {\n    mod util {\n        pub fn g() -> &'static str {\n            \"\"\n        }\n    }\n    let _: &str = util::g();\n}\npub fn h() {\n    let _: u8 = util::g();\n}\n";
    let r = resolver(&com_a_crate_util(&[
        ("a/src/lib.rs", "mod w;\nmod glob;\nmod na_funcao;\nmod a;\nmod fora;\n"),
        ("a/src/w/mod.rs", "pub mod util;\n"),
        ("a/src/w/util.rs", LOCAL),
        // Sem o `use *`, que o `cfg` tira, `util` é a crate.
        ("a/src/glob.rs", glob),
        // O `mod` de uma função só existe nela.
        ("a/src/na_funcao.rs", na_funcao),
        // Quem vale aqui é o `util` do glob: o `mod` some com o `cfg`.
        ("a/src/a/mod.rs", "#[cfg(any())]\nmod util;\npub use crate::w::*;\npub fn f() {\n    let _: &str = util::g();\n}\n"),
        ("a/src/a/util.rs", LOCAL),
        ("a/src/fora.rs", "pub fn f() {\n    let _: &str = crate::a::util::g();\n}\n"),
    ]));
    assert_eq!(r.alvos("a/src/glob.rs"), ["a/src/w/mod.rs"]);
    assert!(r.alvos("a/src/na_funcao.rs").is_empty());
    assert_eq!(r.alvos("a/src/a/mod.rs"), ["a/src/w/mod.rs"]);
    assert_eq!(r.alvos("a/src/fora.rs"), ["a/src/a/mod.rs"]);
    assert_eq!(
        r.duvidas(),
        [("a/src/glob.rs", 4, SOB_CFG), ("a/src/na_funcao.rs", 7, SOB_CFG), ("a/src/na_funcao.rs", 10, SOB_CFG), ("a/src/a/mod.rs", 5, SOB_CFG)]
    );
}

#[test]
fn macro_do_projeto_que_declara_ou_traz_o_nome_nao_o_deixa_cair_na_crate() {
    let gerado = "macro_rules! cria {\n    () => {\n        mod util {\n            pub fn g() -> &'static str {\n                \"\"\n            }\n        }\n    };\n}\ncria!();\npub fn f() {\n    let _: &str = util::g();\n}\n";
    let de_outro = format!("trazer!();\n{USA_O_LOCAL}");
    let r = resolver(&com_a_crate_util(&[
        ("a/src/lib.rs", "#[macro_use]\nmod macros;\nmod w;\nmod gerado;\nmod de_outro;\n"),
        ("a/src/macros.rs", "macro_rules! trazer {\n    () => {\n        use crate::w::*;\n    };\n}\n"),
        ("a/src/w/mod.rs", "pub mod util;\n"),
        ("a/src/w/util.rs", LOCAL),
        ("a/src/gerado.rs", gerado),
        ("a/src/de_outro.rs", &de_outro),
    ]));
    assert!(r.alvos("a/src/gerado.rs").is_empty());
    assert!(r.alvos("a/src/de_outro.rs").is_empty());
    assert_eq!(r.duvidas(), [("a/src/de_outro.rs", 3, DE_MACRO)]);
}

#[test]
fn glob_de_fora_no_pai_so_nao_desvia_o_submodulo_que_se_usa_como_modulo() {
    let r = resolver(&[
        ("Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("src/lib.rs", "mod m;\n"),
        ("src/m/mod.rs", "use std::fs::*;\npub mod irmao;\npub mod write;\nmod usa;\nmod valor;\n"),
        ("src/m/irmao.rs", "pub fn g() {}\n"),
        ("src/m/write.rs", "pub fn g() {}\n"),
        ("src/m/usa.rs", "use super::irmao;\npub fn f() {\n    irmao::g();\n}\n"),
        // Aqui o `write` usado é o `std::fs::write`, que o glob do pai traz junto do módulo.
        ("src/m/valor.rs", "use super::write;\npub fn f() {\n    let _ = write(\"x\", \"y\");\n}\n"),
    ]);
    assert_eq!(r.alvos("src/m/usa.rs"), ["src/m/irmao.rs"]);
    assert_eq!(r.alvos("src/m/valor.rs"), ["src/m/mod.rs"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

/// O `nushell` em miniatura: o `nu-protocol` reexporta um módulo privado por glob, o prelude do `nu-engine` faz glob por
/// esse caminho, que o leitor não segue, e os comandos fazem glob do prelude. O `nu-test-support` depende dos comandos, e
/// os comandos e o motor dependem dele só nos testes.
fn nushell_pequeno<'a>(extras: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut arquivos = vec![
        ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"protocolo\", \"motor\", \"comando\", \"apoio\", \"util\"]\n"),
        ("protocolo/Cargo.toml", "[package]\nname = \"protocolo\"\n"),
        ("protocolo/src/lib.rs", "mod errors;\npub use errors::*;\n"),
        ("protocolo/src/errors/mod.rs", "pub mod shell_error;\n"),
        ("protocolo/src/errors/shell_error/mod.rs", "pub mod io;\n"),
        ("protocolo/src/errors/shell_error/io.rs", "pub struct IoError;\n"),
        (
            "motor/Cargo.toml",
            "[package]\nname = \"motor\"\n[dependencies]\nprotocolo = { path = \"../protocolo\" }\n[dev-dependencies]\napoio = { path = \"../apoio\" }\n",
        ),
        ("motor/src/lib.rs", "pub mod command_prelude;\n"),
        ("motor/src/command_prelude.rs", "pub use protocolo::{\n    shell_error::{io::*},\n};\n"),
        ("util/Cargo.toml", "[package]\nname = \"util\"\n"),
        ("util/src/lib.rs", "pub fn g() {}\n"),
        (
            "comando/Cargo.toml",
            "[package]\nname = \"comando\"\n[dependencies]\nmotor = { path = \"../motor\" }\nutil = { path = \"../util\" }\n\
             [dev-dependencies]\napoio = { path = \"../apoio\" }\n",
        ),
        ("apoio/Cargo.toml", "[package]\nname = \"apoio\"\n[dependencies]\ncomando = { path = \"../comando\" }\n"),
        ("apoio/src/lib.rs", "pub mod tudo;\n"),
        ("apoio/src/tudo.rs", ""),
    ];
    arquivos.extend_from_slice(extras);
    arquivos
}

/// Usa o que o prelude não mostra: a crate `util`, um módulo que só existe noutra crate e o `std`.
const USA_O_PRELUDE: &str = "use motor::command_prelude::*;\npub fn f() {\n    util::g();\n    shell_error::io::nada();\n    std::mem::drop(1);\n}\n";

#[test]
fn glob_de_outra_crate_que_nao_alcanca_o_pacote_nao_deixa_em_duvida() {
    let r = resolver(&nushell_pequeno(&[
        ("comando/src/lib.rs", "mod usa;\nmod meio;\nmod pelo_meio;\n"),
        ("comando/src/usa.rs", USA_O_PRELUDE),
        // O glob do próprio pacote leva ao de fora: o de fora continua sem pôr em dúvida.
        ("comando/src/meio.rs", "pub use motor::command_prelude::*;\n"),
        ("comando/src/pelo_meio.rs", "use crate::meio::*;\npub fn f() {\n    util::g();\n}\n"),
    ]));
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
    assert_eq!(r.alvos("comando/src/usa.rs"), ["motor/src/command_prelude.rs", "util/src/lib.rs"]);
    assert_eq!(r.alvos("comando/src/pelo_meio.rs"), ["comando/src/meio.rs", "util/src/lib.rs"]);
}

#[test]
fn glob_que_alcanca_o_pacote_continua_em_duvida_quando_nao_se_segue() {
    let mut arquivos = nushell_pequeno(&[
        ("comando/src/lib.rs", "pub mod reexporta;\nmod w;\nmod proprio;\nmod do_apoio;\npub mod prelude;\n"),
        ("comando/src/w.rs", "pub mod util {}\n"),
        ("comando/src/reexporta.rs", "pub use crate::w as alvo;\n"),
        ("comando/src/prelude.rs", "pub use crate::reexporta::alvo::*;\n"),
        // Do próprio pacote.
        ("comando/src/proprio.rs", "use crate::reexporta::alvo::*;\npub fn f() {\n    util::g();\n}\n"),
        // De uma `dev-dependency` que depende deste pacote e pode trazer o que é dele.
        ("comando/src/do_apoio.rs", "use apoio::tudo::*;\npub fn f() {\n    util::g();\n}\n"),
        // O teste de integração vê a lib do pacote como outra crate, mas os arquivos são dele.
        ("comando/tests/t.rs", "use comando::prelude::*;\nfn f() {\n    util::g();\n}\n"),
    ]);
    let tudo = arquivos.iter_mut().find(|(caminho, _)| *caminho == "apoio/src/tudo.rs").unwrap();
    tudo.1 = "pub use comando::reexporta::alvo::*;\n";
    let r = resolver(&arquivos);
    assert_eq!(r.duvidas(), [("comando/src/proprio.rs", 3, OPACO), ("comando/src/do_apoio.rs", 3, OPACO), ("comando/tests/t.rs", 3, OPACO)]);
}

/// Como o `test_parser.rs` do `nushell`: o glob da própria lib passa por um de outra crate, que se segue e não tem `mock`.
#[test]
fn glob_de_outra_crate_que_se_segue_e_nao_tem_o_nome_nao_disputa_com_o_submodulo() {
    let r = resolver(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"a\", \"outra\"]\n"),
        ("outra/Cargo.toml", "[package]\nname = \"outra\"\n"),
        ("outra/src/lib.rs", "pub fn f() {}\n"),
        ("a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\noutra = { path = \"../outra\" }\n"),
        ("a/src/lib.rs", "pub use outra::*;\n"),
        ("a/tests/t.rs", "use a::*;\nuse mock::X;\n#[cfg(test)]\nmod mock {\n    pub struct X;\n}\nfn g() {\n    mock::X;\n}\n"),
    ]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

#[test]
fn glob_nao_poe_em_duvida_as_bibliotecas_da_linguagem() {
    let usa = "use crate::reexporta::alvo::*;\nuse std::path::Path;\nuse core::fmt;\npub fn f() {\n    std::mem::drop(1);\n    core::mem::drop(2);\n    \
               alloc::vec::Vec::<u8>::new();\n    proc_macro::TokenStream::new();\n    test::black_box(3);\n}\n";
    let projeto = |lib: &'static str, estat: &'static str, usa: &str| {
        resolver(&[
            ("Cargo.toml", "[package]\nname = \"a\"\n"),
            ("src/lib.rs", lib),
            ("src/reexporta.rs", "pub use crate::w as alvo;\n"),
            ("src/w.rs", ""),
            // Como o `mod std;` e o `mod core;` do `nu_plugin_polars`, que fora de `estat` ninguém vê.
            ("src/estat/mod.rs", estat),
            ("src/estat/std.rs", ""),
            ("src/estat/core.rs", ""),
            ("src/usa.rs", usa),
        ])
    };
    let privados = "mod std;\nmod core;\n#[cfg(test)]\nmod test {}\n";
    let r = projeto("mod estat;\nmod reexporta;\nmod w;\nmod usa;\n", privados, usa);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
    // Um `core` do projeto que se vê dali pode ser o que o glob traz; já um `use core::…` escrito prova que é o da linguagem.
    let visivel = "pub mod estat;\nmod reexporta;\nmod w;\nmod usa;\n";
    let r = projeto(visivel, "mod std;\npub mod core;\n", usa);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
    let sem_use = "use crate::reexporta::alvo::*;\npub fn f() {\n    core::mem::drop(2);\n}\n";
    let r = projeto(visivel, "mod std;\npub mod core;\n", sem_use);
    assert_eq!(r.duvidas(), [("src/usa.rs", 3, OPACO)]);
}

#[test]
fn include_str_so_liga_na_coesao_e_include_conta_no_acoplamento() {
    let t = Tmp::new("orq-saude-rust", "lido");
    let grupo = |a: &str, b: &str| format!("use super::{a};\nuse super::{b};\n");
    for (caminho, texto) in [
        ("a/Cargo.toml", "[package]\nname = \"a\"\n".to_string()),
        // O caso do `nu-command/src`: a documentação lida do README não é dependência da pasta da crate.
        ("a/src/lib.rs", "#![doc = include_str!(\"../README.md\")]\nmod m;\n".to_string()),
        ("a/README.md", "a\n".to_string()),
        ("a/src/m/mod.rs", "mod a_nota;\nmod b_nota;\nmod c_nota;\nmod d_frete;\nmod e_frete;\nmod f_frete;\n".to_string()),
        ("a/src/m/a_nota.rs", grupo("b_nota", "c_nota")),
        ("a/src/m/b_nota.rs", String::new()),
        ("a/src/m/c_nota.rs", String::new()),
        ("a/src/m/d_frete.rs", grupo("e_frete", "f_frete")),
        ("a/src/m/e_frete.rs", String::new()),
        ("a/src/m/f_frete.rs", String::new()),
    ] {
        write(&t.0, caminho, texto);
    }
    let config = Config { limite: 0, ..Config::default() };
    let mut analisador = Analisador::novo(&t.0);
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(caminhos(&r), ["a/src/m"]);
    assert_eq!((modulo(&r, "a/src/m").coesao.valor, r.diagnostico.dependencias_resolvidas), (2, 4));

    // Ler o outro grupo como texto junta os dois, sem virar dependência.
    write(&t.0, "a/src/m/a_nota.rs", grupo("b_nota", "c_nota") + "const D: &[u8] = include_bytes!(\"d_frete.rs\");\n");
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert!(caminhos(&r).is_empty(), "{:?}", caminhos(&r));
    assert_eq!(r.diagnostico.dependencias_resolvidas, 4);
    assert_eq!(analisar(&t.0, &config).violacoes, r.violacoes);

    // O `include!` é código: a pasta passa a depender da de fora.
    write(&t.0, "a/fora/tabela.rs", "const T: u8 = 0;\n");
    write(&t.0, "a/src/lib.rs", "include!(\"../fora/tabela.rs\");\nmod m;\n");
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(caminhos(&r), ["a/src"]);
    assert_eq!(modulo(&r, "a/src").acoplamento.areas[0].caminho, "a/fora");
    assert_eq!(analisar(&t.0, &config).violacoes, r.violacoes);
}

/// Os `include!` do `zellij-utils`, que carregam o código gerado a partir da pasta do `Cargo.toml`: não se viam.
#[test]
fn include_a_partir_do_manifesto_e_codigo_carregado() {
    let do_manifesto = |macro_: &str, resto: &str| format!("{macro_}!(concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    {resto}\n));\n");
    let api = do_manifesto("include", "\"/assets/g.rs\"");
    let pedacos = do_manifesto("include", "\"/assets\", \"/\", \"g.rs\",") + "include!(concat!(\"../assets/\", \"h.rs\"));\n";
    let texto = format!("const A: &str = {}const B: &[u8] = {}", do_manifesto("include_str", "\"/assets/a.txt\""), do_manifesto("include_bytes", "\"/assets/b.bin\""));
    let nao_se_sabe = concat!(
        "include!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"));\n",
        "include!(gerado!());\n",
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), NOME));\n",
        // Sem a barra, seria uma pasta irmã com o nome do pacote no começo.
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"assets/g.rs\"));\n",
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/sumido.rs\"));\n",
        // O dado que não se sabe só deixa de ligar, e o de uma macro depende de quem a usa.
        "const C: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/c\"));\n",
        "macro_rules! traz {\n    ($x:tt) => { include!(concat!(env!(\"OUT_DIR\"), $x)); };\n}\n",
    );
    let arquivos = [
        ("a/Cargo.toml", "[package]\nname = \"a\"\n"),
        ("a/src/lib.rs", "mod api;\nmod pedacos;\nmod texto;\nmod nao_se_sabe;\n#[path = \"../../b/src/emprestado.rs\"]\nmod emprestado;\n"),
        ("a/src/api/mod.rs", &api),
        ("a/src/pedacos.rs", &pedacos),
        ("a/src/texto.rs", &texto),
        ("a/src/nao_se_sabe.rs", nao_se_sabe),
        // Vale o pacote que compila o arquivo; sem árvore, o mais próximo acima dele.
        ("b/Cargo.toml", "[package]\nname = \"b\"\n"),
        ("b/src/lib.rs", ""),
        ("b/src/emprestado.rs", &api),
        ("b/src/solto.rs", &api),
        ("b/assets/g.rs", ""),
        ("a/assets/g.rs", ""),
        ("a/assets/h.rs", ""),
        ("a/assets/a.txt", ""),
        ("a/assets/b.bin", ""),
    ];
    let r = resolver(&arquivos);
    assert_eq!(r.alvos("a/src/api/mod.rs"), ["a/assets/g.rs"]);
    assert_eq!(r.alvos("a/src/pedacos.rs"), ["a/assets/g.rs", "a/assets/h.rs"]);
    assert_eq!(r.alvos("a/src/texto.rs"), ["a/assets/a.txt", "a/assets/b.bin"]);
    assert_eq!(r.alvos("b/src/emprestado.rs"), ["a/assets/g.rs"]);
    assert_eq!(r.alvos("b/src/solto.rs"), ["b/assets/g.rs"]);
    let ao_compilar = "o caminho do `include!` só se sabe ao compilar";
    let duvida = |linha, motivo| ("a/src/nao_se_sabe.rs", linha, motivo);
    assert_eq!(
        r.duvidas(),
        [duvida(1, ao_compilar), duvida(2, ao_compilar), duvida(3, ao_compilar), duvida(4, ao_compilar), duvida(5, "o arquivo incluído não existe")]
    );

    // O código conta no acoplamento; o que se lê como dado, não.
    let t = Tmp::new("orq-saude-rust", "manifesto");
    for (caminho, texto) in [arquivos[0], ("a/src/lib.rs", "mod api;\nmod texto;\n"), arquivos[2], ("a/src/texto/mod.rs", &texto), ("a/assets/g.rs", ""), ("a/assets/a.txt", ""), ("a/assets/b.bin", "")] {
        write(&t.0, caminho, texto);
    }
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert_eq!(caminhos(&r), ["a/src", "a/src/api"]);
    assert_eq!(modulo(&r, "a/src/api").acoplamento.areas[0].caminho, "a/assets");
}

#[test]
fn so_o_que_e_lido_como_texto_nao_forma_grupo() {
    let t = Tmp::new("orq-saude-rust", "so-lido");
    for (caminho, texto) in [
        ("a/Cargo.toml", "[package]\nname = \"a\"\n"),
        ("a/src/lib.rs", "mod m;\n"),
        ("a/src/m/mod.rs", "mod a_nota;\nmod b_nota;\nmod c_nota;\nmod d_frete;\nmod e_frete;\nmod f_frete;\n"),
        ("a/src/m/a_nota.rs", "use super::b_nota;\nuse super::c_nota;\n"),
        ("a/src/m/b_nota.rs", ""),
        ("a/src/m/c_nota.rs", ""),
        ("a/src/m/d_frete.rs", "const E: &str = include_str!(\"e_frete.rs\");\nconst F: &str = include_str!(\"f_frete.rs\");\n"),
        ("a/src/m/e_frete.rs", ""),
        ("a/src/m/f_frete.rs", ""),
    ] {
        write(&t.0, caminho, texto);
    }
    let r = analisar(&t.0, &Config::default());
    assert!(caminhos(&r).is_empty(), "{:?}", caminhos(&r));
}

#[test]
fn a_analise_incremental_refaz_o_que_o_glob_de_outra_crate_decide() {
    let t = Tmp::new("orq-saude-rust", "alheio");
    let extras = [("comando/src/lib.rs", "mod usa;\nmod reexporta;\nmod w;\n"), ("comando/src/usa.rs", USA_O_PRELUDE), ("comando/src/reexporta.rs", ""), ("comando/src/w.rs", "")];
    for (caminho, texto) in nushell_pequeno(&extras) {
        write(&t.0, caminho, texto);
    }
    let mut analisador = Analisador::novo(&t.0);
    let mut confere = |esperadas: usize| {
        let r = analisador.analisar(&Config::default(), |_, _| {}).unwrap();
        let zero = analisar(&t.0, &Config::default());
        let de = |r: &crate::ide::saude::Resultado| (r.violacoes.clone(), r.diagnostico.nao_resolvidos.clone(), r.diagnostico.coesao_nao_avaliada.clone());
        assert_eq!(de(&r), de(&zero));
        assert_eq!(r.diagnostico.nao_resolvidos.len(), esperadas, "{:?}", r.diagnostico.nao_resolvidos);
    };
    confere(0);
    // O motor passa a depender dos comandos: o glob do prelude parte do protocolo, que continua sem alcançá-los.
    write(
        &t.0,
        "motor/Cargo.toml",
        "[package]\nname = \"motor\"\n[dependencies]\nprotocolo = { path = \"../protocolo\" }\ncomando = { path = \"../comando\" }\n",
    );
    confere(0);
    // Só o código muda: o glob passa a partir dos comandos, e pode trazer o que é deles.
    write(&t.0, "motor/src/command_prelude.rs", "pub use comando::reexporta::alvo::*;\n");
    write(&t.0, "comando/src/reexporta.rs", "pub use crate::w as alvo;\n");
    confere(2);
    // E com o prelude por um caminho que se segue, nada fica em dúvida.
    write(&t.0, "motor/src/command_prelude.rs", "pub use protocolo::IoError;\n");
    confere(0);
}

/// A miniatura do `nu-parser/tests/test_parser.rs` do nushell: o `#[case::nome]` do `rstest`, num arquivo com um `use *`
/// que não se segue, era lido como caminho até o módulo `case` do projeto.
#[test]
fn o_nome_de_um_atributo_so_e_do_projeto_com_o_primeiro_pedaco_a_vista() {
    let r = resolver(&[
        ("parser/Cargo.toml", "[package]\nname = \"parser\"\n[dependencies]\nrstest = \"1\"\n"),
        ("parser/src/lib.rs", "mod errors;\npub mod marcas;\npub use errors::*;\npub use shell::io::*;\n"),
        // O `case` do nushell: um módulo fundo, que nenhum dos testes vê.
        ("parser/src/errors.rs", "pub mod shell;\nmod case;\n"),
        ("parser/src/errors/case.rs", ""),
        ("parser/src/errors/shell.rs", "pub mod io;\n"),
        ("parser/src/errors/shell/io.rs", ""),
        ("parser/src/marcas.rs", ""),
        (
            "parser/tests/arvore.rs",
            "use parser::*;\n#[rstest]\n#[case::no_backup(parser::marcas::VALOR)]\nfn a(#[case] v: u8) {}\n\
             macro_de_fora! {\n    #[case::em_macro(1)]\n    fn b() {}\n}\n",
        ),
        // Sem a árvore, lido por fichas.
        ("parser/tests/fichas.rs", "use parser::*;\n#[case::com_erro(1)]\nfn c() {}\n("),
        ("parser/tests/a_vista.rs", "mod apoio;\n#[apoio::teste]\nfn d() {}\n"),
        ("parser/tests/apoio.rs", ""),
        ("parser/tests/de_crate.rs", "#[parser::marcas::teste]\nfn e() {}\n"),
    ]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
    // O argumento do atributo continua lido.
    assert_eq!(r.alvos("parser/tests/arvore.rs"), ["parser/src/lib.rs", "parser/src/marcas.rs"]);
    assert_eq!(r.alvos("parser/tests/fichas.rs"), ["parser/src/lib.rs"]);
    assert_eq!(r.alvos("parser/tests/a_vista.rs"), ["parser/tests/apoio.rs"]);
    assert_eq!(r.alvos("parser/tests/de_crate.rs"), ["parser/src/marcas.rs"]);
}

/// Só leitura, sobre este repositório:
/// `cargo test --release -p orquestrador-core --lib o_proprio_repositorio -- --ignored --nocapture`.
#[test]
#[ignore = "analisa o repositório inteiro e imprime o relatório"]
fn o_proprio_repositorio_nao_tem_dependencia_entre_crates_que_o_cargo_nao_declare() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    // Os assets são bibliotecas de fora, e os testes do editor são amostras que importam arquivos que não existem.
    let fora = ["vendor/", "crates/ui/assets/", "crates/editor/assets/", "crates/editor/tests/"];
    let config = |limite| Config { limite, excluidas: fora.map(String::from).to_vec(), ..Config::default() };
    let mut analisador = Analisador::novo(raiz);
    let mut rodada = |limite| {
        let inicio = Instant::now();
        let resultado = analisador.analisar(&config(limite), |_, _| {}).unwrap();
        (resultado, inicio.elapsed())
    };
    let (completa, tempo) = rodada(10);
    let (segunda, tempo_da_segunda) = rodada(10);
    assert_eq!((segunda.diagnostico.arquivos_lidos, &segunda.violacoes), (0, &completa.violacoes));
    let acusadas: Vec<&str> = completa.violacoes.iter().filter(|m| m.acoplamento.viola).map(|m| m.caminho.as_str()).collect();
    assert!(acusadas.is_empty(), "contando por área, nenhuma pasta passa do limite: {acusadas:?}");
    let da_crate = |caminho: &str| caminho.strip_prefix("crates/").map(|resto| resto.split('/').next().unwrap_or(resto).to_string());
    // Das arestas que a análise resolveu, e não do acoplamento: nele o que é comum ao projeto não aparece.
    let mut achados = BTreeMap::new();
    let arestas = analisador.anterior.iter().flat_map(|a| &a.julgamentos.codigo).flat_map(|j| &j.arestas);
    for aresta in arestas.filter(|a| a.e_dependencia()) {
        let c = &aresta.citacao;
        let Some(de) = da_crate(&c.arquivo) else { continue };
        for para in aresta.caminhos().iter().filter_map(|alvo| da_crate(alvo)).filter(|para| *para != de) {
            achados.entry((de.clone(), para)).or_insert_with(|| format!("{}:{}  {}", c.arquivo, c.linha, c.trecho));
        }
    }
    let mut declarados = BTreeSet::new();
    for pasta in std::fs::read_dir(raiz.join("crates")).unwrap().flatten() {
        let Ok(texto) = std::fs::read_to_string(pasta.path().join("Cargo.toml")) else { continue };
        let pacote = manifesto::ler(&texto).pacote.unwrap();
        for (_, dependencia) in pacote.dependencias.iter().chain(&pacote.dependencias_de_build) {
            if let Some(para) = dependencia.caminho.as_deref().and_then(|c| c.strip_prefix("../")) {
                declarados.insert((pasta.file_name().to_string_lossy().into_owned(), para.to_string()));
            }
        }
    }
    let pares: BTreeSet<(String, String)> = achados.keys().cloned().collect();
    println!("Pares achados: {}; declarados: {}; batem: {}", pares.len(), declarados.len(), pares.intersection(&declarados).count());
    for ((de, para), onde) in &achados {
        println!("  {de} -> {para}  ({onde})");
    }
    println!("Faltam: {:?}", declarados.difference(&pares).collect::<Vec<_>>());
    println!("Sobram: {:?}", pares.difference(&declarados).collect::<Vec<_>>());
    println!("\nViolações (limite 10): {}", completa.violacoes.len());
    for m in &completa.violacoes {
        let (a, c) = (&m.acoplamento, &m.coesao);
        println!("{}  acoplamento {}{}  coesão {}{}", m.caminho, a.valor, if a.viola { " VIOLA" } else { "" }, c.valor, if c.viola { " VIOLA" } else { "" });
        if a.viola {
            for d in a.dependencias() {
                println!("    depende de {} ({})", d.modulo, d.citacoes.len());
            }
            println!("    comuns: {}", a.comuns.join(", "));
        }
        for componente in c.componentes.iter().filter(|_| c.viola) {
            println!("    grupo: {}", nomes(componente).join(", "));
        }
        if c.viola && !c.isolados.is_empty() {
            println!("    isolados: {}", nomes(&c.isolados).join(", "));
        }
    }
    println!("\n=== Adicionar ao Chat ===\n{}", texto_para_chat(raiz, &config(10), &completa.violacoes));
    println!("=== Copiar diagnóstico ===\n{}", completa.diagnostico.texto());
    println!("Análise completa: {} ms; segunda rodada: {} ms", tempo.as_millis(), tempo_da_segunda.as_millis());
    println!("{}", segunda.diagnostico.texto().lines().filter(|l| l.starts_with("Tempo") || l.contains("lidos")).collect::<Vec<_>>().join("\n"));
    assert!(pares.is_subset(&declarados), "dependência entre crates que nenhum Cargo.toml declara");
    assert_eq!(pares, declarados, "dependência entre crates que os Cargo.toml declaram e a análise não achou");
}
