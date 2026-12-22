//! O acoplamento de cada pasta: de quantas áreas do projeto ela depende. Contar pasta a pasta acusava quem só usa o que se
//! organizou em subpastas, ou o que o projeto inteiro usa; por isso a conta é por área, e o que é comum ao projeto fica
//! fora dela.
use super::caminho::{alfabetica, ate_a_raiz, filho, sob};
use super::{Acoplamento, Area, Citacao, Dependencia, Localidade};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A parte das pastas com dependência de fora, em porcentagem, a partir da qual uma área é comum ao projeto: depender do
/// que tantas usam (design system, utilitários, ambiente) não distingue uma pasta das outras.
pub(super) const PORCENTAGEM_DO_COMUM: usize = 30;

/// Quantas pastas, no mínimo, usam uma área comum: num projeto pequeno, 30% são uma ou duas pastas, e isso não faz de
/// nada o chão do projeto.
pub(super) const MINIMO_DE_USUARIAS: usize = 5;

/// Por pasta, as pastas de fora de que ela depende, cada uma com as citações.
pub(super) type Externos<'a> = HashMap<&'a str, HashMap<&'a str, Vec<&'a Citacao>>>;

/// A área pela qual `pasta` depende de `destino`, que está fora dela: um nível abaixo do que as duas têm em comum, ou o
/// próprio destino quando ele está acima da pasta.
pub(super) fn area<'a>(pasta: &str, destino: &'a str) -> &'a str {
    // A raiz contém tudo: sempre se acha.
    match ate_a_raiz(pasta).find(|&comum| comum == destino || sob(destino, comum)) {
        Some(comum) if comum != destino => filho(destino, comum),
        _ => destino,
    }
}

/// Das áreas de que alguma pasta depende, as comuns ao projeto, cada uma com a porcentagem das pastas que a usam. Usa uma
/// área a pasta de fora dela que depende de qualquer coisa dentro dela; o total são as pastas com alguma dependência de
/// fora.
pub(super) fn comuns<'a>(externos: &Externos<'a>) -> HashMap<&'a str, usize> {
    let mut usuarias: HashMap<&str, usize> = HashMap::new();
    for (&pasta, destinos) in externos {
        let mut usadas = HashSet::new();
        for &destino in destinos.keys() {
            // Da área que contém a pasta para cima, ela não é de fora.
            for acima in ate_a_raiz(destino).take_while(|&acima| acima != pasta && !sob(pasta, acima)) {
                // Já contada: as de cima também.
                if !usadas.insert(acima) {
                    break;
                }
            }
        }
        usadas.into_iter().for_each(|usada| *usuarias.entry(usada).or_default() += 1);
    }
    let total = externos.len();
    let comum = |&n: &usize| n >= MINIMO_DE_USUARIAS && n * 100 >= PORCENTAGEM_DO_COMUM * total;
    (externos.iter())
        .flat_map(|(&pasta, destinos)| destinos.keys().map(move |&destino| area(pasta, destino)))
        .filter_map(|area| Some((area, usuarias.get(area).copied().filter(comum)? * 100 / total)))
        .collect()
}

/// O acoplamento de `pasta`, que depende das pastas de `destinos`. A localidade e a conascência são de
/// `conascencia::anexar`.
pub(super) fn medir(
    pasta: &str,
    destinos: HashMap<&str, Vec<&Citacao>>,
    comuns: &HashMap<&str, usize>,
    limite: usize,
) -> Acoplamento {
    let mut por_area: BTreeMap<&str, Vec<Dependencia>> = BTreeMap::new();
    let mut fora_da_conta = BTreeSet::new();
    for (modulo, citacoes) in destinos {
        let area = area(pasta, modulo);
        if comuns.contains_key(area) {
            fora_da_conta.insert(area);
            continue;
        }
        por_area.entry(area).or_default().push(Dependencia {
            modulo: modulo.to_string(),
            citacoes: citacoes.into_iter().cloned().collect(),
            localidade: Localidade::MesmoPacote,
            posicoes: Vec::new(),
            nomes: Vec::new(),
        });
    }
    // As mais citadas primeiro, empate pelo caminho: as pastas em cada área, e as áreas.
    let mut areas: Vec<Area> = por_area
        .into_iter()
        .map(|(caminho, mut dependencias)| {
            dependencias.sort_by(|a, b| b.citacoes.len().cmp(&a.citacoes.len()).then_with(|| alfabetica(&a.modulo, &b.modulo)));
            Area { caminho: caminho.to_string(), dependencias }
        })
        .collect();
    let citacoes = |a: &Area| a.dependencias.iter().map(|d| d.citacoes.len()).sum::<usize>();
    areas.sort_by(|a, b| citacoes(b).cmp(&citacoes(a)).then_with(|| alfabetica(&a.caminho, &b.caminho)));
    let mut comuns: Vec<String> = fora_da_conta.into_iter().map(String::from).collect();
    comuns.sort_by(|a, b| alfabetica(a, b));
    let valor = areas.len();
    Acoplamento { valor, limite, viola: valor > limite, areas, comuns }
}
