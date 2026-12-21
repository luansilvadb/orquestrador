//! As duas medidas de cada pasta sobre o grafo de dependências: acoplamento eferente (de quantas outras pastas ela
//! depende) e coesão (LCOM4 sem os componentes de um item só: quantos grupos que não se conversam há dentro dela).
use super::caminho::{alfabetica, ate_a_raiz, filho, pasta_de, sob};
use super::{Acoplamento, Citacao, Coesao, Dependencia, Item, Localidade, Modulo};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Uma dependência: o par distinto (arquivo, alvo interno), com a primeira citação dele. O arquivo de origem é o da citação.
pub(super) struct Aresta {
    pub alvo: Alvo,
    pub citacao: Citacao,
}

/// De que se depende.
pub(super) enum Alvo {
    /// O arquivo importado, ou os do pacote quando o alvo é uma pasta. Nunca é vazio, não tem o próprio arquivo de
    /// origem, e estão todos diretamente na mesma pasta, que é o módulo de que se depende. Uma aresta só para o pacote
    /// inteiro faz a citação valer uma vez.
    Arquivos(Vec<String>),
    /// Um pacote do projeto de que não se sabe o arquivo (`Resolucao::Pacote`): a raiz dele, que é o módulo de que se
    /// depende. O alvo está em algum lugar sob ela.
    Pacote(String),
    /// O pacote de quem importa (`Resolucao::ProprioPacote`): a raiz dele.
    ProprioPacote(String),
}

impl Aresta {
    /// De um pacote que está em volta de quem importa (o próprio, ou um em que o dele está aninhado) não se sabe o
    /// arquivo. Dá as pastas entre a de origem e a raiz dele, cada uma com essa raiz: nas que têm código do pacote, o alvo
    /// pode estar em qualquer filho, e a coesão fica em dúvida.
    pub(super) fn em_volta(&self) -> impl Iterator<Item = (&str, &str)> {
        let origem = self.citacao.arquivo.as_str();
        let raiz = match &self.alvo {
            Alvo::Pacote(raiz) | Alvo::ProprioPacote(raiz) if sob(origem, raiz) => Some(raiz.as_str()),
            _ => None,
        };
        raiz.into_iter().flat_map(move |raiz| {
            ate_a_raiz(pasta_de(origem)).take_while(move |p| *p == raiz || sob(p, raiz)).map(move |p| (p, raiz))
        })
    }
}

/// Os filhos diretos de uma pasta (caminho e se é pasta).
type Filhos<'a> = BTreeMap<&'a str, bool>;

/// Os módulos com violação, do que tem mais violações ao que tem menos, empate pelo caminho. `arquivos` são os da análise,
/// toda ponta de aresta está neles, `implicitos` são os pacotes implícitos (cada um, os arquivos de uma pasta) e
/// `em_duvida` são as pastas que ficam sem coesão avaliada.
pub(super) fn violacoes(arquivos: &[&str], arestas: &[&Aresta], implicitos: &[&[&str]], em_duvida: &HashSet<&str>, limite: usize) -> Vec<Modulo> {
    let pastas = filhos_de_cada_pasta(arquivos);
    // Participa o que está numa ponta de alguma aresta, e toda pasta acima dele.
    let mut participa: HashSet<&str> = HashSet::new();
    // Por pasta, as citações que a ligam a cada módulo de fora, e os pares de filhos que uma aresta une.
    let mut externos: HashMap<&str, HashMap<&str, Vec<&Citacao>>> = HashMap::new();
    let mut unioes: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for aresta in arestas {
        let origem = aresta.citacao.arquivo.as_str();
        participa.extend(ate_a_raiz(origem));
        // O módulo de que se depende, o que diz se uma pasta contém o alvo e os caminhos dele.
        let (modulo, dentro, alvos): (&str, &str, &[String]) = match &aresta.alvo {
            // Os alvos estão todos na mesma pasta, então um responde por todos.
            Alvo::Arquivos(alvos) => (pasta_de(&alvos[0]), &alvos[0], alvos),
            // De dentro do próprio pacote o alvo pode estar em qualquer lugar dele, até na pasta de quem importa: das
            // pastas até a raiz não se sabe se é de fora nem qual filho (`em_duvida`), e acima dela não sai de um filho.
            Alvo::ProprioPacote(raiz) => {
                participa.extend(ate_a_raiz(raiz));
                continue;
            }
            Alvo::Pacote(raiz) => (raiz, raiz, std::slice::from_ref(raiz)),
        };
        participa.extend(alvos.iter().flat_map(|alvo| ate_a_raiz(alvo)));
        for pasta in ate_a_raiz(pasta_de(origem)) {
            // Um pacote em volta de quem importa (o dele está aninhado) não é de fora da própria raiz, e ali não se sabe
            // que filho é o alvo (`em_duvida`); acima dela, não sai de um filho.
            if pasta == dentro {
                break;
            }
            // A primeira pasta que contém os dois é a única onde a aresta une dois filhos diferentes; dali para cima ela não
            // sai de nenhuma.
            if sob(dentro, pasta) {
                let de = filho(origem, pasta);
                // Os arquivos de um pacote dentro de uma subpasta são um item só, citado uma vez.
                let mut para: Vec<&str> = alvos.iter().map(|alvo| filho(alvo, pasta)).collect();
                para.dedup();
                unioes.entry(pasta).or_default().extend(para.into_iter().map(|para| (de, para)));
                break;
            }
            externos.entry(pasta).or_default().entry(modulo).or_default().push(&aresta.citacao);
        }
    }
    // Os arquivos de um pacote implícito participam e ficam juntos na pasta deles, sem que um cite o outro.
    let mut juntos: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for pacote in implicitos {
        participa.extend(pacote.iter().copied());
        for par in pacote.windows(2) {
            juntos.entry(pasta_de(par[0])).or_default().push((par[0], par[1]));
        }
    }

    let mut modulos = Vec::new();
    for (&caminho, filhos) in &pastas {
        let externos = externos.remove(caminho).unwrap_or_default();
        let coesao = if em_duvida.contains(caminho) {
            Coesao { avaliada: false, valor: 0, viola: false, componentes: Vec::new(), isolados: Vec::new() }
        } else {
            coesao(filhos, &participa, unioes.get(caminho).map_or(&[], Vec::as_slice), juntos.get(caminho).map_or(&[], Vec::as_slice))
        };
        if externos.len() <= limite && !coesao.viola {
            continue;
        }
        modulos.push(Modulo { caminho: caminho.to_string(), acoplamento: acoplamento(externos, limite), coesao });
    }
    let quantas = |m: &Modulo| u8::from(m.acoplamento.viola) + u8::from(m.coesao.viola);
    modulos.sort_by(|a, b| quantas(b).cmp(&quantas(a)).then_with(|| alfabetica(&a.caminho, &b.caminho)));
    modulos
}

/// Cada pasta que tem algum arquivo, em qualquer profundidade, com os seus filhos diretos.
fn filhos_de_cada_pasta<'a>(arquivos: &[&'a str]) -> BTreeMap<&'a str, Filhos<'a>> {
    let mut pastas: BTreeMap<&str, Filhos> = BTreeMap::new();
    for &arquivo in arquivos {
        for (nivel, caminho) in ate_a_raiz(arquivo).take_while(|c| !c.is_empty()).enumerate() {
            // Já registrado: tudo acima também está.
            if pastas.entry(pasta_de(caminho)).or_default().insert(caminho, nivel > 0).is_some() {
                break;
            }
        }
    }
    pastas
}

fn acoplamento(externos: HashMap<&str, Vec<&Citacao>>, limite: usize) -> Acoplamento {
    let mut dependencias: Vec<Dependencia> = externos
        .into_iter()
        // A localidade e a conascência são de `conascencia::anexar`.
        .map(|(modulo, citacoes)| Dependencia {
            modulo: modulo.to_string(),
            citacoes: citacoes.into_iter().cloned().collect(),
            localidade: Localidade::MesmoPacote,
            posicoes: Vec::new(),
            nomes: Vec::new(),
        })
        .collect();
    dependencias.sort_by(|a, b| b.citacoes.len().cmp(&a.citacoes.len()).then_with(|| alfabetica(&a.modulo, &b.modulo)));
    let valor = dependencias.len();
    Acoplamento { valor, limite, viola: valor > limite, dependencias }
}

/// `unioes` são os pares de filhos que um import une; `juntos`, os que ficam unidos sem import.
fn coesao(filhos: &Filhos, participa: &HashSet<&str>, unioes: &[(&str, &str)], juntos: &[(&str, &str)]) -> Coesao {
    let itens: Vec<(&str, bool)> = filhos.iter().filter(|(caminho, _)| participa.contains(*caminho)).map(|(&c, &p)| (c, p)).collect();
    let posicao: HashMap<&str, usize> = itens.iter().enumerate().map(|(i, &(caminho, _))| (caminho, i)).collect();
    let mut acima: Vec<usize> = (0..itens.len()).collect();
    let mut citado = vec![0usize; itens.len()];
    for (de, para) in unioes {
        unir(&mut acima, posicao[de], posicao[para]);
        citado[posicao[para]] += 1;
    }
    for (de, para) in juntos {
        unir(&mut acima, posicao[de], posicao[para]);
    }
    let mut grupos: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..itens.len() {
        grupos.entry(representante(&mut acima, i)).or_default().push(i);
    }
    // Pastas antes de arquivos, cada grupo em ordem alfabética.
    let ordem = |&a: &usize, &b: &usize| itens[b].1.cmp(&itens[a].1).then_with(|| alfabetica(itens[a].0, itens[b].0));
    let item = |i: usize| Item { caminho: itens[i].0.to_string(), pasta: itens[i].1 };
    let (mut componentes, sozinhos): (Vec<Vec<usize>>, Vec<Vec<usize>>) = grupos.into_values().partition(|g| g.len() > 1);
    for componente in &mut componentes {
        componente.sort_by(ordem);
        // O mais citado vai à frente; no empate, o primeiro em ordem alfabética.
        let principal = (0..componente.len())
            .min_by(|&a, &b| {
                let (a, b) = (componente[a], componente[b]);
                citado[b].cmp(&citado[a]).then_with(|| alfabetica(itens[a].0, itens[b].0))
            })
            .unwrap_or(0);
        componente[..=principal].rotate_right(1);
    }
    componentes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| alfabetica(itens[a[0]].0, itens[b[0]].0)));
    let mut isolados: Vec<usize> = sozinhos.into_iter().flatten().collect();
    isolados.sort_by(ordem);
    Coesao {
        avaliada: true,
        valor: componentes.len(),
        viola: componentes.len() > 1,
        componentes: componentes.into_iter().map(|c| c.into_iter().map(item).collect()).collect(),
        isolados: isolados.into_iter().map(item).collect(),
    }
}

/// Junta os grupos de `a` e de `b` no union-find.
fn unir(acima: &mut [usize], a: usize, b: usize) {
    let (a, b) = (representante(acima, a), representante(acima, b));
    acima[a] = b;
}

/// O representante do grupo de `i` no union-find, encurtando o caminho até ele.
fn representante(acima: &mut [usize], mut i: usize) -> usize {
    while acima[i] != i {
        acima[i] = acima[acima[i]];
        i = acima[i];
    }
    i
}
