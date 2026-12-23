//! As duas medidas de cada pasta sobre o grafo de dependências: acoplamento eferente (de quantas áreas do projeto ela
//! depende: `acoplamento`) e coesão (LCOM4 só com os componentes de `MINIMO_DE_ITENS` ou mais itens de código que contam: quantos grupos
//! que não se conversam há dentro dela).
//!
//! O que acompanha o código (teste, story, estilo, imagem e o que mais não se lê) liga os arquivos que usa e aparece no
//! grupo, mas não o forma; e os itens de mesmo nome-base são um só. Sem isso a pasta de componentes, cada um com o teste
//! e o estilo ao lado, teria um grupo por componente. Os grupos ainda passam pelo nome (`assunto`).
use super::acoplamento::{self, Externos};
use super::assunto::{self, Calada};
use super::calibragem;
use super::caminho::{alfabetica, ate_a_raiz, filho, nome_de, pasta_de, sob};
use super::{Citacao, Coesao, Diagnostico, Item, Modulo};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Quantos itens um grupo de coesão precisa ter, contados por nome-base entre os de código que contam. Três, porque um par
/// de arquivos autônomo dentro de uma coleção não é outro assunto: no excalidraw, `RadioButton` + `RadioSelection` em
/// `components`, e `index` + `normalize` em `scene`.
pub(super) const MINIMO_DE_ITENS: usize = 3;

/// O que é teste ou story, pelo nome ou pela pasta em que está, sem diferenciar maiúsculas. É a lista toda: outra
/// linguagem se acrescenta aqui.
const MARCAS_DE_TESTE: [&str; 5] = [".test.", ".spec.", ".cy.", ".stories.", ".story."];
const FINS_DE_TESTE: [&str; 2] = ["_test.go", "_test.rs"];
const NOMES_DE_TESTE: [&str; 1] = ["tests.rs"];
const PASTAS_DE_TESTE: [&str; 5] = ["__tests__", "__mocks__", "__snapshots__", "tests", "test"];

/// Uma dependência: o par distinto (arquivo, alvo interno), com a primeira citação dele. O arquivo de origem é o da citação.
pub(super) struct Aresta {
    pub alvo: Alvo,
    pub citacao: Citacao,
    /// O arquivo só o usa no que existe na compilação dos testes. O que o arquivo inteiro é só o motor sabe (`grafo`).
    pub de_teste: bool,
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
    /// Os arquivos usados só como dado (`Leitor::so_liga`), como em `Arquivos`: não é dependência, e só une na coesão,
    /// como o que uma página cita.
    SoLiga(Vec<String>),
}

impl Aresta {
    /// Se é uma dependência, e não um alvo usado só como dado.
    pub(super) fn e_dependencia(&self) -> bool {
        !matches!(self.alvo, Alvo::SoLiga(_))
    }

    /// Se é uma dependência que só os testes têm; `testes` são os arquivos que só servem a eles.
    pub(super) fn so_nos_testes(&self, testes: &HashSet<&str>) -> bool {
        self.e_dependencia() && (self.de_teste || testes.contains(self.citacao.arquivo.as_str()))
    }

    /// Os caminhos do alvo, de arquivo ou de pacote: o que a página que os cita une.
    pub(super) fn caminhos(&self) -> &[String] {
        match &self.alvo {
            Alvo::Arquivos(arquivos) | Alvo::SoLiga(arquivos) => arquivos,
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

/// Pares de filhos de uma pasta que algo une, por pasta.
type Pares<'a> = HashMap<&'a str, Vec<(&'a str, &'a str)>>;

/// As dependências do projeto vistas de cada pasta. Dele saem as medidas da tela (`violacoes`) e as cruas (`cru`).
pub(super) struct Grafo<'a> {
    pastas: BTreeMap<&'a str, Filhos<'a>>,
    /// O que está numa ponta de alguma aresta, e toda pasta acima dele.
    participa: HashSet<&'a str>,
    /// Sem o que só os testes usam: não é dependência do que a pasta faz.
    externos: Externos<'a>,
    /// Por pasta, as pastas de fora em que está algo que ela usa, também só nos testes.
    pastas_de_fora: HashMap<&'a str, HashSet<&'a str>>,
    /// Os pares que um import une, os que ficam unidos sem import e os que uma página cita juntos ou um arquivo lê como
    /// dado.
    unioes: Pares<'a>,
    juntos: Pares<'a>,
    das_paginas: Pares<'a>,
    /// Os caminhos das páginas: a que o código cita liga o que passa por ela, e não é item.
    de_pagina: HashSet<&'a str>,
    /// O que forma grupo (`que_contam`).
    contam: HashSet<&'a str>,
    em_duvida: &'a HashSet<&'a str>,
}

/// O grafo do projeto. `arquivos` são os da análise, toda ponta de aresta está neles, `codigo` são os deles que têm leitor,
/// `testes`, os que só servem aos testes, `implicitos` são os pacotes implícitos (cada um, os arquivos de uma pasta), `paginas`
/// são as páginas e `em_duvida`, as pastas que ficam sem coesão avaliada.
pub(super) fn grafo<'a>(
    arquivos: &[&'a str],
    codigo: &[&'a str],
    testes: &HashSet<&str>,
    arestas: &[&'a Aresta],
    implicitos: &[&[&'a str]],
    paginas: &[Pagina<'a>],
    em_duvida: &'a HashSet<&'a str>,
) -> Grafo<'a> {
    let pastas = filhos_de_cada_pasta(arquivos);
    let mut participa: HashSet<&str> = HashSet::new();
    let mut externos = Externos::new();
    let mut pastas_de_fora: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut unioes = Pares::new();
    // Os pares (arquivo, o que ele usa só como dado).
    let mut lidos: Vec<(&str, &str)> = Vec::new();
    for aresta in arestas {
        let origem = aresta.citacao.arquivo.as_str();
        // O módulo de que se depende, o que diz se uma pasta contém o alvo e os caminhos dele.
        let (modulo, dentro, alvos): (&'a str, &'a str, &'a [String]) = match &aresta.alvo {
            // O que se lê como dado não é dependência: vai com o que as páginas citam, mais abaixo.
            Alvo::SoLiga(alvos) => {
                lidos.extend(alvos.iter().map(|alvo| (origem, alvo.as_str())));
                continue;
            }
            // Os alvos estão todos na mesma pasta, então um responde por todos.
            Alvo::Arquivos(alvos) => (pasta_de(&alvos[0]), &alvos[0], alvos),
            // De dentro da raiz do pacote o alvo pode estar em qualquer lugar dela, até na pasta de quem importa: para as
            // pastas até ela não se sabe se é de fora nem qual filho (`em_volta`), e acima dela não sai de um filho.
            Alvo::Pacote(raiz) if sob(origem, raiz) => {
                participa.extend(ate_a_raiz(origem).chain(ate_a_raiz(raiz)));
                continue;
            }
            Alvo::Pacote(raiz) => (raiz, raiz, std::slice::from_ref(raiz)),
        };
        participa.extend(ate_a_raiz(origem));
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
            pastas_de_fora.entry(pasta).or_default().insert(modulo);
            if !aresta.so_nos_testes(testes) {
                externos.entry(pasta).or_default().entry(modulo).or_default().push(&aresta.citacao);
            }
        }
    }
    // Os arquivos de um pacote implícito participam e ficam juntos na pasta deles, sem que um cite o outro.
    let mut juntos = Pares::new();
    for pacote in implicitos {
        participa.extend(pacote.iter().copied());
        for par in pacote.windows(2) {
            juntos.entry(pasta_de(par[0])).or_default().push((par[0], par[1]));
        }
    }

    // As que citam um mesmo nome que o projeto não tem podem ter em comum o que ele é (o build o escreve, o servidor o
    // tem de fora): contam como uma página só. O limite: isso só une enquanto o código não cita uma delas. Citando, o que
    // só as outras carregam passa a formar grupo com quem a citou, e esse grupo a mais pode mostrar a pasta sem razão.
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
    let mut das_paginas = Pares::new();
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

    // O que um arquivo usa só como dado une os dois como uma página: na primeira pasta que contém ambos.
    for (origem, alvo) in lidos {
        if let Some(pasta) = ate_a_raiz(pasta_de(origem)).find(|pasta| sob(alvo, pasta)) {
            das_paginas.entry(pasta).or_default().push((filho(origem, pasta), filho(alvo, pasta)));
        }
    }

    let de_pagina = paginas.iter().map(|p| p.caminho).collect();
    Grafo { pastas, participa, externos, pastas_de_fora, unioes, juntos, das_paginas, de_pagina, contam: que_contam(codigo), em_duvida }
}

/// As pastas que montam o projeto: a de um pacote de que nada fora dele depende (um aplicativo) e o `src` dele. Ligar as
/// partes é o papel delas, e o que muda ali não chega a mais ninguém: o acoplamento não as mostra.
fn que_montam(grafo: &Grafo, pacotes: &[HashSet<&str>]) -> HashSet<String> {
    let mut usadas: HashSet<&str> = HashSet::new();
    for (&pasta, destinos) in &grafo.externos {
        for &destino in destinos.keys() {
            usadas.extend(ate_a_raiz(destino).take_while(|&acima| acima != pasta && !sob(pasta, acima)));
        }
    }
    // A raiz contém tudo: não há fora dela.
    let de_ninguem = pacotes.iter().flatten().filter(|p| !p.is_empty() && !usadas.contains(*p));
    de_ninguem.flat_map(|p| [p.to_string(), format!("{p}/src")]).collect()
}

/// Os módulos a mostrar: os que passam do limite, do que depende de mais áreas ao que depende de menos; depois os que só
/// têm os grupos, pelo número deles; no empate, o caminho. As que o nome dos itens deixa de mostrar pelos grupos vão ao
/// `diagnostico`. Sem `limite`, ele sai do próprio projeto (`calibragem`), e as que montam o projeto (`que_montam`, pelas
/// pastas de `pacotes`) só aparecem pelos grupos; o usado vem junto.
pub(super) fn violacoes(grafo: &Grafo, pacotes: &[HashSet<&str>], limite: Option<usize>, diagnostico: &mut Diagnostico) -> (Vec<Modulo>, usize) {
    // O comum se sabe do projeto inteiro, antes de medir cada pasta.
    let comuns = acoplamento::comuns(&grafo.externos);
    diagnostico.areas_comuns = comuns.iter().map(|(&area, comum)| (area.to_string(), comum.porcentagem)).collect();
    diagnostico.areas_comuns.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| alfabetica(&a.0, &b.0)));

    let montam = if limite.is_none() { que_montam(grafo, pacotes) } else { HashSet::new() };
    let limite = limite.unwrap_or_else(|| {
        let medidas = grafo.externos.iter().filter(|(pasta, _)| !montam.contains(**pasta));
        calibragem::limite(medidas.map(|(pasta, externos)| acoplamento::quantas(pasta, externos, &comuns)).collect())
    });
    let nenhum = HashMap::new();
    let mut modulos = Vec::new();
    for &caminho in grafo.pastas.keys() {
        let externos = grafo.externos.get(caminho).unwrap_or(&nenhum);
        let (coesao, calada) = if grafo.em_duvida.contains(caminho) {
            (Coesao::nao_avaliada(), None)
        } else {
            grafo.coesao(caminho)
        };
        match calada {
            Some(Calada::NomeEmComum) => diagnostico.caladas_pelo_nome.push(caminho.to_string()),
            Some(Calada::SemMarca) => diagnostico.caladas_sem_marca.push(caminho.to_string()),
            None => {}
        }
        // Contar por área só diminui: quem cabe no limite pasta a pasta nem precisa ser medido.
        if externos.len() <= limite && !coesao.viola {
            continue;
        }
        let mut acoplamento = acoplamento::medir(caminho, externos, &comuns, limite);
        if acoplamento.viola && montam.contains(caminho) {
            diagnostico.montam.push((caminho.to_string(), acoplamento.valor));
            acoplamento.viola = false;
        }
        if !acoplamento.viola && !coesao.viola {
            continue;
        }
        modulos.push(Modulo { caminho: caminho.to_string(), acoplamento, coesao, funcoes: Vec::new() });
    }
    let ordem = |m: &Modulo| {
        let a = &m.acoplamento;
        std::cmp::Reverse((a.viola, if a.viola { a.valor } else { m.coesao.valor }))
    };
    modulos.sort_by(|a, b| ordem(a).cmp(&ordem(b)).then_with(|| alfabetica(&a.caminho, &b.caminho)));
    diagnostico.caladas_pelo_nome.sort_by(|a, b| alfabetica(a, b));
    diagnostico.caladas_sem_marca.sort_by(|a, b| alfabetica(a, b));
    (modulos, limite)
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

/// Os arquivos de código que contam para formar um grupo, e as pastas que têm algum, em qualquer profundidade.
fn que_contam<'a>(codigo: &[&'a str]) -> HashSet<&'a str> {
    let mut contam = HashSet::new();
    for &arquivo in codigo.iter().filter(|arquivo| !e_de_teste(arquivo)) {
        for caminho in ate_a_raiz(arquivo) {
            // Já registrado: tudo acima também está.
            if !contam.insert(caminho) {
                break;
            }
        }
    }
    contam
}

/// Se o arquivo é teste ou story (`MARCAS_DE_TESTE` e as outras listas).
pub(super) fn e_de_teste(arquivo: &str) -> bool {
    let nome = nome_de(arquivo).to_ascii_lowercase();
    MARCAS_DE_TESTE.iter().any(|marca| nome.contains(marca))
        || FINS_DE_TESTE.iter().any(|fim| nome.ends_with(fim))
        || NOMES_DE_TESTE.contains(&nome.as_str())
        || pasta_de(arquivo).split('/').any(|pasta| PASTAS_DE_TESTE.iter().any(|de_teste| pasta.eq_ignore_ascii_case(de_teste)))
}

/// O nome até o primeiro ponto, em minúsculas; o que começa por ponto usa o nome inteiro. Os itens de uma pasta que o têm
/// em comum são um só: `Button.tsx` e `Button.module.css`, `foo.rs` e `foo/`.
pub(super) fn nome_base(caminho: &str) -> String {
    let nome = nome_de(caminho);
    let base = match nome.starts_with('.') {
        true => nome,
        false => nome.split('.').next().unwrap_or(nome),
    };
    base.to_lowercase()
}

/// Os itens de uma pasta.
struct Itens<'a> {
    /// Caminho e se é pasta, em ordem de caminho.
    itens: Vec<(&'a str, bool)>,
    posicao: HashMap<&'a str, usize>,
}

impl<'a> Grafo<'a> {
    /// Quantas pastas de fora têm algo que `pasta` usa, também só nos testes.
    pub(super) fn pastas_de_fora(&self, pasta: &str) -> usize {
        self.pastas_de_fora.get(pasta).map_or(0, HashSet::len)
    }

    pub(super) fn pastas(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.pastas.keys().copied()
    }

    /// Os itens de `caminho`: o que participa e o que só uma página cita, que entra para poder ser puxado a um grupo, ou
    /// servir de ponte entre dois.
    fn itens(&self, caminho: &str) -> Itens<'a> {
        let citados: HashSet<&str> = de(&self.das_paginas, caminho).iter().flat_map(|&(de, para)| [de, para]).collect();
        let do_item = |(caminho, _): &(&&str, &bool)| self.participa.contains(**caminho) || citados.contains(**caminho);
        let filhos = self.pastas.get(caminho).into_iter().flatten();
        let itens: Vec<(&str, bool)> = filhos.filter(do_item).map(|(&c, &p)| (c, p)).collect();
        let posicao = itens.iter().enumerate().map(|(i, &(caminho, _))| (caminho, i)).collect();
        Itens { itens, posicao }
    }

    /// Quantos grupos de `MINIMO_DE_ITENS` ou mais itens de código `caminho` tem só pelos imports, ou `None` se a coesão
    /// dela está em dúvida. É a conta da medida crua (`cru`): nem o nome-base nem a palavra em comum juntam ou tiram nada, e
    /// por isso renomear não a muda. A subpasta é um item só: pôr cada grupo na sua resolve a coesão da pasta.
    pub(super) fn grupos_por_import(&self, caminho: &str) -> Option<usize> {
        if self.em_duvida.contains(caminho) {
            return None;
        }
        let Itens { itens, posicao } = self.itens(caminho);
        let mut acima: Vec<usize> = (0..itens.len()).collect();
        for (de, para) in de(&self.unioes, caminho).iter().chain(de(&self.juntos, caminho)) {
            unir(&mut acima, posicao[de], posicao[para]);
        }
        let e_item = |&i: &usize| !self.de_pagina.contains(itens[i].0);
        let formado = marcar(&mut acima, e_item, |grupo| {
            grupo.iter().filter(|&&i| self.contam.contains(itens[i].0)).count() >= MINIMO_DE_ITENS
        });
        for (de, para) in de(&self.das_paginas, caminho) {
            unir(&mut acima, posicao[de], posicao[para]);
        }
        Some(separar(&mut acima).iter().filter(|grupo| grupo.iter().any(|&i| formado[i])).count())
    }

    /// A coesão de `caminho` como a tela a mostra.
    ///
    /// Os itens de mesmo nome-base ficam juntos, e um grupo precisa de `MINIMO_DE_ITENS` nomes-base entre os que contam. Ele
    /// tem ainda de conter itens que os imports já ligavam (dois bastam, o mínimo é do grupo inteiro): o nome em comum só
    /// junta e a conta só tira, então nunca há mais grupos do que os imports dão. As páginas só unem: é grupo só o que contém
    /// um já formado sem elas, por tudo isso, então com elas nunca há mais grupos do que sem elas.
    ///
    /// Depois vem o assunto (`assunto::juntar`), que também só tira. O segundo valor é por que os grupos deixaram de aparecer.
    fn coesao(&self, caminho: &str) -> (Coesao, Option<Calada>) {
        let Grafo { participa, de_pagina, contam, .. } = self;
        let Itens { itens, posicao } = self.itens(caminho);
        let mut acima: Vec<usize> = (0..itens.len()).collect();
        let mut citado = vec![0usize; itens.len()];
        for (de, para) in de(&self.unioes, caminho) {
            unir(&mut acima, posicao[de], posicao[para]);
            citado[posicao[para]] += 1;
        }
        for (de, para) in de(&self.juntos, caminho) {
            unir(&mut acima, posicao[de], posicao[para]);
        }
        let e_item = |&i: &usize| !de_pagina.contains(itens[i].0);
        let conta = |&i: &usize| contam.contains(itens[i].0);
        let bases: Vec<String> = itens.iter().map(|&(caminho, _)| nome_base(caminho)).collect();
        // O que os imports ligam, antes do nome em comum: este, sozinho, não faz o que eles não fizeram.
        let dos_imports = marcar(&mut acima, e_item, |grupo| grupo.len() > 1);
        // O que só uma página cita não existe sem ela: não empresta o nome-base a grupo nenhum.
        unir_por_base(&mut acima, &bases, |i| participa.contains(itens[i].0));
        let formado = marcar(&mut acima, e_item, |grupo| {
            let nomes: HashSet<&String> = grupo.iter().copied().filter(conta).map(|i| &bases[i]).collect();
            grupo.iter().any(|&i| dos_imports[i]) && nomes.len() >= MINIMO_DE_ITENS
        });
        let sem_paginas = separar(&mut acima);
        for (de, para) in de(&self.das_paginas, caminho) {
            unir(&mut acima, posicao[de], posicao[para]);
        }
        unir_por_base(&mut acima, &bases, |_| true);
        let e_grupo = |grupo: &Vec<usize>| grupo.iter().any(|&i| formado[i]);
        // Pastas antes de arquivos, cada grupo em ordem alfabética.
        let ordem = |&a: &usize, &b: &usize| itens[b].1.cmp(&itens[a].1).then_with(|| alfabetica(itens[a].0, itens[b].0));
        let item = |i: usize| Item { caminho: itens[i].0.to_string(), pasta: itens[i].1 };
        let (componentes, outros): (Vec<Vec<usize>>, Vec<Vec<usize>>) =
            separar(&mut acima).into_iter().map(|grupo| grupo.into_iter().filter(e_item).collect()).partition(e_grupo);
        let nome = |i: usize| (formado[i] && conta(&i)).then_some(itens[i]);
        let assunto::Assuntos { mut grupos, sem_marca, calada } = assunto::juntar(componentes, &sem_paginas, nome);
        for (componente, _) in &mut grupos {
            componente.sort_by(ordem);
            // Dos que contam, o mais citado vai à frente; no empate, o primeiro em ordem alfabética.
            let principal = (0..componente.len())
                .filter(|&k| conta(&componente[k]))
                .min_by(|&a, &b| {
                    let (a, b) = (componente[a], componente[b]);
                    citado[b].cmp(&citado[a]).then_with(|| alfabetica(itens[a].0, itens[b].0))
                })
                .unwrap_or(0);
            componente[..=principal].rotate_right(1);
        }
        grupos.sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| alfabetica(itens[a[0]].0, itens[b[0]].0)));
        let (componentes, marcas): (Vec<Vec<usize>>, Vec<Vec<String>>) = grupos.into_iter().unzip();
        // O que só uma página cita e não entrou em grupo não participa de import nenhum.
        let soltos = outros.into_iter().flatten().chain(sem_marca);
        let mut isolados: Vec<usize> = soltos.filter(|&i| participa.contains(itens[i].0)).collect();
        isolados.sort_by(ordem);
        let coesao = Coesao {
            avaliada: true,
            valor: componentes.len(),
            viola: componentes.len() > 1,
            componentes: componentes.into_iter().map(|c| c.into_iter().map(item).collect()).collect(),
            marcas,
            isolados: isolados.into_iter().map(item).collect(),
        };
        (coesao, calada)
    }
}

/// Os pares de `pasta`.
fn de<'p, 'a>(pares: &'p Pares<'a>, pasta: &str) -> &'p [(&'a str, &'a str)] {
    pares.get(pasta).map_or(&[], Vec::as_slice)
}

/// Os itens dos grupos do union-find que passam na prova, que recebe cada grupo só com os itens (`e_item`).
fn marcar(acima: &mut [usize], e_item: impl Fn(&usize) -> bool, prova: impl Fn(&[usize]) -> bool) -> Vec<bool> {
    let mut marcados = vec![false; acima.len()];
    for mut grupo in separar(acima) {
        grupo.retain(&e_item);
        if prova(&grupo) {
            grupo.into_iter().for_each(|i| marcados[i] = true);
        }
    }
    marcados
}

/// Junta no union-find os itens de mesmo nome-base, entre os que `entra` aceita.
fn unir_por_base(acima: &mut [usize], bases: &[String], entra: impl Fn(usize) -> bool) {
    let mut primeiro_de: HashMap<&str, usize> = HashMap::new();
    for (i, base) in bases.iter().enumerate().filter(|&(i, _)| entra(i)) {
        let primeiro = *primeiro_de.entry(base).or_insert(i);
        unir(acima, i, primeiro);
    }
}

/// Os grupos do union-find, na ordem do representante, cada um com os seus em ordem crescente.
pub(super) fn separar(acima: &mut [usize]) -> Vec<Vec<usize>> {
    let mut grupos: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..acima.len() {
        grupos.entry(representante(acima, i)).or_default().push(i);
    }
    grupos.into_values().collect()
}

/// Junta os grupos de `a` e de `b` no union-find.
pub(super) fn unir(acima: &mut [usize], a: usize, b: usize) {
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
