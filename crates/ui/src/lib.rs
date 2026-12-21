//! Peças de interface comuns à bancada e aos crates de tela: tema, recursos embutidos, estado salvo, widgets e a faixa
//! de abas. Contrato dos crates de tela em `README.md`.
// A saída dos macros do GPUI aponta para `gpui::`; o alias resolve tudo pelo Kit.
extern crate gpui_kit as gpui;

pub mod avisos;
pub mod barra;
pub mod caminhos;
pub mod colagem;
pub mod estado;
pub mod faixa;
pub mod gatilho;
pub mod icones_arquivo;
pub mod janela;
pub mod lista;
pub(crate) mod quebra;
pub mod recursos;
pub mod sondagem;
pub mod tema;
pub mod widgets;

pub use icones_arquivo::icone_arquivo;
pub use gatilho::Gatilho;
pub use faixa::{Aba, ArrastoAba, EstadoFaixa, FaixaAbas, MoverAba};
pub use lista::{EstadoLista, ItemLista, ListaAbas};
