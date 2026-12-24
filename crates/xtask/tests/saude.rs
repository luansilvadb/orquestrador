//! O que a Saúde acha com o compilador, em projetos de verdade: o que ela aponta e, sobretudo, o que ela cala. Por fora, pelo
//! `xtask`, porque é o próprio executável que fica no lugar do compilador.
use std::path::{Path, PathBuf};
use std::process::Command;

const MANIFESTO: &str = "[package]\nname = \"prova\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";

/// Um projeto numa pasta temporária, apagado no fim.
struct Projeto(PathBuf);

impl Projeto {
    fn novo(nome: &str, arquivos: &[(&str, &str)]) -> Projeto {
        let p = Projeto::sem_manifesto(nome, arquivos);
        p.escrever("Cargo.toml", MANIFESTO);
        p.escrever("Cargo.lock", "version = 4\n\n[[package]]\nname = \"prova\"\nversion = \"0.0.0\"\n");
        p
    }

    fn sem_manifesto(nome: &str, arquivos: &[(&str, &str)]) -> Projeto {
        let p = Projeto(std::env::temp_dir().join(format!("orq-saude-{nome}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&p.0);
        for (arquivo, texto) in arquivos {
            p.escrever(arquivo, texto);
        }
        p
    }

    fn escrever(&self, arquivo: &str, texto: &str) {
        let caminho = self.0.join(arquivo);
        std::fs::create_dir_all(caminho.parent().unwrap()).unwrap();
        std::fs::write(caminho, texto).unwrap();
    }

    /// As linhas de APAGAR da lista, e a do que não se verificou.
    fn apagar(&self) -> Vec<String> {
        self.lista("APAGAR", &self.0.join("target"))
    }

    fn lista(&self, etapa: &str, target: &Path) -> Vec<String> {
        let saida = Command::new(env!("CARGO_BIN_EXE_xtask")).arg("saude").arg(&self.0).env("CARGO_TARGET_DIR", target).output().unwrap();
        let texto = String::from_utf8(saida.stdout).unwrap() + &String::from_utf8_lossy(&saida.stderr);
        texto.lines().filter_map(|l| l.strip_prefix(etapa)).map(|l| l.trim().to_string()).collect()
    }
}

impl Drop for Projeto {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// O nome comum engana quem só conta palavras: `nova` e `ler` aparecem em todo lugar, e aqui ninguém chama estas.
#[test]
fn acha_o_que_o_programa_nunca_alcanca_mesmo_com_o_nome_citado() {
    let principal = "mod a;\nmod b;\nfn main() {\n    let nova = a::ler();\n    println!(\"{nova}\");\n}\n";
    let a = "pub fn ler() -> u8 {\n    1\n}\r\npub struct A;\nimpl A {\n    pub fn nova() -> A {\n        ajudante();\n        A\n    }\n}\nfn ajudante() {}\n";
    let b = "// ç: a posição é em bytes\npub fn ler() -> u8 {\n    interna()\n}\nfn interna() -> u8 {\n    if false { interna() } else { 2 }\n}\n";
    let p = Projeto::novo("alcance", &[("src/main.rs", principal), ("src/a.rs", a), ("src/b.rs", b)]);
    let esperado = [
        "A::nova · src/a.rs:6 · ninguém usa",
        "ajudante · src/a.rs:11 · só o que também é para apagar usa",
        "ler · src/b.rs:2 · ninguém usa",
        "interna · src/b.rs:5 · só o que também é para apagar usa",
    ];
    assert_eq!(p.apagar(), esperado);
    assert_eq!(std::fs::read_to_string(p.0.join("src/a.rs")).unwrap(), a, "o código do projeto não é tocado");

    // Feita a tarefa, ela sai; o arquivo que saiu do projeto sai da cópia.
    p.escrever("src/main.rs", &principal.replace("mod b;\n", ""));
    std::fs::remove_file(p.0.join("src/b.rs")).unwrap();
    p.escrever("src/a.rs", "pub fn ler() -> u8 {\n    1\n}\n");
    assert_eq!(p.apagar(), [""; 0]);
}

#[test]
fn acha_a_constante_sem_uso_e_o_campo_que_se_preenche_e_nunca_se_le() {
    let principal = r#"mod dados;
use dados::{Ficha, Marca};
const LIMITE: usize = 2;
static NOME: &str = "ficha";
const SO_DA_MORTA: u8 = 4;
const MORTA: u8 = SO_DA_MORTA + 1;
fn main() {
    let peso = LIMITE as u32;
    let mut ficha = Ficha { nome: NOME.into(), peso, cor: Some(3), altura: 1, ..Default::default() };
    ficha.cor = None;
    ficha.somado += 1;
    ficha.dentro.push(5);
    let Ficha { altura, .. } = &ficha;
    println!("{altura} {} {}", ficha.nome, Ficha::MAXIMO);
    let marca = Marca { igual: 1, guarda: Box::new(2), _reservado: 0 };
    println!("{}", marca == marca.clone());
    let em_macro = vec![dados::Ponto { x: 1, y: 2 }];
    println!("{}", em_macro[0].y);
}
"#;
    let dados = r#"#[derive(Clone, Debug, Default)]
pub struct Ficha {
    pub nome: String,
    /// Em quilos.
    pub peso: u32,
    pub cor: Option<u8>,
    pub altura: u32,
    pub somado: u32,
    pub dentro: Vec<u8>,
}
impl Ficha {
    pub const MAXIMO: u8 = 9;
    pub const MINIMO: u8 = 1;
}
#[derive(Clone, PartialEq)]
pub struct Marca {
    pub igual: u8,
    pub guarda: Box<u8>,
    pub _reservado: u8,
}
pub struct Ponto {
    pub x: u8,
    pub y: u8,
}
pub struct NuncaCriada {
    pub campo: u8,
}
pub trait Versao {
    const VERSAO: u32;
}
impl Versao for Ficha {
    const VERSAO: u32 = 7;
}
const _: () = assert!(CONFERIDA > 0);
const CONFERIDA: u8 = 1;
"#;
    let p = Projeto::novo("dados", &[("src/main.rs", principal), ("src/dados.rs", dados)]);
    let esperado = [
        "Ficha.peso · src/dados.rs:5 · preenchido e nunca lido",
        "Ficha.cor · src/dados.rs:6 · preenchido e nunca lido",
        "Ficha::MINIMO · src/dados.rs:13 · ninguém usa",
        "SO_DA_MORTA · src/main.rs:5 · só o que também é para apagar usa",
        "MORTA · src/main.rs:6 · ninguém usa",
    ];
    assert_eq!(p.apagar(), esperado);
}

#[test]
fn cala_sobre_o_que_o_compilador_pode_nao_ter_visto() {
    let principal = r#"#![allow(dead_code, deprecated, unknown_lints)]
use std::fmt::{self, Display};
mod orfa_de_uso;
struct Dado(u8);
impl Display for Dado {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        pelo_trait();
        write!(f, "{}", self.0)
    }
}
fn pelo_trait() {}
#[cfg(target_os = "none")]
fn noutro_sistema() {
    so_noutro_sistema(DE_OUTRO_SISTEMA);
}
fn so_noutro_sistema(_: u8) {}
const DE_OUTRO_SISTEMA: u8 = 1;
#[cfg(not(target_os = "none"))]
fn neste_sistema() {}
macro_rules! nunca_chamada {
    () => {
        por_macro()
    };
}
fn por_macro() {}
#[no_mangle]
extern "C" fn entregue() {
    pela_entregue();
}
fn pela_entregue() {}
#[deprecated]
fn ja_obsoleta() {
    pela_obsoleta();
}
fn pela_obsoleta() {}
static TABELA: [fn(); 1] = [na_tabela];
fn na_tabela() {}
fn como_valor() {}
/// Um exemplo:
/// ```
/// prova::no_exemplo();
/// ```
fn main() {
    let f: fn() = como_valor;
    f();
    println!("{}", Dado(TABELA.len() as u8));
    #[cfg(target_os = "none")]
    num_bloco();
}
fn num_bloco() {}
fn no_exemplo() {}
// Citados, só o compilador diz deles.
const _: &str = "noutro_sistema neste_sistema ja_obsoleta no_exemplo x";
"#;
    let p = Projeto::novo("silencio", &[("src/main.rs", principal), ("src/orfa_de_uso.rs", "use super::Dado;\n"), ("src/solto.rs", "fn x() { super::do_arquivo_solto(); }\n")]);
    // A condicional que compila aqui é julgada como as outras.
    assert_eq!(p.apagar(), ["neste_sistema · src/main.rs:19 · ninguém usa"]);
}

#[test]
fn o_que_so_os_testes_usam_so_sai_quando_os_testes_sao_so_dele() {
    let principal = r#"fn main() {
    viva();
}
fn viva() -> u8 {
    1
}
fn so_dela() -> u8 {
    de_dentro()
}
fn de_dentro() -> u8 {
    2
}
fn com_a_viva() -> u8 {
    presa()
}
fn presa() -> u8 {
    3
}
fn no_exemplo() {}
// Citada, só o compilador diz dela.
const _: &str = "no_exemplo";
fn porta() -> u8 {
    viva()
}
struct Dado;
impl From<Dado> for u8 {
    fn from(_: Dado) -> u8 {
        viva()
    }
}
fn porta_do_trait() -> u8 {
    u8::from(Dado)
}
#[cfg(test)]
mod testes {
    use super::*;
    fn ajuda() -> u8 {
        so_dela()
    }
    #[test]
    fn um() {
        assert_eq!(ajuda(), 2);
    }
    #[test]
    fn dois() {
        assert_eq!(com_a_viva(), viva() + 2);
    }
    #[test]
    fn provam_o_que_esta_vivo_por_uma_porta() {
        assert_eq!(porta(), 1);
    }
    #[test]
    fn e_pelo_trait() {
        assert_eq!(porta_do_trait(), 1);
    }
}
"#;
    let p = Projeto::novo("testes", &[("src/main.rs", principal), ("examples/e.rs", "fn main() {}\n")]);
    let esperado = [
        "so_dela · src/main.rs:7 · só os testes dela usam, apague junto",
        "de_dentro · src/main.rs:10 · só o que também é para apagar usa",
        "no_exemplo · src/main.rs:19 · ninguém usa",
    ];
    assert_eq!(p.apagar(), esperado);
}

#[test]
fn o_que_e_pub_num_pacote_para_publicar_e_de_quem_esta_de_fora() {
    let aberta = "pub fn aberta() {\n    usada_por_ela();\n}\nfn usada_por_ela() {}\npub(crate) fn fechada() {}\npub const ABERTA: u8 = 1;\n";
    let p = Projeto::novo("publico", &[("src/main.rs", "fn main() {}\n"), ("src/lib.rs", aberta)]);
    assert_eq!(p.apagar().len(), 4);
    p.escrever("Cargo.toml", &format!("{MANIFESTO}description = \"x\"\nlicense = \"MIT\"\n"));
    assert_eq!(p.apagar(), ["fechada · src/lib.rs:5 · ninguém usa"]);
}

/// O `build.rs` roda onde o projeto está: o que ele gera e lê pode não estar no Git.
#[test]
fn o_que_o_build_precisa_e_o_git_ignora_continua_ao_alcance_dele() {
    let build = "fn main() {\n    let gerado = std::fs::read_to_string(\"ignorado/numero.txt\").unwrap();\n    let saida = std::env::var(\"OUT_DIR\").unwrap();\n    std::fs::write(format!(\"{saida}/n.rs\"), format!(\"pub fn numero() -> u8 {{ crate::do_gerado() + {gerado} }}\")).unwrap();\n}\n";
    let principal = "include!(concat!(env!(\"OUT_DIR\"), \"/n.rs\"));\nfn do_gerado() -> u8 {\n    1\n}\nfn esquecida() {}\nfn main() {\n    println!(\"{}\", numero());\n}\n";
    let arquivos = [("build.rs", build), ("src/main.rs", principal), (".gitignore", "ignorado\n"), ("ignorado/numero.txt", "2")];
    assert_eq!(Projeto::novo("build", &arquivos).apagar(), ["esquecida · src/main.rs:5 · ninguém usa"]);
}

/// Com muitas dependências, os argumentos do compilador não cabem num comando do Windows, e o Cargo os manda num arquivo.
#[test]
fn compila_tambem_o_pacote_cujos_argumentos_nao_cabem_num_comando() {
    let recursos: String = (0..1500).map(|i| format!("recurso-de-nome-comprido-numero-{i} = []\n")).collect();
    let principal = "mod a;\nmod b;\nfn main() {\n    a::ler();\n}\n";
    let p = Projeto::novo("comprido", &[("src/main.rs", principal), ("src/a.rs", "pub fn ler() {}\n"), ("src/b.rs", "pub fn ler() {}\n")]);
    p.escrever("Cargo.toml", &format!("{MANIFESTO}[features]\n{recursos}"));
    assert_eq!(p.apagar(), ["ler · src/b.rs:1 · ninguém usa"]);
}

/// Duas cópias do mesmo repositório com uma `target` só: para o Cargo, os pacotes são o mesmo.
#[test]
fn dois_projetos_de_mesmo_nome_na_mesma_target_nao_se_confundem() {
    let principal = "mod a;\nmod b;\nfn main() {\n    a::ler();\n    for i in vec![1, 2] {\n        println!(\"{i}\");\n    }\n}\n";
    let ler = "pub fn ler() {}\n";
    let um = Projeto::novo("um", &[("src/main.rs", principal), ("src/a.rs", ler), ("src/b.rs", ler)]);
    let do_outro = principal.replace("a::", "b::").replace("vec!", "");
    let outro = Projeto::novo("outro", &[("src/main.rs", &do_outro), ("src/a.rs", ler), ("src/b.rs", ler)]);
    let target = um.0.join("de-todos");
    let listas = |p: &Projeto| (p.lista("APAGAR", &target), p.lista("POLIR", &target).len());
    assert_eq!(listas(&um), (vec!["ler · src/b.rs:1 · ninguém usa".to_string()], 1));
    assert_eq!(listas(&outro), (vec!["ler · src/a.rs:1 · ninguém usa".to_string()], 0));
}

#[test]
fn o_projeto_que_nao_compila_nao_e_verificado() {
    let p = Projeto::novo("quebrado", &[("src/main.rs", "fn main() { nao_existe(); }\nfn morta() {}\n")]);
    assert_eq!(p.apagar(), ["morta · src/main.rs:2 · ninguém usa", "em Rust não verificado: o projeto não compila, ou o código cita um arquivo que o Git ignora."]);
}

const PACOTE: &str = r#"{"name": "prova", "version": "0.0.0", "private": true, "main": "src/main.ts"}"#;

#[test]
fn em_typescript_acha_o_que_o_programa_nunca_alcanca() {
    let principal = "import { ler } from './a';\nimport { ler as outro } from './c';\nconst nova = ler();\nconsole.log(nova, outro());\n";
    let a = "// ç: a posição é em bytes\nexport function ler() { return 1; }\nexport function nova() { return ajudante(); }\nfunction ajudante() { return LIMITE; }\nconst LIMITE = 3;\nexport interface Forma { lado: number }\n";
    let b = "export function ler() { return ler; }\nexport function soNoTeste() { return 2; }\nexport function usada() { return estado; }\nlet estado = 0;\nexport function zerar() { estado = 0; }\n";
    let c = "export { usada as ler } from './b';\n";
    let teste = "import { soNoTeste, usada, zerar } from '../src/b';\nbeforeEach(() => zerar());\ntest('a', () => { usada(); });\n";
    let so_dela = "import { soNoTeste } from '../src/b';\ntest('b', () => { soNoTeste(); });\n";
    let p = Projeto::sem_manifesto(
        "ts-alcance",
        &[("package.json", PACOTE), ("src/main.ts", principal), ("src/a.ts", a), ("src/b.ts", b), ("src/c.ts", c), ("tests/b.test.ts", teste), ("tests/so.test.ts", so_dela)],
    );
    let esperado = [
        "nova · src/a.ts:3 · ninguém usa",
        "ajudante · src/a.ts:4 · só o que também é para apagar usa",
        "LIMITE · src/a.ts:5 · só o que também é para apagar usa",
        "Forma · src/a.ts:6 · ninguém usa",
        "ler · src/b.ts:1 · ninguém usa",
        "soNoTeste · src/b.ts:2 · só os testes dela usam, apague junto",
    ];
    assert_eq!(p.apagar(), esperado);
    assert_eq!(std::fs::read_to_string(p.0.join("src/a.ts")).unwrap(), a, "o código do projeto não é tocado");

    // Feita a tarefa, ela sai.
    p.escrever("src/a.ts", "export function ler() { return 1; }\n");
    p.escrever("src/b.ts", "export function usada() { return estado; }\nlet estado = 0;\nexport function zerar() { estado = 0; }\n");
    std::fs::remove_file(p.0.join("tests/so.test.ts")).unwrap();
    p.escrever("tests/b.test.ts", &teste.replace("soNoTeste, ", ""));
    assert_eq!(p.apagar(), [""; 0]);
}

/// Cada arquivo usa o que tem de um jeito que não se segue. A `morta` prova que se julgou.
#[test]
fn em_typescript_o_que_o_compilador_pode_nao_ter_visto_conta_como_uso() {
    let principal = "import * as inteiro from './inteiro';\nimport './efeito';\nimport { deBarril } from './barril';\nimport velho from './velho.js';\n\
        declare const solto: any;\nsolto.peloAny();\nsolto['peloTexto']();\nsolto.usar(inteiro);\ndeBarril();\nvelho();\nimport('./dinamico').then(m => solto(m));\n";
    let efeito = "export function peloAny() {}\nexport function peloTexto() {}\nexport function naPagina() {}\nconst registro = registrar();\nfunction registrar() { return 1; }\n\
        const _guarda = 1;\n@marcar\nclass Decorada {}\nfunction marcar(alvo: unknown) {}\nclass Estatica { static { registrar(); } }\nfunction morta() {}\n";
    let velho = "const { doJs } = require('./antigo.js');\nmodule.exports = () => doJs();\n";
    let p = Projeto::sem_manifesto(
        "ts-duvida",
        &[
            ("package.json", PACOTE),
            ("index.html", "<button onclick=\"naPagina()\">x</button>\n"),
            ("src/main.ts", principal),
            ("src/inteiro.ts", "export function doInteiro() {}\n"),
            ("src/dinamico.ts", "export function doDinamico() {}\n"),
            ("src/barril.ts", "export * from './fundo';\n"),
            ("src/fundo.ts", "export function deBarril() {}\nexport function esquecida() {}\n"),
            ("src/efeito.ts", efeito),
            ("src/velho.js", velho),
            ("src/antigo.js", "function doJs() {}\nmodule.exports = { doJs };\n"),
        ],
    );
    assert_eq!(p.apagar(), ["morta · src/efeito.ts:11 · ninguém usa", "esquecida · src/fundo.ts:2 · ninguém usa"]);
}

/// O import que só se sabe rodando pode trazer qualquer arquivo: o que ele usa se vê pelo nome.
#[test]
fn em_typescript_o_import_calculado_nao_cala_o_projeto() {
    let principal = "import { ler } from './b';\nler();\nconst qual = process.argv[2];\nimport(qual).then(m => m.citada());\n";
    let a = "export function citada() {}\nexport function ler() {}\nexport function morta() {}\n";
    let usa_a = "import { usada } from './a';\nusada();\nexport function ler() {}\n";
    let p = Projeto::sem_manifesto(
        "ts-calculado",
        &[("package.json", PACOTE), ("src/main.ts", principal), ("src/a.ts", &format!("{a}export function usada() {{}}\n")), ("src/b.ts", usa_a)],
    );
    assert_eq!(p.apagar(), ["morta · src/a.ts:3 · ninguém usa"]);
}

/// Um pacote usa o que está noutro; e o que é feito para publicar é de quem está de fora.
#[test]
fn em_typescript_o_pacote_publicavel_e_de_quem_esta_de_fora() {
    let lib = "export function doApp() {}\nexport function deFora() {}\nfunction interna() {}\n";
    let manifesto = |privado: bool| format!(r#"{{"name": "@prova/lib", "version": "1.0.0", "private": {privado}, "main": "src/index.ts"}}"#);
    let p = Projeto::sem_manifesto(
        "ts-pacotes",
        &[
            ("package.json", r#"{"name": "raiz", "private": true, "workspaces": ["pacotes/*"]}"#),
            ("pacotes/app/package.json", r#"{"name": "@prova/app", "private": true, "main": "src/main.ts", "dependencies": {"@prova/lib": "*"}}"#),
            ("pacotes/app/src/main.ts", "import { doApp } from '../../lib/src/util';\ndoApp();\n"),
            ("pacotes/lib/package.json", &manifesto(false)),
            ("pacotes/lib/src/index.ts", "export {};\n"),
            ("pacotes/lib/src/util.ts", lib),
        ],
    );
    assert_eq!(p.apagar(), ["interna · pacotes/lib/src/util.ts:3 · ninguém usa"]);
    p.escrever("pacotes/lib/package.json", &manifesto(true));
    assert_eq!(p.apagar(), ["deFora · pacotes/lib/src/util.ts:2 · ninguém usa", "interna · pacotes/lib/src/util.ts:3 · ninguém usa"]);
}
