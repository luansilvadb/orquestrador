//! Terminais: o motor (estado em Rust de cada terminal), o desenho, os painéis do Orquestrador e do Terminal.
pub mod colar;
pub mod cores;
pub mod links;
pub mod motor;
mod rolagem;
pub mod teclas;
pub mod vista;
pub mod escolha;
pub mod painel;
pub mod portao;
#[cfg(test)]
pub(crate) mod testes;
