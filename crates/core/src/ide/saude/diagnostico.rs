//! O diagnóstico de uma análise, para quem mantém a rota: a tela e o relatório não o mostram.
use super::Citacao;
use crate::ide::search::{reason_text, Skipped};
use std::fmt::Write;
use std::time::Duration;

/// Um import que é do projeto e cujo alvo não se achou.
#[derive(Clone, Debug, PartialEq)]
pub struct NaoResolvido {
    pub citacao: Citacao,
    pub motivo: &'static str,
}

/// O que a análise viu e o que deixou de fora.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagnostico {
    /// Arquivos com leitor, fora das pastas excluídas.
    pub arquivos_analisados: usize,
    /// Arquivos e manifestos que precisaram ser lidos nesta rodada: 0 quando nada mudou.
    pub arquivos_lidos: usize,
    /// Pares distintos (arquivo, alvo interno).
    pub dependencias_resolvidas: usize,
    pub nao_resolvidos: Vec<NaoResolvido>,
    /// Pastas sem coesão avaliada ("" é a raiz).
    pub coesao_nao_avaliada: Vec<String>,
    /// Quantos arquivos há de cada extensão sem leitor, da mais numerosa à menos; "" é sem extensão.
    pub sem_leitor: Vec<(String, usize)>,
    /// Arquivos de código e manifestos que não puderam ser lidos como texto.
    pub pulados: Vec<Skipped>,
    /// Quanto cada fase levou, na ordem em que rodaram.
    pub tempos: Vec<(&'static str, Duration)>,
}

impl Diagnostico {
    /// O texto de "Copiar diagnóstico": uma informação por linha, e os itens de cada lista recuados abaixo da contagem.
    pub fn texto(&self) -> String {
        let mut t = String::new();
        // `writeln!` numa `String` não falha.
        let _ = writeln!(t, "Arquivos analisados: {}", self.arquivos_analisados);
        let _ = writeln!(t, "Arquivos lidos nesta rodada: {}", self.arquivos_lidos);
        let _ = writeln!(t, "Dependências resolvidas: {}", self.dependencias_resolvidas);
        let _ = writeln!(t, "Imports internos não resolvidos: {}", self.nao_resolvidos.len());
        for n in &self.nao_resolvidos {
            let _ = writeln!(t, "  {}:{}  {}  ({})", n.citacao.arquivo, n.citacao.linha, n.citacao.trecho, n.motivo);
        }
        let _ = writeln!(t, "Pastas com coesão não avaliada: {}", self.coesao_nao_avaliada.len());
        for pasta in &self.coesao_nao_avaliada {
            let _ = writeln!(t, "  {}", if pasta.is_empty() { "(raiz)" } else { pasta });
        }
        let _ = writeln!(t, "Arquivos sem leitor: {}", self.sem_leitor.iter().map(|(_, n)| n).sum::<usize>());
        for (extensao, n) in &self.sem_leitor {
            if extensao.is_empty() {
                let _ = writeln!(t, "  (sem extensão): {n}");
            } else {
                let _ = writeln!(t, "  .{extensao}: {n}");
            }
        }
        let _ = writeln!(t, "Arquivos pulados: {}", self.pulados.len());
        for p in &self.pulados {
            let _ = writeln!(t, "  {}  ({})", p.path, reason_text(p.reason));
        }
        for (fase, tempo) in &self.tempos {
            let _ = writeln!(t, "Tempo de {fase}: {} ms", tempo.as_millis());
        }
        t
    }
}
