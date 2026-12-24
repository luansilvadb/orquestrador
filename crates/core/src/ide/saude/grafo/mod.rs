//! O que o programa nunca alcança. O nome igual não diz quem é quem; o compilador da linguagem, sim. Dele sai o grafo de quem
//! usa quem, e o que nenhum caminho liga ao começo do programa é para apagar.
//!
//! Os princípios são os mesmos em toda linguagem, e o julgamento é um só (`julgar`). O que muda é como se pergunta ao
//! compilador:
//! - o que ele pode não ter visto conta como uso;
//! - o que só os testes usam só sai se eles não provam mais nada;
//! - o código do projeto nunca é tocado.
mod julgar;
mod lsp;
mod rust;
mod ts;

pub use rust::compilar;
pub(super) use rust::rodar as rodar_rust;
pub(super) use ts::rodar as rodar_ts;

use tree_sitter::Node;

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
