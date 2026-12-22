//! A tela Saúde: as medidas de acoplamento e coesão por pasta, achadas pelo motor de `orquestrador_core::ide::saude`.
//! Só mostra: não julga, não corrige nem sugere correção. API e eventos em `README.md`.
// A saída dos macros do GPUI aponta para `gpui::`; o alias resolve tudo pelo Kit.
extern crate gpui_kit as gpui;

pub mod logica;
mod tela;

pub use logica::{Ajustes, PreferenciaSaude};
pub use tela::{EventoSaude, TelaSaude};
