//! Testes do acoplamento contado por área, e do que fica fora da conta por ser comum ao projeto.
use super::acoplamento::{self, Externos};
use super::caminho::pasta_de;
use super::medidas::{self, Alvo, Aresta};
use super::texto::SOBRE_A_PARTIDA;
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

/// As comuns de um grafo dado pasta a pasta, cada uma com a porcentagem e com o que diz se vale também para as pastas de
/// fora dela. As citações não contam para isso.
fn comuns<'a>(pastas: &[(&'a str, &[&'a str])]) -> BTreeMap<&'a str, (usize, bool)> {
    let externos: Externos = pastas.iter().map(|&(pasta, destinos)| (pasta, destinos.iter().map(|&d| (d, Vec::new())).collect())).collect();
    acoplamento::comuns(&externos).into_iter().map(|(area, c)| (area, (c.porcentagem, c.para_as_de_fora))).collect()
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
        comuns(&pastas).get("lib").map(|&(porcentagem, _)| porcentagem)
    };
    assert_eq!(resultado(4, 4), None, "quatro pastas não bastam, nem sendo todas");
    assert_eq!(resultado(5, 5), Some(100));
    assert_eq!(resultado(6, 20), Some(30), "trinta por cento é comum");
    assert_eq!(resultado(5, 16), Some(31));
    assert_eq!(resultado(5, 17), None, "29%");
}

#[test]
fn a_pasta_de_dentro_so_e_usuaria_da_area_pelo_que_esta_direto_nela() {
    let usam = |destino: &'static str| comuns(&["lib/a", "lib/b", "lib/c", "lib/d", "lib/e"].map(|p| (p, std::slice::from_ref(&destino))));
    // Pela pasta irmã, `lib/x` é comum; `lib`, a área, não ganha usuária.
    assert_eq!(usam("lib/x"), BTreeMap::from([("lib/x", (100, true))]));
    // Pelo que está direto em `lib`, ganha, só para as de dentro; e a raiz, que não tem pasta de fora, também.
    assert_eq!(usam("lib"), BTreeMap::from([("lib", (100, false))]));
    assert_eq!(usam(""), BTreeMap::from([("", (100, false))]));

    // Três de fora e duas de dentro: cada lado tem a sua conta.
    let de_fora_e_de_dentro = |de_dentro: &'static str| {
        let (fora, dentro) = (["lib/x"], [de_dentro]);
        let pastas: [(&str, &[&str]); 5] = [("p1", &fora), ("p2", &fora), ("p3", &fora), ("lib/a", &dentro), ("lib/b", &dentro)];
        comuns(&pastas).get("lib").copied()
    };
    assert_eq!(de_fora_e_de_dentro("lib"), Some((100, false)), "para as de dentro, as cinco; para as de fora, três");
    assert_eq!(de_fora_e_de_dentro("lib/x"), None, "três de fora não bastam");
}

#[test]
fn a_area_comum_so_contando_as_de_dentro_nao_sai_da_conta_das_de_fora() {
    // `usam` pastas de fora dependem de `lib/x`, e cinco de dentro, do que está direto em `lib`.
    let da_area = |usam: usize| {
        let (fora, dentro, outra): ([&str; 1], [&str; 1], [&str; 1]) = (["lib/x"], ["lib"], ["so"]);
        let nomes: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        let mut pastas: Vec<(&str, &[&str])> =
            nomes.iter().enumerate().map(|(i, p)| (p.as_str(), if i < usam { &fora[..] } else { &outra[..] })).collect();
        pastas.extend(["lib/a", "lib/b", "lib/c", "lib/d", "lib/e"].map(|p| (p, &dentro[..])));
        comuns(&pastas).get("lib").copied()
    };
    // Nenhuma de fora: cinco de quinze.
    assert_eq!(da_area(0), Some((33, false)));
    // Quatro de fora não bastam para as de fora: a porcentagem é a das nove.
    assert_eq!(da_area(4), Some((60, false)));
    // Cinco bastam: vale para os dois lados, e a porcentagem é a das de fora.
    assert_eq!(da_area(5), Some((33, true)));
}

/// O `caddy` em miniatura: o pacote da raiz, que quase toda pasta importa, e um módulo que usa também o vizinho.
#[test]
fn em_go_o_pacote_da_raiz_que_as_pastas_importam_e_comum() {
    let usa = "package p\nimport \"ex.com/app\"\n";
    let t = projeto(
        "raiz-comum",
        &[
            ("go.mod", GO_MOD),
            ("app.go", "package app\n"),
            ("modules/http/h.go", "package http\nimport (\n\t\"ex.com/app\"\n\t\"ex.com/app/modules/tls\"\n)\n"),
            ("modules/tls/t.go", usa),
            ("modules/log/l.go", usa),
            ("modules/events/e.go", usa),
            ("cmd/c.go", usa),
        ],
    );
    let config = Config { limite: 0, ..Config::default() };
    let r = analisar(&t.0, &config);
    assert_eq!(r.diagnostico.areas_comuns, [(String::new(), 100)]);
    assert_eq!(caminhos(&r), ["modules/http"]);
    let a = &modulo(&r, "modules/http").acoplamento;
    assert_eq!((a.valor, a.comuns.clone()), (1, vec![String::new()]));
    // No texto, a raiz vai pelo nome da pasta do projeto.
    let projeto = t.0.file_name().unwrap().to_string_lossy();
    let texto = texto_para_chat(&t.0, &config, &r.violacoes);
    assert!(texto.contains(&format!("\nComuns ao projeto, fora da conta de áreas: {projeto}\n")), "{texto}");
}

#[test]
fn a_raiz_vira_comum_e_deixa_de_ser_e_o_incremental_da_o_mesmo_que_do_zero() {
    let usa = "package p\nimport \"ex.com/app\"\n";
    let t = projeto(
        "raiz-incremental",
        &[
            ("go.mod", GO_MOD),
            ("app.go", "package app\n"),
            ("m/m.go", "package m\nimport (\n\t\"ex.com/app\"\n\t\"ex.com/app/x\"\n)\n"),
            ("x/x.go", "package x\n"),
            ("p1/p.go", usa),
            ("p2/p.go", usa),
            ("p3/p.go", usa),
        ],
    );
    let config = Config { limite: 0, ..Config::default() };
    let mut analisador = Analisador::novo(&t.0);
    // A conta de `m`, que nenhuma das mudanças toca, e as áreas comuns.
    let mut rodar = || {
        let sem_a_rodada = |mut r: Resultado| {
            r.diagnostico.arquivos_lidos = 0;
            r.diagnostico.tempos.clear();
            r
        };
        let incremental = sem_a_rodada(analisador.analisar(&config, |_, _| {}).unwrap());
        assert_eq!(incremental, sem_a_rodada(analisar(&t.0, &config)));
        (modulo(&incremental, "m").acoplamento.valor, incremental.diagnostico.areas_comuns)
    };
    let comum = vec![(String::new(), 100)];
    assert_eq!(rodar(), (2, vec![]), "quatro pastas não bastam");
    crate::testutil::write(&t.0, "p4/p.go", usa);
    assert_eq!(rodar(), (1, comum.clone()));
    // A quinta passa a usar uma subpasta: isso não é usar a raiz.
    crate::testutil::write(&t.0, "p4/p.go", "package p\nimport \"ex.com/app/x\"\n");
    assert_eq!(rodar(), (2, vec![]));
    crate::testutil::write(&t.0, "p4/p.go", usa);
    assert_eq!(rodar(), (1, comum));
    std::fs::remove_file(t.0.join("p4/p.go")).unwrap();
    assert_eq!(rodar(), (2, vec![]));
}

/// O `excalidraw` em miniatura: as pastas de dentro de `comp` dependem do que está direto nela, e `actions`, de fora, de
/// uma subpasta. `comp` é o chão das de dentro, e continua dependência de `actions`.
fn com_comum_de_dentro(tag: &str) -> crate::testutil::Tmp {
    let usa = "package p\nimport (\n\t\"ex.com/app/comp\"\n\t\"ex.com/app/x\"\n)\n";
    projeto(
        tag,
        &[
            ("go.mod", GO_MOD),
            ("comp/c.go", "package comp\n"),
            ("comp/a/a.go", usa),
            ("comp/b/b.go", usa),
            ("comp/c/c.go", usa),
            ("comp/d/d.go", usa),
            ("comp/e/e.go", usa),
            ("comp/sub/s.go", "package sub\n"),
            ("actions/a.go", "package actions\nimport \"ex.com/app/comp/sub\"\n"),
            ("x/x.go", "package x\n"),
        ],
    )
}

#[test]
fn a_dependencia_verdadeira_de_quem_esta_fora_continua_na_conta() {
    let t = com_comum_de_dentro("comum-de-dentro");
    let config = Config { limite: 0, ..Config::default() };
    let r = analisar(&t.0, &config);
    // São sete pastas, contando a própria `comp`, pelo que as de dentro dela importam. `x`, de que seis de fora dele
    // dependem, é comum para todo mundo; `comp`, só para as de dentro.
    assert_eq!(r.diagnostico.areas_comuns, [("comp".to_string(), 85), ("x".to_string(), 85)]);
    assert_eq!(caminhos(&r), ["actions"]);
    let a = &modulo(&r, "actions").acoplamento;
    assert_eq!((a.valor, a.areas[0].caminho.as_str(), a.comuns.len()), (1, "comp", 0));
    assert!(r.diagnostico.texto().contains("\n  comp  (usada por 85% das pastas)\n"), "{}", r.diagnostico.texto());
}

#[test]
fn a_area_comum_de_um_lado_passa_ao_outro_e_o_incremental_da_o_mesmo_que_do_zero() {
    let t = com_comum_de_dentro("comum-de-dentro-incremental");
    let config = Config { limite: 0, ..Config::default() };
    let mut analisador = Analisador::novo(&t.0);
    let mut rodar = || {
        let sem_a_rodada = |mut r: Resultado| {
            r.diagnostico.arquivos_lidos = 0;
            r.diagnostico.tempos.clear();
            r
        };
        let incremental = sem_a_rodada(analisador.analisar(&config, |_, _| {}).unwrap());
        assert_eq!(incremental, sem_a_rodada(analisar(&t.0, &config)));
        let de_actions = incremental.violacoes.iter().find(|m| m.caminho == "actions").map_or(0, |m| m.acoplamento.valor);
        (de_actions, incremental.diagnostico.areas_comuns.iter().any(|(area, _)| area == "comp"))
    };
    let usa = "package p\nimport \"ex.com/app/comp/sub\"\n";
    assert_eq!(rodar(), (1, true));
    // Com `actions`, são cinco de fora.
    for p in ["p1", "p2", "p3", "p4"] {
        crate::testutil::write(&t.0, &format!("{p}/p.go"), usa);
    }
    assert_eq!(rodar(), (0, true));
    std::fs::remove_file(t.0.join("p4/p.go")).unwrap();
    assert_eq!(rodar(), (1, true));
    // Sem o que está direto em `comp` entre as de dentro, ela deixa de ser comum para elas.
    for p in ["a", "b", "c", "d", "e"] {
        crate::testutil::write(&t.0, &format!("comp/{p}/{p}.go"), "package p\nimport \"ex.com/app/x\"\n");
    }
    assert_eq!(rodar(), (1, false));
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

/// Os que mais se importam: sem eles quase nada chega a comum. Os dois últimos estão direto numa pasta que tem outras
/// dentro, a raiz e `a`: é neles que a de dentro conta como usuária.
const POPULARES: [&str; 5] = ["ui/i/1.f", "ui/j/1.f", "lib/k/1.f", "r.f", "a/1.f"];

/// A pasta da regra escrita de novo, por componentes do caminho.
fn area_direta(pasta: &str, destino: &str) -> String {
    let partes = |c: &str| c.split('/').filter(|p| !p.is_empty()).map(String::from).collect::<Vec<_>>();
    let (de, para) = (partes(pasta), partes(destino));
    let comum = de.iter().zip(&para).take_while(|(a, b)| a == b).count();
    para[..(comum + 1).min(para.len())].join("/")
}

fn dentro(caminho: &str, pasta: &str) -> bool {
    pasta.is_empty() || caminho == pasta || caminho.starts_with(&format!("{pasta}/"))
}

#[test]
fn por_area_a_conta_so_diminui_e_e_a_da_regra_escrita_do_jeito_mais_direto() {
    let mut s = Sorteio(0xa7ea);
    let (mut com_comum, mut agrupou, mut diminuiu, mut por_dentro, mut raiz_comum, mut so_de_dentro) = (0, 0, 0, 0, 0, 0);
    for caso in 0..3_000 {
        let pares: Vec<(&str, &str)> = (0..1 + s.ate(50))
            .map(|_| {
                let de = POOL[s.ate(POOL.len())];
                let para = if s.ate(3) == 0 { POPULARES[s.ate(POPULARES.len())] } else { POOL[s.ate(POOL.len())] };
                (de, para)
            })
            .filter(|(de, para)| de != para)
            .collect();

        // Sem área nem comum: as pastas de fora de cada uma.
        let mut por_pasta: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for &(de, para) in &pares {
            let mut pasta = pasta_de(de);
            while !pasta.is_empty() && !dentro(para, pasta) {
                por_pasta.entry(pasta).or_default().insert(pasta_de(para));
                pasta = pasta_de(pasta);
            }
        }
        // As de fora da área usam qualquer coisa de dentro dela; as de dentro, o que está direto nela.
        let de_fora = |area: &str| {
            por_pasta.iter().filter(|(pasta, destinos)| !dentro(pasta, area) && destinos.iter().any(|d| dentro(d, area))).count()
        };
        let de_dentro = |area: &str| por_pasta.iter().filter(|(pasta, destinos)| dentro(pasta, area) && destinos.contains(area)).count();
        let basta = |n: usize| n >= 5 && n * 10 >= por_pasta.len() * 3;
        // A regra anterior à raiz comum: só as de fora contam, para todo mundo.
        let comum_so_pelas_de_fora = |area: &str| basta(de_fora(area));
        let comum = |pasta: &str, area: &str| {
            comum_so_pelas_de_fora(area) || (dentro(pasta, area) && basta(de_fora(area) + de_dentro(area)))
        };

        let arestas: Vec<Aresta> = pares
            .iter()
            .map(|&(de, para)| {
                let citacao = Citacao { arquivo: de.into(), linha: 1, coluna: 1, trecho: String::new() };
                Aresta { alvo: Alvo::Arquivos(vec![para.into()]), citacao, de_teste: false }
            })
            .collect();
        let refs: Vec<&Aresta> = arestas.iter().collect();
        let mut diagnostico = Diagnostico::default();
        let modulos = medidas::violacoes(&medidas::grafo(&POOL, &POOL, &Default::default(), &refs, &[], &[], &Default::default()), &[], Some(0), &mut diagnostico).0;

        let mut todas_as_comuns = BTreeMap::new();
        for (&pasta, destinos) in &por_pasta {
            let (mut contam, mut fora): (BTreeMap<String, BTreeSet<&str>>, BTreeSet<String>) = Default::default();
            for &destino in destinos {
                let area = area_direta(pasta, destino);
                if comum(pasta, &area) {
                    let usuarias = if comum_so_pelas_de_fora(&area) { de_fora(&area) } else { de_fora(&area) + de_dentro(&area) };
                    todas_as_comuns.insert(area.clone(), usuarias * 100 / por_pasta.len());
                    fora.insert(area);
                } else {
                    contam.entry(area).or_default().insert(destino);
                }
            }
            // O número nunca passa do que seria sem nenhuma área comum.
            let todas: BTreeSet<String> = destinos.iter().map(|d| area_direta(pasta, d)).collect();
            assert!(contam.len() <= todas.len(), "caso {caso}, `{pasta}`: {contam:?} > {todas:?}");
            // E, contra a regra anterior, só se perde uma área que contém a pasta: de quem está fora dela, a conta é a mesma.
            let antes: BTreeSet<String> = todas.iter().filter(|area| !comum_so_pelas_de_fora(area)).cloned().collect();
            let agora: BTreeSet<String> = contam.keys().cloned().collect();
            assert!(agora.is_subset(&antes), "caso {caso}, `{pasta}`: {agora:?} fora de {antes:?}");
            assert!(antes.difference(&agora).all(|area| dentro(pasta, area)), "caso {caso}, `{pasta}`: {antes:?} -> {agora:?}");
            if !destinos.iter().any(|d| dentro(pasta, d)) {
                assert_eq!(agora, antes, "caso {caso}, `{pasta}`");
            }
            por_dentro += usize::from(agora.len() < antes.len());
            raiz_comum += usize::from(fora.contains(""));
            so_de_dentro += usize::from(contam.keys().any(|area| !dentro(pasta, area) && basta(de_fora(area) + de_dentro(area))));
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
    // O sorteio passa muitas vezes pelos efeitos da regra, inclusive o de uma área comum só de um lado: contada por quem
    // está fora e fora da conta de quem está dentro.
    let contagens = [com_comum, agrupou, diminuiu, por_dentro, raiz_comum, so_de_dentro];
    assert!(contagens.iter().all(|&n| n > 1000), "{contagens:?}");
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
                Partida: pastas externas 5; nomes externos 5; imports curinga 0; arquivos 4\n\
                Acoplamento eferente (Ce): 3 áreas.\n\
                - ui:\n\
                \x20 - ui/a (mesmo pacote): m.go:3, sub/s.go:3\n\
                \x20   Nome, grau 1: a\n\
                \x20 - ui/b (mesmo pacote): m.go:4\n\
                \x20   Nome, grau 1: b\n\
                - x (mesmo pacote): m.go:6\n\
                \x20 Nome, grau 1: x\n\
                - y (mesmo pacote): sub/s.go:5\n\
                \x20 Nome, grau 1: y\n\
                Comuns ao projeto, fora da conta de áreas: comum\n";
    // Em `m/sub`, o que `m` detalha só se cita; a área de dentro de `m` é só dela.
    let de_sub = "m/sub\n\
                  Partida: pastas externas 5; nomes externos 5; imports curinga 0; arquivos 1\n\
                  Acoplamento eferente (Ce): 3 áreas.\n\
                  Ligações detalhadas em m: ui/a, y (2)\n\
                  - m/irmao:\n\
                  \x20 - m/irmao/i1 (mesmo pacote): s.go:6\n\
                  \x20   Nome, grau 1: i1\n\
                  \x20 - m/irmao/i2 (mesmo pacote): s.go:7\n\
                  \x20   Nome, grau 1: i2\n\
                  Comuns ao projeto, fora da conta de áreas: comum\n";
    let texto = texto_para_chat(&t.0, &config, &r.violacoes);
    let esperado = format!("Saúde do código: medidas de 2 módulos. São números, não problemas apontados.\n{SOBRE_A_PARTIDA}\n{de_m}\n{de_sub}");
    assert_eq!(texto, esperado);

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

/// O aplicativo, de que nenhum outro pacote depende, usa todas as partes: é o papel dele, e não aparece. A biblioteca que
/// faz o mesmo aparece, porque o que muda nela chega a quem a usa.
#[test]
fn a_pasta_que_monta_o_projeto_nao_aparece_pelas_areas() {
    let partes = ["a", "b", "c", "d", "e", "f"];
    let pacote = |nome: &str, usa: &[&str]| {
        let usa: String = usa.iter().map(|d| format!("{d} = {{ path = \"../{d}\" }}\n")).collect();
        format!("[package]\nname = \"{nome}\"\n[dependencies]\n{usa}")
    };
    let usa_todas: String = partes.iter().map(|p| format!("use {p}::F;\n")).collect();
    let mut arquivos = vec![("Cargo.toml".to_string(), "[workspace]\nmembers = [\"crates/*\"]\n".to_string())];
    for parte in partes {
        arquivos.push((format!("crates/{parte}/Cargo.toml"), pacote(parte, &[])));
        arquivos.push((format!("crates/{parte}/src/lib.rs"), "pub struct F;\n".to_string()));
    }
    // Pastas comuns, para haver com o que comparar.
    for i in 0..6 {
        arquivos.push((format!("crates/n{i}/Cargo.toml"), pacote(&format!("n{i}"), &["a"])));
        arquivos.push((format!("crates/n{i}/src/lib.rs"), "use a::F;\n".to_string()));
    }
    arquivos.push(("crates/app/Cargo.toml".to_string(), pacote("app", &partes)));
    arquivos.push(("crates/app/src/main.rs".to_string(), usa_todas.clone()));
    arquivos.push(("crates/nucleo/Cargo.toml".to_string(), pacote("nucleo", &partes)));
    arquivos.push(("crates/nucleo/src/lib.rs".to_string(), usa_todas + "pub struct N;\n"));
    arquivos.push(("crates/usa/Cargo.toml".to_string(), pacote("usa", &["nucleo"])));
    arquivos.push(("crates/usa/src/lib.rs".to_string(), "use nucleo::N;\n".to_string()));
    let arquivos: Vec<(&str, &str)> = arquivos.iter().map(|(c, t)| (c.as_str(), t.as_str())).collect();
    let t = projeto("monta", &arquivos);

    let r = Analisador::novo(&t.0).analisar_calibrado(&[], |_, _| {}).unwrap();
    assert_eq!(caminhos(&r), ["crates/nucleo", "crates/nucleo/src"]);
    let montam: Vec<&str> = r.diagnostico.montam.iter().map(|(pasta, _)| pasta.as_str()).collect();
    assert_eq!(montam, ["crates/app", "crates/app/src"], "o diagnóstico diz o que ficou de fora");
    // Com um limite pedido, aparece tudo o que passa dele.
    let r = analisar(&t.0, &Config { limite: 4, ..Config::default() });
    assert_eq!(caminhos(&r), ["crates/app", "crates/app/src", "crates/nucleo", "crates/nucleo/src"]);
}

/// Cada dependência de `caminho`, com a linha da primeira citação.
fn citadas(r: &Resultado, caminho: &str) -> Vec<(String, u32)> {
    let dependencias = modulo(r, caminho).acoplamento.areas.iter().flat_map(|a| &a.dependencias);
    let mut citadas: Vec<(String, u32)> = dependencias.map(|d| (d.modulo.clone(), d.citacoes[0].linha)).collect();
    citadas.sort();
    citadas
}

#[test]
fn o_que_so_os_testes_usam_nao_e_dependencia_da_pasta() {
    let t = projeto(
        "so-nos-testes",
        &[
            ("Cargo.toml", "[package]\nname = \"p\"\n"),
            ("src/lib.rs", "mod usa;\nmod a;\nmod b;\nmod c;\nmod d;\nmod e;\n"),
            // `b` só se usa sob `cfg(test)`. `c`, nos testes e depois fora deles: vale a citação de fora.
            (
                "src/usa/mod.rs",
                "use crate::a::A;\n#[cfg(test)]\nmod t {\n    use crate::b::B;\n    use crate::c::C;\n}\nuse crate::c::C;\n#[cfg(test)]\nmod provas;\n",
            ),
            // `d` só no arquivo que um `mod` de teste declara, e `e` só no que é de teste pelo nome.
            ("src/usa/provas.rs", "use crate::d::D;\n"),
            ("src/usa/tests.rs", "use crate::e::E;\n"),
            ("src/a/mod.rs", "pub struct A;\n"),
            ("src/b/mod.rs", "pub struct B;\n"),
            ("src/c/mod.rs", "pub struct C;\n"),
            ("src/d/mod.rs", "pub struct D;\n"),
            ("src/e/mod.rs", "pub struct E;\n"),
        ],
    );
    let com = |arquivo: &str, texto: &str| {
        crate::testutil::write(&t.0, arquivo, texto);
        analisar(&t.0, &Config { limite: 0, ..Config::default() })
    };
    let r = com("src/a/mod.rs", "pub struct A;\n");
    assert_eq!(citadas(&r, "src/usa"), [("src/a".to_string(), 1), ("src/c".to_string(), 7)]);
    assert_eq!(r.diagnostico.so_nos_testes, 2, "`b` e `d`: ninguém declara o `tests.rs`");

    // O módulo deixa de ser só dos testes: o arquivo dele, que não mudou, passa a contar.
    let r = com("src/usa/mod.rs", "use crate::a::A;\nmod provas;\n#[cfg(test)]\nmod tests;\n");
    assert_eq!(citadas(&r, "src/usa"), [("src/a".to_string(), 1), ("src/d".to_string(), 1)]);
}

#[test]
fn em_go_e_ts_o_teste_se_ve_pelo_nome() {
    let t = projeto(
        "so-nos-testes-nome",
        &[
            ("go.mod", GO_MOD),
            ("usa/usa.go", "package usa\nimport _ \"ex.com/app/a\"\n"),
            ("usa/usa_test.go", "package usa\nimport (\n\t_ \"ex.com/app/a\"\n\t_ \"ex.com/app/b\"\n)\n"),
            ("a/a.go", "package a\n"),
            ("b/b.go", "package b\n"),
            ("web/tela/t.ts", "import '../x/x';\n"),
            ("web/tela/t.test.ts", "import '../y/y';\nimport './t';\n"),
            ("web/x/x.ts", "export {};\n"),
            ("web/y/y.ts", "export {};\n"),
        ],
    );
    let config = Config { limite: 0, ..Config::default() };
    let r = analisar(&t.0, &config);
    assert_eq!(caminhos(&r), ["usa", "web/tela"]);
    assert_eq!(citadas(&r, "usa"), [("a".to_string(), 2)]);
    assert_eq!(citadas(&r, "web/tela"), [("web/x".to_string(), 1)]);
    // A partida segue com tudo: levar uma dependência para os testes não pode parecer trabalho feito.
    let texto = texto_para_chat(&t.0, &config, &r.violacoes);
    assert_eq!(texto.matches("Partida: pastas externas 2;").count(), 2, "{texto}");
}
