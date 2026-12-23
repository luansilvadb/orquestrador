//! As decisões do projeto somadas por pasta e as funções dele, para o antes e depois (`partida`) e para achar as complexas
//! (`historico`). O que se soma são as decisões, e não a complexidade: picotar uma função em pedaços deixa a soma igual, e
//! só o que foi simplificado a diminui. Levar o código para outra pasta baixa a soma desta e não a do projeto.
use super::caminho::{ate_a_raiz, sob};
use super::funcoes::{self, nome_da_chave, ultimo_nome, Funcoes};
use super::leitura::{em_paralelo, ler};
use super::medidas::e_de_teste;
use super::{Analisador, Complexa};
use crate::ide::files;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// A complexidade a partir da qual uma função pode aparecer na rota, se também muda.
pub const COMPLEXIDADE_MINIMA: u32 = 15;

/// As funções de cada arquivo de código, sem os de teste.
#[derive(Clone, Default)]
pub(super) struct Inventario(Arc<BTreeMap<String, Arc<Funcoes>>>);

/// O que uma pasta (com as subpastas) decide.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Decisoes {
    /// A complexidade e o nome da mais complexa. No empate, a primeira em ordem de caminho.
    pub maior: Option<(u32, String)>,
    pub soma: u32,
    /// As que estão no que as macros recebem, fora da soma: se sobem enquanto ela cai, só mudaram de lugar.
    pub em_macros: u32,
}

/// Os arquivos de `codigo` que só servem aos testes: pelo nome ou pela pasta (`e_de_teste`), ou porque o `mod` que os declara
/// só existe na compilação deles.
fn arquivos_de_teste<'a>(codigo: impl Iterator<Item = (&'a str, &'a Arc<Funcoes>)> + Clone) -> HashSet<&'a str> {
    let modulos: HashSet<&str> = codigo.clone().flat_map(|(_, f)| &f.modulos_de_teste).map(String::as_str).collect();
    // O `mod testes;` é `testes.rs` ou `testes/mod.rs`, e o que está em `testes/`.
    let num_modulo = |arquivo: &str| arquivo.strip_suffix(".rs").is_some_and(|m| ate_a_raiz(m).any(|acima| modulos.contains(acima)));
    codigo.map(|(arquivo, _)| arquivo).filter(|arquivo| e_de_teste(arquivo) || num_modulo(arquivo)).collect()
}

impl Inventario {
    pub(super) fn de<'a>(codigo: impl Iterator<Item = (&'a str, &'a Arc<Funcoes>)> + Clone) -> Inventario {
        let testes = arquivos_de_teste(codigo.clone());
        Inventario(Arc::new(codigo.filter(|(arquivo, _)| !testes.contains(arquivo)).map(|(a, f)| (a.to_string(), f.clone())).collect()))
    }

    /// Cada função fora dos testes, com o arquivo, em ordem de caminho e de linha.
    fn funcoes(&self) -> impl Iterator<Item = (&str, &funcoes::Funcao)> {
        self.0.iter().flat_map(|(arquivo, f)| f.funcoes.iter().filter(|f| !f.de_teste).map(move |f| (arquivo.as_str(), f)))
    }

    /// As de `COMPLEXIDADE_MINIMA` ou mais. A que a gramática não entendeu por inteiro fica de fora: a conta pode não ser a
    /// dela.
    pub(super) fn complexas(&self) -> Vec<Complexa> {
        let complexas = self.funcoes().filter(|(_, f)| f.complexidade() >= COMPLEXIDADE_MINIMA && !f.com_erro);
        let complexa = |(arquivo, f): (&str, &funcoes::Funcao)| Complexa {
            arquivo: arquivo.to_string(),
            linha: f.linha,
            chave: f.chave.clone(),
            complexidade: f.complexidade(),
        };
        complexas.map(complexa).collect()
    }

    /// Na raiz (""), as do projeto.
    pub(super) fn decisoes(&self, pasta: &str) -> Decisoes {
        let mut t = Decisoes::default();
        for (_, f) in self.0.iter().filter(|(arquivo, _)| sob(arquivo, pasta)) {
            t.soma += f.decisoes();
            t.em_macros += f.em_macros;
            for funcao in f.funcoes.iter().filter(|f| !f.de_teste) {
                if t.maior.as_ref().is_none_or(|(maior, _)| funcao.complexidade() > *maior) {
                    t.maior = Some((funcao.complexidade(), nome_da_chave(&funcao.chave)));
                }
            }
        }
        t
    }

    /// As funções de `pasta` que não havia em `antes`, pela chave. A que só mudou de arquivo não é nova: há uma de mesmo
    /// nome que sumiu de onde estava.
    pub(super) fn novas(&self, antes: &Inventario, pasta: &str) -> Vec<&str> {
        let chaves = |i: &Inventario| -> HashSet<(String, String)> {
            i.funcoes().map(|(arquivo, f)| (arquivo.to_string(), f.chave.clone())).collect()
        };
        let (havia, ha) = (chaves(antes), chaves(self));
        let mut sumidas: HashMap<String, usize> = HashMap::new();
        for (_, chave) in havia.difference(&ha) {
            *sumidas.entry(nome_da_chave(chave)).or_default() += 1;
        }
        let so_mudou_de_lugar = |chave: &str, sumidas: &mut HashMap<String, usize>| {
            sumidas.get_mut(&nome_da_chave(chave)).is_some_and(|resta| {
                let havia = *resta > 0;
                *resta = resta.saturating_sub(1);
                havia
            })
        };
        let mut novas = Vec::new();
        for (arquivo, f) in self.funcoes() {
            let nova = !havia.contains(&(arquivo.to_string(), f.chave.clone())) && !so_mudou_de_lugar(&f.chave, &mut sumidas);
            if nova && sob(arquivo, pasta) {
                novas.push(f.chave.as_str());
            }
        }
        novas
    }
}

impl Analisador {
    /// As funções da última análise.
    pub(super) fn inventario(&self) -> Inventario {
        Inventario::de(self.funcoes_lidas())
    }

    /// Os arquivos de código que só servem aos testes.
    pub(super) fn arquivos_de_teste(&self) -> HashSet<&str> {
        arquivos_de_teste(self.funcoes_lidas())
    }

    /// Cada arquivo que se pôde ler, com as funções dele.
    fn funcoes_lidas(&self) -> impl Iterator<Item = (&str, &Arc<Funcoes>)> + Clone {
        self.codigo.iter().filter_map(|(rel, g)| Some((rel.as_str(), &g.leitura.as_ref().ok()?.funcoes)))
    }

    /// Das funções `chaves`, quantas o projeto chama uma vez só, fora dos testes. A conta é pelo nome, e a que divide o dela
    /// com outra do projeto fica de fora, porque não se sabe de qual é a chamada. Lê de novo os arquivos que citam alguma.
    pub(super) fn chamadas_uma_vez(&self, inventario: &Inventario, chaves: &[&str]) -> Result<usize, String> {
        let mut quantas: HashMap<&str, usize> = HashMap::new();
        for (_, f) in inventario.funcoes() {
            *quantas.entry(ultimo_nome(&f.chave)).or_default() += 1;
        }
        let nomes: HashSet<&str> = chaves.iter().map(|chave| ultimo_nome(chave)).filter(|nome| quantas.get(nome) == Some(&1)).collect();
        if nomes.is_empty() {
            return Ok(0);
        }
        let base = files::base_projeto(&self.dir);
        let arquivos: Vec<&String> = inventario.0.keys().collect();
        let usos_de = |arquivo: &&String| {
            let leitor = &self.leitores[self.leitor_de(arquivo)?];
            let texto = ler(&self.dir, &base, arquivo, leitor.teto_do_codigo(arquivo)).ok()?;
            nomes.iter().any(|nome| texto.contains(nome)).then(|| funcoes::usos(leitor.as_ref(), arquivo, &texto, &nomes))
        };
        let mut usos: HashMap<String, usize> = HashMap::new();
        for (nome, vezes) in em_paralelo(&arquivos, usos_de, |_| {})?.into_iter().flatten().flatten() {
            *usos.entry(nome).or_default() += vezes;
        }
        Ok(chaves.iter().filter(|chave| usos.get(ultimo_nome(chave)) == Some(&1)).count())
    }
}

#[cfg(test)]
mod testes;
