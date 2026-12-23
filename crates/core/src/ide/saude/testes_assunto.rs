//! O assunto dos grupos de coesão (`assunto`): as regras pelo motor inteiro, os nove casos reais em miniatura e grafos e
//! nomes aleatórios.
use super::medidas::{self, Alvo, Aresta, MINIMO_DE_ITENS};
use super::testes::{analisar, caminhos, modulo, nomes};
use super::testes_coesao::Sorteio;
use super::{texto_para_chat, Citacao, Coesao, Config, Diagnostico, Resultado};
use crate::testutil::{write, Tmp};
use std::collections::{BTreeSet, HashSet};



/// Um projeto com a pasta `m` de uma linha por item, `item: alvo alvo`, em que a subpasta termina em "/".
fn projeto(tag: &str, itens: &str) -> Tmp {
    let tmp = Tmp::new("orq-saude-assunto", tag);
    for linha in itens.lines().filter(|l| !l.is_empty()) {
        let (item, alvos) = linha.split_once(':').unwrap_or((linha, ""));
        let (arquivo, ate_m) = match item.strip_suffix('/') {
            Some(pasta) => (format!("m/{pasta}/index.ts"), "../"),
            None => (format!("m/{item}"), "./"),
        };
        let import = |alvo: &str| {
            let sem = alvo.strip_suffix('/').or_else(|| alvo.strip_suffix(".tsx")).or_else(|| alvo.strip_suffix(".ts"));
            format!("import '{ate_m}{}';\n", sem.unwrap_or(alvo))
        };
        write(&tmp.0, &arquivo, alvos.split_whitespace().map(import).collect::<String>());
    }
    tmp
}

/// A análise do projeto de `itens`, sem nada em dúvida.
fn medir(tag: &str, itens: &str) -> Resultado {
    let r = analisar(&projeto(tag, itens).0, &Config::default());
    let d = &r.diagnostico;
    assert_eq!((&d.coesao_nao_avaliada, &d.nao_resolvidos), (&Vec::new(), &Vec::new()), "{tag}");
    r
}

/// As pastas que o nome deixou de acusar: (pelo nome em comum, por grupo sem marca).
fn caladas(r: &Resultado) -> (Vec<&str>, Vec<&str>) {
    (textos(&r.diagnostico.caladas_pelo_nome), textos(&r.diagnostico.caladas_sem_marca))
}

fn textos(pastas: &[String]) -> Vec<&str> {
    pastas.iter().map(String::as_str).collect()
}

const PEDIDOS: &str = "pedido.ts: pedidoItem.ts pedidoTotal.ts\npedidoItem.ts\npedidoTotal.ts\n";
const USUARIOS: &str = "usuario.ts: usuarioPerfil.ts usuarioSessao.ts\nusuarioPerfil.ts\nusuarioSessao.ts\n";
/// Um grupo que se importa e não tem nome em comum.
const AVULSOS: &str = "data.ts: moeda.ts texto.ts\nmoeda.ts\ntexto.ts\n";

#[test]
fn o_nome_em_comum_junta_o_que_os_imports_separam() {
    // O envio cita o pedido num nome só: são dois assuntos.
    let envio = "envio.ts: envioPedido.ts envioRota.ts\nenvioPedido.ts\nenvioRota.ts\n";
    let r = medir("um-nome", &format!("{PEDIDOS}{envio}"));
    assert_eq!(caminhos(&r), ["m"]);
    assert_eq!(modulo(&r, "m").coesao.marcas, [["envio"], ["pedido"]]);
    assert_eq!(caladas(&r), (vec![], vec![]));
    // Em dois, é o mesmo assunto.
    let envio = "envio.ts: envioPedido.ts envioPedidos2.ts\nenvioPedido.ts\nenvioPedidos2.ts\n";
    let r = medir("dois-nomes", &format!("{PEDIDOS}{envio}"));
    assert!(r.violacoes.is_empty());
    assert_eq!(caladas(&r), (vec!["m"], vec![]));
    let texto = r.diagnostico.texto();
    let linhas = "Pastas com grupos não mostrados, por nome em comum: 1\n  m\nPastas com grupos não mostrados, por grupo sem marca: 0\n";
    assert!(texto.contains(linhas), "{texto}");
}

#[test]
fn o_grupo_sem_nome_em_comum_nao_conta_e_vai_para_os_isolados() {
    let r = medir("um-com-marca", &format!("{PEDIDOS}{AVULSOS}"));
    assert!(r.violacoes.is_empty());
    assert_eq!(caladas(&r), (vec![], vec!["m"]));
    let texto = r.diagnostico.texto();
    let linhas = "Pastas com grupos não mostrados, por nome em comum: 0\nPastas com grupos não mostrados, por grupo sem marca: 1\n  m\n";
    assert!(texto.contains(linhas), "{texto}");

    let tmp = projeto("dois-com-marca", &format!("{PEDIDOS}{AVULSOS}{USUARIOS}"));
    let r = analisar(&tmp.0, &Config::default());
    let c = &modulo(&r, "m").coesao;
    assert_eq!((caminhos(&r), c.valor, caladas(&r)), (vec!["m"], 2, (vec![], vec![])));
    assert_eq!(nomes(&c.isolados), ["m/data.ts", "m/moeda.ts", "m/texto.ts"]);
    // O número e o texto falam dos mesmos dois grupos; a partida conta também o sem marca, que os imports formam.
    let texto = texto_para_chat(&tmp.0, &Config::default(), &r.violacoes);
    assert!(texto.contains("; arquivos 9; grupos por import 3\n"), "{texto}");
    let grupos = "Coesão (LCOM4): 2 componentes.\n\
                  - pedido: pedidoItem.ts, pedido.ts, pedidoTotal.ts\n\
                  - usuario: usuarioPerfil.ts, usuario.ts, usuarioSessao.ts\n";
    assert!(texto.ends_with(grupos), "{texto}");
}

#[test]
fn so_o_nome_dos_itens_que_contam_marca_o_grupo() {
    // Os testes e o estilo têm nome em comum; o código, não: o grupo segue sem marca.
    let acompanhados = "data.ts: moeda.ts texto.ts cupomTema.css\nmoeda.ts\ntexto.ts\ncupomTema.css\n\
                        cupomData.test.ts: data.ts\ncupomMoeda.test.ts: data.ts\ncupomTexto.test.ts: data.ts\n";
    let r = medir("nome-do-teste", &format!("{PEDIDOS}{acompanhados}"));
    assert!(r.violacoes.is_empty());
    assert_eq!(caladas(&r), (vec![], vec!["m"]));
}

#[test]
fn a_subpasta_entra_com_o_nome_dela() {
    let itens = "cupom/\nvale.ts: cupom/ cupomValor.ts\ncupomValor.ts\n";
    let r = medir("subpasta", &format!("{PEDIDOS}{itens}"));
    assert_eq!(modulo(&r, "m").coesao.marcas, [["cupom"], ["pedido"]]);
}

#[test]
fn o_texto_traz_ate_tres_marcas_da_mais_frequente_a_menos() {
    let envios = "envioRotaPrazoTaxa.ts: taxaPrazoRotaEnvio.ts envio.ts\ntaxaPrazoRotaEnvio.ts\nenvio.ts\n";
    let tmp = projeto("tres-marcas", &format!("{PEDIDOS}{envios}"));
    let r = analisar(&tmp.0, &Config::default());
    assert_eq!(modulo(&r, "m").coesao.marcas, [vec!["envio", "prazo", "rota", "taxa"], vec!["pedido"]]);
    let texto = texto_para_chat(&tmp.0, &Config::default(), &r.violacoes);
    assert!(texto.contains("\n- envio, prazo, rota: envio.ts, envioRotaPrazoTaxa.ts, taxaPrazoRotaEnvio.ts\n"), "{texto}");
}

#[test]
fn a_pagina_nunca_cria_um_assunto() {
    // Dois grupos sem marca; juntos, `cupom` estaria em um terço deles.
    let dois = "data.ts: moeda.ts cupomXa.ts\nmoeda.ts\ncupomXa.ts\n\
                texto.ts: hora.ts cupomXb.ts\nhora.ts\ncupomXb.ts\n";
    let tudo = format!("{PEDIDOS}{dois}");
    let sem = medir("sem-pagina", &tudo);
    assert_eq!((sem.violacoes.len(), caladas(&sem)), (0, (vec![], vec!["m"])));
    let tmp = projeto("com-pagina", &tudo);
    write(&tmp.0, "um.html", "<script src=\"m/data.ts\"></script><script src=\"m/texto.ts\"></script>\n");
    let com = analisar(&tmp.0, &Config::default());
    assert_eq!((com.diagnostico.paginas_lidas, com.violacoes.len(), caladas(&com)), (1, 0, (vec![], vec!["m"])));
}

#[test]
fn renomear_um_arquivo_muda_o_assunto_como_numa_analise_do_zero() {
    let tmp = projeto("renomear", &format!("{PEDIDOS}{AVULSOS}"));
    let mut analisador = super::Analisador::novo(&tmp.0);
    let mut rodar = || {
        let r = analisador.analisar(&Config::default(), |_, _| {}).unwrap();
        let do_zero = analisar(&tmp.0, &Config::default());
        assert_eq!(r.violacoes, do_zero.violacoes);
        assert_eq!(caladas(&r), caladas(&do_zero));
        let marcas = r.violacoes.first().map_or(Vec::new(), |m| m.coesao.marcas.clone());
        (marcas, r.diagnostico.caladas_sem_marca.len())
    };
    assert_eq!(rodar(), (vec![], 1));
    // Com dois nomes em `cupom`, os avulsos ganham assunto; quem os importa muda junto.
    let renomear = |de: &str, para: &str| std::fs::rename(tmp.0.join(de), tmp.0.join(para)).unwrap();
    renomear("m/moeda.ts", "m/cupomMoeda.ts");
    renomear("m/texto.ts", "m/cupomTexto.ts");
    write(&tmp.0, "m/data.ts", "import './cupomMoeda';\nimport './cupomTexto';\n");
    assert_eq!(rodar(), (vec![vec!["cupom".to_string()], vec!["pedido".to_string()]], 0));
    renomear("m/cupomTexto.ts", "m/texto.ts");
    write(&tmp.0, "m/data.ts", "import './cupomMoeda';\nimport './texto';\n");
    assert_eq!(rodar(), (vec![], 1));
}

/// Os nove casos que a regra só dos imports acusava em sete projetos: só os nomes e os imports entre eles. Só o primeiro é
/// problema de verdade.
#[test]
fn dos_nove_casos_reais_so_o_dos_relatorios_e_acusado() {
    let r = medir("reports-reports", REPORTS_REPORTS);
    assert_eq!(caminhos(&r), ["m"]);
    let marcas: [&[&str]; 2] = [&["forecast", "balance", "series"], &["card", "report"]];
    assert_eq!(modulo(&r, "m").coesao.marcas, marcas);

    // (o caso, os itens, se é o nome em comum que o cala)
    for (tag, itens, pelo_nome) in [
        ("banksync", BANKSYNC, true),
        ("schedules", SCHEDULES, true),
        ("mobile", MOBILE, true),
        ("mobile-budget", MOBILE_BUDGET, true),
        ("goals-editor", GOALS_EDITOR, true),
        ("hooks", HOOKS, false),
        ("loot-core-shared", LOOT_CORE_SHARED, false),
        ("web-pages", WEB_PAGES, false),
    ] {
        let r = medir(tag, itens);
        assert!(r.violacoes.is_empty(), "{tag}: {:?}", r.violacoes);
        let esperado = if pelo_nome { (vec!["m"], vec![]) } else { (vec![], vec!["m"]) };
        assert_eq!(caladas(&r), esperado, "{tag}");
    }
}

// Grafos e nomes aleatórios, contra a regra escrita de novo e do jeito mais direto.

/// As formas que um nome pode ter, cada uma com a palavra que a regra tem de tirar dela; vazia, nenhuma.
const VOCABULARIO: [(&str, &str); 12] = [
    ("pedido", "pedido"), ("pedidos", "pedido"), ("frete", "frete"), ("cupom", "cupom"), ("perfil", "perfil"),
    ("category", "category"), ("categories", "category"), ("sessão", "sessao"), ("use", ""), ("index", ""), ("id", ""),
    ("types", ""),
];

/// Os arquivos de `m`, cada um com as palavras dele, e quem importa quem.
struct Caso {
    arquivos: Vec<(String, BTreeSet<&'static str>)>,
    arestas: Vec<(usize, usize)>,
}

fn sortear(s: &mut Sorteio) -> Caso {
    let temas = 1 + s.ate(3);
    let arquivos: Vec<(String, BTreeSet<&'static str>)> = (0..3 + s.ate(18))
        .map(|i| {
            // Cada bairro puxa para um tema, para haver marcas; o resto é do vocabulário todo.
            let do_tema = VOCABULARIO[[0, 2, 3][i % temas]];
            let escolhidas: Vec<(&str, &str)> = (0..1 + s.ate(3))
                .map(|k| if k == 0 && s.ate(3) > 0 { do_tema } else { VOCABULARIO[s.ate(VOCABULARIO.len())] })
                .collect();
            let emendar = |(k, forma): (usize, &str)| {
                let mut letras = forma.chars();
                match letras.next() {
                    Some(inicial) if k > 0 => inicial.to_uppercase().chain(letras).collect(),
                    _ => forma.to_string(),
                }
            };
            let nome: String = escolhidas.iter().map(|e| e.0).enumerate().map(emendar).collect();
            // O número separa os arquivos sem acrescentar palavra.
            let palavras = escolhidas.iter().map(|e| e.1).filter(|p| !p.is_empty()).collect();
            (format!("m/{nome}{i}.ts"), palavras)
        })
        .collect();
    let bairros = 2 + s.ate(3);
    let arestas = (0..s.ate(24))
        .map(|_| {
            let bairro: Vec<usize> = (s.ate(bairros.min(arquivos.len()))..arquivos.len()).step_by(bairros).collect();
            (bairro[s.ate(bairro.len())], bairro[s.ate(bairro.len())])
        })
        .filter(|(de, para)| de != para)
        .collect();
    Caso { arquivos, arestas }
}

/// Junta os conjuntos que `mesmo` disser, até não haver o que juntar.
pub(super) fn fechar<T: Clone>(mut conjuntos: Vec<Vec<T>>, mesmo: impl Fn(&[T], &[T]) -> bool) -> Vec<Vec<T>> {
    loop {
        let par = (0..conjuntos.len())
            .flat_map(|a| (0..a).map(move |b| (a, b)))
            .find(|&(a, b)| mesmo(&conjuntos[a], &conjuntos[b]) || mesmo(&conjuntos[b], &conjuntos[a]));
        let Some((a, b)) = par else { return conjuntos };
        let dele = conjuntos.remove(a);
        conjuntos[b].extend(dele);
    }
}

/// Os arquivos e as marcas de um grupo.
type Grupo<'a> = (BTreeSet<&'a str>, BTreeSet<&'a str>);

/// O que a regra tem de achar: os grupos com marca; e quantos grupos os imports dão e quantos sobram depois do nome.
fn referencia(caso: &Caso) -> (Vec<Grupo<'_>>, usize, usize) {
    let participam: BTreeSet<usize> = caso.arestas.iter().flat_map(|&(a, b)| [a, b]).collect();
    let ligados = |a: &[usize], b: &[usize]| caso.arestas.iter().any(|(de, para)| a.contains(de) && b.contains(para));
    let grupos: Vec<Vec<usize>> = fechar(participam.into_iter().map(|i| vec![i]).collect(), ligados)
        .into_iter()
        .filter(|g| g.len() >= MINIMO_DE_ITENS)
        .collect();
    let quantos = |grupo: &[usize], palavra: &str| grupo.iter().filter(|&&i| caso.arquivos[i].1.contains(palavra)).count();
    let marcas = |grupo: &[usize]| -> BTreeSet<&str> {
        let palavras = grupo.iter().flat_map(|&i| caso.arquivos[i].1.iter().copied());
        palavras.filter(|p| quantos(grupo, p) >= 2 && quantos(grupo, p) * 3 >= grupo.len()).collect()
    };
    let havia = grupos.len();
    // Compara-se grupo dos imports com grupo dos imports, numa passada: o que se junta não vira um terceiro a comparar.
    let junta = |a: &[usize], b: &[usize]| marcas(a).iter().any(|m| quantos(b, m) >= 2);
    let classes = fechar(grupos.into_iter().map(|g| vec![g]).collect(), |a: &[Vec<usize>], b: &[Vec<usize>]| {
        a.iter().any(|x| b.iter().any(|y| junta(x, y)))
    });
    let unidos = classes.len();
    let com_marca = classes
        .into_iter()
        .map(|classe| {
            let arquivos = classe.concat().iter().map(|&i| caso.arquivos[i].0.as_str()).collect();
            (arquivos, classe.iter().flat_map(|g| marcas(g)).collect::<BTreeSet<&str>>())
        })
        .filter(|(_, marcas)| !marcas.is_empty())
        .collect();
    (com_marca, havia, unidos)
}

/// A coesão de `m`, quando viola, e o diagnóstico, pela porta do módulo.
fn medidas_de(arquivos: &[&str], arestas: &[(&str, &str)]) -> (Option<Coesao>, Diagnostico) {
    let arestas: Vec<Aresta> = arestas
        .iter()
        .map(|&(de, para)| {
            let citacao = Citacao { arquivo: de.into(), linha: 1, coluna: 1, trecho: String::new() };
            Aresta { alvo: Alvo::Arquivos(vec![para.into()]), citacao, de_teste: false }
        })
        .collect();
    let refs: Vec<&Aresta> = arestas.iter().collect();
    let mut d = Diagnostico::default();
    let modulos = medidas::violacoes(&medidas::grafo(arquivos, arquivos, &HashSet::new(), &refs, &[], &[], &HashSet::new()), &[], Some(10), &mut d).0;
    (modulos.into_iter().find(|m| m.caminho == "m").map(|m| m.coesao), d)
}

#[test]
fn em_grafos_e_nomes_aleatorios_so_tira_grupos_e_nao_depende_da_ordem() {
    let mut s = Sorteio(0xa55);
    // Acusadas, caladas pelo nome e caladas sem marca.
    let mut vistos = [0usize; 3];
    for caso_n in 0..20_000 {
        let caso = sortear(&mut s);
        let mut arquivos: Vec<&str> = caso.arquivos.iter().map(|a| a.0.as_str()).collect();
        let mut arestas: Vec<(&str, &str)> = caso.arestas.iter().map(|&(a, b)| (arquivos[a], arquivos[b])).collect();
        arquivos.sort();
        let (coesao, d) = medidas_de(&arquivos, &arestas);
        let (esperados, havia, unidos) = referencia(&caso);
        assert!(esperados.len() <= havia, "caso {caso_n}");
        assert_eq!(coesao.is_some(), esperados.len() > 1, "caso {caso_n}: {esperados:?}");
        let calada = havia > 1 && esperados.len() < 2;
        assert_eq!(
            (d.caladas_pelo_nome.len(), d.caladas_sem_marca.len()),
            (usize::from(calada && unidos < 2), usize::from(calada && unidos >= 2)),
            "caso {caso_n}: {havia} grupos, {unidos} unidos, {esperados:?}"
        );
        if let Some(c) = &coesao {
            let achados: BTreeSet<BTreeSet<&str>> = c.componentes.iter().map(|g| g.iter().map(|i| i.caminho.as_str()).collect()).collect();
            assert_eq!(achados, esperados.iter().map(|g| g.0.clone()).collect(), "caso {caso_n}");
            for (grupo, marcas) in c.componentes.iter().zip(&c.marcas) {
                let dele: BTreeSet<&str> = grupo.iter().map(|i| i.caminho.as_str()).collect();
                let (_, esperadas) = esperados.iter().find(|g| g.0 == dele).expect("grupo");
                // A marca vem na forma que o nome tem.
                let palavra = |forma: &str| VOCABULARIO.iter().find(|v| v.0.replace('ã', "a") == forma).expect("forma").1;
                let achadas: Vec<&str> = marcas.iter().map(|m| palavra(m)).collect();
                assert_eq!(achadas.iter().copied().collect::<BTreeSet<_>>(), *esperadas, "caso {caso_n}: {dele:?}");
                let em = |p: &str| caso.arquivos.iter().filter(|a| dele.contains(a.0.as_str()) && a.1.contains(p)).count();
                assert!(achadas.windows(2).all(|w| em(w[0]) >= em(w[1])), "caso {caso_n}: {marcas:?}");
            }
        }
        // A mesma coisa com tudo ao contrário e rodado.
        arquivos.reverse();
        let meio = arestas.len() / 2;
        arestas.rotate_left(meio);
        arestas.reverse();
        let (outra, outro) = medidas_de(&arquivos, &arestas);
        assert_eq!((&outra, &outro.caladas_pelo_nome, &outro.caladas_sem_marca), (&coesao, &d.caladas_pelo_nome, &d.caladas_sem_marca), "caso {caso_n}");
        vistos[0] += usize::from(coesao.is_some());
        vistos[1] += d.caladas_pelo_nome.len();
        vistos[2] += d.caladas_sem_marca.len();
    }
    // O sorteio passa bastante pelos três.
    assert!(vistos.iter().all(|&n| n > 500), "{vistos:?}");
}

// Os nove casos: os itens dos grupos que os imports formam e os imports entre eles (`actual` e `gogs`).

/// `components/banksync`.
const BANKSYNC: &str = "
bankSyncUtils.ts
AccountRow.tsx
AccountsHeader.tsx
AccountsList.tsx: AccountRow.tsx
AutomaticSyncSettings.test.tsx: AutomaticSyncSettings.tsx
AutomaticSyncSettings.tsx: bankSyncInterval.ts
bankSyncInterval.test.ts: bankSyncInterval.ts
bankSyncInterval.ts
bankSyncUtils.test.ts: bankSyncUtils.ts
BuiltInProviders.tsx: useBuiltInBankSyncProviders.ts
index.tsx: AccountsHeader.tsx AccountsList.tsx AutomaticSyncSettings.tsx BuiltInProviders.tsx bankSyncUtils.ts useBuiltInBankSyncProviders.ts
useBuiltInBankSyncProviders.test.ts: useBuiltInBankSyncProviders.ts
useBuiltInBankSyncProviders.ts: bankSyncUtils.ts
EditSyncAccount.tsx: BankSyncCheckboxOptions.tsx FieldMapping.tsx useBankSyncAccountSettings.ts
BankSyncCheckboxOptions.tsx
FieldMapping.tsx: EditSyncAccount.tsx
useBankSyncAccountSettings.ts: EditSyncAccount.tsx
";

/// `components/budget/goals/editor`.
const GOALS_EDITOR: &str = "
fieldLayout.ts
AmountAdjustment.tsx
BySaveAutomation.tsx: fieldLayout.ts
FixedAutomation.tsx: fieldLayout.ts
HistoricalAutomation.tsx: AmountAdjustment.tsx fieldLayout.ts
LimitAutomation.tsx: fieldLayout.ts
PercentageAutomation.tsx: fieldLayout.ts
ScheduleAutomation.tsx: AmountAdjustment.tsx fieldLayout.ts
AmountAdjustmentSummary.tsx
HistoricalAutomationReadOnly.tsx: AmountAdjustmentSummary.tsx
ScheduleAutomationReadOnly.tsx: AmountAdjustmentSummary.tsx
";

/// `components/mobile`.
const MOBILE: &str = "
transactions/: FloatingActionBar.tsx MobileBackButton.tsx MobileForms.tsx PullToRefresh.tsx utils.ts
accounts/: MobileBackButton.tsx MobileNavTabs.tsx PullToRefresh.tsx transactions/
banksync/: MobileBackButton.tsx MobileNavTabs.tsx
budget/: MobileBackButton.tsx MobileNavTabs.tsx MobileSheet.tsx MobileSheetMenuRows.tsx MobileSheetNotes.tsx MobileSheetRow.tsx MobileSheetSection.tsx PullToRefresh.tsx transactions/
payees/: ActionableGridListItem.tsx MobileBackButton.tsx MobileForms.tsx MobileNavTabs.tsx utils.ts
rules/: ActionableGridListItem.tsx MobileBackButton.tsx MobileNavTabs.tsx utils.ts
schedules/: ActionableGridListItem.tsx MobileBackButton.tsx MobileNavTabs.tsx
tags/: ActionableGridListItem.tsx MobileBackButton.tsx MobileForms.tsx MobileNavTabs.tsx utils.ts
ActionableGridListItem.test.tsx: ActionableGridListItem.tsx
ActionableGridListItem.tsx
FloatingActionBar.tsx
MobileBackButton.tsx
MobileForms.test.tsx: MobileForms.tsx
MobileForms.tsx
MobileNavTabs.test.tsx: MobileNavTabs.tsx
MobileNavTabs.tsx
MobileSheet.tsx
MobileSheetMenuRows.tsx: MobileSheetRow.tsx
MobileSheetNotes.tsx
MobileSheetRow.tsx
MobileSheetSection.tsx
PullToRefresh.test.tsx: PullToRefresh.tsx
PullToRefresh.tsx
utils.ts
MobileSheetActions.tsx
MobileSheetCategoryPicker.tsx: MobileSheetPickerField.tsx
MobileSheetConfirm.tsx: MobileSheetActions.tsx
MobileSheetDeleteConfirm.tsx: MobileSheetCategoryPicker.tsx MobileSheetConfirm.tsx
MobileSheetPickerField.tsx
";

/// `components/mobile/budget`.
const MOBILE_BUDGET: &str = "
BudgetTable.tsx: ExpenseGroupList.tsx IncomeGroup.tsx
BalanceCell.tsx: BudgetTable.tsx
BudgetCell.tsx: BudgetTable.tsx
BudgetPage.tsx: BudgetTable.tsx
ExpenseCategoryList.tsx: ExpenseCategoryListItem.tsx
ExpenseCategoryListItem.test.tsx: BudgetCell.tsx ExpenseCategoryListItem.tsx SpentCell.tsx
ExpenseCategoryListItem.tsx: BalanceCell.tsx BudgetCell.tsx BudgetTable.tsx SpentCell.tsx
ExpenseGroupList.tsx: ExpenseGroupListItem.tsx
ExpenseGroupListItem.tsx: BudgetTable.tsx ExpenseCategoryList.tsx GroupBudgetCell.tsx
GroupBudgetCell.tsx
IncomeCategoryList.tsx: IncomeCategoryListItem.tsx
IncomeCategoryListItem.tsx: BalanceCell.tsx BudgetCell.tsx BudgetTable.tsx
IncomeGroup.tsx: BudgetTable.tsx GroupBudgetCell.tsx IncomeCategoryList.tsx
SpentCell.tsx: BudgetTable.tsx
CategoryTransactions.tsx
CategoryPage.tsx: CategoryTransactions.tsx UncategorizedTransactions.tsx
UncategorizedTransactions.tsx
";

/// `components/reports/reports`.
const REPORTS_REPORTS: &str = "
balanceForecastSeries.ts: balanceForecastChartData.ts
BalanceForecast.tsx: BalanceForecastContributors.tsx ForecastSeriesEditor.tsx ForecastSeriesKey.tsx ForecastSeriesSummary.tsx ForecastSeriesTooltip.tsx balanceForecastChartData.ts balanceForecastRange.ts balanceForecastSeries.ts
BalanceForecastCard.tsx: ForecastSeriesKey.tsx ForecastSeriesSummary.tsx ForecastSeriesTooltip.tsx balanceForecastChartData.ts balanceForecastRange.ts balanceForecastSeries.ts
balanceForecastChartData.test.ts: balanceForecastChartData.ts
balanceForecastChartData.ts
BalanceForecastContributors.tsx: ForecastAmount.tsx ForecastContributorsTable.tsx
balanceForecastRange.test.ts: balanceForecastChartData.ts balanceForecastRange.ts
balanceForecastRange.ts
balanceForecastSeries.test.ts: balanceForecastSeries.ts
ForecastAmount.tsx
ForecastContributorsTable.tsx: ForecastAmount.tsx
ForecastSeriesEditor.tsx: ForecastSeriesKey.tsx balanceForecastSeries.ts
ForecastSeriesKey.tsx
ForecastSeriesSummary.tsx: ForecastSeriesKey.tsx balanceForecastSeries.ts
ForecastSeriesTooltip.tsx: ForecastSeriesKey.tsx balanceForecastSeries.ts
CustomReportListCards.tsx: GetCardData.tsx MissingReportCard.tsx
CustomReportListCards.test.tsx: CustomReportListCards.tsx GetCardData.tsx
GetCardData.tsx
MissingReportCard.tsx
";

/// `components/schedules`.
const SCHEDULES: &str = "
scheduleSort.ts
DiscoverSchedules.tsx: SchedulesTable.tsx
index.tsx: SchedulesTable.tsx
ScheduleLink.tsx: SchedulesTable.tsx
scheduleSort.test.ts: scheduleSort.ts
ScheduleSortHeader.tsx: scheduleSort.ts
SchedulesTable.tsx: ScheduleSortHeader.tsx StatusBadge.tsx scheduleSort.ts
StatusBadge.tsx
CustomUpcomingLength.tsx
schedule-edit-utils.ts: ScheduleEditForm.tsx
ScheduleCalculatorAmountInput.tsx
ScheduleEditForm.tsx: CustomUpcomingLength.tsx ScheduleCalculatorAmountInput.tsx
ScheduleEditModal.tsx: ScheduleEditForm.tsx schedule-edit-utils.ts
UpcomingLength.tsx: CustomUpcomingLength.tsx
";

/// `hooks`.
const HOOKS: &str = "
useSyncedPref.ts
useAccountBalances.ts: useSpreadsheet.tsx
useAccountPreviewTransactions.test.ts: useAccountPreviewTransactions.ts
useAccountPreviewTransactions.ts: useAccounts.ts usePayees.ts usePreviewTransactions.ts useSheetValue.ts useSyncedPref.ts useTransactions.ts
useAccounts.ts
useAkahuStatus.ts: useSyncServerStatus.ts
useAppLockStatus.test.ts: useAppLockStatus.ts useFeatureFlag.ts useOnVisible.ts
useAppLockStatus.ts: useFeatureFlag.ts useOnVisible.ts
useAutomaticBankSync.test.ts: useAccounts.ts useAutomaticBankSync.ts useLocalPref.ts useSyncServerStatus.ts useSyncedPref.ts
useAutomaticBankSync.ts: useAccounts.ts useLocalPref.ts useSyncServerStatus.ts useSyncedPref.ts
useCachedSchedules.tsx: useSchedules.ts
useCategories.ts
useCategory.ts
useCategoryPreviewTransactions.ts: useCategory.ts useCategoryScheduleGoalTemplates.ts usePreviewTransactions.ts useSheetValue.ts
useCategoryScheduleGoalTemplateIndicator.ts: useCategoryScheduleGoalTemplates.ts useLocale.ts useSyncedPref.ts
useCategoryScheduleGoalTemplates.ts: useCachedSchedules.tsx useFeatureFlag.ts useSchedules.ts
useCurrentAccess.ts: useMetadataPref.ts
useDateFormat.ts: useSyncedPref.ts
useDisplayPayee.tsx: useAccounts.ts usePayees.ts useTransactions.ts
useEnableBankingStatus.ts: useSyncServerStatus.ts
useEncryptionKeyNeedsUpgrade.ts: useMetadataPref.ts
useFeatureFlag.ts: useSyncedPref.ts
useFormat.test.ts: useFormat.ts useSyncedPref.ts
useFormat.ts: useSyncedPref.ts
useFormulaExecution.test.ts: useFormulaExecution.ts
useFormulaExecution.ts: useGlobalPref.ts useLocale.ts
useGlobalPref.ts
useGoCardlessStatus.ts: useSyncServerStatus.ts
useIsTestEnv.ts
useLocale.ts: useGlobalPref.ts
useLocalPref.ts: useMetadataPref.ts
useLocationPermission.ts: useOnVisible.ts
useMetadataPref.ts
useMetaThemeColor.test.ts: useMetaThemeColor.ts
useMetaThemeColor.ts: useGlobalPref.ts
useMobileAppUrlOpen.test.ts: useMobileAppUrlOpen.ts
useMobileAppUrlOpen.ts: useNavigate.ts
useNavigate.ts
useNewsFeed.test.ts: useGlobalPref.ts useNewsFeed.ts
useNewsFeed.ts: useGlobalPref.ts
useNewsNotification.test.tsx: useGlobalPref.ts useNewsNotification.ts
useNewsNotification.ts: useGlobalPref.ts useNavigate.ts useNewsFeed.ts
useOnVisible.test.ts: useOnVisible.ts
useOnVisible.ts
useOverspentCategories.ts: useCategories.ts useSpreadsheet.tsx useSyncedPref.ts
usePayees.ts
usePluggyAiStatus.ts: useSyncServerStatus.ts
usePreviewTransactions.test.ts: usePreviewTransactions.ts
usePreviewTransactions.ts: useCachedSchedules.tsx useSyncedPref.ts useTransactions.ts
usePrivacyMode.ts: useSyncedPref.ts
useReducedMotion.ts: useIsTestEnv.ts
useSchedules.test.ts: useSchedules.ts useSyncedPref.ts
useSchedules.ts: useSyncedPref.ts
useSheetName.tsx
useSheetValue.ts: useSheetName.tsx useSpreadsheet.tsx
useSidebarMenu.test.tsx: useIsTestEnv.ts useNavigate.ts useSidebarMenu.ts useSyncServerStatus.ts
useSidebarMenu.ts: useIsTestEnv.ts useSyncServerStatus.ts useSyncedPref.ts
useSimpleFinStatus.ts: useSyncServerStatus.ts
useSpreadsheet.test.tsx: useSheetValue.ts useSpreadsheet.tsx
useSpreadsheet.tsx
useSyncServerStatus.ts
useSyncStatus.ts: useMetadataPref.ts
useTagCSS.ts: useTags.ts
useTags.ts: useSyncedPref.ts
useTemplateMigration.test.ts: useFeatureFlag.ts useLocalPref.ts useTemplateMigration.ts
useTemplateMigration.ts: useFeatureFlag.ts useLocalPref.ts
useTransactions.test.ts: useTransactions.ts
useTransactions.ts
useTransactionsSearch.ts: useFormat.ts
useTransactionTableColumns.ts: useSyncedPref.ts
useRefEventListener.ts
useContextMenu.test.ts: useContextMenu.ts useRefEventListener.ts
useContextMenu.ts: useRefEventListener.ts
useCursorPosition.ts: useRefEventListener.ts
useInputRefValue.ts: useRefEventListener.ts
useRefEventListener.test.ts: useRefEventListener.ts
useQuery.ts
useNotes.ts: useQuery.ts
useTransactionFilters.ts: useQuery.ts
";

/// `packages/loot-core/src/shared`.
const LOOT_CORE_SHARED: &str = "
months.ts: memoize.ts platform.ts
forecast-contributors.test.ts: forecast-contributors.ts
forecast-contributors.ts: months.ts
memoize.ts
months.test.ts: months.ts
platform.electron.ts: platform.ts
platform.ts
query.test.ts: query.ts
query.ts
schedules.test.ts: months.ts schedules.ts
schedules.ts: months.ts query.ts
tags.test.ts: tags.ts
tags.ts: query.ts
templates.test.ts: templates.ts
templates.ts: months.ts
util.ts: currencies.ts
formulas/: currencies.ts util.ts
arithmetic.test.ts: arithmetic.ts util.ts
arithmetic.ts: util.ts
currencies.test.ts: currencies.ts
currencies.ts: util.ts
transactions.test.ts: transactions.ts
transactions.ts: util.ts
util.test.ts: util.ts
";

/// `web/src/pages`.
const WEB_PAGES: &str = "
user/: org/
org/: user/
repo/: user/
Webhooks.tsx: org/ repo/
NotFound.tsx
admin/: NotFound.tsx ServerError.tsx
ServerError.tsx
";
