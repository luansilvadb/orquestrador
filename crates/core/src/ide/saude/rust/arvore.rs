//! As árvores de módulos: uma por alvo (lib, bin, teste, exemplo, bench, build) de cada pacote do projeto. É por elas
//! que um caminho chega a um arquivo, e um nome de crate, à árvore de outro pacote.
use super::super::caminho::{ate_a_raiz, juntar, pasta_de, resolver_relativo};
use super::super::leitor::Projeto;
use super::fonte::{Declaracao, Fonte, Vis};
use super::manifesto::{Dependencia, Manifesto, Pacote, FAMILIAS};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

/// Módulos um dentro do outro além disto não são seguidos: ninguém escreve, e a pilha agradece.
const NIVEIS: usize = 128;

#[derive(Default)]
pub(super) struct Indice {
    pub fontes: HashMap<String, Arc<Fonte>>,
    pub nos: Vec<No>,
    pub crates: Vec<Crate>,
    /// Os nós de cada arquivo, pelo bloco que abre o módulo.
    de: HashMap<String, HashMap<usize, Vec<usize>>>,
    /// Os `mod x;` que acharam arquivo em alguma árvore: (arquivo, bloco, nome).
    mods_com_arquivo: HashSet<(String, usize, String)>,
    /// Os nomes pelos quais alguma crate do projeto é chamada no código.
    pub nomes_de_crate: HashSet<String>,
    /// Os nomes pelos quais um caminho pode chegar a um módulo ou crate do projeto: os deles e os apelidos de `use`. Um
    /// nome fora daqui não leva a arquivo nenhum, venha de onde vier.
    pub nomeaveis: HashSet<String>,
    /// Os `macro_rules!` do projeto que deixam um `use` onde são invocados.
    pub macros_com_use: HashSet<String>,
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
    /// O arquivo dele depende de como se compila (`cfg_attr(path)`, ou `#[path]` sob `cfg`): um `use *` não o enumera.
    pub opaco: bool,
}

pub(super) struct Crate {
    pub raiz: usize,
    /// O que cada nome de crate do projeto quer dizer nesta: a crate dele, ou por que não se sabe. Os nomes que não estão
    /// aqui são bibliotecas de fora.
    pub externas: HashMap<String, Result<usize, &'static str>>,
    /// Os `macro_rules!` exportados em qualquer arquivo dela, que a raiz também declara.
    pub exportadas: HashSet<String>,
    /// Os nomes das dependências sem `path`: bibliotecas de fora, com certeza.
    pub de_fora: HashSet<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Tipo {
    Lib,
    /// Bin, teste, exemplo e bench: enxergam a lib do próprio pacote pelo nome.
    Outro,
    Build,
}

impl Indice {
    pub(super) fn nos_de(&self, arquivo: &str, bloco: usize) -> &[usize] {
        self.de.get(arquivo).and_then(|blocos| blocos.get(&bloco)).map_or(&[], Vec::as_slice)
    }

    /// Os módulos com um `impl` de um tipo chamado `tipo` que tem `funcao`. Montado só quando alguma chamada pede.
    pub(super) fn com_impl(&self, tipo: &str, funcao: &str) -> &[usize] {
        let impls = self.impls.get_or_init(|| {
            let mut impls: HashMap<(String, String), Vec<usize>> = HashMap::new();
            for (no, modulo) in self.nos.iter().enumerate() {
                let Some(fonte) = self.fontes.get(&modulo.arquivo) else { continue };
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
        let traits = self.traits.get_or_init(|| {
            let mut traits: HashMap<String, Vec<usize>> = HashMap::new();
            for (no, modulo) in self.nos.iter().enumerate() {
                let Some(fonte) = self.fontes.get(&modulo.arquivo) else { continue };
                for (_, _, funcao) in fonte.de_trait.iter().filter(|a| a.0 == modulo.escopo) {
                    traits.entry(funcao.clone()).or_default().push(no);
                }
            }
            traits
        });
        traits.get(funcao).map_or(&[], Vec::as_slice)
    }

    pub(super) fn mod_com_arquivo(&self, arquivo: &str, bloco: usize, nome: &str) -> bool {
        self.mods_com_arquivo.contains(&(arquivo.to_string(), bloco, nome.to_string()))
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
        self.nos[filho].opaco = !declaracao.condicionais.is_empty() || declaracao.cfg && declaracao.atributo.is_some();
        self.nos[pai].filhos.entry(declaracao.nome.clone()).or_default().push(filho);
        filho
    }

    /// A árvore da crate que começa em `arquivo`.
    fn plantar(&mut self, arquivo: String, projeto: &Projeto) -> usize {
        let krate = self.crates.len();
        let raiz = self.novo(None, krate, arquivo, 0, Vis::Publica);
        self.crates.push(Crate { raiz, externas: HashMap::new(), exportadas: HashSet::new(), de_fora: HashSet::new() });
        self.descer(raiz, true, &mut Vec::new(), projeto);
        krate
    }

    /// Os submódulos do módulo que é o arquivo inteiro. `mod_rs` é a raiz, o `mod.rs` e o arquivo de um `#[path]`, cujos
    /// filhos ficam na pasta dele; os de `a.rs` ficam em `a/`. `acima` são os arquivos até aqui, contra o ciclo.
    fn descer(&mut self, no: usize, mod_rs: bool, acima: &mut Vec<String>, projeto: &Projeto) {
        let arquivo = self.nos[no].arquivo.clone();
        let Some(fonte) = self.fontes.get(&arquivo).cloned() else { return };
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
        for declaracao in fonte.modulos.iter().filter(|d| fonte.escopos[d.escopo].modulo == bloco) {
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
                        self.mods_com_arquivo.insert((self.nos[no].arquivo.clone(), declaracao.escopo, nome.clone()));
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

pub(super) fn montar(fontes: HashMap<String, Arc<Fonte>>, projeto: &Projeto) -> Indice {
    let manifestos: BTreeMap<&str, &Manifesto> = projeto.manifestos::<Manifesto>().map(|(caminho, m)| (pasta_de(caminho), m)).collect();
    let mut arquivos: Vec<String> = fontes.keys().cloned().collect();
    arquivos.sort();
    let mut indice = Indice { fontes, ..Indice::default() };
    // A crate da lib de cada pacote, e de que pacote e tipo é cada crate.
    let mut libs: HashMap<&str, usize> = HashMap::new();
    let mut origens = Vec::new();
    for (&pasta, manifesto) in &manifestos {
        let Some(pacote) = &manifesto.pacote else { continue };
        for (arquivo, tipo) in raizes(pasta, pacote, &arquivos, projeto) {
            let krate = indice.plantar(arquivo, projeto);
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
    for (krate, (pasta, pacote, tipo)) in origens.into_iter().enumerate() {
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
    indice.macros_com_use = indice.fontes.values().flat_map(|fonte| &fonte.macros_com_use).cloned().collect();
    indice
}

/// Os nomes de `Indice::nomeaveis`. Um `use a::b as c` (ou `extern crate x as y`) só dá a `c` o que `b` alcança: é apelido
/// do projeto quando `b` é, o que se fecha em cadeia.
fn nomeaveis(indice: &Indice) -> HashSet<String> {
    let modulos = indice.nos.iter().flat_map(|no| no.filhos.keys());
    let mut nomes: HashSet<String> = modulos.chain(&indice.nomes_de_crate).cloned().collect();
    let usos = indice.fontes.values().flat_map(|fonte| &fonte.usos);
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
    let (base, dependencia) = if dependencia.workspace {
        // A raiz do workspace é o manifesto com `[workspace]` mais próximo acima.
        let (raiz, declaradas) = ate_a_raiz(pasta).find_map(|p| Some((p, manifestos.get(p)?.workspace.as_ref()?)))?;
        (raiz, declaradas.get(chave)?)
    } else {
        (pasta, dependencia)
    };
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
