//! Backend do Orquestrador, sem interface: terminais em que um CLI orquestra e outros executam. Só para Windows.
#[cfg(not(windows))]
compile_error!("O Orquestrador só roda no Windows.");

pub mod agents;
pub mod clis;
pub mod config;
pub mod core;
pub mod ide;
pub mod open_paths;
pub mod platform;
pub mod proc;
pub mod publicar;
pub mod trava;
pub mod uso;
#[cfg(test)]
mod testutil;
