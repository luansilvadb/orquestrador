//! O acoplamento de cada pasta: de quantas áreas do projeto ela depende. Contar pasta a pasta acusava quem só usa o que se
//! organizou em subpastas, ou o que o projeto inteiro usa; por isso a conta é por área, e o que é comum ao projeto fica
//! fora dela. O comum se decide para cada lado da área: quem está dentro dela e quem está fora.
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

/// Uma área comum às pastas de dentro dela e, com `para_as_de_fora`, também às demais. São dois lados porque a de dentro
/// conta como usuária pelo que está direto na área (sem isso a raiz, que contém todas, nunca seria comum), e o que só é
/// comum contando-as não pode tirar uma dependência verdadeira da conta de quem está fora.
pub(super) struct Comum {
    /// A parte das pastas que a usam: só as de fora quando elas bastam, e senão somadas às de dentro.
    pub porcentagem: usize,
    pub para_as_de_fora: bool,
}

impl Comum {
    /// Se a área, `area`, fica fora da conta de `pasta`.
    fn vale(&self, pasta: &str, area: &str) -> bool {
        self.para_as_de_fora || sob(pasta, area)
    }
}

/// Das áreas de que alguma pasta depende, as comuns ao projeto. Para a pasta de fora de uma área, as usuárias dela são as
/// de fora, que dependem de qualquer coisa dentro dela; para a de dentro, somam-se as de dentro que dependem do que está
/// direto nela. O total são as pastas com alguma dependência de fora.
pub(super) fn comuns<'a>(externos: &Externos<'a>) -> HashMap<&'a str, Comum> {
    // Por área, quantas pastas de fora dela a usam, e quantas de dentro.
    let mut usuarias: HashMap<&str, (usize, usize)> = HashMap::new();
    for (&pasta, destinos) in externos {
        let mut usadas = HashSet::new();
        for &destino in destinos.keys() {
            // O destino é a pasta em que estão os arquivos: acima de quem depende, é essa área que ele usa, e só ela.
            if sob(pasta, destino) {
                usadas.insert(destino);
            }
            // Da área que contém a pasta para cima, o que está mais fundo não a faz usuária.
            for acima in ate_a_raiz(destino).take_while(|&acima| acima != pasta && !sob(pasta, acima)) {
                // Já contada: as de cima também.
                if !usadas.insert(acima) {
                    break;
                }
            }
        }
        for usada in usadas {
            let (de_fora, de_dentro) = usuarias.entry(usada).or_default();
            *(if sob(pasta, usada) { de_dentro } else { de_fora }) += 1;
        }
    }
    let total = externos.len();
    let comum = |n: usize| n >= MINIMO_DE_USUARIAS && n * 100 >= PORCENTAGEM_DO_COMUM * total;
    (externos.iter())
        .flat_map(|(&pasta, destinos)| destinos.keys().map(move |&destino| (pasta, area(pasta, destino))))
        .filter_map(|(pasta, area)| {
            let &(de_fora, de_dentro) = usuarias.get(area)?;
            let para_as_de_fora = comum(de_fora);
            let contadas = if para_as_de_fora { de_fora } else { de_fora + de_dentro };
            let achada = Comum { porcentagem: contadas * 100 / total, para_as_de_fora };
            (comum(contadas) && achada.vale(pasta, area)).then_some((area, achada))
        })
        .collect()
}

/// De quantas áreas `pasta` depende: o `valor` de `medir`, sem montar o resto.
pub(super) fn quantas(pasta: &str, destinos: &HashMap<&str, Vec<&Citacao>>, comuns: &HashMap<&str, Comum>) -> usize {
    let areas: HashSet<&str> = destinos.keys().map(|&destino| area(pasta, destino)).collect();
    areas.into_iter().filter(|area| !comuns.get(area).is_some_and(|comum| comum.vale(pasta, area))).count()
}

/// O acoplamento de `pasta`, que depende das pastas de `destinos`. A localidade e a conascência são de
/// `conascencia::anexar`.
pub(super) fn medir(
    pasta: &str,
    destinos: &HashMap<&str, Vec<&Citacao>>,
    comuns: &HashMap<&str, Comum>,
    limite: usize,
) -> Acoplamento {
    let mut por_area: BTreeMap<&str, Vec<Dependencia>> = BTreeMap::new();
    let mut fora_da_conta = BTreeSet::new();
    for (&modulo, citacoes) in destinos {
        let area = area(pasta, modulo);
        if comuns.get(area).is_some_and(|comum| comum.vale(pasta, area)) {
            fora_da_conta.insert(area);
            continue;
        }
        por_area.entry(area).or_default().push(Dependencia {
            modulo: modulo.to_string(),
            citacoes: citacoes.iter().copied().cloned().collect(),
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
