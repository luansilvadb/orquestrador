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
        self.acompanhamento.comparar().unwrap()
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
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 12; nomes externos 24 → 24; arquivos 1 → 1\n{NENHUMA_NOVA}"));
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
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 1; nomes externos 24 → 24; arquivos 1 → 1\n{NENHUMA_NOVA}"));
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
        format!("src/loja: pastas externas 0 → 0; nomes externos 0 → 0; arquivos 6 → 6; grupos por import 2 → 2\n{NENHUMA_NOVA}")
    );
}

#[test]
fn linha_4_um_arquivo_com_o_nome_do_outro_ate_o_primeiro_ponto() {
    let t = dois_grupos("cru-linha-4");
    t.mover("src/loja/envio.ts", "src/loja/pedido.envio.ts");
    assert!(t.na_tela().is_empty(), "`pedido.ts` e `pedido.envio.ts` contam como um item");
    assert_eq!(
        t.secao(),
        format!("src/loja: pastas externas 0 → 0; nomes externos 0 → 0; arquivos 6 → 6; grupos por import 2 → 2\n{NENHUMA_NOVA}")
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
        format!("src/loja: pastas externas 0 → 0; nomes externos 0 → 0; arquivos 6 → 6; grupos por import 2 → 0\n{NENHUMA_NOVA}")
    );
}

// ---------------------------------------------------------------- o que mais ela promete

/// O outro lado das linhas 1 e 2: largar metade dos módulos tira os nomes deles.
#[test]
fn desfazer_a_dependencia_diminui_os_nomes() {
    let t = doze_modulos("cru-desfaz");
    let metade: String = usa_os_doze(|i| format!("../m{i}")).lines().enumerate().filter(|(k, _)| k % 12 < 6).map(|(_, l)| format!("{l}\n")).collect();
    t.escrever("src/app/a.ts", &metade);
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 6; nomes externos 24 → 12; arquivos 1 → 1\n{NENHUMA_NOVA}"));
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
    assert_eq!(t.secao(), format!("src/app: pastas externas 12 → 1; nomes externos 24 → 24; arquivos 1 → 1\n{NENHUMA_NOVA}"));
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
    assert_eq!(t.secao(), format!("src/app: pastas externas 4 → 1; nomes externos 8 → 8; arquivos 1 → 1\n{NENHUMA_NOVA}"));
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
    assert_eq!(t.secao(), format!("app: pastas externas 2 → 2; nomes externos 2 → 2; arquivos 2 → 2\n{NENHUMA_NOVA}"));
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
    assert_eq!(t.secao(), format!("app: pastas externas 2 → 2; nomes externos 2 → 2; arquivos 1 → 1\n{NENHUMA_NOVA}"));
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
    let novas = "Pastas que passaram a aparecer: app (acoplamento: pastas externas 2 → 2; nomes externos 2 → 2)\n";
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
                  pastas externas 12 → 12; nomes externos 24 → 24; arquivos 1 → 2\n";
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
    assert_eq!(cruas["src/app"], Crua { pastas: 12, nomes: 24, arquivos: 1, grupos: Some(0) });
    assert_eq!(cruas, do_zero());
    t.escrever("src/app/a.ts", "import { n1 } from '../m1';\nn1;\n");
    let (_, cruas) = analisador.analisar_com_cruas(&config).unwrap();
    assert_eq!(cruas["src/app"], Crua { pastas: 1, nomes: 1, arquivos: 1, grupos: Some(0) });
    assert_eq!(cruas, do_zero());
}
