//! O que o programa nunca alcança. O nome igual não diz quem é quem; o compilador da linguagem, sim. Dele sai o grafo de quem
//! usa quem, e o que nenhum caminho liga ao começo do programa é para apagar.
//!
//! Os princípios são os mesmos em toda linguagem, e o julgamento é um só (`julgar`). O que muda é como se pergunta ao
//! compilador:
//! - o que ele pode não ter visto conta como uso;
//! - o que só os testes usam só sai se eles não provam mais nada;
//! - o código do projeto nunca é tocado.
mod go;
mod julgar;
mod lsp;
mod rust;
mod ts;

pub(super) use go::rodar as rodar_go;
pub use rust::compilar;
pub(super) use rust::rodar as rodar_rust;
pub(super) use ts::rodar as rodar_ts;

use super::leitura::{em_paralelo, ler};
use super::TETO_DO_TEXTO;
use crate::ide::files;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tree_sitter::Node;

/// Os de `por_nome` que os textos de `arquivos` citam: do que o compilador não lê, qualquer nome pode ser um uso.
fn citados_em(dir: &Path, arquivos: &[&String], por_nome: &HashMap<&str, Vec<usize>>) -> Result<HashSet<usize>, String> {
    let base = files::base_projeto(dir);
    let deste = |rel: &&String| {
        let texto = ler(dir, &base, rel, TETO_DO_TEXTO).unwrap_or_default();
        let palavras = texto.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'));
        palavras.filter_map(|p| por_nome.get(p)).flatten().copied().collect::<HashSet<usize>>()
    };
    Ok(em_paralelo(arquivos, deste, |_| {})?.into_iter().flatten().collect())
}

/// Quantos núcleos um compilador usa, como o Go os lê em `GOMAXPROCS`: o usuário segue trabalhando.
fn metade_dos_nucleos() -> String {
    std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)).to_string()
}

/// Passa pelos nós, cada um antes dos que estão dentro dele. `ver` responde se é para descer no nó.
fn percorrer<'a>(raiz: Node<'a>, mut ver: impl FnMut(Node<'a>) -> bool) {
    let mut cursor = raiz.walk();
    loop {
        if ver(cursor.node()) && cursor.goto_first_child() {
            continue;
        }
        while cursor.node().id() == raiz.id() || !cursor.goto_next_sibling() {
            if cursor.node().id() == raiz.id() || !cursor.goto_parent() {
                return;
            }
        }
    }
}
