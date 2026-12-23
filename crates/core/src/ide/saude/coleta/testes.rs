//! O que se soma dos julgamentos, com julgamentos escritos à mão.
use super::super::leitores;
use super::super::medidas::Alvo;
use super::*;

fn carimbo() -> super::super::leitura::Carimbo {
    super::super::leitura::carimbo(std::path::Path::new(env!("CARGO_MANIFEST_DIR")), "Cargo.toml").unwrap()
}

/// Os três leitores são Go, Rust e TypeScript, nesta ordem.
const RUST: usize = 1;
const TS: usize = 2;

fn arquivo(rel: &str, leitor: usize) -> ComLeitor<'_> {
    (rel, carimbo(), leitor)
}

fn citacao(arquivo: &str, linha: u32) -> Citacao {
    Citacao { arquivo: arquivo.into(), linha, coluna: 1, trecho: String::new() }
}

fn sem_alvo(arquivo: &str) -> NaoResolvido {
    NaoResolvido { citacao: citacao(arquivo, 1), motivo: "?".into() }
}

/// O que saiu de uma coleta: as pastas em dúvida, em ordem, e o diagnóstico.
fn coletar(codigo: &[ComLeitor], julgados: &[Julgado], com_pacote: &[&str]) -> (Vec<String>, Diagnostico) {
    let leitores = leitores();
    let com_pacote = vec![com_pacote.iter().copied().collect::<HashSet<&str>>(); 3];
    let mut coleta = Coleta::nova(&leitores, codigo, &com_pacote, Diagnostico::default());
    coleta.arquivos(julgados);
    let mut em_duvida: Vec<String> = coleta.em_duvida.iter().map(|p| p.to_string()).collect();
    em_duvida.sort();
    (em_duvida, coleta.diagnostico)
}

#[test]
fn o_arquivo_que_nao_se_leu_poe_em_duvida_a_pasta_e_as_de_cima_menos_o_binario() {
    let codigo = [arquivo("a/b/x.rs", RUST), arquivo("c/d/y.rs", RUST), arquivo("e/z.ts", TS)];
    let pulado = |motivo| Julgado { pulado: Some(motivo), ..Julgado::default() };
    let julgados = [pulado(SkipReason::Unreadable), pulado(SkipReason::Binary), pulado(SkipReason::TooLarge)];
    let (em_duvida, d) = coletar(&codigo, &julgados, &[]);
    assert_eq!(em_duvida, ["", "a", "a/b", "e"]);
    let pulados: Vec<&str> = d.pulados.iter().map(|p| p.arquivo.as_str()).collect();
    assert_eq!(pulados, ["a/b/x.rs", "c/d/y.rs", "e/z.ts"]);
    // O teto é o do leitor, e não o da pesquisa.
    assert!(d.pulados[2].motivo.starts_with("O arquivo passa de ") && d.pulados[2].motivo.ends_with(" MiB."), "{}", d.pulados[2].motivo);
}

#[test]
fn o_import_sem_alvo_poe_as_de_cima_em_duvida_e_a_pasta_citada_de_dentro_so_ela() {
    let codigo = [arquivo("a/b/x.rs", RUST), arquivo("c/d/y.rs", RUST), arquivo("c/d/z.rs", RUST)];
    let citada = |linha| Julgado { citadas_de_dentro: vec![("c".into(), citacao("c/d/y.rs", linha))], ..Julgado::default() };
    let julgados = [Julgado { nao_resolvidos: vec![sem_alvo("a/b/x.rs")], com_erro: true, ..Julgado::default() }, citada(3), citada(9)];
    let (em_duvida, d) = coletar(&codigo, &julgados, &[]);
    assert_eq!(em_duvida, ["", "a", "a/b", "c"], "a raiz é só de `a`");
    assert_eq!(d.com_erro_de_sintaxe, ["a/b/x.rs"]);
    assert_eq!(d.nao_resolvidos, [sem_alvo("a/b/x.rs")]);
    assert_eq!(d.citadas_de_dentro, BTreeMap::from([("c".to_string(), citacao("c/d/y.rs", 3))]), "vale a primeira citação");
}

#[test]
fn as_contagens_somam_as_de_cada_arquivo() {
    let codigo = [arquivo("a/x.rs", RUST), arquivo("b/y.rs", RUST)];
    let julgado = |n| Julgado { ate_o_pacote: n, chamadas_incertas: 10 * n, curingas: 100 * n, ..Julgado::default() };
    let (em_duvida, d) = coletar(&codigo, &[julgado(1), julgado(2)], &[]);
    assert_eq!((d.ate_o_pacote, d.chamadas_incertas, d.curingas_sem_nomes), (3, 30, 300));
    assert_eq!(em_duvida, Vec::<String>::new(), "contar não é duvidar");
}

/// Quem importa o próprio pacote pelo nome não diz qual arquivo: a dúvida vai da pasta dele até a raiz do pacote, só onde há
/// código do pacote. O de um pacote aninhado não é do de fora.
#[test]
fn o_pacote_citado_de_dentro_poe_em_duvida_as_pastas_com_codigo_dele() {
    let do_pacote = |rel: &str, raiz: &str| Julgado {
        arestas: vec![Aresta { alvo: Alvo::Pacote(raiz.into()), citacao: citacao(rel, 1), de_teste: false }],
        ..Julgado::default()
    };
    let codigo = [arquivo("p/src/a/x.ts", TS), arquivo("p/y.ts", TS)];
    let (em_duvida, _) = coletar(&codigo, &[do_pacote("p/src/a/x.ts", "p"), Julgado::default()], &["p"]);
    assert_eq!(em_duvida, ["p", "p/src", "p/src/a"], "a pasta acima do pacote fica de fora");
    // `p/src` é outro pacote: o que há nele não é de `p`.
    let (em_duvida, _) = coletar(&codigo, &[do_pacote("p/src/a/x.ts", "p"), Julgado::default()], &["p", "p/src"]);
    assert_eq!(em_duvida, ["p"]);
    // Uma raiz sem manifesto não é fronteira: a dúvida vale em todas.
    let (em_duvida, _) = coletar(&codigo, &[do_pacote("p/src/a/x.ts", "p"), Julgado::default()], &["p/src"]);
    assert_eq!(em_duvida, ["p", "p/src", "p/src/a"]);
    // De fora do pacote, a citação não deixa dúvida nenhuma.
    let (em_duvida, _) = coletar(&[arquivo("q/z.ts", TS)], &[do_pacote("q/z.ts", "p")], &["p"]);
    assert_eq!(em_duvida, Vec::<String>::new());
}

#[test]
fn a_pagina_une_o_que_cita_e_so_deixa_duvida_no_que_nao_se_sabe() {
    let (leitores, com_pacote) = (leitores(), vec![HashSet::new(); 3]);
    let mut coleta = Coleta::nova(&leitores, &[], &com_pacote, Diagnostico::default());
    let paginas = [arquivo("a/i.html", TS), arquivo("b/i.html", TS), arquivo("c/i.html", TS)];
    let julgadas = [
        Julgado {
            arestas: vec![Aresta { alvo: Alvo::Arquivos(vec!["a/x.ts".into(), "a/y.ts".into()]), citacao: citacao("a/i.html", 1), de_teste: false }],
            recursos_ausentes: vec!["logo.png".into()],
            ..Julgado::default()
        },
        Julgado { nao_resolvidos: vec![sem_alvo("b/i.html")], ..Julgado::default() },
        Julgado { pulado: Some(SkipReason::Unreadable), ..Julgado::default() },
    ];
    coleta.paginas(&paginas, &julgadas);
    assert_eq!(coleta.em_duvida, HashSet::from(["", "b", "c"]));
    assert!(coleta.arestas.is_empty(), "não é dependência");
    let citados: Vec<(&str, &[&str], &[String])> = coleta.citados.iter().map(|p| (p.caminho, p.citados.as_slice(), p.ausentes)).collect();
    assert_eq!(citados[0], ("a/i.html", &["a/x.ts", "a/y.ts"][..], &["logo.png".to_string()][..]));
    assert_eq!((citados.len(), citados[1].1.len(), citados[2].1.len()), (3, 0, 0));
    let d = &coleta.diagnostico;
    assert_eq!(d.paginas_lidas, 2);
    let linhas: Vec<(&str, u32)> = d.paginas_em_duvida.iter().map(|n| (n.citacao.arquivo.as_str(), n.citacao.linha)).collect();
    assert_eq!(linhas, [("b/i.html", 1), ("c/i.html", 0)]);
}

#[test]
fn o_que_pode_citar_e_nao_se_le_poe_em_duvida_e_se_conta_por_extensao() {
    let (leitores, com_pacote) = (leitores(), vec![HashSet::new(); 3]);
    let mut coleta = Coleta::nova(&leitores, &[], &com_pacote, Diagnostico::default());
    coleta.sem_ler(vec![("a/x.mdx", "mdx".into()), ("a/b/y.vue", "vue".into()), ("a/z.vue", "vue".into())]);
    assert_eq!(coleta.em_duvida, HashSet::from(["", "a", "a/b"]));
    assert_eq!(coleta.diagnostico.citam_sem_ler, [("vue".to_string(), 2), ("mdx".to_string(), 1)]);
}
