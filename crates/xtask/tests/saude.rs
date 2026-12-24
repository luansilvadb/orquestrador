//! O que a Saúde acha com o compilador, em projetos de verdade: o que ela aponta e, sobretudo, o que ela cala. Por fora, pelo
//! `xtask`, porque é o próprio executável que fica no lugar do compilador.
mod projeto;

use projeto::{Projeto, MANIFESTO};

/// O nome comum engana quem só conta palavras: `nova` e `ler` aparecem em todo lugar, e aqui ninguém chama estas.
#[test]
fn acha_o_que_o_programa_nunca_alcanca_mesmo_com_o_nome_citado() {
    let principal = "mod a;\nmod b;\nfn main() {\n    let nova = a::ler();\n    println!(\"{nova}\");\n}\n";
    let a = "pub fn ler() -> u8 {\n    1\n}\r\npub struct A;\nimpl A {\n    pub fn nova() -> A {\n        ajudante();\n        A\n    }\n}\nfn ajudante() {}\n";
    let b = "// ç: a posição é em bytes\npub fn ler() -> u8 {\n    interna()\n}\nfn interna() -> u8 {\n    if false { interna() } else { 2 }\n}\n";
    let p = Projeto::novo("alcance", &[("src/main.rs", principal), ("src/a.rs", a), ("src/b.rs", b)]);
    let esperado = [
        "A · src/a.rs:4 · só o que também é para apagar usa",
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
        "NuncaCriada · src/dados.rs:25 · ninguém usa",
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
    // A condicional que compila aqui é julgada como as outras, e o arquivo que nenhum `mod` declara não é do programa.
    assert_eq!(p.apagar(), ["solto.rs · src/solto.rs:1 · ninguém importa", "neste_sistema · src/main.rs:19 · ninguém usa"]);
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
/// Um objeto serve para tudo o que pede a forma dele, e quem o recebe de fora chama nele o que quiser.
#[test]
fn em_typescript_o_metodo_so_sai_quando_ninguem_pode_chama_lo() {
    let principal = r#"import { Botao, Conta, Filha, type Forma } from './contas';
import Padrao from './padrao';
import { Servico } from './contas';
customElements.define('x-botao', Botao);
new Servico().atende();
new Padrao().chamado();
const conta = new Conta('a', 1);
const forma: Forma = conta;
const solta: any = conta;
console.log(forma.area(), conta.usado(), solta.semTipo(), conta['entreColchetes'](), new Filha().usado());
"#;
    let contas = r#"export interface Forma { area(): number }
export class Conta {
  private lido = 1;
  private preenchido = 0;
  #oculto = 0;
  private guarda = new Map<string, number>();
  publico = 3;
  constructor(private nome: string, private parametro: number) { this.preenchido = 2; this.#oculto = 4; }
  usado(): string { return this.nome + this.lido; }
  esquecido(): void { this.interno(); }
  private interno(): void {}
  semTipo(): number { return 1; }
  entreColchetes(): number { return 2; }
  area(): number { return 3; }
  toJSON(): number { return 4; }
  emDuas(): number { return 5; }
  naPagina(): number { return 6; }
}
export class Filha extends Conta {
  constructor() { super('b', 2); }
  quemHerda(): void {}
  private soMeu(): void {}
  emDuas(): number { return 7; }
}
export class Botao extends HTMLElement {
  connectedCallback(): void {}
}
const marcada = (classe: unknown, _: unknown) => console.log(classe);
@marcada
export class Servico {
  atende(): void {}
  @marcada pelaMarca(): void {}
  parado(): void {}
}
export default class { semNome(): void {} }
"#;
    let padrao = "export default class Padrao {\n  chamado(): void {}\n  parado2(): void {}\n}\n";
    // O `apply` quem chama é a ferramenta, que recebe o objeto da configuração, mesmo montado noutro arquivo.
    let ferramenta = "const { criar } = require('./plugins');\nclass Daqui { apply() {} }\nmodule.exports = { plugins: [criar(), new Daqui()] };\n";
    let plugins = "class Plugin { apply() {} }\nexports.criar = () => new Plugin();\n";
    // Só aqui não se sabe o que a biblioteca pede. O `fs` é do Node, e o motor sabe o que ele pede.
    let ilha = "const { app } = require('electron');\nclass Janela { abrir() {} fechar() {} }\nconst janela = new Janela();\njanela.abrir();\napp.on(janela);\n";
    let outra = "const fs = require('fs');\nclass Disco { ler() { return fs.readFileSync('a'); } apagar() {} }\nnew Disco().ler();\n";
    let p = Projeto::sem_manifesto(
        "ts-metodos",
        &[
            ("package.json", r#"{ "name": "prova", "private": true, "main": "src/main.ts", "scripts": { "disco": "node disco.js", "ilha": "node ilha.js" } }"#),
            ("src/main.ts", principal),
            ("src/contas.ts", contas),
            ("src/padrao.ts", padrao),
            ("webpack.config.js", ferramenta),
            ("plugins.js", plugins),
            ("ilha.js", ilha),
            ("disco.js", outra),
            // O texto que cita a classe não chama os métodos dela.
            ("textos/pt.json", r#"{ "Conta": "a sua conta", "naPagina": "x" }"#),
        ],
    );
    let esperado = [
        "Disco.apagar · disco.js:2 · ninguém usa",
        "Conta.preenchido · src/contas.ts:4 · preenchido e nunca lido",
        "Conta.#oculto · src/contas.ts:5 · preenchido e nunca lido",
        "Conta.parametro · src/contas.ts:8 · preenchido e nunca lido",
        "Conta.esquecido · src/contas.ts:10 · ninguém usa",
        "Conta.interno · src/contas.ts:11 · só o que também é para apagar usa",
        "Filha.quemHerda · src/contas.ts:21 · ninguém usa",
        "Filha.soMeu · src/contas.ts:22 · ninguém usa",
        "Servico.parado · src/contas.ts:33 · ninguém usa",
        "Padrao.parado2 · src/padrao.ts:3 · ninguém usa",
    ];
    assert_eq!(p.apagar(), esperado);
}

/// O arquivo por onde se começa entrega o que exporta, seja qual for a forma de exportar.
#[test]
fn em_typescript_o_que_se_entrega_de_qualquer_forma_fica() {
    let principal = r#"import * as pecas from './pecas';
import { Interna } from './interna';
import { eixo } from './eixo';
new Interna().usado();
export { pecas, eixo };
export * as outras from './outras';
export { Roda as Aro } from './roda';
export { default } from './padrao';
export * from './repasse';
"#;
    let classe = |nome: &str, metodo: &str| format!("export class {nome} {{ {metodo}() {{}} }}\n");
    let p = Projeto::sem_manifesto(
        "ts-entregas",
        &[
            ("package.json", PACOTE),
            ("src/main.ts", principal),
            ("src/pecas.ts", &format!("{}export function solta() {{}}\n", classe("Peca", "girar"))),
            ("src/outras.ts", &classe("Outra", "mover")),
            ("src/roda.ts", &classe("Roda", "rodar")),
            ("src/padrao.ts", "class Padrao { abrir() {} }\nexport default new Padrao();\n"),
            ("src/repasse.ts", "export { Mola as Molinha } from './mola';\n"),
            ("src/mola.ts", &classe("Mola", "esticar")),
            ("src/eixo.ts", "class Eixo { travar() {} }\nexport const { eixo } = { eixo: new Eixo() };\n"),
            // O nome de um arquivo inteiro também é o de uma função daqui.
            ("src/interna.ts", "export class Interna { usado() { pecas(); } sobrando() {} }\nfunction pecas() {}\n"),
        ],
    );
    assert_eq!(p.apagar(), ["Interna.sobrando · src/interna.ts:1 · ninguém usa"]);
}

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

#[test]
fn em_go_acha_o_que_o_programa_nunca_alcanca() {
    let principal = "package main\n\nimport \"prova/util\"\n\nfunc main() {\n\tnova := util.Ler()\n\tprintln(nova, util.Usada())\n}\n\nfunc Ler() int { return ajudante() }\n\nfunc ajudante() int { return limite }\n\nconst limite = 3\n";
    let util = "// ç: o nome igual não é o mesmo\npackage util\n\ntype Conta struct{ total int }\n\nfunc (c *Conta) Somar(n int) { c.total += n }\n\nfunc (c *Conta) Zerar() { c.total = 0 }\n\n\
        func Ler() int {\n\tc := Conta{}\n\tsoma := c.Somar\n\tsoma(1)\n\treturn c.total\n}\n\nfunc Usada() int { return estado }\n\nvar estado int\n\nfunc zerar() { estado = 0 }\n\nfunc SoNoTeste() int { return 2 }\n\ntype Forma interface{ Lado() int }\n";
    let teste = "package util\n\nimport \"testing\"\n\nfunc TestUsada(t *testing.T) {\n\tzerar()\n\tif Usada() != 0 {\n\t\tt.Fatal()\n\t}\n}\n";
    let so_dela = "package util_test\n\nimport (\n\t\"prova/util\"\n\t\"testing\"\n)\n\nfunc TestSo(t *testing.T) { util.SoNoTeste() }\n";
    let p = Projeto::sem_manifesto(
        "go-alcance",
        &[("go.mod", "module prova\n\ngo 1.18\n"), ("main.go", principal), ("util/util.go", util), ("util/util_test.go", teste), ("util/so_test.go", so_dela)],
    );
    let esperado = [
        "Ler · main.go:10 · ninguém usa",
        "ajudante · main.go:12 · só o que também é para apagar usa",
        "limite · main.go:14 · só o que também é para apagar usa",
        "Conta.Zerar · util/util.go:8 · ninguém usa",
        "SoNoTeste · util/util.go:23 · só os testes dela usam, apague junto",
        "Forma · util/util.go:25 · ninguém usa",
    ];
    assert_eq!(p.apagar(), esperado);
    assert_eq!(std::fs::read_to_string(p.0.join("util/util.go")).unwrap(), util, "o código do projeto não é tocado");
}

/// Cada arquivo usa o que tem de um jeito que não se segue. A `morta` prova que se julgou.
#[test]
fn em_go_o_que_o_compilador_pode_nao_ter_visto_conta_como_uso() {
    let principal = "package main\n\nimport (\n\t\"fmt\"\n\t\"os\"\n\t\"text/template\"\n)\n\ntype Forma interface{ Area() int }\n\ntype Quadrado struct{}\n\nfunc (Quadrado) Area() int { return 1 }\n\n\
        func (Quadrado) String() string { return \"q\" }\n\nfunc (Quadrado) NaPagina() int { return 1 }\n\nfunc (Quadrado) NoTexto() int { return 1 }\n\nvar registro = registrar()\n\nfunc registrar() int { return 1 }\n\n\
        const (\n\tUm = iota\n\tDois\n)\n\nconst (\n\tTres = iota + 3\n\tQuatro\n)\n\nfunc main() {\n\tvar f Forma = Quadrado{}\n\tfmt.Println(f.Area(), f, Dois)\n\t\
        template.Must(template.New(\"x\").Parse(\"{{.NoTexto}}\")).Execute(os.Stdout, f)\n}\n\nfunc doLinux() {}\n\nfunc morta() {}\n";
    let conferida = "package main\n\ntype pedida interface{ Fazer() }\n\ntype cumpre struct{}\n\nfunc (cumpre) Fazer() {}\n\nvar _ pedida = cumpre{}\n";
    let p = Projeto::sem_manifesto(
        "go-duvida",
        &[
            ("go.mod", "module github.com/prova/prova\n\ngo 1.22\n"),
            ("main.go", principal),
            ("conferida.go", conferida),
            ("so_linux.go", "//go:build linux\n\npackage main\n\nfunc init() { doLinux() }\n"),
            ("pagina.tmpl", "{{.NaPagina}}\n"),
            ("gerado.go", "// Code generated por algo. DO NOT EDIT.\n\npackage main\n\nfunc gerada() {}\n"),
        ],
    );
    let esperado = [
        "pedida · conferida.go:3 · só o que também é para apagar usa",
        "cumpre · conferida.go:5 · só o que também é para apagar usa",
        "cumpre.Fazer · conferida.go:7 · só o que também é para apagar usa",
        "Tres · main.go:31 · só o que também é para apagar usa",
        "Quatro · main.go:32 · só o que também é para apagar usa",
        "morta · main.go:43 · ninguém usa",
    ];
    assert_eq!(p.apagar(), esperado);
}

/// Um módulo que se pode baixar, sem ser um programa, é de quem está de fora, menos o que ele guarda em `internal`.
#[test]
fn em_go_o_modulo_que_se_pode_baixar_e_de_quem_esta_de_fora() {
    let p = Projeto::sem_manifesto(
        "go-modulos",
        &[
            ("app/go.mod", "module app\n\ngo 1.22\n\nrequire exemplo.com/lib v0.0.0\n\nreplace exemplo.com/lib => ../lib\n"),
            ("app/main.go", "package main\n\nimport \"exemplo.com/lib/nucleo\"\n\nfunc main() { nucleo.DoApp() }\n"),
            ("lib/go.mod", "module exemplo.com/lib\n\ngo 1.22\n"),
            ("lib/nucleo/n.go", "package nucleo\n\nfunc DoApp() {}\n\nfunc DeFora() {}\n"),
            ("lib/internal/i/i.go", "package i\n\nfunc DeFora() {}\n\nfunc interna() {}\n\nfunc Usada() {}\n"),
            ("lib/lib.go", "package lib\n\nimport \"exemplo.com/lib/internal/i\"\n\nfunc DeFora() { i.Usada() }\n\nfunc interna() {}\n"),
        ],
    );
    let esperado = ["DeFora · lib/internal/i/i.go:3 · ninguém usa", "interna · lib/internal/i/i.go:5 · ninguém usa", "interna · lib/lib.go:7 · ninguém usa"];
    assert_eq!(p.apagar(), esperado);
}

#[test]
fn em_go_o_projeto_que_nao_compila_nao_e_verificado() {
    let p = Projeto::sem_manifesto("go-quebrado", &[("go.mod", "module prova\n"), ("main.go", "package main\n\nfunc main() { naoExiste() }\n")]);
    let [linha] = p.apagar().try_into().unwrap();
    assert!(linha.starts_with("em Go não verificado: o Go não compilou o projeto (") && linha.contains("naoExiste"), "{linha}");
}
