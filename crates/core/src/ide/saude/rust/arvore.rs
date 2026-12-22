//! As árvores de módulos: uma por alvo (lib, bin, teste, exemplo, bench, build) de cada pacote do projeto. É por elas
//! que um caminho chega a um arquivo, e um nome de crate, à árvore de outro pacote.
use super::super::caminho::{ate_a_raiz, juntar, pasta_de, resolver_relativo};
use super::super::leitor::Projeto;
use super::fonte::{Declaracao, Fonte, Vis};
use super::manifesto::{Dependencia, Manifesto, Pacote, FAMILIAS};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

/// Módulos um dentro do outro além disto não são seguidos: ninguém escreve, e a pilha agradece.
const NIVEIS: usize = 128;

/// A senha de quem consultou o que junta todos os arquivos (`com_impl` e `com_trait`); a de um arquivo é o número dele.
const GLOBAIS: u32 = u32::MAX;

thread_local! {
    /// As senhas do que a thread consultou desde a última colheita.
    static CONSULTAS: RefCell<HashSet<u32>> = RefCell::default();
}

fn anotar_consulta(senha: u32) {
    CONSULTAS.with_borrow_mut(|consultas| consultas.insert(senha));
}

/// O que a thread consultou desde a última chamada.
pub(super) fn colher_consultas() -> Vec<u32> {
    CONSULTAS.with_borrow_mut(std::mem::take).into_iter().collect()
}

#[derive(Default)]
pub(super) struct Indice {
    /// Por arquivo, a senha e o que se leu dele. Fora daqui só se chega por `fonte`, que anota a consulta: é o que
    /// garante que a análise incremental saiba de quem cada arquivo dependeu.
    fontes: HashMap<String, (u32, Arc<Fonte>)>,
    pub nos: Vec<No>,
    pub crates: Vec<Crate>,
    /// Os nós de cada arquivo, pelo bloco que abre o módulo.
    de: HashMap<String, HashMap<usize, Vec<usize>>>,
    /// Os arquivos que cada `mod x;` achou, somadas as árvores: por arquivo e posição em `Fonte::modulos`.
    arquivos_dos_mods: HashMap<(String, usize), BTreeSet<String>>,
    /// Os nomes pelos quais alguma crate do projeto é chamada no código.
    pub nomes_de_crate: HashSet<String>,
    /// Os nomes pelos quais um caminho pode chegar a um módulo ou crate do projeto: os deles e os apelidos de `use`. Um
    /// nome fora daqui não leva a arquivo nenhum, venha de onde vier.
    pub nomeaveis: HashSet<String>,
    /// Os `macro_rules!` do projeto que deixam um `use` onde são invocados.
    pub macros_com_use: HashSet<String>,
    /// Por nome, os pacotes com um módulo chamado assim ou um `use` que dá o nome a outra coisa: só de lá um `use *` que não
    /// se segue pode trazer algo com o nome.
    pub declarado_em: HashMap<String, HashSet<usize>>,
    /// Por (tipo, função), os módulos com um `impl` que a tem.
    impls: OnceLock<HashMap<(String, String), Vec<usize>>>,
    /// Por função, os módulos com um `trait` que a declara.
    traits: OnceLock<HashMap<String, Vec<usize>>>,
}

/// Um módulo numa árvore.
pub(super) struct No {
    pub pai: Option<usize>,
    pub krate: usize,
    pub arquivo: String,
    /// O bloco do arquivo que é o módulo: 0, ou o do `mod x { … }`.
    pub escopo: usize,
    /// Os submódulos; mais de um com o mesmo nome são as variantes de um `cfg`.
    pub filhos: HashMap<String, Vec<usize>>,
    /// Com que nome o pai o declara; na raiz, o da lib do pacote.
    pub nome: String,
    /// Com que visibilidade o pai o declara.
    pub vis: Vis,
    /// Todas as variantes de `cfg` deste módulo, ele inclusive; vazio quando é a única.
    pub variantes: Vec<usize>,
    /// Pode não existir onde o nome é usado: o `mod` tem um `#[cfg(…)]`, ou está num bloco de dentro (função, macro).
    pub cfg: bool,
    /// O arquivo dele depende de como se compila (`cfg_attr(path)`): um `use *` não o enumera.
    pub opaco: bool,
}

impl No {
    /// Se é o mesmo módulo no que outro arquivo pode ver. O `escopo` fica de fora: só serve para ler a fonte do próprio
    /// arquivo, e quem a leu é refeito quando ela muda (senão todo bloco novo antes de um `mod tests` mudaria a árvore).
    fn igual(&self, outro: &No) -> bool {
        (self.pai, self.krate, &self.arquivo, &self.filhos, &self.nome) == (outro.pai, outro.krate, &outro.arquivo, &outro.filhos, &outro.nome)
            && self.vis == outro.vis
            && self.variantes == outro.variantes
            && (self.cfg, self.opaco) == (outro.cfg, outro.opaco)
    }
}

#[derive(PartialEq)]
pub(super) struct Crate {
    pub raiz: usize,
    /// O que cada nome de crate do projeto quer dizer nesta: a crate dele, ou por que não se sabe. Os nomes que não estão
    /// aqui são bibliotecas de fora.
    pub externas: HashMap<String, Result<usize, &'static str>>,
    /// Os `macro_rules!` exportados em qualquer arquivo dela, que a raiz também declara.
    pub exportadas: HashSet<String>,
    /// Os nomes das dependências sem `path`: bibliotecas de fora, com certeza.
    pub de_fora: HashSet<String>,
    /// O número do pacote dela.
    pub pacote: usize,
    /// A pasta do `Cargo.toml` dele.
    pub pasta: String,
    /// Os pacotes que um nome saído da lib deste pacote pode alcançar (`alcances`).
    pub alcance: Arc<HashSet<usize>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Tipo {
    Lib,
    /// Bin, teste, exemplo e bench: enxergam a lib do próprio pacote pelo nome.
    Outro,
    Build,
}

impl Indice {
    /// O que se leu de `arquivo`, anotando que se consultou. `None` para o que não é um arquivo Rust lido nesta análise.
    pub(super) fn fonte(&self, arquivo: &str) -> Option<&Arc<Fonte>> {
        let (senha, fonte) = self.fontes.get(arquivo)?;
        anotar_consulta(*senha);
        Some(fonte)
    }

    /// Comparando com o índice da análise anterior: as senhas que deixaram de valer porque os arquivos `mudados` mudaram.
    /// `None` quando mudou a árvore de módulos, algo que se sabe do projeto inteiro ou quais arquivos se leram.
    pub(super) fn vencidas(&self, antes: &Indice, mudados: &[&str]) -> Option<HashSet<u32>> {
        let mesmos_arquivos = self.fontes.len() == antes.fontes.len()
            && self.fontes.iter().all(|(arquivo, (senha, _))| antes.fontes.get(arquivo).is_some_and(|(outra, _)| outra == senha));
        let mesma_arvore = mesmos_arquivos
            && self.nos.len() == antes.nos.len()
            && self.nos.iter().zip(&antes.nos).all(|(a, b)| a.igual(b))
            && self.crates == antes.crates
            && self.nomes_de_crate == antes.nomes_de_crate
            && self.nomeaveis == antes.nomeaveis
            && self.declarado_em == antes.declarado_em
            && self.macros_com_use == antes.macros_com_use;
        if !mesma_arvore {
            return None;
        }
        let mut vencidas: HashSet<u32> = mudados.iter().filter_map(|arquivo| Some(self.fontes.get(*arquivo)?.0)).collect();
        // O `mod x;` que fecha um ciclo acha o arquivo sem virar nó: quem o escreve, mesmo sem mudar, pode ganhar ou
        // perder o arquivo com a árvore igual.
        let outros_mods = |um: &Indice, outro: &Indice| -> Vec<u32> {
            let mudou = um.arquivos_dos_mods.iter().filter(|(chave, achados)| outro.arquivos_dos_mods.get(*chave) != Some(*achados));
            mudou.filter_map(|((arquivo, _), _)| Some(self.fontes.get(arquivo)?.0)).collect()
        };
        vencidas.extend(outros_mods(self, antes));
        vencidas.extend(outros_mods(antes, self));
        if mudados.iter().any(|arquivo| self.associadas_de(arquivo) != antes.associadas_de(arquivo)) {
            vencidas.insert(GLOBAIS);
        }
        Some(vencidas)
    }

    /// As funções de `impl` e de `trait` de cada módulo do arquivo, como (nó, se é de trait, tipo, função): a parte que
    /// ele dá a `com_impl` e `com_trait`.
    fn associadas_de(&self, arquivo: &str) -> HashSet<(usize, bool, &str, &str)> {
        let mut dele = HashSet::new();
        let Some((_, fonte)) = self.fontes.get(arquivo) else { return dele };
        for (&bloco, nos) in self.de.get(arquivo).into_iter().flatten() {
            let de = |no: usize| {
                let impls = fonte.associadas.iter().map(|a| (false, a));
                let traits = fonte.de_trait.iter().map(|a| (true, a));
                impls.chain(traits).filter(|(_, a)| a.0 == bloco).map(move |(de_trait, a)| (no, de_trait, a.1.as_str(), a.2.as_str()))
            };
            for &no in nos {
                dele.extend(de(no));
            }
        }
        dele
    }

    pub(super) fn nos_de(&self, arquivo: &str, bloco: usize) -> &[usize] {
        self.de.get(arquivo).and_then(|blocos| blocos.get(&bloco)).map_or(&[], Vec::as_slice)
    }

    /// Os módulos com um `impl` de um tipo chamado `tipo` que tem `funcao`. Montado só quando alguma chamada pede.
    pub(super) fn com_impl(&self, tipo: &str, funcao: &str) -> &[usize] {
        anotar_consulta(GLOBAIS);
        let impls = self.impls.get_or_init(|| {
            let mut impls: HashMap<(String, String), Vec<usize>> = HashMap::new();
            for (no, modulo) in self.nos.iter().enumerate() {
                let Some((_, fonte)) = self.fontes.get(&modulo.arquivo) else { continue };
                for (_, tipo, funcao) in fonte.associadas.iter().filter(|a| a.0 == modulo.escopo) {
                    impls.entry((tipo.clone(), funcao.clone())).or_default().push(no);
                }
            }
            impls
        });
        impls.get(&(tipo.to_string(), funcao.to_string())).map_or(&[], Vec::as_slice)
    }

    /// Os módulos com um `trait` que declara `funcao`. Montado só quando alguma chamada pede.
    pub(super) fn com_trait(&self, funcao: &str) -> &[usize] {
        anotar_consulta(GLOBAIS);
        let traits = self.traits.get_or_init(|| {
            let mut traits: HashMap<String, Vec<usize>> = HashMap::new();
            for (no, modulo) in self.nos.iter().enumerate() {
                let Some((_, fonte)) = self.fontes.get(&modulo.arquivo) else { continue };
                for (_, _, funcao) in fonte.de_trait.iter().filter(|a| a.0 == modulo.escopo) {
                    traits.entry(funcao.clone()).or_default().push(no);
                }
            }
            traits
        });
        traits.get(funcao).map_or(&[], Vec::as_slice)
    }

    /// Os arquivos que o `mod x;` na posição `i` de `arquivo` achou; `None` se nenhum.
    pub(super) fn arquivos_do_mod(&self, arquivo: &str, i: usize) -> Option<&BTreeSet<String>> {
        self.arquivos_dos_mods.get(&(arquivo.to_string(), i))
    }

    /// O alvo que é depender do módulo `no` a partir de `de`: o arquivo dele ou, quando ele tem um por sistema, a pasta.
    /// De dentro de uma das variantes, é ela que está em uso.
    pub(super) fn alvo_de(&self, no: usize, de: usize) -> String {
        let variantes = &self.nos[no].variantes;
        let em_uso = std::iter::successors(Some(de), |&acima| self.nos[acima].pai).find(|acima| variantes.contains(acima));
        let pasta = || um_alvo(variantes.iter().map(|&v| self.nos[v].arquivo.as_str()));
        em_uso.is_none().then(pasta).flatten().unwrap_or_else(|| self.nos[em_uso.unwrap_or(no)].arquivo.clone())
    }

    /// O caminho do módulo `no` dentro do arquivo dele: vazio no módulo que é o arquivo, `a::b` num `mod b` escrito em
    /// `mod a`. Sem a crate nem o que está acima do arquivo, para ser o mesmo em todas as árvores em que ele está.
    pub(super) fn escrito_em(&self, no: usize) -> String {
        let acima = std::iter::successors(Some(no), |&acima| self.nos[acima].pai);
        let mut nomes: Vec<&str> = acima.take_while(|&no| self.nos[no].escopo != 0).map(|no| self.nos[no].nome.as_str()).collect();
        nomes.reverse();
        nomes.join("::")
    }

    /// O `CARGO_MANIFEST_DIR` com que `arquivo` se compila: a pasta do pacote que o carrega ou, fora de toda árvore, a do
    /// mais próximo acima dele. `None` quando não há um só.
    pub(super) fn pasta_do_manifesto<'a>(&'a self, arquivo: &'a str, projeto: &Projeto) -> Option<&'a str> {
        let nos = self.de.get(arquivo).into_iter().flat_map(HashMap::values).flatten();
        let pastas: BTreeSet<&str> = nos.map(|&no| self.crates[self.nos[no].krate].pasta.as_str()).collect();
        if pastas.is_empty() {
            let de_pacote: HashSet<&str> = projeto.manifestos::<Manifesto>().filter(|(_, m)| m.pacote.is_some()).map(|(c, _)| pasta_de(c)).collect();
            return ate_a_raiz(pasta_de(arquivo)).find(|pasta| de_pacote.contains(pasta));
        }
        pastas.first().copied().filter(|_| pastas.len() == 1)
    }

    /// Há algum módulo com este nome, em qualquer árvore?
    pub(super) fn tem_modulo(&self, nome: &str) -> bool {
        self.nos.iter().any(|no| no.filhos.contains_key(nome))
    }

    fn novo(&mut self, pai: Option<usize>, krate: usize, arquivo: String, escopo: usize, vis: Vis) -> usize {
        let no = self.nos.len();
        self.de.entry(arquivo.clone()).or_default().entry(escopo).or_default().push(no);
        let nome = String::new();
        self.nos.push(No { pai, krate, arquivo, escopo, filhos: HashMap::new(), nome, vis, variantes: Vec::new(), cfg: false, opaco: false });
        no
    }

    /// O submódulo que `declaracao` escreve em `pai`.
    fn novo_filho(&mut self, pai: usize, declaracao: &Declaracao, arquivo: String, escopo: usize) -> usize {
        let filho = self.novo(Some(pai), self.nos[pai].krate, arquivo, escopo, declaracao.vis.clone());
        self.nos[filho].nome = declaracao.nome.clone();
        self.nos[filho].cfg = declaracao.cfg || declaracao.escopo != self.nos[pai].escopo;
        self.nos[filho].opaco = !declaracao.condicionais.is_empty();
        self.nos[pai].filhos.entry(declaracao.nome.clone()).or_default().push(filho);
        filho
    }

    /// A árvore da crate que começa em `arquivo`, do pacote de `pasta`.
    fn plantar(&mut self, arquivo: String, pasta: &str, projeto: &Projeto) -> usize {
        let krate = self.crates.len();
        let raiz = self.novo(None, krate, arquivo, 0, Vis::Publica);
        let (pacote, pasta, alcance) = (0, pasta.to_string(), Arc::default());
        self.crates.push(Crate { raiz, externas: HashMap::new(), exportadas: HashSet::new(), de_fora: HashSet::new(), pacote, pasta, alcance });
        self.descer(raiz, true, &mut Vec::new(), projeto);
        krate
    }

    /// Os submódulos do módulo que é o arquivo inteiro. `mod_rs` é a raiz, o `mod.rs` e o arquivo de um `#[path]`, cujos
    /// filhos ficam na pasta dele; os de `a.rs` ficam em `a/`. `acima` são os arquivos até aqui, contra o ciclo.
    fn descer(&mut self, no: usize, mod_rs: bool, acima: &mut Vec<String>, projeto: &Projeto) {
        let arquivo = self.nos[no].arquivo.clone();
        let Some(fonte) = self.fontes.get(&arquivo).map(|(_, fonte)| fonte.clone()) else { return };
        let exportadas = fonte.itens.iter().filter(|i| i.exportado).map(|i| i.nome.clone());
        self.crates[self.nos[no].krate].exportadas.extend(exportadas);
        let pasta = pasta_de(&arquivo).to_string();
        let filhos_em = match arquivo.rsplit_once('.') {
            Some((sem_extensao, _)) if !mod_rs => sem_extensao.to_string(),
            _ => pasta.clone(),
        };
        acima.push(arquivo);
        self.declarar(no, &fonte, &filhos_em, &pasta, acima, 0, projeto);
        acima.pop();
    }

    /// Os `mod` escritos no módulo `no`. `filhos_em` é a pasta onde um `mod x;` procura, e `atributo_em`, a de onde um
    /// `#[path]` parte.
    #[allow(clippy::too_many_arguments)]
    fn declarar(&mut self, no: usize, fonte: &Fonte, filhos_em: &str, atributo_em: &str, acima: &mut Vec<String>, nivel: usize, projeto: &Projeto) {
        if nivel > NIVEIS || acima.len() > NIVEIS {
            return;
        }
        let bloco = self.nos[no].escopo;
        for (i, declaracao) in fonte.modulos.iter().enumerate().filter(|(_, d)| fonte.escopos[d.escopo].modulo == bloco) {
            let nome = &declaracao.nome;
            let atributo = declaracao.atributo.as_ref().map(|a| resolver_relativo(atributo_em, a));
            match declaracao.corpo {
                Some(corpo) => {
                    let pasta = atributo.flatten().unwrap_or_else(|| juntar(filhos_em, nome));
                    let filho = self.novo_filho(no, declaracao, self.nos[no].arquivo.clone(), corpo);
                    self.declarar(filho, fonte, &pasta, &pasta, acima, nivel + 1, projeto);
                }
                None => {
                    let candidatos = match atributo {
                        Some(alvo) => vec![(alvo, true)],
                        None => {
                            let base = juntar(filhos_em, nome);
                            vec![(Some(format!("{base}.rs")), false), (Some(format!("{base}/mod.rs")), true)]
                        }
                    };
                    let existe = |(alvo, mod_rs): (Option<String>, bool)| Some((alvo.filter(|a| projeto.tem_arquivo(a))?, mod_rs));
                    // O de sempre e o de cada `cfg_attr`: achando dois, o alvo depende de como se compila.
                    let condicionais = declaracao.condicionais.iter().map(|c| (resolver_relativo(atributo_em, c), true));
                    let achados = candidatos.into_iter().find_map(existe).into_iter().chain(condicionais.filter_map(existe));
                    for (alvo, mod_rs) in achados {
                        self.arquivos_dos_mods.entry((self.nos[no].arquivo.clone(), i)).or_default().insert(alvo.clone());
                        if acima.contains(&alvo) {
                            continue;
                        }
                        let filho = self.novo_filho(no, declaracao, alvo, 0);
                        self.descer(filho, mod_rs, acima, projeto);
                    }
                }
            }
        }
        let repetidos: Vec<Vec<usize>> = self.nos[no].filhos.values().filter(|v| v.len() > 1).cloned().collect();
        for variantes in repetidos {
            for &variante in &variantes {
                self.nos[variante].variantes = variantes.clone();
            }
        }
    }
}

/// O alvo comum a todos os `arquivos`: o próprio, se é um só, ou a pasta deles, com "/" no fim. `None` quando estão em
/// pastas diferentes.
pub(super) fn um_alvo<'a>(mut arquivos: impl Iterator<Item = &'a str>) -> Option<String> {
    let primeiro = arquivos.next()?;
    let (mut um_so, pasta) = (true, pasta_de(primeiro));
    for arquivo in arquivos {
        um_so &= arquivo == primeiro;
        if pasta_de(arquivo) != pasta {
            return None;
        }
    }
    Some(if um_so { primeiro.to_string() } else { format!("{pasta}/") })
}

pub(super) fn montar(fontes: HashMap<String, Arc<Fonte>>, projeto: &Projeto) -> Indice {
    let manifestos: BTreeMap<&str, &Manifesto> = projeto.manifestos::<Manifesto>().map(|(caminho, m)| (pasta_de(caminho), m)).collect();
    let mut arquivos: Vec<String> = fontes.keys().cloned().collect();
    arquivos.sort();
    // A senha é a posição em ordem alfabética: igual de uma análise a outra enquanto os arquivos forem os mesmos.
    let com_senha = fontes.into_iter().map(|(arquivo, fonte)| {
        let senha = arquivos.binary_search(&arquivo).expect("a lista é a das chaves") as u32;
        (arquivo, (senha, fonte))
    });
    let mut indice = Indice { fontes: com_senha.collect(), ..Indice::default() };
    // A crate da lib de cada pacote, e de que pacote e tipo é cada crate.
    let mut libs: HashMap<&str, usize> = HashMap::new();
    let mut origens = Vec::new();
    for (&pasta, manifesto) in &manifestos {
        let Some(pacote) = &manifesto.pacote else { continue };
        for (arquivo, tipo) in raizes(pasta, pacote, &arquivos, projeto) {
            let krate = indice.plantar(arquivo, pasta, projeto);
            let raiz = indice.crates[krate].raiz;
            indice.nos[raiz].nome = pacote.nome_da_lib.clone();
            if tipo == Tipo::Lib {
                libs.insert(pasta, krate);
                indice.nomes_de_crate.insert(pacote.nome_da_lib.clone());
            }
            origens.push((pasta, pacote, tipo));
        }
    }
    // Só agora todas as libs têm número.
    let alcances = alcances(&manifestos);
    for (krate, (pasta, pacote, tipo)) in origens.into_iter().enumerate() {
        if let Some((numero, alcance)) = alcances.get(pasta) {
            indice.crates[krate].pacote = *numero;
            indice.crates[krate].alcance = alcance.clone();
        }
        let declaradas = if tipo == Tipo::Build { &pacote.dependencias_de_build } else { &pacote.dependencias };
        let mut externas = HashMap::new();
        let mut de_fora = HashSet::new();
        for (chave, dependencia) in declaradas {
            let Some((nome, alvo)) = nome_de_crate(pasta, chave, dependencia, &manifestos, &libs, projeto) else { continue };
            let Some(alvo) = alvo else {
                de_fora.insert(nome);
                continue;
            };
            indice.nomes_de_crate.insert(nome.clone());
            let atual = externas.entry(nome).or_insert(alvo);
            if *atual != alvo {
                *atual = Err("mais de uma dependência com este nome");
            }
        }
        if let (Tipo::Outro, Some(&lib)) = (tipo, libs.get(pasta)) {
            externas.insert(pacote.nome_da_lib.clone(), Ok(lib));
        }
        indice.crates[krate].externas = externas;
        indice.crates[krate].de_fora = de_fora;
    }
    indice.nomeaveis = nomeaveis(&indice);
    indice.declarado_em = declarado_em(&indice);
    indice.macros_com_use = indice.fontes.values().flat_map(|(_, fonte)| &fonte.macros_com_use).cloned().collect();
    indice
}

/// O `Indice::declarado_em`.
fn declarado_em(indice: &Indice) -> HashMap<String, HashSet<usize>> {
    let mut nomes: HashMap<String, HashSet<usize>> = HashMap::new();
    for no in &indice.nos {
        let usos = indice.fontes.get(&no.arquivo).into_iter().flat_map(|(_, fonte)| &fonte.usos);
        let apelidos = usos.filter_map(|u| u.nome.as_ref().filter(|&nome| u.caminho.segmentos.last() != Some(nome)));
        for nome in no.filhos.keys().chain(apelidos) {
            nomes.entry(nome.clone()).or_default().insert(indice.crates[no.krate].pacote);
        }
    }
    nomes
}

/// Os nomes de `Indice::nomeaveis`. Um `use a::b as c` (ou `extern crate x as y`) só dá a `c` o que `b` alcança: é apelido
/// do projeto quando `b` é, o que se fecha em cadeia.
fn nomeaveis(indice: &Indice) -> HashSet<String> {
    let modulos = indice.nos.iter().flat_map(|no| no.filhos.keys());
    let mut nomes: HashSet<String> = modulos.chain(&indice.nomes_de_crate).cloned().collect();
    let usos = indice.fontes.values().flat_map(|(_, fonte)| &fonte.usos);
    let apelidos: Vec<(&String, &str)> = usos.filter_map(|u| Some((u.nome.as_ref()?, u.caminho.segmentos.last()?.as_str()))).collect();
    loop {
        let antes = nomes.len();
        for &(nome, alvo) in &apelidos {
            if nome != alvo && (matches!(alvo, "crate" | "$crate" | "self" | "super") || nomes.contains(alvo)) {
                nomes.insert(nome.clone());
            }
        }
        if nomes.len() == antes {
            return nomes;
        }
    }
}

/// O arquivo em que começa cada alvo do pacote de `pasta`, sem repetir: os declarados e os que o Cargo acha sozinho.
fn raizes(pasta: &str, pacote: &Pacote, arquivos: &[String], projeto: &Projeto) -> Vec<(String, Tipo)> {
    let existente = |caminho: &str| resolver_relativo(pasta, caminho).filter(|c| projeto.tem_arquivo(c));
    let mut raizes = Vec::new();
    let lib = pacote.lib.as_deref().or(pacote.autolib.then_some("src/lib.rs"));
    raizes.extend(lib.and_then(existente).map(|a| (a, Tipo::Lib)));
    raizes.extend(pacote.build.as_deref().and_then(existente).map(|a| (a, Tipo::Build)));
    for (i, (familia, pasta_da_familia, _)) in FAMILIAS.iter().enumerate() {
        for alvo in &pacote.declarados[i] {
            let achado = match (&alvo.caminho, &alvo.nome) {
                (Some(caminho), _) => existente(caminho),
                (None, Some(nome)) => existente(&format!("{pasta_da_familia}/{nome}.rs"))
                    .or_else(|| existente(&format!("{pasta_da_familia}/{nome}/main.rs")))
                    .or_else(|| (*familia == "bin" && *nome == pacote.nome).then(|| existente("src/main.rs")).flatten()),
                (None, None) => None,
            };
            raizes.extend(achado.map(|a| (a, Tipo::Outro)));
        }
        if !pacote.automaticos[i] {
            continue;
        }
        if *familia == "bin" {
            raizes.extend(existente("src/main.rs").map(|a| (a, Tipo::Outro)));
        }
        let prefixo = format!("{}/", juntar(pasta, pasta_da_familia));
        let achados = arquivos.iter().filter(|arquivo| {
            arquivo.strip_prefix(&prefixo).is_some_and(|resto| match resto.split_once('/') {
                None => resto.ends_with(".rs"),
                Some((_, dentro)) => dentro == "main.rs",
            })
        });
        raizes.extend(achados.map(|a| (a.clone(), Tipo::Outro)));
    }
    let mut vistos = HashSet::new();
    raizes.retain(|(arquivo, _)| vistos.insert(arquivo.clone()));
    raizes
}

/// Por pasta de pacote, o número dele e os pacotes que um nome saído da lib dele pode alcançar: ele e, em cadeia, os das
/// dependências por caminho que não são de dev. Uma de dev pode fechar um ciclo, mas não chega à lib que os outros usam.
fn alcances<'a>(manifestos: &BTreeMap<&'a str, &Manifesto>) -> HashMap<&'a str, (usize, Arc<HashSet<usize>>)> {
    let pacotes: Vec<(&str, &Pacote)> = manifestos.iter().filter_map(|(&pasta, m)| Some((pasta, m.pacote.as_ref()?))).collect();
    let numeros: HashMap<&str, usize> = pacotes.iter().enumerate().map(|(numero, &(pasta, _))| (pasta, numero)).collect();
    let numero_de = |pasta: &str, chave: &str, dependencia: &Dependencia| {
        let (base, dependencia) = herdada(pasta, chave, dependencia, manifestos)?;
        numeros.get(resolver_relativo(base, dependencia.caminho.as_deref()?)?.as_str()).copied()
    };
    let diretas: Vec<Vec<usize>> = (pacotes.iter())
        .map(|&(pasta, pacote)| pacote.dependencias_normais.iter().filter_map(|(chave, d)| numero_de(pasta, chave, d)).collect())
        .collect();
    let alcance = |de: usize| {
        let (mut vistos, mut faltam) = (HashSet::from([de]), vec![de]);
        while let Some(pacote) = faltam.pop() {
            faltam.extend(diretas[pacote].iter().copied().filter(|&d| vistos.insert(d)));
        }
        Arc::new(vistos)
    };
    pacotes.iter().enumerate().map(|(numero, &(pasta, _))| (pasta, (numero, alcance(numero)))).collect()
}

/// A dependência como está declarada: a `workspace = true` de um pacote de `pasta` é a da raiz do workspace. Vem com a pasta
/// de que o `path` dela parte.
fn herdada<'a>(
    pasta: &'a str,
    chave: &str,
    dependencia: &'a Dependencia,
    manifestos: &BTreeMap<&str, &'a Manifesto>,
) -> Option<(&'a str, &'a Dependencia)> {
    if !dependencia.workspace {
        return Some((pasta, dependencia));
    }
    // A raiz do workspace é o manifesto com `[workspace]` mais próximo acima.
    let (raiz, declaradas) = ate_a_raiz(pasta).find_map(|p| Some((p, manifestos.get(p)?.workspace.as_ref()?)))?;
    Some((raiz, declaradas.get(chave)?))
}

/// O nome que uma dependência tem no código do pacote de `pasta`, e a crate do projeto para onde ele leva: sem alvo, a
/// biblioteca é de fora com certeza (não tem `path`). `None` quando não conta nem como uma coisa nem como outra: a que sai
/// do projeto ou está fora da análise.
fn nome_de_crate(
    pasta: &str,
    chave: &str,
    dependencia: &Dependencia,
    manifestos: &BTreeMap<&str, &Manifesto>,
    libs: &HashMap<&str, usize>,
    projeto: &Projeto,
) -> Option<(String, Option<Result<usize, &'static str>>)> {
    let (base, dependencia) = herdada(pasta, chave, dependencia, manifestos)?;
    let pela_chave = chave.replace('-', "_");
    let Some(caminho) = dependencia.caminho.as_deref() else { return Some((pela_chave, None)) };
    let alvo = resolver_relativo(base, caminho)?;
    let motivo = match manifestos.get(alvo.as_str()) {
        Some(Manifesto { pacote: Some(pacote), .. }) => {
            let nome = if dependencia.pacote.is_some() { pela_chave } else { pacote.nome_da_lib.clone() };
            return Some((nome, Some(libs.get(alvo.as_str()).copied().ok_or("a dependência por caminho não tem biblioteca"))));
        }
        Some(_) => "o Cargo.toml da dependência não descreve um pacote",
        // Listado mas não lido: está fora da análise, e o que há nele também.
        None if projeto.tem_arquivo(&juntar(&alvo, "Cargo.toml")) => return None,
        None => "dependência por caminho sem Cargo.toml",
    };
    Some((pela_chave, Some(Err(motivo))))
}
