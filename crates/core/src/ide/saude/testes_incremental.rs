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

    fn e_manifesto(&self, caminho: &str) -> bool {
        self.0.e_manifesto(caminho)
    }

    fn manifestos_referidos(&self, projeto: &Projeto) -> Vec<String> {
        self.0.manifestos_referidos(projeto)
    }

    fn teto_do_codigo(&self, caminho: &str) -> u64 {
        self.0.teto_do_codigo(caminho)
    }

    fn teto_do_manifesto(&self, caminho: &str) -> u64 {
        self.0.teto_do_manifesto(caminho)
    }

    fn so_liga(&self, arquivo: &str, import: &ImportBruto, alvo: &str) -> bool {
        self.0.so_liga(arquivo, import, alvo)
    }

    fn ignora(&self, caminho: &str) -> bool {
        self.0.ignora(caminho)
    }

    fn extrair(&self, caminho: &str, texto: &str) -> Extraido {
        self.0.extrair(caminho, texto)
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

    fn citam_sem_ler(&self) -> &'static [&'static str] {
        self.0.citam_sem_ler()
    }

    fn paginas(&self) -> &'static [&'static str] {
        self.0.paginas()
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
        let leitores: Vec<Box<dyn Leitor>> =
            vec![Box::new(Espiao(go::Go, anotados.clone())), Box::new(Espiao(rust::Rust, anotados.clone())), Box::new(Espiao(ts::Ts, anotados.clone()))];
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
        let (incremental, cruas) = self.analisador.analisar_com_cruas(&self.config).unwrap();
        let julgados = self.anotados.lock().unwrap().iter().cloned().collect();
        let (do_zero, cruas_do_zero) = Analisador::novo(&self.tmp.0).analisar_com_cruas(&self.config).unwrap();
        assert_eq!(cruas, cruas_do_zero);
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

/// Um monorepo TS: `app` usa `lib` pelo nome e o que o `tsconfig` apelida, com uma chamada longa.
fn monorepo(tag: &str) -> Cenario {
    Cenario::novo(
        tag,
        &[
            ("package.json", r#"{"workspaces":["p/*"]}"#),
            ("tsconfig.json", r#"{"extends":"./base.tsconfig.json"}"#),
            ("base.tsconfig.json", r#"{"compilerOptions":{"paths":{"@apelido":["./p/lib/a.ts"]}}}"#),
            ("p/app/package.json", r#"{"name":"app","dependencies":{"lib":"workspace:*"}}"#),
            ("p/app/src/main.ts", "import { f } from 'lib';\nimport '@apelido';\nf(1, 2, 3, 4);\n"),
            ("p/app/src/outro.ts", "import './main';\n"),
            ("p/lib/package.json", r#"{"name":"lib","exports":"./a.ts"}"#),
            ("p/lib/a.ts", "export function f() {}\n"),
            ("p/lib/b.ts", "export function f() {}\n"),
        ],
    )
}

const DO_MONOREPO: [&str; 4] = ["p/app/src/main.ts", "p/app/src/outro.ts", "p/lib/a.ts", "p/lib/b.ts"];

#[test]
fn em_ts_mudar_um_arquivo_julga_so_ele() {
    let mut c = monorepo("ts-arquivo");
    assert_eq!(c.rodar().julgados, DO_MONOREPO);
    assert!(c.rodar().julgados.is_empty());
    // Nem quem o importa: o que se diz de um arquivo não vem do conteúdo de outro.
    c.escrever("p/lib/a.ts", "export function f() {}\nexport const g = 1;\n");
    assert_eq!(c.rodar().julgados, ["p/lib/a.ts"]);
    c.escrever("p/app/src/main.ts", "import { f } from 'lib';\nf(1, 2, 3, 4);\n");
    assert_eq!(c.rodar().julgados, ["p/app/src/main.ts"]);
}

#[test]
fn em_ts_mudar_um_manifesto_julga_o_leitor_inteiro_e_vale_como_do_zero() {
    let mut c = monorepo("ts-manifesto");
    let antes = c.rodar();
    assert_eq!(antes.resultado.diagnostico.conascencia_de_posicao.total, 1);
    // O `tsconfig` estendido, que não se chama `tsconfig.json`.
    c.escrever("base.tsconfig.json", r#"{"compilerOptions":{"paths":{"@apelido":["./p/lib/nada.ts"]}}}"#);
    let r = c.rodar();
    assert_eq!(r.julgados, DO_MONOREPO);
    assert_eq!(r.resultado.diagnostico.nao_resolvidos.len(), 1);
    // O `exports` de um pacote.
    c.escrever("p/lib/package.json", r#"{"name":"lib","exports":"./b.ts"}"#);
    assert_eq!(c.rodar().julgados, DO_MONOREPO);
    // O nome de um pacote, que o tira do alcance.
    c.escrever("p/lib/package.json", r#"{"name":"outra","exports":"./b.ts"}"#);
    let r = c.rodar();
    assert_eq!(r.julgados, DO_MONOREPO);
    assert_eq!(r.resultado.diagnostico.conascencia_de_posicao.total, 0);
    // E de volta.
    c.escrever("base.tsconfig.json", r#"{"compilerOptions":{"paths":{"@apelido":["./p/lib/a.ts"]}}}"#);
    c.escrever("p/lib/package.json", r#"{"name":"lib","exports":"./a.ts"}"#);
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn em_ts_arquivo_novo_ou_apagado_muda_a_resolucao() {
    let mut c = monorepo("ts-novo");
    let antes = c.rodar();
    c.apagar("p/lib/a.ts");
    let sem = c.rodar();
    // O apelido fica sem alvo; o `lib`, cujo `exports` aponta para o arquivo apagado, vale pelo pacote.
    let d = &sem.resultado.diagnostico;
    assert_eq!((d.nao_resolvidos.len(), d.ate_o_pacote), (1, 1));
    c.escrever("p/lib/a.ts", "export function f() {}\n");
    assert_eq!(c.rodar().resultado, antes.resultado);
    // Um `tsconfig` novo passa a valer para os arquivos sob ele.
    c.escrever("p/app/tsconfig.json", "{}");
    let r = c.rodar();
    assert_eq!(r.resultado.diagnostico.nao_resolvidos.len(), 1, "o apelido é do `tsconfig` de cima, que já não é o dele");
    c.apagar("p/app/tsconfig.json");
    assert_eq!(c.rodar().resultado, antes.resultado);
}

#[test]
fn em_ts_a_base_estendida_com_qualquer_nome_vale_como_manifesto() {
    let base = r#"{"extends":"./fundo.json"}"#;
    let apelido = |alvo: &str| format!(r#"{{"compilerOptions":{{"paths":{{"@x":["../src/x/{alvo}.ts"]}}}}}}"#);
    let mut c = Cenario::novo(
        "ts-base",
        &[
            ("tsconfig.json", r#"{"extends":"./config/base.json"}"#),
            ("config/base.json", base),
            ("config/fundo.json", &apelido("a")),
            ("src/main.ts", "import '@x';\n"),
            ("src/x/a.ts", ""),
        ],
    );
    let antes = c.rodar();
    assert_eq!(antes.resultado.diagnostico.dependencias_resolvidas, 1);
    assert!(c.rodar().julgados.is_empty());
    // A última da cadeia, que nenhum nome diz ser de configuração.
    c.escrever("config/fundo.json", &apelido("nada"));
    let r = c.rodar();
    assert_eq!((r.julgados.len(), r.resultado.diagnostico.nao_resolvidos.len()), (2, 1));
    c.escrever("config/fundo.json", &apelido("a"));
    assert_eq!(c.rodar().resultado, antes.resultado);
    // Deixar de estender tira-a dos manifestos, e voltar a estender a traz.
    c.escrever("config/base.json", "{}");
    assert_eq!(c.rodar().resultado.diagnostico.dependencias_resolvidas, 0);
    c.escrever("config/base.json", base);
    assert_eq!(c.rodar().resultado, antes.resultado);
    // Uma base que só aparece depois.
    c.apagar("config/fundo.json");
    assert_eq!(c.rodar().resultado.diagnostico.nao_resolvidos.len(), 1);
    c.escrever("config/fundo.json", &apelido("a"));
    assert_eq!(c.rodar().resultado, antes.resultado);
    // Excluída a pasta da base, ela segue sendo lida para quem a estende.
    c.config.excluidas = vec!["config".to_string()];
    assert_eq!(c.rodar().resultado.diagnostico.dependencias_resolvidas, 1);
    c.escrever("config/fundo.json", &apelido("nada"));
    assert_eq!(c.rodar().resultado.diagnostico.nao_resolvidos.len(), 1);
}

#[test]
fn em_ts_a_base_que_deixa_de_ser_estendida_sai_na_mesma_rodada() {
    // O leitor olha os `paths` de todo `tsconfig` do projeto: o que já não é pedido não pode sobrar nesta rodada.
    let mut c = Cenario::novo(
        "ts-base-solta",
        &[
            ("package.json", r#"{"dependencies":{"@x/y":"1"}}"#),
            ("tsconfig.json", r#"{"extends":"./config/base.json"}"#),
            ("config/base.json", r#"{"compilerOptions":{"paths":{"@x/*":["../nada/*"]}}}"#),
            ("src/main.ts", "import '@x/y';\n"),
        ],
    );
    let motivos = |r: &Rodada| r.resultado.diagnostico.nao_resolvidos.iter().map(|n| n.motivo.to_string()).collect::<Vec<_>>();
    assert_eq!(motivos(&c.rodar()), ["casa com paths de tsconfig.json"]);
    // `rodar` confere com a análise do zero, que sem o `extends` nem lê a base.
    c.escrever("tsconfig.json", "{}");
    assert!(motivos(&c.rodar()).is_empty());
}

#[test]
fn em_ts_a_cadeia_de_bases_nao_se_sustenta_sozinha() {
    // A base lida só porque alguém a pediu não pede a dela: deixando o `tsconfig.build.json` de estender, sai a cadeia.
    let mut c = Cenario::novo(
        "ts-cadeia-solta",
        &[
            ("package.json", r#"{"dependencies":{"@x/y":"1"}}"#),
            ("tsconfig.build.json", r#"{"extends":"./config/base.json"}"#),
            ("config/base.json", r#"{"extends":"./fundo.json"}"#),
            ("config/fundo.json", r#"{"compilerOptions":{"paths":{"@x/*":["../nada/*"]}}}"#),
            ("src/main.ts", "import '@x/y';\n"),
        ],
    );
    let motivos = |r: &Rodada| r.resultado.diagnostico.nao_resolvidos.iter().map(|n| n.motivo.to_string()).collect::<Vec<_>>();
    assert_eq!(motivos(&c.rodar()), ["casa com paths de tsconfig.build.json"]);
    c.escrever("tsconfig.build.json", "{}");
    assert!(motivos(&c.rodar()).is_empty());
}

#[test]
fn em_ts_a_base_com_nome_de_tsconfig_em_pasta_excluida_sai_quando_deixa_de_ser_pedida() {
    // O nome a faz manifesto por si; numa pasta excluída ela só vale enquanto alguém a pede. Vale para a que pede outra,
    // e para as que se referenciam uma à outra, que não podem sustentar-se sozinhas.
    let paths = r#""compilerOptions":{"paths":{"@x/*":["../nada/*"]}}"#;
    let so_paths = format!("{{{paths}}}");
    let com = |referencia: &str| format!(r#"{{{paths},"references":[{{"path":"{referencia}"}}]}}"#);
    let (de_a, de_b) = (com("./tsconfig.b.json"), com("./tsconfig.a.json"));
    // O nome do caso, o tsconfig da raiz e os da pasta excluída.
    type Caso<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);
    let casos: [Caso; 3] = [
        ("sozinha", r#"{"extends":"./config/tsconfig.base.json"}"#, &[("config/tsconfig.base.json", &so_paths)]),
        (
            "cadeia",
            r#"{"extends":"./config/tsconfig.base.json"}"#,
            &[("config/tsconfig.base.json", r#"{"extends":"./tsconfig.fundo.json"}"#), ("config/tsconfig.fundo.json", &so_paths)],
        ),
        ("ciclo", r#"{"references":[{"path":"./config/tsconfig.a.json"}]}"#, &[("config/tsconfig.a.json", &de_a), ("config/tsconfig.b.json", &de_b)]),
    ];
    for (tag, raiz, excluidos) in casos {
        let mut arquivos = vec![("package.json", r#"{"dependencies":{"@x/y":"1"}}"#), ("tsconfig.json", raiz), ("src/main.ts", "import '@x/y';\n")];
        arquivos.extend_from_slice(excluidos);
        let mut c = Cenario::novo(&format!("ts-excluida-{tag}"), &arquivos);
        c.config.excluidas = vec!["config".to_string()];
        let antes = c.rodar();
        assert_eq!(antes.resultado.diagnostico.nao_resolvidos.len(), 1, "{tag}");
        assert!(antes.resultado.diagnostico.nao_resolvidos[0].motivo.starts_with("casa com paths de "), "{tag}");
        // `rodar` confere com a análise do zero, que sem o pedido nem lê o que está na pasta excluída.
        c.escrever("tsconfig.json", "{}");
        assert!(c.rodar().resultado.diagnostico.nao_resolvidos.is_empty(), "{tag}");
        c.escrever("tsconfig.json", raiz);
        assert_eq!(c.rodar().resultado, antes.resultado, "{tag}");
    }
}

#[test]
fn em_ts_o_pacote_sem_build_passa_a_arquivo_quando_o_build_aparece_e_volta() {
    let mut c = Cenario::novo(
        "ts-build",
        &[
            ("package.json", r#"{"workspaces":["p/*"]}"#),
            ("p/app/package.json", r#"{"name":"app","dependencies":{"lib":"workspace:*"}}"#),
            ("p/app/main.ts", "import { f } from 'lib';\nf(1, 2, 3, 4);\n"),
            ("p/lib/package.json", r#"{"name":"lib","exports":"./dist/index.js"}"#),
            ("p/lib/src/index.ts", "export function f(a, b, c, d) {}\n"),
        ],
    );
    let destino = |r: &Rodada| {
        let app = r.resultado.violacoes.iter().find(|m| m.caminho == "p/app").unwrap();
        let modulos: Vec<String> = app.acoplamento.dependencias().map(|d| d.modulo.clone()).collect();
        let linha = "Imports resolvidos só até o pacote (sem build): ";
        let ate_o_pacote = r.resultado.diagnostico.texto().lines().find_map(|l| l.strip_prefix(linha).map(str::to_string));
        (modulos, ate_o_pacote.unwrap_or_default())
    };
    let sem_build = c.rodar();
    assert_eq!(destino(&sem_build), (vec!["p/lib".to_string()], "1".to_string()));
    c.escrever("p/lib/dist/index.js", "export function f(a, b, c, d) {}\n");
    assert_eq!(destino(&c.rodar()), (vec!["p/lib/dist".to_string()], "0".to_string()));
    c.apagar("p/lib/dist/index.js");
    assert_eq!(c.rodar().resultado, sem_build.resultado);
    // Tirado do `exports` o que se pede, já não se sabe o que é; de volta, o pacote.
    c.escrever("p/lib/package.json", r#"{"name":"lib","exports":{"./outro":"./dist/outro.js"}}"#);
    assert_eq!(c.rodar().resultado.diagnostico.nao_resolvidos.len(), 1);
    c.escrever("p/lib/package.json", r#"{"name":"lib","exports":"./dist/index.js"}"#);
    assert_eq!(c.rodar().resultado, sem_build.resultado);
}

#[test]
fn em_ts_a_citacao_de_dentro_entra_e_sai_como_do_zero() {
    let com = "const path = require('path');\npath.join(__dirname, '..');\n";
    let mut c = Cenario::novo("ts-de-dentro", &[("app/a.js", "require('./b');\n"), ("app/b.js", ""), ("app/sub/x.js", com)]);
    let sem_coesao = |r: &Rodada| r.resultado.diagnostico.coesao_nao_avaliada.clone();
    assert_eq!(sem_coesao(&c.rodar()), ["app"]);
    // Quem cita não é julgado de novo quando outro muda, e a dúvida dele continua; o limite só refaz as medidas.
    c.escrever("app/b.js", "require('./a');\n");
    let r = c.rodar();
    assert_eq!((sem_coesao(&r), r.julgados), (vec!["app".to_string()], vec!["app/b.js".to_string()]));
    c.config.limite = 1;
    assert_eq!(sem_coesao(&c.rodar()), ["app"]);
    c.escrever("app/sub/x.js", "const path = require('path');\n");
    assert!(sem_coesao(&c.rodar()).is_empty());
    c.escrever("app/sub/x.js", com);
    assert_eq!(sem_coesao(&c.rodar()), ["app"]);
}

#[test]
fn em_ts_o_html_e_o_que_ele_cita_entram_mudam_e_saem_como_do_zero() {
    let mut c = Cenario::novo(
        "html",
        &[
            ("app/a-nota.js", "import './x-nota';\n"), ("app/x-nota.js", ""), ("app/c-nota.js", "import './x-nota';\n"),
            ("app/b-frete.js", "import './y-frete';\n"), ("app/y-frete.js", ""), ("app/d-frete.js", "import './y-frete';\n"),
        ],
    );
    let vistos = |r: &Rodada| {
        let app = r.resultado.violacoes.iter().find(|m| m.caminho == "app" && m.coesao.viola);
        let d = &r.resultado.diagnostico;
        (app.is_some(), d.coesao_nao_avaliada.len(), d.paginas_lidas, d.paginas_em_duvida.len())
    };
    assert_eq!(vistos(&c.rodar()), (true, 0, 0, 0));
    // Criado: une os dois grupos.
    let pagina = "<script src=\"/app/a-nota.js\"></script>\n<script type=\"module\">import '../app/b-frete'</script>\n";
    c.escrever("web/index.html", pagina);
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    // Sem mudança, o que se guardou vale, também quando só o limite muda.
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    c.config.limite = 3;
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    c.config.limite = 0;
    // Um arquivo citado sai: dúvida. Volta com outra extensão, e o import sem extensão o acha.
    c.apagar("app/b-frete.js");
    assert_eq!(vistos(&c.rodar()), (false, 2, 1, 1));
    c.escrever("app/b-frete.ts", "import './y-frete';\n");
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    c.apagar("app/a-nota.js");
    assert_eq!(vistos(&c.rodar()), (false, 2, 1, 1));
    // O caminho absoluto passa a valer numa pasta mais perto do HTML.
    c.escrever("web/app/a-nota.js", "");
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    c.apagar("web/app/a-nota.js");
    c.escrever("app/a-nota.js", "import './x-nota';\n");
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    // O HTML muda: deixa de unir, sem julgar de novo nenhum arquivo de código; ilegível; e some.
    c.escrever("web/index.html", "<script src=\"/app/a-nota.js\"></script>\n");
    let r = c.rodar();
    assert_eq!((vistos(&r), r.julgados), ((true, 0, 1, 0), Vec::<String>::new()));
    c.escrever("web/index.html", "\0");
    assert_eq!(vistos(&c.rodar()), (true, 2, 0, 1));
    c.escrever("web/index.html", pagina);
    assert_eq!(vistos(&c.rodar()), (false, 0, 1, 0));
    c.apagar("web/index.html");
    assert_eq!(vistos(&c.rodar()), (true, 0, 0, 0));
    // Sem código JavaScript, o HTML deixa de se ler; com ele de volta, volta.
    c.escrever("web/index.html", pagina);
    for arquivo in ["app/a-nota.js", "app/x-nota.js", "app/c-nota.js", "app/b-frete.ts", "app/y-frete.js", "app/d-frete.js"] {
        c.apagar(arquivo);
    }
    assert_eq!(vistos(&c.rodar()), (false, 0, 0, 0));
    c.escrever("app/a-nota.js", "");
    assert_eq!(c.rodar().resultado.diagnostico.paginas_lidas, 1);
}

#[test]
fn em_ts_a_public_e_o_recurso_que_so_e_duvida_com_um_arquivo_do_nome_saem_como_do_zero() {
    let pagina = "<link rel=stylesheet href=\"/tema.css\"><script src=\"/app/a.js\"></script>\n<script src=\"/raw.js\"></script>\n";
    let arquivos = [("app/a.js", "import './x';\n"), ("app/x.js", ""), ("app/b.js", "import './y';\n"), ("app/y.js", ""), ("index.html", pagina)];
    let mut c = Cenario::novo("public", &arquivos);
    let vistos = |r: &Rodada| {
        let d = &r.resultado.diagnostico;
        let motivos: Vec<u32> = d.paginas_em_duvida.iter().map(|n| n.citacao.linha).collect();
        (d.coesao_nao_avaliada.len(), motivos)
    };
    // Sem o `raw.js`, dúvida; o `tema.css`, de que não há arquivo, não.
    assert_eq!(vistos(&c.rodar()), (1, vec![2]));
    c.escrever("public/raw.js", "");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    // Criado noutra pasta, o `tema.css` passa a poder ser o que a página cita, e o HTML, que é o mesmo, fica em dúvida.
    c.escrever("app/tema.css", "");
    assert_eq!(vistos(&c.rodar()), (1, vec![1]));
    // Na `public/`, o `/tema.css` se acha.
    c.escrever("public/tema.css", "");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    c.apagar("public/tema.css");
    assert_eq!(vistos(&c.rodar()), (1, vec![1]));
    c.apagar("app/tema.css");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    c.apagar("public/raw.js");
    assert_eq!(vistos(&c.rodar()), (1, vec![2]));
}

#[test]
fn em_ts_o_arquivo_com_o_nome_do_recurso_que_falta_criado_ou_apagado_em_qualquer_pasta_sai_como_do_zero() {
    let arquivos = [
        ("app/a-nota.js", "import './x-nota';\n"),
        ("app/x-nota.js", ""),
        ("app/b-frete.js", "import './y-frete';\n"),
        ("app/y-frete.js", ""),
        ("app/c-nota.js", "import './x-nota';\n"),
        ("app/d-frete.js", "import './y-frete';\n"),
        ("app/um.html", "<script src=\"a-nota.js\"></script><link rel=stylesheet href=\"tema.css\">\n"),
        ("app/package.json", r#"{"name":"app"}"#),
    ];
    let mut c = Cenario::novo("recurso", &arquivos);
    let vistos = |r: &Rodada| {
        let app = r.resultado.violacoes.iter().find(|m| m.caminho == "app" && m.coesao.viola);
        let d = &r.resultado.diagnostico;
        (app.is_some(), d.coesao_nao_avaliada.len(), d.nao_resolvidos.len(), d.paginas_em_duvida.len())
    };
    // Não há o `tema.css`: nada em dúvida, e os dois grupos se acusam.
    assert_eq!(vistos(&c.rodar()), (true, 0, 0, 0));
    c.escrever("fundo/do/poco/tema.css", "");
    assert_eq!(vistos(&c.rodar()), (false, 2, 0, 1));
    c.apagar("fundo/do/poco/tema.css");
    assert_eq!(vistos(&c.rodar()), (true, 0, 0, 0));
    // O absoluto do código que não se acha é dúvida, até estar na `public/` do pacote.
    c.escrever("app/b-frete.js", "import './y-frete';\nimport logo from '/logo.svg';\n");
    assert_eq!(vistos(&c.rodar()), (false, 2, 1, 0));
    c.escrever("app/public/logo.svg", "");
    assert_eq!(vistos(&c.rodar()), (true, 0, 0, 0));
    // A segunda página que cita o mesmo nome que não há liga o que as duas carregam; sem ela, volta.
    c.escrever("app/dois.html", "<script src=\"b-frete.js\"></script><link rel=stylesheet href=\"/tema.css\">\n");
    assert_eq!(vistos(&c.rodar()), (false, 0, 0, 0));
    c.apagar("app/dois.html");
    assert_eq!(vistos(&c.rodar()), (true, 0, 0, 0));
    // Sem o `name`, o pacote do arquivo passa a ser a raiz do projeto, e a `public/` do app deixa de valer.
    c.escrever("app/package.json", "{}");
    assert_eq!(vistos(&c.rodar()), (false, 2, 1, 0));
}

#[test]
fn em_ts_o_que_se_acha_na_public_pelo_relativo_ou_depois_do_marcador_sai_como_do_zero() {
    let pagina = "<link rel=stylesheet href=\"favicon.ico\">\n<script src=\"{{ base }}/env.js\"></script>\n";
    let mut c = Cenario::novo("servidos", &[("app/a.js", "import './x';\n"), ("app/x.js", ""), ("src/index.html", pagina)]);
    let vistos = |r: &Rodada| {
        let d = &r.resultado.diagnostico;
        let linhas: Vec<u32> = d.paginas_em_duvida.iter().map(|n| n.citacao.linha).collect();
        (d.coesao_nao_avaliada.len(), linhas)
    };
    assert_eq!(vistos(&c.rodar()), (2, vec![2]));
    c.escrever("public/env.js", "");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    c.escrever("public/favicon.ico", "");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    // Com o segundo candidato não se sabe qual é.
    c.escrever("src/public/favicon.ico", "");
    assert_eq!(vistos(&c.rodar()), (2, vec![1]));
    c.apagar("public/favicon.ico");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    c.apagar("src/public/favicon.ico");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
    // Fora dos lugares em que se procura, o arquivo com o nome é dúvida.
    c.escrever("outro/favicon.ico", "");
    assert_eq!(vistos(&c.rodar()), (2, vec![1]));
    c.escrever("public/favicon.ico", "");
    assert_eq!(vistos(&c.rodar()), (0, vec![]));
}

#[test]
fn o_que_conta_para_o_grupo_e_o_mesmo_de_uma_analise_do_zero() {
    let mut c = Cenario::novo(
        "acompanhantes",
        &[
            ("m/pedido.ts", "import './pedidoItem';\n"),
            ("m/pedidoItem.ts", ""),
            ("m/pedidoTotal.ts", "import './pedido';\n"),
            ("m/usuario.ts", "import './usuario.module.css';\nimport './usuarioPerfil';\n"),
            ("m/usuarioPerfil.ts", ""),
            ("m/usuario.module.css", ""),
        ],
    );
    // Cada rodada confere o incremental com a análise do zero.
    let grupos = |r: Rodada| r.resultado.violacoes.iter().find(|m| m.caminho == "m").map_or(0, |m| m.coesao.valor);
    assert_eq!(grupos(c.rodar()), 0, "o estilo não faz um segundo grupo");
    c.escrever("m/sessao.test.ts", "import './usuario';\n");
    assert_eq!(grupos(c.rodar()), 0, "nem o teste");
    c.escrever("m/perfil.ts", "");
    c.escrever("m/usuario.ts", "import './usuario.module.css';\nimport './usuarioPerfil';\nimport './perfil';\n");
    assert_eq!(grupos(c.rodar()), 2);
    // Sem import nenhum mudar de lugar: o que deixa de contar é o arquivo, pelo nome.
    c.apagar("m/perfil.ts");
    c.escrever("m/usuario.ts", "import './usuario.module.css';\nimport './usuarioPerfil';\nimport './perfil.spec';\n");
    c.escrever("m/perfil.spec.ts", "");
    assert_eq!(grupos(c.rodar()), 0);
    // A subpasta passa a contar quando ganha um código que conta.
    c.escrever("m/usuario.ts", "import './usuarioPerfil';\nimport './partes/a.css';\n");
    c.escrever("m/partes/a.css", "");
    assert_eq!(grupos(c.rodar()), 0);
    c.escrever("m/partes/b.ts", "");
    assert_eq!(grupos(c.rodar()), 2);
}

#[test]
fn a_pagina_que_so_une_chega_muda_e_sai_como_numa_analise_do_zero() {
    let mut c = Cenario::novo(
        "pagina-e-grupos",
        &[
            ("m/a-nota.js", "import './a-nota.css';\nimport './h-nota.js';\n"), ("m/a-nota.css", ""), ("m/h-nota.js", ""), ("m/b-cupom.js", ""),
            ("m/c-frete.js", "import './d-frete.js';\nimport './f-frete.js';\n"), ("m/d-frete.js", ""), ("m/f-frete.js", ""),
        ],
    );
    // Cada rodada confere o incremental com a análise do zero.
    let grupos = |r: Rodada| r.resultado.violacoes.iter().find(|m| m.caminho == "m").map_or(0, |m| m.coesao.valor);
    assert_eq!(grupos(c.rodar()), 0);
    c.escrever("index.html", "<script src=\"m/a-nota.js\"></script><script src=\"m/b-cupom.js\"></script>\n");
    assert_eq!(grupos(c.rodar()), 0, "o par não completa um grupo com o que a página cita");
    c.escrever("m/b-cupom.js", "import './e-cupom.js';\nimport './g-cupom.js';\n");
    c.escrever("m/e-cupom.js", "");
    c.escrever("m/g-cupom.js", "");
    assert_eq!(grupos(c.rodar()), 2);
    c.escrever("index.html", "<script src=\"m/b-cupom.js\"></script><script src=\"m/c-frete.js\"></script>\n");
    assert_eq!(grupos(c.rodar()), 0, "a página une os dois");
    c.apagar("index.html");
    assert_eq!(grupos(c.rodar()), 2);
}

#[test]
fn a_area_vira_comum_e_deixa_de_ser_por_outra_pasta_e_sai_como_do_zero() {
    let usa = "package p\nimport \"ex.com/app/base/c\"\n";
    let outras: Vec<String> = (1..=12).map(|i| format!("q{i:02}/q.go")).collect();
    let outra = "package q\nimport \"ex.com/app/outra\"\n";
    let mut arquivos = vec![("go.mod", "module ex.com/app\n"), ("base/c/c.go", "package c\n"), ("outra/o.go", "package outra\n")];
    arquivos.extend(["m/m.go", "p1/p.go", "p2/p.go", "p3/p.go"].map(|caminho| (caminho, usa)));
    arquivos.extend(outras.iter().map(|caminho| (caminho.as_str(), outra)));
    let mut c = Cenario::novo("comum", &arquivos);
    // A conta de `m`, que nenhuma das mudanças toca. Cada rodada confere o incremental com a análise do zero.
    let conta = |r: Rodada| r.resultado.violacoes.iter().find(|m| m.caminho == "m").map_or(0, |m| m.acoplamento.valor);
    assert_eq!(conta(c.rodar()), 1, "quatro pastas usando não fazem `base` comum");
    c.escrever("p4/p.go", usa);
    assert_eq!(conta(c.rodar()), 1, "cinco de dezessete são 29%");
    // Sai uma pasta que nem usa `base`: a porcentagem sobe.
    c.apagar("q12/q.go");
    assert_eq!(conta(c.rodar()), 0, "cinco de dezesseis são 31%");
    c.escrever("q12/q.go", outra);
    assert_eq!(conta(c.rodar()), 1);
    c.apagar("q12/q.go");
    c.apagar("p4/p.go");
    assert_eq!(conta(c.rodar()), 1);
}
