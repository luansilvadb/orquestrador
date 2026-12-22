//! Testes do acoplamento contado por área, e do que fica fora da conta por ser comum ao projeto.
use super::acoplamento::{self, Externos};
use super::caminho::pasta_de;
use super::medidas::{self, Alvo, Aresta};
use super::testes::{analisar, caminhos, modulo};
use super::testes_conascencia::{projeto, GO_MOD};
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn a_area_e_um_nivel_abaixo_do_que_as_duas_tem_em_comum() {
    for (destino, area) in [
        ("src/ui/icones", "src/ui"),
        ("src/ui/botoes", "src/ui"),
        ("src/telas/perfil/foto", "src/telas/perfil"),
        // O nome de uma pasta não é prefixo do de outra.
        ("src/telas/login2/x", "src/telas/login2"),
        ("lib/a/b", "lib"),
        // Acima da pasta, a área é o próprio destino.
        ("src/telas", "src/telas"),
        ("src", "src"),
        ("", ""),
    ] {
        assert_eq!(acoplamento::area("src/telas/login", destino), area, "{destino}");
    }
}

/// As comuns de um grafo dado pasta a pasta. As citações não contam para isso.
fn comuns<'a>(pastas: &[(&'a str, &[&'a str])]) -> BTreeMap<&'a str, usize> {
    let externos: Externos = pastas.iter().map(|&(pasta, destinos)| (pasta, destinos.iter().map(|&d| (d, Vec::new())).collect())).collect();
    acoplamento::comuns(&externos).into_iter().collect()
}

#[test]
fn comum_e_o_que_trinta_por_cento_das_pastas_e_no_minimo_cinco_usam() {
    let nomes: Vec<String> = (0..30).map(|i| format!("p{i:02}")).collect();
    // `usam` pastas dependem de `lib`, por duas pastas de dentro dela, e as outras, cada uma, de uma pasta só sua.
    let resultado = |usam: usize, total: usize| {
        let pastas: Vec<(&str, Vec<&str>)> = nomes[..total]
            .iter()
            .enumerate()
            .map(|(i, p)| (p.as_str(), if i < usam { vec!["lib/a", "lib/b"] } else { vec![p.as_str()] }))
            .map(|(p, destinos)| (p, if destinos == [p] { vec!["so"] } else { destinos }))
            .collect();
        let pastas: Vec<(&str, &[&str])> = pastas.iter().map(|(p, d)| (*p, d.as_slice())).collect();
        comuns(&pastas).get("lib").copied()
    };
    assert_eq!(resultado(4, 4), None, "quatro pastas não bastam, nem sendo todas");
    assert_eq!(resultado(5, 5), Some(100));
    assert_eq!(resultado(6, 20), Some(30), "trinta por cento é comum");
    assert_eq!(resultado(5, 16), Some(31));
    assert_eq!(resultado(5, 17), None, "29%");
}

#[test]
fn a_pasta_de_dentro_da_area_nao_e_usuaria_dela() {
    let dentro: [(&str, &[&str]); 5] =
        [("lib/a", &["lib/x"]), ("lib/b", &["lib/x"]), ("lib/c", &["lib/x"]), ("lib/d", &["lib/x"]), ("lib/e", &["lib/x"])];
    // Entre si, `lib/x` é comum; `lib`, a área, não tem ninguém de fora usando.
    assert_eq!(comuns(&dentro), BTreeMap::from([("lib/x", 100)]));
}

/// Um sorteio de 64 bits (xorshift), com a semente fixa de cada teste.
struct Sorteio(u64);

impl Sorteio {
    fn ate(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const POOL: [&str; 20] = [
    "r.f", "a/1.f", "a/x/1.f", "a/x/y/1.f", "a/z/1.f", "b/1.f", "b/p/1.f", "b/p/q/1.f", "c/m/1.f", "c/n/1.f", "d/e/1.f", "e/1.f",
    "f/g/1.f", "f/h/1.f", "ui/1.f", "ui/i/1.f", "ui/j/1.f", "lib/1.f", "lib/k/1.f", "lib/k/l/1.f",
];

/// Os que mais se importam: sem eles quase nada chega a comum.
const POPULARES: [&str; 3] = ["ui/i/1.f", "ui/j/1.f", "lib/k/1.f"];

/// A pasta da regra escrita de novo, por componentes do caminho.
fn area_direta(pasta: &str, destino: &str) -> String {
    let partes = |c: &str| c.split('/').filter(|p| !p.is_empty()).map(String::from).collect::<Vec<_>>();
    let (de, para) = (partes(pasta), partes(destino));
    let comum = de.iter().zip(&para).take_while(|(a, b)| a == b).count();
    para[..(comum + 1).min(para.len())].join("/")
}

fn dentro(caminho: &str, pasta: &str) -> bool {
    caminho == pasta || caminho.starts_with(&format!("{pasta}/"))
}

#[test]
fn por_area_a_conta_so_diminui_e_e_a_da_regra_escrita_do_jeito_mais_direto() {
    let mut s = Sorteio(0xa7ea);
    let (mut com_comum, mut agrupou, mut diminuiu) = (0, 0, 0);
    for caso in 0..3_000 {
        let pares: Vec<(&str, &str)> = (0..1 + s.ate(50))
            .map(|_| {
                let de = POOL[s.ate(POOL.len())];
                let para = if s.ate(3) == 0 { POPULARES[s.ate(POPULARES.len())] } else { POOL[s.ate(POOL.len())] };
                (de, para)
            })
            .filter(|(de, para)| de != para)
            .collect();

        // Hoje, sem área nem comum: as pastas de fora de cada uma.
        let mut hoje: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for &(de, para) in &pares {
            let mut pasta = pasta_de(de);
            while !pasta.is_empty() && !dentro(para, pasta) {
                hoje.entry(pasta).or_default().insert(pasta_de(para));
                pasta = pasta_de(pasta);
            }
        }
        let usuarias = |area: &str| {
            let de_fora = hoje.iter().filter(|(pasta, _)| !dentro(pasta, area));
            de_fora.filter(|(_, destinos)| destinos.iter().any(|d| dentro(d, area))).count()
        };
        let comum = |area: &str| !area.is_empty() && usuarias(area) >= 5 && usuarias(area) * 10 >= hoje.len() * 3;

        let arestas: Vec<Aresta> = pares
            .iter()
            .map(|&(de, para)| {
                let citacao = Citacao { arquivo: de.into(), linha: 1, coluna: 1, trecho: String::new() };
                Aresta { alvo: Alvo::Arquivos(vec![para.into()]), citacao }
            })
            .collect();
        let refs: Vec<&Aresta> = arestas.iter().collect();
        let mut diagnostico = Diagnostico::default();
        let modulos = medidas::violacoes(&POOL, &POOL, &refs, &[], &[], &Default::default(), 0, &mut diagnostico);

        let mut todas_as_comuns = BTreeMap::new();
        for (&pasta, destinos) in &hoje {
            let (mut contam, mut fora): (BTreeMap<String, BTreeSet<&str>>, BTreeSet<String>) = Default::default();
            for &destino in destinos {
                let area = area_direta(pasta, destino);
                if comum(&area) {
                    todas_as_comuns.insert(area.clone(), usuarias(&area) * 100 / hoje.len());
                    fora.insert(area);
                } else {
                    contam.entry(area).or_default().insert(destino);
                }
            }
            let Some(m) = modulos.iter().find(|m| m.caminho == pasta) else {
                assert!(contam.is_empty(), "caso {caso}: falta `{pasta}`, com {contam:?}");
                continue;
            };
            let a = &m.acoplamento;
            let achadas: BTreeMap<String, BTreeSet<&str>> = (a.areas.iter())
                .map(|area| (area.caminho.clone(), area.dependencias.iter().map(|d| d.modulo.as_str()).collect()))
                .collect();
            assert_eq!(achadas, contam, "caso {caso}, `{pasta}`: {pares:?}");
            assert_eq!((a.valor, a.viola), (contam.len(), !contam.is_empty()), "caso {caso}, `{pasta}`");
            assert_eq!(a.comuns.iter().cloned().collect::<BTreeSet<_>>(), fora, "caso {caso}, `{pasta}`");
            assert!(a.valor <= destinos.len(), "caso {caso}, `{pasta}`: {} > {}", a.valor, destinos.len());
            com_comum += usize::from(!fora.is_empty());
            agrupou += usize::from(contam.values().any(|d| d.len() > 1));
            diminuiu += usize::from(a.valor < destinos.len());
        }
        let diagnosticadas: BTreeMap<String, usize> = diagnostico.areas_comuns.into_iter().collect();
        assert_eq!(diagnosticadas, todas_as_comuns, "caso {caso}: {pares:?}");
    }
    // O sorteio passa pelos dois efeitos da regra, muitas vezes.
    assert!(com_comum > 1000 && agrupou > 1000 && diminuiu > 1000, "{com_comum}, {agrupou}, {diminuiu}");
}

/// `m` usa duas pastas de `ui`, `x`, o `comum` que cinco outras usam e, por `m/sub`, `y` e duas pastas de `m/irmao`.
fn com_areas(tag: &str) -> crate::testutil::Tmp {
    let usa_o_comum = "package p\nimport \"ex.com/app/comum/c1\"\n";
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            ("m/m.go", "package m\nimport (\n\t\"ex.com/app/ui/a\"\n\t\"ex.com/app/ui/b\"\n\t\"ex.com/app/comum/c1\"\n\t\"ex.com/app/x\"\n)\n"),
            (
                "m/sub/s.go",
                "package sub\nimport (\n\t\"ex.com/app/ui/a\"\n\t\"ex.com/app/comum/c1\"\n\t\"ex.com/app/y\"\n\t\"ex.com/app/m/irmao/i1\"\n\t\
                 \"ex.com/app/m/irmao/i2\"\n)\n",
            ),
            ("m/irmao/i1/i.go", "package i1\n"),
            ("m/irmao/i2/i.go", "package i2\n"),
            ("p1/p.go", usa_o_comum),
            ("p2/p.go", usa_o_comum),
            ("p3/p.go", usa_o_comum),
            ("p4/p.go", usa_o_comum),
            ("comum/c1/c.go", "package c1\n"),
            ("ui/a/a.go", "package a\n"),
            ("ui/b/b.go", "package b\n"),
            ("x/x.go", "package x\n"),
            ("y/y.go", "package y\n"),
        ],
    )
}

#[test]
fn no_texto_uma_linha_por_area_com_as_pastas_dela_e_as_comuns_no_fim() {
    let t = com_areas("acoplamento-texto");
    let config = Config { limite: 1, ..Config::default() };
    let r = analisar(&t.0, &config);
    assert_eq!(caminhos(&r), ["m", "m/sub"]);
    let a = &modulo(&r, "m").acoplamento;
    assert_eq!((a.valor, a.comuns.clone()), (3, vec!["comum".to_string()]));

    let de_m = "m\n\
                Partida: módulos externos 3; nomes externos 4; arquivos 4\n\
                Acoplamento eferente (Ce): 3 módulos externos, limite 1.\n\
                - ui:\n\
                \x20 - ui/a (mesmo pacote): m.go:3, sub/s.go:3\n\
                \x20   Nome, grau 1: a\n\
                \x20 - ui/b (mesmo pacote): m.go:4\n\
                \x20   Nome, grau 1: b\n\
                - x (mesmo pacote): m.go:6\n\
                \x20 Nome, grau 1: x\n\
                - y (mesmo pacote): sub/s.go:5\n\
                \x20 Nome, grau 1: y\n\
                Comuns ao projeto, fora da conta: comum\n";
    // Em `m/sub`, o que `m` detalha só se cita; a área de dentro de `m` é só dela.
    let de_sub = "m/sub\n\
                  Partida: módulos externos 3; nomes externos 4; arquivos 1\n\
                  Acoplamento eferente (Ce): 3 módulos externos, limite 1.\n\
                  Ligações detalhadas em m: ui/a, y (2)\n\
                  - m/irmao:\n\
                  \x20 - m/irmao/i1 (mesmo pacote): s.go:6\n\
                  \x20   Nome, grau 1: i1\n\
                  \x20 - m/irmao/i2 (mesmo pacote): s.go:7\n\
                  \x20   Nome, grau 1: i2\n\
                  Comuns ao projeto, fora da conta: comum\n";
    let texto = texto_para_chat(&t.0, &config, &r.violacoes);
    let esperado = format!("Saúde do código: 2 módulos com violação.\n\n{de_m}\n{de_sub}\nCritério");
    assert!(texto.starts_with(&esperado), "{texto}");

    // Sozinha, a área de uma pasta só, mais funda que ela, também diz as duas.
    let sozinha = texto_para_chat(&t.0, &config, [modulo(&r, "m/sub")]);
    assert!(sozinha.contains("\n- ui:\n  - ui/a (mesmo pacote): s.go:3\n    Nome, grau 1: a\n"), "{sozinha}");
}

#[test]
fn o_diagnostico_diz_as_comuns_e_a_conascencia_delas_fica_fora_das_violacoes() {
    let t = com_areas("acoplamento-diagnostico");
    let r = analisar(&t.0, &Config { limite: 1, ..Config::default() });
    assert_eq!(r.diagnostico.areas_comuns, [("comum".to_string(), 100)]);
    let texto = r.diagnostico.texto();
    assert!(texto.contains("\nÁreas comuns ao projeto, fora da conta do acoplamento: 1\n  comum  (usada por 100% das pastas)\n"), "{texto}");
    // Treze pares de Nome no projeto; os seis que não aparecem são os de `comum`.
    assert_eq!(r.diagnostico.conascencia_de_nome, Contagem { total: 13, fora_das_violacoes: 6 });
}

#[test]
fn a_partida_conta_areas_e_o_numero_cai_quando_uma_vira_comum() {
    let t = com_areas("acoplamento-partida");
    let config = Config { limite: 1, ..Config::default() };
    let acompanhamento = Acompanhamento::novo(&t.0);
    let (_, registrar) = acompanhamento.preparar(&config, &analisar(&t.0, &config).violacoes).unwrap();
    registrar(&acompanhamento);
    // Três pastas novas passam a usar `y`; `m` não muda.
    for p in ["p5", "p6", "p7"] {
        crate::testutil::write(&t.0, &format!("{p}/p.go"), "package p\nimport \"ex.com/app/y\"\n");
    }
    let texto = acompanhamento.comparar().unwrap();
    let esperado = "m: módulos externos 3 → 2; nomes externos 4 → 3; arquivos 4 → 4\n\
                    m/sub: módulos externos 3 → 2; nomes externos 4 → 3; arquivos 1 → 1\n\
                    Violações novas: nenhuma\n";
    assert_eq!(texto, esperado);
}
