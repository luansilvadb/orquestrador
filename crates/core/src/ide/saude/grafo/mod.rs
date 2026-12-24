//! O que o programa nunca alcança, em Rust. O nome igual não diz quem é quem; o compilador, sim: numa cópia do projeto, cada
//! função, constante e campo leva uma marca de obsoleto, e ele avisa em cada lugar que os usa. Disso sai o grafo de quem usa
//! quem, e o que nenhum caminho liga ao começo do programa é para apagar.
//!
//! O que o compilador pode não ter visto conta como uso: o que só compila noutro sistema ou com outra configuração.
mod compilador;
mod copia;
mod dados;
mod julgar;
mod pontos;

pub use compilador::compilar;

use super::apagar::Pacotes;
use super::cargo::{self, Aviso, Projeto, Trecho};
use super::Item;
use copia::Copia;
use julgar::{Grafo, Uso, Visto};
use std::path::Path;

/// O que o compilador achou no projeto do `Cargo.toml` de `raiz`.
pub(super) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let pasta = dir.join(raiz);
    let destino = Projeto::de(&pasta)?.destino()?;
    let fontes = pontos::ler(dir, arquivos)?;
    let copia = Copia::acertar(dir, &destino, arquivos, &fontes)?;
    let mut ligado = Ok(());
    let saida = cargo::compilar(&pasta, &destino, "check", |cmd| ligado = compilador::usar_a_copia(cmd.arg("--all-targets"), dir, &copia.pasta));
    ligado?;
    let saida = saida.map_err(|motivo| match motivo.as_str() {
        cargo::NAO_COMPILA => format!("{motivo}, ou o código cita um arquivo que o Git ignora"),
        _ => motivo,
    })?;
    let mut grafo = Grafo::novo(&fontes);
    for aviso in cargo::avisos(&saida) {
        anotar(&mut grafo, &aviso, &copia);
    }
    let mut pacotes = Pacotes::novo(dir, arquivos);
    Ok(grafo.julgar(|arquivo| pacotes.so_o_projeto_usa(arquivo)))
}

/// Leva ao grafo o que o compilador disse.
fn anotar(grafo: &mut Grafo, aviso: &Aviso, copia: &Copia) {
    let Some(trecho) = aviso.trecho() else { return };
    let lugar = |t: &Trecho| -> Option<(Visto, Uso)> { grafo.lugar(&copia.relativo(&t.file_name)?, t.byte_start..t.byte_end) };
    let onde = trecho.de_dentro_para_fora().find_map(lugar);
    match (aviso.codigo(), onde) {
        ("unknown_lints", Some((onde, _))) if aviso.texto().contains(pontos::COMPILADO) => grafo.compilou(onde),
        ("deprecated", onde) => {
            if let Some(usado) = grafo.marcado(aviso.texto()) {
                grafo.usou(usado, onde);
            }
        }
        _ => {}
    }
}
