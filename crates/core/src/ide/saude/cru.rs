//! A medida crua de cada pasta: a que a partida e a seção SAÚDE comparam (`partida`). A da tela conta por área, tira o que é
//! comum ao projeto e olha o nome dos arquivos. Isso serve para escolher o que mostrar, mas o número também cai quando
//! alguém só move ou renomeia um arquivo. Aqui não há área, comum nem palavra: um nome usado de fora é ele e o lugar onde
//! está definido, e só deixa de contar quando ninguém na pasta o usa mais.
//!
//! O que ela não vê: a reexportação não é seguida, e o nome que passa por uma fachada é o da fachada.
use super::caminho::{ate_a_raiz, pasta_de, sob};
use super::julgamento::Julgado;
use super::medidas::Grafo;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Os números crus de uma pasta, com as subpastas dela.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Crua {
    /// As pastas de fora em que está algo de que ela depende, também as comuns ao projeto. É só contexto: juntar os
    /// arquivos de fora numa pasta a diminui sem desfazer dependência nenhuma.
    pub pastas: usize,
    /// Pares distintos (lugar onde está definido, nome) dos nomes usados de fora.
    pub nomes: usize,
    /// Os arquivos de código.
    pub arquivos: usize,
    /// `Grafo::grupos_por_import`; `None` quando a coesão está em dúvida.
    pub grupos: Option<usize>,
}

/// Toda pasta com algum arquivo na análise.
pub(super) type Cruas = BTreeMap<String, Crua>;

/// `codigo` são os arquivos de código da análise, cada um com o que se concluiu dele.
pub(super) fn medir<'a>(grafo: &Grafo, codigo: impl Iterator<Item = (&'a str, &'a Julgado)>) -> Cruas {
    let mut nomes: HashMap<&str, HashSet<&(String, String)>> = HashMap::new();
    let mut arquivos: HashMap<&str, usize> = HashMap::new();
    for (arquivo, julgado) in codigo {
        for pasta in ate_a_raiz(pasta_de(arquivo)) {
            *arquivos.entry(pasta).or_default() += 1;
        }
        for nome in &julgado.nomes {
            // Da primeira pasta que contém também o lugar para cima, o nome é de dentro.
            for pasta in ate_a_raiz(pasta_de(arquivo)).take_while(|pasta| !sob(&nome.0, pasta)) {
                nomes.entry(pasta).or_default().insert(nome);
            }
        }
    }
    let de = |pasta: &str| Crua {
        pastas: grafo.externos().get(pasta).map_or(0, HashMap::len),
        nomes: nomes.get(pasta).map_or(0, HashSet::len),
        arquivos: arquivos.get(pasta).copied().unwrap_or_default(),
        grupos: grafo.grupos_por_import(pasta),
    };
    grafo.pastas().map(|pasta| (pasta.to_string(), de(pasta))).collect()
}
