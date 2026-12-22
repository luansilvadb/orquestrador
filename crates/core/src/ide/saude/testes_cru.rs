//! A medida crua (`cru`) no antes e depois. Os cinco primeiros testes são os jeitos de só mover ou renomear que tiravam a
//! pasta da lista da tela: em cada um ela some dali, e os números crus dizem se algo mudou. Os seguintes são o que mais a
//! medida promete.
use super::cru::Crua;
use super::testes::{analisar, caminhos};
use super::testes_conascencia::{projeto, CRATE, GO_MOD};
use super::*;
use crate::testutil::{write, Tmp};

/// Um projeto e o que foi ao chat dele.
struct Trabalho {
    tmp: Tmp,
    config: Config,
    acompanhamento: Acompanhamento,
}

impl Trabalho {
    /// Manda ao chat `pastas`, que a tela tem de mostrar.
    fn novo(tag: &str, limite: usize, arquivos: &[(&str, &str)], pastas: &[&str]) -> Trabalho {
        let tmp = projeto(tag, arquivos);
        let config = Config { limite, ..Config::default() };
        let r = analisar(&tmp.0, &config);
        assert!(pastas.iter().all(|p| caminhos(&r).contains(p)), "{pastas:?} em {:?}", caminhos(&r));
        let acompanhamento = Acompanhamento::novo(&tmp.0);
        let enviadas = r.violacoes.iter().filter(|m| pastas.contains(&m.caminho.as_str()));
        acompanhamento.preparar(&config, enviadas).unwrap().1(&acompanhamento);
        Trabalho { tmp, config, acompanhamento }
    }

    fn mover(&self, de: &str, para: &str) {
        let para = self.tmp.0.join(para);
        std::fs::create_dir_all(para.parent().unwrap()).unwrap();
        std::fs::rename(self.tmp.0.join(de), para).unwrap();
    }

    fn escrever(&self, caminho: &str, texto: &str) {
        write(&self.tmp.0, caminho, texto);
    }

    /// As pastas que a tela mostra agora.
    fn na_tela(&self) -> Vec<String> {
        caminhos(&analisar(&self.tmp.0, &self.config)).into_iter().map(String::from).collect()
    }

    fn secao(&self) -> String {
        // Aqui se prova a medida crua; a linha das funções tem os testes dela na partida.
        self.acompanhamento.comparar().unwrap().split_inclusive('\n').filter(|linha| !linha.starts_with("  maior função")).collect()
    }
}

/// `src/app/a.ts` com o `formatar` e um nome próprio de cada um dos 12 módulos, que estão em `lugar(i)`.
fn usa_os_doze(lugar: impl Fn(usize) -> String) -> String {
    let imports = (1..=12).map(|i| format!("import {{ formatar as f{i}, n{i} }} from '{}';\n", lugar(i)));
    let usos = (1..=12).map(|i| format!("f{i}(n{i});\n"));
    imports.chain(usos).collect()
}

fn doze_modulos(tag: &str) -> Trabalho {
    let mut arquivos: Vec<(String, String)> =
        (1..=12).map(|i| (format!("src/m{i}/index.ts"), format!("export function formatar(x) {{}}\nexport const n{i} = {i};\n"))).collect();
    arquivos.push(("src/app/a.ts".into(), usa_os_doze(|i| format!("../m{i}"))));
    let arquivos: Vec<(&str, &str)> = arquivos.iter().map(|(c, t)| (c.as_str(), t.as_str())).collect();
    Trabalho::novo(tag, 10, &arquivos, &["src/app"])
}

/// `src/loja` com dois grupos de três arquivos, que não se importam.
fn dois_grupos(tag: &str) -> Trabalho {
    let arquivos = [
        ("src/loja/pedido.ts", "import './pedidoItem';\nimport './pedidoTotal';\n"),
        ("src/loja/pedidoItem.ts", ""),
        ("src/loja/pedidoTotal.ts", ""),
        ("src/loja/envio.ts", "import './envioRota';\nimport './envioPrazo';\n"),
        ("src/loja/envioRota.ts", ""),
        ("src/loja/envioPrazo.ts", ""),
    ];
    Trabalho::novo(tag, 10, &arquivos, &["src/loja"])
}

const NENHUMA_NOVA: &str = "Pastas que passaram a aparecer: nenhuma\n";

// ---------------------------------------------------------------- só mover ou renomear

#[test]
fn linha_1_doze_modulos_cada_um_na_sua_subpasta_de_libs() {
    let t = doze_modulos("cru-linha-1");
    for i in 1..=12 {
        t.mover(&format!("src/m{i}"), &format!("src/libs/m{i}"));
    }
    t.escrever("src/app/a.ts", &usa_os_doze(|i| format!("../libs/m{i}")));
    assert!(t.na_tela().is_empty(), "12 áreas viram 1");
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 12; nomes externos 24 → 24; imports curinga 0 → 0; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

#[test]
fn linha_2_doze_modulos_soltos_na_mesma_pasta() {
    let t = doze_modulos("cru-linha-2");
    for i in 1..=12 {
        t.mover(&format!("src/m{i}/index.ts"), &format!("src/libs/m{i}.ts"));
    }
    t.escrever("src/app/a.ts", &usa_os_doze(|i| format!("../libs/m{i}")));
    assert!(t.na_tela().is_empty(), "12 áreas viram 1");
    // Os 12 `formatar` continuam 12: cada um é de um arquivo.
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 1; nomes externos 24 → 24; imports curinga 0 → 0; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

#[test]
fn linha_3_dois_arquivos_com_a_palavra_do_outro_grupo() {
    let t = dois_grupos("cru-linha-3");
    t.mover("src/loja/envioRota.ts", "src/loja/envioPedidoRota.ts");
    t.mover("src/loja/envioPrazo.ts", "src/loja/envioPedidoPrazo.ts");
    t.escrever("src/loja/envio.ts", "import './envioPedidoRota';\nimport './envioPedidoPrazo';\n");
    assert!(t.na_tela().is_empty(), "a palavra em comum junta os dois");
    assert_eq!(
        t.secao(),
        format!("src/loja: pastas externas 0 → 0; nomes externos 0 → 0; imports curinga 0 → 0; arquivos 6 → 6; grupos por import 2 → 2\n{NENHUMA_NOVA}")
    );
}

#[test]
fn linha_4_um_arquivo_com_o_nome_do_outro_ate_o_primeiro_ponto() {
    let t = dois_grupos("cru-linha-4");
    t.mover("src/loja/envio.ts", "src/loja/pedido.envio.ts");
    assert!(t.na_tela().is_empty(), "`pedido.ts` e `pedido.envio.ts` contam como um item");
    assert_eq!(
        t.secao(),
        format!("src/loja: pastas externas 0 → 0; nomes externos 0 → 0; imports curinga 0 → 0; arquivos 6 → 6; grupos por import 2 → 2\n{NENHUMA_NOVA}")
    );
}

/// Esta não esconde nada: separar os dois assuntos é a correção, e tem de aparecer como resolvida.
#[test]
fn linha_5_cada_grupo_na_sua_subpasta_resolve() {
    let t = dois_grupos("cru-linha-5");
    for (grupo, itens) in [("pedido", ["pedido", "pedidoItem", "pedidoTotal"]), ("envio", ["envio", "envioRota", "envioPrazo"])] {
        for item in itens {
            t.mover(&format!("src/loja/{item}.ts"), &format!("src/loja/{grupo}/{item}.ts"));
        }
    }
    assert!(t.na_tela().is_empty());
    assert_eq!(
        t.secao(),
        format!("src/loja: pastas externas 0 → 0; nomes externos 0 → 0; imports curinga 0 → 0; arquivos 6 → 6; grupos por import 2 → 0\n{NENHUMA_NOVA}")
    );
}

// ---------------------------------------------------------------- passar por uma fachada

/// Uma linha por módulo, dos 12.
fn doze(linha: impl Fn(usize) -> String) -> String {
    (1..=12).map(|i| format!("{}\n", linha(i))).collect()
}

#[test]
fn em_ts_a_fachada_de_export_asterisco_as_nao_diminui_os_nomes() {
    let t = doze_modulos("cru-fachada-ts");
    t.escrever("src/libs/index.ts", &doze(|i| format!("export * as m{i} from '../m{i}';")));
    t.escrever("src/app/a.ts", &doze(|i| format!("import {{ m{i} }} from '../libs';\nm{i}.formatar(m{i}.n{i});")));
    assert_eq!(t.na_tela(), ["src/libs"], "a fachada fica com as 12 áreas de `src/app`");
    let nova = "Pastas que passaram a aparecer: src/libs (acoplamento: pastas externas 0 → 12; nomes externos 0 → 0; imports curinga 0 → 12)\n";
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 1; nomes externos 24 → 24; imports curinga 0 → 0; arquivos 1 → 1\n{nova}"));
}

#[test]
fn em_rust_a_fachada_de_pub_use_de_modulo_nao_diminui_os_nomes() {
    let mods = doze(|i| format!("pub mod m{i};"));
    let usa = || format!("pub fn f() {{\n{}}}\n", doze(|i| format!("    m{i}::formatar(m{i}::N{i});")));
    let mut arquivos = vec![("Cargo.toml".to_string(), CRATE.to_string()), ("src/lib.rs".into(), format!("pub mod app;\n{mods}"))];
    arquivos.push(("src/app/mod.rs".into(), format!("{}{}", doze(|i| format!("use crate::m{i};")), usa())));
    arquivos.extend((1..=12).map(|i| (format!("src/m{i}/mod.rs"), format!("pub fn formatar(x: u8) {{}}\npub const N{i}: u8 = {i};\n"))));
    let arquivos: Vec<(&str, &str)> = arquivos.iter().map(|(c, t)| (c.as_str(), t.as_str())).collect();
    let t = Trabalho::novo("cru-fachada-rust", 10, &arquivos, &["src/app"]);
    t.escrever("src/lib.rs", &format!("pub mod app;\npub mod libs;\n{mods}"));
    t.escrever("src/libs/mod.rs", &doze(|i| format!("pub use crate::m{i};")));
    t.escrever("src/app/mod.rs", &format!("{}{}", doze(|i| format!("use crate::libs::m{i};")), usa()));
    assert_eq!(t.na_tela(), ["src/libs"], "a fachada fica com as 12 áreas de `src/app`");
    let nova = "Pastas que passaram a aparecer: src/libs (acoplamento: pastas externas 0 → 12; nomes externos 0 → 12; imports curinga 0 → 0)\n";
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 1; nomes externos 24 → 24; imports curinga 0 → 0; arquivos 1 → 1\n{nova}"));
}

/// As medidas cruas de `pasta` num projeto com estes arquivos.
fn crua(tag: &str, arquivos: &[(&str, &str)], pasta: &str) -> Crua {
    let tmp = projeto(tag, arquivos);
    Analisador::novo(&tmp.0).analisar_com_cruas(&Config::default()).unwrap().1[pasta]
}

/// Dois módulos de que `src/app` usa três nomes: `carregar` e `Item` de `m1`, e o `default` de `m2`. Seja qual for o jeito
/// de os passar adiante, são três. `arquivos` são a fachada e quem a usa.
#[track_caller]
fn tres_nomes_em_ts(tag: &str, arquivos: &[(&str, &str)]) {
    let mut todos = vec![
        ("src/m1.ts", "export function carregar() {}\nexport interface Item {}\nconst privado = 1;\n"),
        ("src/m2.ts", "export default function () {}\nexport const outro = 1;\n"),
    ];
    todos.extend(arquivos);
    assert_eq!(crua(tag, &todos, "src/app").nomes, 3, "{arquivos:#?}");
}

#[test]
fn em_ts_todo_jeito_de_reexportar_da_os_mesmos_nomes() {
    let usa = "import { carregar, Item, m2 } from '../libs';\nm2(carregar() as Item);\n";
    tres_nomes_em_ts("cru-ts-direto", &[("src/app/a.ts", "import { carregar, Item } from '../m1';\nimport m2 from '../m2';\nm2(carregar() as Item);\n")]);
    tres_nomes_em_ts(
        "cru-ts-por-nome",
        &[("src/app/a.ts", usa), ("src/libs/index.ts", "export { carregar, type Item } from '../m1';\nexport { default as m2 } from '../m2';\n")],
    );
    // Trocar o nome no caminho não faz outro nome.
    tres_nomes_em_ts(
        "cru-ts-apelido",
        &[
            ("src/app/a.ts", "import { busca, Coisa, m2 } from '../libs';\nimport { carregar } from '../m1';\nm2(busca() as Coisa, carregar);\n"),
            ("src/libs/index.ts", "export { carregar as busca, Item as Coisa } from '../m1';\nexport { default as m2 } from '../m2';\n"),
        ],
    );
    tres_nomes_em_ts(
        "cru-ts-importa-e-exporta",
        &[("src/app/a.ts", usa), ("src/libs/index.ts", "import { carregar, Item } from '../m1';\nimport m2 from '../m2';\nexport { carregar, Item, m2 };\n")],
    );
    // `export *`, em dois andares, com o que a própria fachada define.
    tres_nomes_em_ts(
        "cru-ts-tudo",
        &[
            ("src/app/a.ts", usa),
            ("src/libs/index.ts", "export * from './dentro';\nexport * from 'react';\nexport const daqui = 1;\n"),
            ("src/libs/dentro.ts", "export * from '../m1';\nexport { default as m2 } from '../m2';\n"),
        ],
    );
    // O módulo inteiro: pelo nome, por dentro de `import * as`, aberto num `const {}`, num tipo e em JSX.
    let modulos = "import * as um from '../m1';\nexport { um };\nexport * as dois from '../m2';\n";
    for (tag, texto) in [
        ("cru-ts-modulo", "import { um, dois } from '../libs';\ndois.default(um.carregar() as um.Item);\n"),
        ("cru-ts-asterisco", "import * as libs from '../libs';\nlibs.dois.default(libs.um.carregar() as libs.um.Item);\n"),
        ("cru-ts-const", "import { um, dois } from '../libs';\nconst { carregar } = um;\nconst { default: d } = dois;\nd(carregar() as um.Item);\n"),
        ("cru-ts-const-fundo", "import * as libs from '../libs';\nconst { um: { carregar }, dois } = libs;\nconst { Item } = libs.um;\ndois.default(carregar(Item));\n"),
        ("cru-ts-jsx", "import { um, dois } from '../libs';\nexport const a = <um.carregar x={dois['default']} y={null as um.Item} />;\n"),
    ] {
        tres_nomes_em_ts(tag, &[("src/app/a.tsx", texto), ("src/libs/index.ts", modulos)]);
    }
    // A fachada dentro da própria pasta.
    tres_nomes_em_ts(
        "cru-ts-de-dentro",
        &[
            ("src/app/a.ts", "import { m1, m2 } from './fachada';\nm2.default(m1.carregar() as m1.Item);\n"),
            ("src/app/fachada.ts", "export * as m1 from '../m1';\nexport * as m2 from '../m2';\n"),
        ],
    );
}

/// Dois módulos de que `src/app` usa três nomes: `carregar` e `Item` (por um método dele) de `m1`, e `outro` de `m2`.
#[track_caller]
fn tres_nomes_em_rust(tag: &str, libs: &str, app: &str) {
    let arquivos = [
        ("Cargo.toml", CRATE),
        ("src/lib.rs", "pub mod app;\npub mod libs;\npub mod m1;\npub mod m2;\n"),
        ("src/m1.rs", "pub fn carregar() {}\npub struct Item;\nimpl Item {\n    pub fn novo() {}\n    pub fn velho() {}\n}\nfn privada() {}\n"),
        ("src/m2.rs", "pub fn outro() {}\npub enum Erro { A, B }\n"),
        ("src/libs/mod.rs", libs),
        ("src/app/mod.rs", app),
        // Só vale com um `mod fachada;` em `app`.
        ("src/app/fachada.rs", "pub use crate::m1;\npub use crate::m2::*;\n"),
    ];
    assert_eq!(crua(tag, &arquivos, "src/app").nomes, 3, "{libs}\n{app}");
}

#[test]
fn em_rust_todo_jeito_de_reexportar_da_os_mesmos_nomes() {
    let usa = |m1: &str, m2: &str| format!("pub fn f() {{\n    {m1}carregar();\n    {m1}Item::novo();\n    {m1}Item::velho();\n    {m2}outro();\n}}\n");
    let com = |uses: &str, m1: &str, m2: &str| format!("{uses}\n{}", usa(m1, m2));
    let modulos = "pub use crate::m1;\npub use crate::m2 as dois;\n";
    tres_nomes_em_rust("cru-rs-direto", "", &usa("crate::m1::", "crate::m2::"));
    tres_nomes_em_rust("cru-rs-modulo", modulos, &usa("crate::libs::m1::", "crate::libs::dois::"));
    // O `use` do módulo não é um nome a mais: o que se usa é o que se cita dele.
    tres_nomes_em_rust("cru-rs-use-do-modulo", modulos, &com("use crate::libs::{dois, m1};", "m1::", "dois::"));
    tres_nomes_em_rust("cru-rs-use-do-nome", modulos, &com("use crate::libs::{dois::outro, m1::{carregar, Item}};", "", ""));
    tres_nomes_em_rust("cru-rs-use-de-use", modulos, &com("use crate::libs::{dois, m1};\nuse dois::outro;\nuse m1::{carregar, Item};", "", ""));
    tres_nomes_em_rust("cru-rs-por-nome", "pub use crate::m1::{carregar, Item};\npub use crate::m2::outro;\n", &usa("crate::libs::", "crate::libs::"));
    // Trocar o nome no caminho não faz outro nome.
    let apelidos = "pub use crate::m1::{carregar as busca, Item};\npub use crate::m2::outro;\n";
    tres_nomes_em_rust("cru-rs-apelido", apelidos, &com("use crate::libs::busca as _;", "crate::m1::", "crate::libs::"));
    // `use *`, em dois andares.
    let andares = "pub use dentro::*;\nmod dentro {\n    pub use crate::m1::*;\n    pub use crate::m2::outro;\n}\n";
    tres_nomes_em_rust("cru-rs-tudo", andares, &usa("crate::libs::", "crate::libs::"));
    // De um enum, o nome é o enum, também pelo repasse.
    let enum_ = "pub fn f() -> u8 {\n    crate::m1::carregar();\n    crate::m1::Item::novo();\n    match crate::m2::pega() { A => 1, B => 2 }\n}\n";
    let enum_ = format!("use crate::libs::Erro::*;\n{}", enum_.replace("crate::m2::pega()", "x"));
    tres_nomes_em_rust("cru-rs-enum", "pub use crate::m2::Erro;\n", &enum_);
    // A fachada dentro da própria pasta, num módulo do mesmo arquivo e noutro arquivo.
    let de_dentro = format!("mod fachada {{\n    pub use crate::m1;\n    pub use crate::m2::*;\n}}\n{}", usa("fachada::m1::", "fachada::"));
    tres_nomes_em_rust("cru-rs-de-dentro", "", &de_dentro);
    tres_nomes_em_rust("cru-rs-de-dentro-noutro", "", &com("mod fachada;\nuse fachada::m1;", "m1::", "fachada::"));
}

/// De um módulo que não se lê (código gerado, por um `include!` de fora), cada nome ainda é um, direto ou por uma fachada.
#[test]
fn em_rust_o_que_vem_de_codigo_gerado_nao_vira_um_nome_so() {
    let usa = |base: &str| format!("pub fn f() {{\n    {base}carregar();\n    {base}Item::novo();\n    {base}Item::velho();\n    {base}dois::outro();\n}}\n");
    for (tag, libs, app) in [
        ("cru-gerado-direto", "", usa("crate::gerado::api::")),
        ("cru-gerado-nome", "pub use crate::gerado::api::{carregar, dois, Item};\n", usa("crate::libs::")),
        ("cru-gerado-modulo", "pub use crate::gerado::api;\n", usa("crate::libs::api::")),
        ("cru-gerado-use", "pub use crate::gerado::api;\n", format!("use crate::libs::api;\n{}", usa("api::"))),
    ] {
        let arquivos = [
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "pub mod app;\npub mod gerado;\npub mod libs;\n"),
            ("src/gerado.rs", "include!(concat!(env!(\"OUT_DIR\"), \"/api.rs\"));\n"),
            ("src/libs/mod.rs", libs),
            ("src/app/mod.rs", app.as_str()),
        ];
        assert_eq!(crua(tag, &arquivos, "src/app").nomes, 3, "{libs}\n{app}");
    }
}

/// A resolução hesita num `mod` sob `cfg` com um `use *` ao lado, mas o que está nele continua a ser da pasta.
#[test]
fn em_rust_o_submodulo_sob_cfg_nao_poe_para_fora_o_que_e_da_pasta() {
    let arquivos = [
        ("Cargo.toml", CRATE),
        ("src/lib.rs", "mod m1;\nmod rede;\n"),
        ("src/m1.rs", "pub fn carregar() {}\n"),
        ("src/rede/mod.rs", "#[cfg(feature = \"rede\")]\nmod http;\n#[cfg(feature = \"rede\")]\npub use self::http::*;\n"),
        ("src/rede/http/mod.rs", "pub(super) mod cliente;\nmod pega;\npub use pega::Pega;\n"),
        ("src/rede/http/cliente.rs", "pub struct Corpo;\npub fn pede() {}\n"),
        (
            "src/rede/http/pega.rs",
            "use crate::m1::carregar;\nuse crate::rede::http::cliente::{pede, Corpo};\npub struct Pega;\npub fn f(_: Corpo) {\n    pede();\n    carregar();\n}\n",
        ),
    ];
    assert_eq!(crua("cru-sob-cfg", &arquivos, "src/rede/http").nomes, 1, "só o `carregar` é de fora");
}

/// Onde não se sabe de onde o nome vem, ele fica com a fachada: conta, e uma vez só.
#[test]
fn o_repasse_que_nao_se_sabe_para_na_fachada() {
    let usa = "import { a } from '../libs';\na();\n";
    let nomes = |tag: &str, arquivos: &[(&str, &str)]| {
        let mut todos = vec![("src/app/a.ts", usa), ("src/m1.ts", "export const a = 1;\n"), ("src/m2.ts", "export const a = 2;\n")];
        todos.extend(arquivos);
        crua(tag, &todos, "src/app").nomes
    };
    // Dois `export *` com o mesmo nome, um ciclo, e um objeto montado com o que se importou.
    assert_eq!(nomes("cru-disputa", &[("src/libs/index.ts", "export * from '../m1';\nexport * from '../m2';\n")]), 1);
    assert_eq!(
        nomes("cru-ciclo", &[("src/libs/index.ts", "export { a } from './b';\n"), ("src/libs/b.ts", "export { a } from './index';\nexport * from './index';\n")]),
        1
    );
    assert_eq!(nomes("cru-objeto", &[("src/libs/index.ts", "import * as m1 from '../m1';\nexport const a = { m1 };\n")]), 1);
}

/// A fachada passa a apontar para outro módulo e quem a usa não muda: a conta tem de mudar do mesmo jeito.
#[test]
fn incremental_segue_a_fachada_que_muda_sozinha() {
    let t = projeto(
        "cru-fachada-incremental",
        &[
            ("src/app/a.ts", "import { a } from '../libs';\nimport { b } from '../m2';\na(b);\n"),
            ("src/libs.ts", "export { a } from './m1';\n"),
            ("src/m1.ts", "export const a = 1;\n"),
            ("src/m2.ts", "export const b = 2;\n"),
        ],
    );
    let mut analisador = Analisador::novo(&t.0);
    let mut nomes = || analisador.analisar_com_cruas(&Config::default()).unwrap().1["src/app"].nomes;
    assert_eq!(nomes(), 2);
    write(&t.0, "src/libs.ts", "export { b as a } from './m2';\n");
    assert_eq!(nomes(), 1, "`a` e `b` são o mesmo nome");
}

// ---------------------------------------------------------------- trocar os nomes por um curinga

/// Abrir os módulos com um curinga baixa os nomes sem desfazer dependência nenhuma: a contagem dos curingas o diz.
#[test]
fn trocar_os_nomes_por_um_import_curinga_aparece_no_antes_e_depois() {
    let t = doze_modulos("cru-curinga-ts");
    t.escrever("src/app/a.ts", &doze(|i| format!("export * from '../m{i}';")));
    let de_app = "src/app: pastas externas 12 → 12; nomes externos 24 → 0; imports curinga 0 → 12; arquivos 1 → 1\n";
    assert_eq!(t.secao(), format!("{de_app}{NENHUMA_NOVA}"));

    let mut arquivos = vec![("Cargo.toml".to_string(), CRATE.to_string()), ("src/lib.rs".into(), format!("pub mod app;\n{}", doze(|i| format!("pub mod m{i};"))))];
    arquivos.push(("src/app/mod.rs".into(), format!("pub fn f() {{\n{}}}\n", doze(|i| format!("    crate::m{i}::f{i}(crate::m{i}::N{i});")))));
    arquivos.extend((1..=12).map(|i| (format!("src/m{i}/mod.rs"), format!("pub fn f{i}(x: u8) {{}}\npub const N{i}: u8 = {i};\n"))));
    let arquivos: Vec<(&str, &str)> = arquivos.iter().map(|(c, t)| (c.as_str(), t.as_str())).collect();
    let t = Trabalho::novo("cru-curinga-rust", 10, &arquivos, &["src/app"]);
    let abertos = doze(|i| format!("use crate::m{i}::*;"));
    t.escrever("src/app/mod.rs", &format!("{abertos}pub fn f() {{\n{}}}\n", doze(|i| format!("    f{i}(N{i});"))));
    assert_eq!(t.secao(), format!("{de_app}{NENHUMA_NOVA}"));

    let arquivos = [
        ("go.mod", GO_MOD),
        ("app/a.go", "package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc A() { x.F(); x.G(); y.H() }\n"),
        ("x/x.go", "package x\nfunc F() {}\nfunc G() {}\n"),
        ("y/y.go", "package y\nfunc H() {}\n"),
    ];
    let t = Trabalho::novo("cru-curinga-go", 1, &arquivos, &["app"]);
    t.escrever("app/a.go", "package app\nimport (\n\t. \"ex.com/app/x\"\n\t. \"ex.com/app/y\"\n)\nfunc A() { F(); G(); H() }\n");
    assert_eq!(t.secao(), format!("app: pastas externas 2 → 2; nomes externos 3 → 0; imports curinga 0 → 2; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

/// Conta o import que traz de fora da pasta, e cada um uma vez: não o de dentro dela, o de biblioteca, nem o sem alvo.
#[test]
fn so_conta_o_curinga_do_que_e_de_fora_da_pasta() {
    let arquivos = [
        ("src/app/a.ts", "export * from './b';\nexport * from '../m1';\nexport * from 'react';\nexport * from './nao-existe';\n"),
        ("src/app/b.ts", "import * as m1 from '../m1';\nguardar(m1);\nm1.a();\nmostrar({ ...m1 });\n"),
        ("src/app/dentro/c.ts", "export * from '../b';\n"),
        ("src/m1.ts", "export const a = 1;\n"),
    ];
    let de = |pasta: &str| {
        let Crua { nomes, curingas, .. } = crua("cru-curinga-de-fora", &arquivos, pasta);
        (nomes, curingas)
    };
    // `a.ts` e `b.ts` abrem o `m1`; o `a` que `b.ts` escreve continua um nome.
    assert_eq!(de("src/app"), (1, 2));
    assert_eq!(de("src/app/dentro"), (0, 1), "`b.ts` é de fora de `dentro`");
    assert_eq!(de("src"), (0, 0));
}

/// O módulo que chega por uma fachada da própria pasta é de fora; o enum, por onde quer que chegue, é um nome.
#[test]
fn em_rust_o_curinga_e_seguido_pelos_repasses() {
    let de = |tag: &str, app: &str| {
        let arquivos = [
            ("Cargo.toml", CRATE),
            ("src/lib.rs", "pub mod app;\npub mod libs;\npub mod m1;\n"),
            ("src/m1.rs", "pub fn carregar() {}\npub enum Erro { A, B }\npub mod dentro {\n    pub fn outro() {}\n}\n"),
            ("src/libs/mod.rs", "pub use crate::m1;\npub use crate::m1::Erro;\n"),
            ("src/app/mod.rs", app),
            ("src/app/fachada.rs", "pub use crate::m1;\n"),
        ];
        crua(tag, &arquivos, "src/app").curingas
    };
    assert_eq!(de("cru-curinga-direto", "use crate::m1::*;\npub fn f() {\n    carregar();\n}\n"), 1);
    assert_eq!(de("cru-curinga-fachada", "use crate::libs::m1::*;\npub fn f() {\n    carregar();\n}\n"), 1);
    assert_eq!(de("cru-curinga-use-de-use", "use crate::libs::m1;\nuse m1::dentro::*;\npub fn f() {\n    outro();\n}\n"), 1);
    assert_eq!(de("cru-curinga-de-dentro", "mod fachada;\nuse fachada::m1::*;\npub fn f() {\n    carregar();\n}\n"), 1);
    assert_eq!(de("cru-curinga-so-de-dentro", "mod fachada;\nuse fachada::*;\npub fn f() {\n    m1::carregar();\n}\n"), 0);
    for (tag, caminho) in [("cru-curinga-enum", "m1::Erro"), ("cru-curinga-enum-fachada", "libs::Erro"), ("cru-curinga-enum-modulo", "libs::m1::Erro")] {
        assert_eq!(de(tag, &format!("use crate::{caminho}::*;\npub fn f() {{\n    let _ = A;\n}}\n")), 0, "{caminho}");
    }
}

// ---------------------------------------------------------------- o que mais ela promete

/// O outro lado das linhas 1 e 2: largar metade dos módulos tira os nomes deles.
#[test]
fn desfazer_a_dependencia_diminui_os_nomes() {
    let t = doze_modulos("cru-desfaz");
    let metade: String = usa_os_doze(|i| format!("../m{i}")).lines().enumerate().filter(|(k, _)| k % 12 < 6).map(|(_, l)| format!("{l}\n")).collect();
    t.escrever("src/app/a.ts", &metade);
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 6; nomes externos 24 → 12; imports curinga 0 → 0; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

/// Num arquivo só, os 12 `formatar` precisam de nomes diferentes, e a conta não cai.
#[test]
fn juntar_os_modulos_num_arquivo_nao_diminui_os_nomes() {
    let t = doze_modulos("cru-junta");
    let juntos: String = (1..=12).map(|i| format!("export function formatar{i}(x) {{}}\nexport const n{i} = {i};\n")).collect();
    let imports: String = (1..=12).map(|i| format!("import {{ formatar{i}, n{i} }} from '../libs';\nformatar{i}(n{i});\n")).collect();
    for i in 1..=12 {
        std::fs::remove_dir_all(t.tmp.0.join(format!("src/m{i}"))).unwrap();
    }
    t.escrever("src/libs.ts", &juntos);
    t.escrever("src/app/a.ts", &imports);
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 1; nomes externos 24 → 24; imports curinga 0 → 0; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

/// Em Rust um arquivo pode ter vários módulos escritos nele, cada um com o seu `formatar`: o lugar é o módulo.
#[test]
fn em_rust_o_lugar_e_o_modulo_mesmo_com_todos_num_arquivo() {
    let usa = |base: &str| -> String {
        let usos = (1..=4).map(|i| format!("    {base}m{i}::formatar();\n    {base}m{i}::dentro::formatar();\n"));
        format!("pub fn f() {{\n{}}}\n", usos.collect::<String>())
    };
    let modulo = "pub fn formatar() {}\npub mod dentro {\n    pub fn formatar() {}\n}\n";
    let lib = "pub mod app;\npub mod m1;\npub mod m2;\npub mod m3;\npub mod m4;\n";
    let usa_antes = usa("crate::");
    let arquivos = [
        ("Cargo.toml", CRATE),
        ("src/lib.rs", lib),
        ("src/app/mod.rs", usa_antes.as_str()),
        ("src/m1/mod.rs", modulo),
        ("src/m2/mod.rs", modulo),
        ("src/m3/mod.rs", modulo),
        ("src/m4/mod.rs", modulo),
    ];
    let t = Trabalho::novo("cru-rust", 3, &arquivos, &["src/app"]);
    for i in 1..=4 {
        std::fs::remove_dir_all(t.tmp.0.join(format!("src/m{i}"))).unwrap();
    }
    t.escrever("src/lib.rs", "pub mod app;\npub mod libs;\n");
    t.escrever("src/libs/mod.rs", &(1..=4).map(|i| format!("pub mod m{i} {{\n{modulo}}}\n")).collect::<String>());
    t.escrever("src/app/mod.rs", &usa("crate::libs::"));
    assert_eq!(t.secao(), format!("src/app: pastas externas 4 → 1; nomes externos 8 → 8; imports curinga 0 → 0; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

/// Em Go o lugar é o pacote: o mesmo nome em dois pacotes são dois, usado por quantos arquivos for.
#[test]
fn em_go_o_lugar_e_o_pacote() {
    let usa = |base: &str| format!("package app\nimport (\n\t\"ex.com/app/{base}x\"\n\t\"ex.com/app/{base}y\"\n)\nfunc A() {{ x.F(); y.F() }}\n");
    let (um, outro) = (usa(""), usa("").replace("func A", "func B"));
    let arquivos = [
        ("go.mod", GO_MOD),
        ("app/a.go", um.as_str()),
        ("app/b.go", outro.as_str()),
        ("x/x.go", "package x\nfunc F() {}\n"),
        ("y/y.go", "package y\nfunc F() {}\n"),
    ];
    let t = Trabalho::novo("cru-go", 1, &arquivos, &["app"]);
    t.mover("x", "libs/x");
    t.mover("y", "libs/y");
    t.escrever("app/a.go", &usa("libs/"));
    t.escrever("app/b.go", &usa("libs/").replace("func A", "func B"));
    assert!(t.na_tela().is_empty());
    assert_eq!(t.secao(), format!("app: pastas externas 2 → 2; nomes externos 2 → 2; imports curinga 0 → 0; arquivos 2 → 2\n{NENHUMA_NOVA}"));
}

/// O que o projeto inteiro usa conta como o resto: a área virar comum, por causa das outras pastas, não muda os números.
#[test]
fn a_area_que_vira_comum_nao_muda_os_numeros() {
    let usa = |pacote: &str| format!("package {pacote}\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc A() {{ x.F(); y.F() }}\n");
    let app = usa("app");
    let arquivos = [("go.mod", GO_MOD), ("app/a.go", app.as_str()), ("x/x.go", "package x\nfunc F() {}\n"), ("y/y.go", "package y\nfunc F() {}\n")];
    let t = Trabalho::novo("cru-comum", 1, &arquivos, &["app"]);
    for p in ["p1", "p2", "p3", "p4"] {
        t.escrever(&format!("{p}/p.go"), &format!("package {p}\nimport \"ex.com/app/y\"\nfunc P() {{ y.F() }}\n"));
    }
    assert!(t.na_tela().is_empty(), "`y` virou comum");
    assert_eq!(t.secao(), format!("app: pastas externas 2 → 2; nomes externos 2 → 2; imports curinga 0 → 0; arquivos 1 → 1\n{NENHUMA_NOVA}"));
}

/// E o contrário: a área que deixa de ser comum traz à tela uma pasta em que ninguém mexeu, e os números dizem isso.
#[test]
fn a_pasta_que_aparece_sem_mudar_traz_os_mesmos_numeros() {
    let de_y = |p: &str| format!("package {p}\nimport \"ex.com/app/y\"\nfunc P() {{ y.F() }}\n");
    let (p1, p2, p3, p4) = (de_y("p1"), de_y("p2"), de_y("p3"), de_y("p4"));
    let usa = "package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc A() { x.F(); y.F() }\n";
    let outra = "package outra\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/z\"\n)\nfunc A() { x.F(); z.F() }\n";
    let arquivos = [
        ("go.mod", GO_MOD),
        ("app/a.go", usa),
        ("outra/o.go", outra),
        ("p1/p.go", p1.as_str()),
        ("p2/p.go", p2.as_str()),
        ("p3/p.go", p3.as_str()),
        ("p4/p.go", p4.as_str()),
        ("x/x.go", "package x\nfunc F() {}\n"),
        ("y/y.go", "package y\nfunc F() {}\n"),
        ("z/z.go", "package z\nfunc F() {}\n"),
    ];
    let t = Trabalho::novo("cru-deixa-de-ser-comum", 1, &arquivos, &["outra"]);
    std::fs::remove_dir_all(t.tmp.0.join("p4")).unwrap();
    assert_eq!(t.na_tela(), ["app", "outra"]);
    let novas = "Pastas que passaram a aparecer: app (acoplamento: pastas externas 2 → 2; nomes externos 2 → 2; imports curinga 0 → 0)\n";
    assert!(t.secao().ends_with(novas), "{}", t.secao());
}

/// A pasta enviada que só mudou de lugar não "deixa de existir": os números são os do lugar novo, e ele não entra nas que
/// passaram a aparecer.
#[test]
fn a_pasta_enviada_que_muda_de_lugar_e_achada() {
    let t = doze_modulos("cru-pasta-muda");
    t.escrever("src/app/b.ts", "export const b = 1;\n");
    t.mover("src/app", "src/nucleo/tela");
    t.escrever("src/nucleo/tela/a.ts", &usa_os_doze(|i| format!("../../m{i}")));
    // `b.ts` nasceu depois do envio: dos arquivos de antes havia um, e é ele que se acha.
    let secao = t.secao();
    let achada = "src/app: agora em src/nucleo/tela (1 de 1 arquivos, pelo nome e pelo tamanho): \
                  pastas externas 12 → 12; nomes externos 24 → 24; imports curinga 0 → 0; arquivos 1 → 2\n";
    assert!(secao.starts_with(achada), "{secao}");
    assert!(!secao.contains("src/nucleo/tela (acoplamento"), "{secao}");
}

/// Apagar a pasta e criar outra com um arquivo de mesmo nome não é mudar de lugar.
#[test]
fn a_pasta_apagada_nao_se_confunde_com_uma_nova() {
    let t = doze_modulos("cru-pasta-apagada");
    std::fs::remove_dir_all(t.tmp.0.join("src/app")).unwrap();
    t.escrever("src/outra/a.ts", "export const a = 1;\n");
    assert_eq!(t.secao(), format!("src/app: não existe mais\n{NENHUMA_NOVA}"));
}

/// Um import sem alvo põe a coesão em dúvida: os grupos não se contam, em vez de sumirem.
#[test]
fn grupos_em_duvida_nao_viram_zero() {
    let t = dois_grupos("cru-duvida");
    t.escrever("src/loja/envioRota.ts", "import './que-nao-existe';\n");
    let secao = t.secao();
    assert!(secao.contains("; grupos por import 2 → não avaliados\n"), "{secao}");
}

/// A conta feita na análise que reaproveita a anterior é a de uma do zero.
#[test]
fn incremental_da_o_mesmo_que_do_zero() {
    let t = doze_modulos("cru-incremental");
    let config = Config { limite: 10, ..Config::default() };
    let mut analisador = Analisador::novo(&t.tmp.0);
    // Sem as cruas, como a tela: pedi-las depois não pode responder com o que não se mediu.
    analisador.analisar(&config, |_, _| {}).unwrap();
    let do_zero = || Analisador::novo(&t.tmp.0).analisar_com_cruas(&config).unwrap().1;
    let (_, cruas) = analisador.analisar_com_cruas(&config).unwrap();
    assert_eq!(cruas["src/app"], Crua { pastas: 12, nomes: 24, curingas: 0, arquivos: 1, grupos: Some(0) });
    assert_eq!(cruas, do_zero());
    t.escrever("src/app/a.ts", "import { n1 } from '../m1';\nn1;\n");
    let (_, cruas) = analisador.analisar_com_cruas(&config).unwrap();
    assert_eq!(cruas["src/app"], Crua { pastas: 1, nomes: 1, curingas: 0, arquivos: 1, grupos: Some(0) });
    assert_eq!(cruas, do_zero());
}
