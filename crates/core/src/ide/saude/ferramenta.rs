//! Os programas que já sabem achar o que o motor não procura: o compilador de cada linguagem, o que o programa nunca alcança; o
//! fallow, o que ninguém importa em TypeScript e JavaScript; e o Clippy, o `go fix` e o oxlint, o que se escreve mais rápido.
//! Demoram segundos: quem usa os roda à parte, quando muda o que eles leem.
use super::caminho::{ate_a_raiz, extensao, juntar, nome_de, pasta_de};
use super::{clippy, de_terceiros, e_de_teste, fallow, gofix, grafo, oxlint, Etapa, Item};
use super::lingua::Lingua;
use crate::proc::{self, FalhaPrazo, Saida};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// O que uma ferramenta achou, ou por que não se verificou nada.
pub type Achados = Result<Vec<Item>, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ferramenta {
    Fallow,
    /// O compilador de TypeScript.
    Tsc,
    /// O de Rust.
    Rustc,
    /// O de Go.
    Go,
    Clippy,
    GoFix,
    Oxlint,
}

impl Ferramenta {
    pub fn etapa(self) -> Etapa {
        match self {
            Ferramenta::Fallow | Ferramenta::Tsc | Ferramenta::Rustc | Ferramenta::Go => Etapa::Apagar,
            Ferramenta::Clippy | Ferramenta::GoFix | Ferramenta::Oxlint => Etapa::Polir,
        }
    }

    /// A etapa e a linguagem, como a tela as diz.
    fn assunto(self) -> String {
        let lingua = match self {
            Ferramenta::Fallow | Ferramenta::Tsc | Ferramenta::Oxlint => "TypeScript/JavaScript",
            Ferramenta::Rustc | Ferramenta::Clippy => "Rust",
            Ferramenta::Go | Ferramenta::GoFix => "Go",
        };
        format!("{} em {lingua}", self.etapa().nome())
    }

    pub fn verificando(self) -> String {
        format!("{}: verificando…", self.assunto())
    }

    pub fn nao_verificada(self, motivo: &str) -> String {
        format!("{} não verificado: {motivo}.", self.assunto())
    }

    /// O arquivo que diz onde o projeto começa para ela; vazio, tanto faz.
    pub(super) fn manifesto(self) -> &'static str {
        match self {
            Ferramenta::Fallow | Ferramenta::Tsc => "package.json",
            Ferramenta::Oxlint => "",
            Ferramenta::Rustc | Ferramenta::Clippy => "Cargo.toml",
            Ferramenta::Go | Ferramenta::GoFix => "go.mod",
        }
    }

    /// Se o arquivo pode mudar o que ela responde.
    pub(super) fn le(self, arquivo: &str) -> bool {
        match self {
            Ferramenta::Fallow | Ferramenta::Tsc => !matches!(extensao(arquivo).as_str(), "rs" | "go" | "md"),
            Ferramenta::Go => !matches!(extensao(arquivo).as_str(), "rs" | "md"),
            Ferramenta::GoFix => matches!(extensao(arquivo).as_str(), "go" | "mod" | "sum" | "work"),
            Ferramenta::Oxlint => Lingua::de(arquivo).is_some_and(Lingua::e_ts),
            Ferramenta::Rustc | Ferramenta::Clippy => {
                let de_configurar = ["Cargo.toml", "Cargo.lock", "clippy.toml", ".clippy.toml", "rust-toolchain", "rust-toolchain.toml"];
                extensao(arquivo) == "rs" || de_configurar.contains(&nome_de(arquivo)) || format!("/{arquivo}").contains("/.cargo/")
            }
        }
    }

    /// As pastas em que ela roda: as que têm o manifesto e não estão dentro de outra que também o tem.
    pub(super) fn raizes(self, arquivos: &[String]) -> Vec<&str> {
        if self.manifesto().is_empty() {
            return vec![""];
        }
        let com_manifesto = |a: &&String| nome_de(a) == self.manifesto() && !de_terceiros(a) && !e_de_teste(a) && !instalado(a);
        let tem = |pasta: &str| arquivos.binary_search(&juntar(pasta, self.manifesto())).is_ok();
        let de_fora = |pasta: &&str| pasta.is_empty() || !ate_a_raiz(pasta_de(pasta)).any(tem);
        arquivos.iter().filter(com_manifesto).map(|a| pasta_de(a)).filter(de_fora).collect()
    }

    /// Roda a ferramenta no projeto em `dir`, cujos arquivos são `arquivos` (`Resultado::arquivos`). Demora: chame de uma
    /// thread de fundo.
    pub fn rodar(self, dir: &Path, arquivos: &[String]) -> Achados {
        sem_derrubar(|| self.procurar(dir, arquivos))
    }

    fn procurar(self, dir: &Path, arquivos: &[String]) -> Achados {
        let raizes = self.raizes(arquivos);
        let mut itens = Vec::new();
        for raiz in &raizes {
            itens.extend(match self {
                // O projeto é um só para ele: um pacote usa o que está noutro.
                Ferramenta::Tsc => return grafo::rodar_ts(dir, &raizes, arquivos),
                Ferramenta::Go => return grafo::rodar_go(dir, arquivos),
                Ferramenta::Oxlint => return oxlint::rodar(dir, arquivos),
                Ferramenta::Fallow => fallow::rodar(dir, raiz, arquivos)?,
                Ferramenta::Rustc => grafo::rodar_rust(dir, raiz, arquivos)?,
                Ferramenta::Clippy => clippy::rodar(dir, raiz, arquivos)?,
                Ferramenta::GoFix => gofix::rodar(dir, raiz, arquivos)?,
            });
        }
        Ok(itens)
    }
}

/// Um pânico numa thread de fundo fecharia o app, com o que estivesse por salvar: ele vira o motivo de não se ter verificado.
fn sem_derrubar(procurar: impl FnOnce() -> Achados) -> Achados {
    catch_unwind(AssertUnwindSafe(procurar)).unwrap_or_else(|_| Err("falha interna da Saúde".into()))
}

fn instalado(arquivo: &str) -> bool {
    arquivo.split('/').any(|pasta| pasta == "node_modules")
}

/// Roda `cmd` até o fim ou até `prazo`; `nome` é o programa, no motivo da falha.
pub(super) fn executar(cmd: Command, nome: &str, prazo: Duration) -> Result<Saida, String> {
    match proc::saida_com_prazo(cmd, b"", prazo) {
        Ok(saida) if saida.estourou => Err(format!("o {nome} passou de {} minutos", prazo.as_secs() / 60)),
        Ok(saida) => Ok(saida),
        Err(FalhaPrazo::Iniciar(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("o {nome} não está instalado")),
        Err(FalhaPrazo::Iniciar(e) | FalhaPrazo::Aguardar(e) | FalhaPrazo::Ler(e)) => Err(format!("o {nome} não rodou ({e})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_falha_interna_de_uma_ferramenta_nao_fecha_o_app() {
        assert_eq!(sem_derrubar(|| panic!("de propósito")), Err("falha interna da Saúde".into()));
        assert_eq!(sem_derrubar(|| Ok(Vec::new())), Ok(Vec::new()));
    }
}
