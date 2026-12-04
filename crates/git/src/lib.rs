//! A tela Git (lateral) e as vistas de comparação e de conflito do editor. API pública em `README.md`.
// A saída dos macros do GPUI aponta para `gpui::`; o alias resolve tudo pelo Kit.
extern crate gpui_kit as gpui;

pub(crate) mod comparar;
pub(crate) mod comparador;
pub(crate) mod comum;
pub mod conflito_texto;
pub mod fonte;
pub(crate) mod grafo;
pub(crate) mod guarda;
pub(crate) mod realce;
pub mod simulado;
pub(crate) mod sondagem;
pub mod tela;
mod tela_grafo;
pub mod conflito;
pub mod diff;
#[cfg(test)]
mod testes;

pub use comum::{Alvo, Lado};
pub use fonte::{Fonte, FonteCore, FonteGit};
pub use guarda::GuardaGit;
pub use tela::{EventoGit, TelaGit};
pub use diff::{EventoDiff, VisaoDiff};
pub use conflito::{EventoConflito, RascunhoConflito, VisaoConflito};

/// Atalhos das vistas (F8/Shift+F8 no comparador, Ctrl+S no conflito, Shift+F10 e tecla de menu na tela Git). Chame uma vez, depois do `gpui_kit::init`.
pub fn init(cx: &mut gpui_kit::App) {
    realce::aquecer();
    diff::init(cx);
    tela::init(cx);
    conflito::init(cx);
}
