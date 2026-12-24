//! Quem usa quem em Rust: numa cópia do projeto, cada função, constante, tipo e campo leva uma marca de obsoleto, e o compilador avisa
//! em cada lugar que os usa. O que ele pode não ter visto é o que só compila noutro sistema ou com outra configuração.
mod compilador;
mod copia;
mod dados;
mod ligar;
mod pontos;

pub use compilador::compilar;

use crate::ide::saude::apagar::Pacotes;
use crate::ide::saude::cargo::{self, Aviso, Projeto, Trecho};
use crate::ide::saude::{orfaos, Ferramenta, Item};
use copia::Copia;
use ligar::{Ligacoes, Uso, Visto};
use std::path::Path;

/// O que o compilador achou no projeto do `Cargo.toml` de `raiz`.
pub(in crate::ide::saude) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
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
    let mut ligacoes = Ligacoes::novas(&fontes);
    for aviso in cargo::avisos(&saida) {
        anotar(&mut ligacoes, &aviso, &copia);
    }
    let mut itens = orfaos::itens(dir, arquivos, ligacoes.sem_quem_declare(), Ferramenta::Rustc)?;
    ligacoes.ignorar(&itens);
    let mut pacotes = Pacotes::novo(dir, arquivos);
    itens.extend(ligacoes.julgar(|arquivo| pacotes.so_o_projeto_usa(arquivo)));
    Ok(itens)
}

/// Guarda o que o compilador disse.
fn anotar(ligacoes: &mut Ligacoes, aviso: &Aviso, copia: &Copia) {
    let Some(trecho) = aviso.trecho() else { return };
    let lugar = |t: &Trecho| -> Option<(Visto, Uso)> { ligacoes.lugar(&copia.relativo(&t.file_name)?, t.byte_start..t.byte_end) };
    let onde = trecho.de_dentro_para_fora().find_map(lugar);
    match (aviso.codigo(), onde) {
        ("unknown_lints", Some((onde, _))) if aviso.texto().contains(pontos::COMPILADO) => ligacoes.compilou(onde),
        ("deprecated", onde) => {
            if let Some(usado) = ligacoes.marcado(aviso.texto()) {
                ligacoes.usou(usado, onde);
            }
        }
        _ => {}
    }
}
