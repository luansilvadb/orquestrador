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
    /// Um pacote do projeto de que não se sabe o arquivo (`Resolucao::Pacote`): a raiz dele. O alvo está em algum lugar
    /// sob ela.
    Pacote(String),
}

impl Aresta {
    /// Os caminhos do alvo, de arquivo ou de pacote: o que a página que os cita une.
    pub(super) fn caminhos(&self) -> &[String] {
        match &self.alvo {
            Alvo::Arquivos(arquivos) => arquivos,
            Alvo::Pacote(raiz) => std::slice::from_ref(raiz),
        }
    }

    /// De um pacote em cuja raiz está quem importa (o dele, ou um em que o dele está aninhado) não se sabe o arquivo. Dá
    /// as pastas entre a de origem e essa raiz, cada uma com ela: nas que têm código do pacote, o alvo pode estar em
    /// qualquer filho, e a coesão fica em dúvida.
    pub(super) fn em_volta(&self) -> impl Iterator<Item = (&str, &str)> {
        let origem = self.citacao.arquivo.as_str();
        let raiz = match &self.alvo {
            Alvo::Pacote(raiz) if sob(origem, raiz) => Some(raiz.as_str()),
            _ => None,
        };
        raiz.into_iter().flat_map(move |raiz| {
            ate_a_raiz(pasta_de(origem)).take_while(move |p| *p == raiz || sob(p, raiz)).map(move |p| (p, raiz))
        })
    }
}

/// Uma página (`Leitor::paginas`) e o que ela cita.
pub(super) struct Pagina<'a> {
    pub caminho: &'a str,
    /// Os caminhos do que cita e se achou.
    pub citados: Vec<&'a str>,
    /// Os nomes do que cita e o projeto não tem (`Resolucao::RecursoAusente`).
    pub ausentes: &'a [String],
}

/// Os filhos diretos de uma pasta (caminho e se é pasta).
type Filhos<'a> = BTreeMap<&'a str, bool>;

/// Os módulos com violação, do que tem mais violações ao que tem menos, empate pelo caminho. `arquivos` são os da análise,
/// toda ponta de aresta está neles, `implicitos` são os pacotes implícitos (cada um, os arquivos de uma pasta),
/// `paginas` são as páginas e `em_duvida`, as pastas que ficam sem coesão avaliada.
pub(super) fn violacoes(
    arquivos: &[&str],
    arestas: &[&Aresta],
    implicitos: &[&[&str]],
    paginas: &[Pagina],
    em_duvida: &HashSet<&str>,
    limite: usize,
) -> Vec<Modulo> {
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
            // De dentro da raiz do pacote o alvo pode estar em qualquer lugar dela, até na pasta de quem importa: para as
            // pastas até ela não se sabe se é de fora nem qual filho (`em_volta`), e acima dela não sai de um filho.
            Alvo::Pacote(raiz) if sob(origem, raiz) => {
                participa.extend(ate_a_raiz(raiz));
                continue;
            }
            Alvo::Pacote(raiz) => (raiz, raiz, std::slice::from_ref(raiz)),
        };
        participa.extend(alvos.iter().flat_map(|alvo| ate_a_raiz(alvo)));
        for pasta in ate_a_raiz(pasta_de(origem)) {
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

    // As que citam um mesmo nome que o projeto não tem podem ter em comum o que ele é (o build o escreve, o servidor o
    // tem de fora): contam como uma página só. O limite: isso só une enquanto o código não cita uma delas. Citando, o que
    // só as outras carregam passa a formar grupo com quem a citou, e esse grupo a mais pode acusar a pasta sem razão.
    let mut acima: Vec<usize> = (0..paginas.len()).collect();
    let mut primeira_de: HashMap<&str, usize> = HashMap::new();
    for (i, pagina) in paginas.iter().enumerate() {
        for nome in pagina.ausentes {
            let primeira = *primeira_de.entry(nome).or_insert(i);
            unir(&mut acima, i, primeira);
        }
    }
    let mut ligadas: BTreeMap<usize, Vec<&Pagina>> = BTreeMap::new();
    for (i, pagina) in paginas.iter().enumerate() {
        ligadas.entry(representante(&mut acima, i)).or_default().push(pagina);
    }
    // O que uma página cita fica junto em cada pasta que o contém: um par do primeiro filho citado a cada outro. O filho em
    // que a própria página está entra também, se já é item ali (nela mesma, quando o código a cita): o que ele é depende do
    // que ela carrega.
    let mut das_paginas: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for juntas in ligadas.values() {
        let mut primeiro: HashMap<&str, &str> = HashMap::new();
        let proprias = juntas.iter().map(|p| (p.caminho, true));
        let citados = juntas.iter().flat_map(|p| p.citados.iter().map(|&c| (c, false)));
        for (citado, e_a_pagina) in proprias.chain(citados) {
            for pasta in ate_a_raiz(citado).skip(1) {
                let este = filho(citado, pasta);
                if e_a_pagina && !participa.contains(este) {
                    continue;
                }
                let de = *primeiro.entry(pasta).or_insert(este);
                if de != este {
                    das_paginas.entry(pasta).or_default().push((de, este));
                }
            }
        }
    }

    let de_pagina: HashSet<&str> = paginas.iter().map(|p| p.caminho).collect();
    let mut modulos = Vec::new();
    for (&caminho, filhos) in &pastas {
        let externos = externos.remove(caminho).unwrap_or_default();
        let coesao = if em_duvida.contains(caminho) {
            Coesao { avaliada: false, valor: 0, viola: false, componentes: Vec::new(), isolados: Vec::new() }
        } else {
            let de = |pares: &HashMap<&str, Vec<_>>| pares.get(caminho).cloned().unwrap_or_default();
            coesao(filhos, &participa, &de(&unioes), &de(&juntos), &de(&das_paginas), &de_pagina)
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

/// `unioes` são os pares de filhos que um import une; `juntos`, os que ficam unidos sem import; `paginas`, os que uma
/// página cita juntos. As páginas só unem: o grupo que apenas elas formariam não é grupo, e não acusa. Uma página
/// (`de_pagina`) que o código cita liga o que passa por ela, e não é item.
fn coesao(
    filhos: &Filhos,
    participa: &HashSet<&str>,
    unioes: &[(&str, &str)],
    juntos: &[(&str, &str)],
    paginas: &[(&str, &str)],
    de_pagina: &HashSet<&str>,
) -> Coesao {
    // O que só uma página cita entra para poder ser puxado a um grupo, ou servir de ponte entre dois.
    let citados: HashSet<&str> = paginas.iter().flat_map(|&(de, para)| [de, para]).collect();
    let do_item = |(caminho, _): &(&&str, &bool)| participa.contains(**caminho) || citados.contains(**caminho);
    let itens: Vec<(&str, bool)> = filhos.iter().filter(do_item).map(|(&c, &p)| (c, p)).collect();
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
    // Quem já está num grupo antes das páginas: só o grupo com um destes conta.
    let mut tamanho = vec![0usize; itens.len()];
    for i in 0..itens.len() {
        tamanho[representante(&mut acima, i)] += 1;
    }
    let agrupado: Vec<bool> = (0..itens.len()).map(|i| tamanho[representante(&mut acima, i)] > 1).collect();
    for (de, para) in paginas {
        unir(&mut acima, posicao[de], posicao[para]);
    }
    let mut grupos: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..itens.len() {
        grupos.entry(representante(&mut acima, i)).or_default().push(i);
    }
    // Pastas antes de arquivos, cada grupo em ordem alfabética.
    let ordem = |&a: &usize, &b: &usize| itens[b].1.cmp(&itens[a].1).then_with(|| alfabetica(itens[a].0, itens[b].0));
    let item = |i: usize| Item { caminho: itens[i].0.to_string(), pasta: itens[i].1 };
    for grupo in grupos.values_mut() {
        grupo.retain(|&i| !de_pagina.contains(itens[i].0));
    }
    let (mut componentes, sozinhos): (Vec<Vec<usize>>, Vec<Vec<usize>>) =
        grupos.into_values().partition(|g| g.len() > 1 && g.iter().any(|&i| agrupado[i]));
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
    // O que só uma página cita e não entrou em grupo não participa de import nenhum.
    let mut isolados: Vec<usize> = sozinhos.into_iter().flatten().filter(|&i| participa.contains(itens[i].0)).collect();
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
