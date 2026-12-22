//! Tudo o que é específico do Windows: processos e Job, consulta de processo, COM, Lixeira, Explorer, clipboard,
//! memória, pastas do usuário e os nomes dos shells, implementados em `windows.rs`. Fora daqui nenhum módulo chama a
//! API do sistema diretamente.
//!
//! O clipboard (`snapshot`, `set_files` e `clear_if_same`) só pode ser usado da thread da interface. O `OpenClipboard`
//! sem janela não separa as threads do mesmo processo: duas "abrem" ao mesmo tempo, e o `CloseClipboard` de uma fecha o
//! clipboard da outra no meio do uso. O clipboard de texto do GPUI já roda na interface; com tudo numa thread só, nada
//! coincide.
use std::path::PathBuf;

mod windows;

pub use windows::*;

/// Sem os espaços nem as aspas em volta.
fn sem_aspas(s: &str) -> &str {
    s.trim().trim_matches('"').trim()
}

/// Uma pasta na forma de comparar: sem espaços nem aspas em volta, sem a barra final (`\` ou `/`) e em minúsculas.
pub fn normalizar_pasta(p: &str) -> String {
    sem_aspas(p).trim_end_matches(['\\', '/']).to_lowercase()
}

/// Os itens de um valor de PATH: divididos por `;`, sem espaços nem aspas em volta e sem os vazios.
pub fn itens_do_path(valor: &str) -> impl Iterator<Item = &str> {
    valor.split(';').map(sem_aspas).filter(|p| !p.is_empty())
}

/// Os arquivos no clipboard: os caminhos, na ordem, e se foram recortados (`cut`) ou copiados. `paths` vem vazio quando
/// o clipboard não tem arquivos.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// O que `situacao_do_processo` acha: não existe, existe mas não dá para ler, ou foi lido (a hora de início e se ainda roda).
#[derive(Debug, PartialEq)]
pub enum Situacao {
    Inexistente,
    Ilegivel,
    Lido { criada: u64, rodando: bool },
}

/// Por que uma operação de shell (Lixeira ou colagem) não foi feita. A mensagem para o usuário fica em `files.rs`.
#[derive(Debug, PartialEq)]
pub enum ErroShell {
    /// O COM não iniciou na thread.
    SemCom,
    /// O Windows não criou a operação.
    SemOperacao,
    /// O caminho do item não foi achado pelo Shell.
    ItemAusente,
    /// O Windows recusou, abortou ou não executou a operação.
    Recusada,
    /// O item não cabe na Lixeira, ou a da unidade está desligada: só daria para apagar de vez.
    SemLixeira,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasta_normalizada_ignora_caixa_barra_final_aspas_e_espacos() {
        let base = normalizar_pasta(r"C:\Users\u\.local\bin");
        for variante in [r"c:\users\U\.LOCAL\bin", r"C:\Users\u\.local\bin\", r"C:\Users\u\.local\bin/", r#" "C:\Users\u\.local\bin\" "#] {
            assert_eq!(normalizar_pasta(variante), base, "{variante}");
        }
        assert_ne!(normalizar_pasta(r"C:\Users\u\.local"), base);
    }

    #[test]
    fn itens_do_path_sem_vazios_nem_aspas() {
        let itens: Vec<&str> = itens_do_path(r#"C:\a;; "C:\b c" ;C:\d\;"#).collect();
        assert_eq!(itens, [r"C:\a", r"C:\b c", r"C:\d\"]);
    }
}
