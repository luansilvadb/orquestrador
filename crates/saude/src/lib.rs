//! A tela Saúde: a lista do que dá para limpar no código sem mudar o que ele faz, achada pelo motor de
//! `orquestrador_core::ide::saude`. Só mostra e copia: quem corrige é outro. API e eventos em `README.md`.
// A saída dos macros do GPUI aponta para `gpui::`; o alias resolve tudo pelo Kit.
extern crate gpui_kit as gpui;

mod logica;
mod tela;

pub use tela::{EventoSaude, TelaSaude};
