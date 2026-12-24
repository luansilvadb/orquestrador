//! Um projeto de mentira, numa pasta temporária, e o que a Saúde diz dele.
// Cada bateria de testes usa uma parte.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub const MANIFESTO: &str = "[package]\nname = \"prova\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";

/// Um projeto numa pasta temporária, apagado no fim.
pub struct Projeto(pub PathBuf);

impl Projeto {
    pub fn novo(nome: &str, arquivos: &[(&str, &str)]) -> Projeto {
        let p = Projeto::sem_manifesto(nome, arquivos);
        p.escrever("Cargo.toml", MANIFESTO);
        p.escrever("Cargo.lock", "version = 4\n\n[[package]]\nname = \"prova\"\nversion = \"0.0.0\"\n");
        p
    }

    pub fn sem_manifesto(nome: &str, arquivos: &[(&str, &str)]) -> Projeto {
        let p = Projeto(std::env::temp_dir().join(format!("orq-saude-{nome}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&p.0);
        for (arquivo, texto) in arquivos {
            p.escrever(arquivo, texto);
        }
        p
    }

    pub fn escrever(&self, arquivo: &str, texto: &str) {
        let caminho = self.0.join(arquivo);
        std::fs::create_dir_all(caminho.parent().unwrap()).unwrap();
        std::fs::write(caminho, texto).unwrap();
    }

    /// As linhas de APAGAR da lista, e a do que não se verificou.
    pub fn apagar(&self) -> Vec<String> {
        self.lista("APAGAR", &self.0.join("target"))
    }

    pub fn lista(&self, etapa: &str, target: &Path) -> Vec<String> {
        let saida = Command::new(env!("CARGO_BIN_EXE_xtask")).arg("saude").arg(&self.0).env("CARGO_TARGET_DIR", target).output().unwrap();
        let texto = String::from_utf8(saida.stdout).unwrap() + &String::from_utf8_lossy(&saida.stderr);
        texto.lines().filter_map(|l| l.strip_prefix(etapa)).map(|l| l.trim().to_string()).collect()
    }
}

impl Drop for Projeto {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
