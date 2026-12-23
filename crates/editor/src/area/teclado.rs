//! O que cada tecla da área do editor pede: só a decisão, sem janela e sem mexer em nada. Quem executa é a
//! [`AreaEditor`](super::AreaEditor).
//!
//! São duas consultas, na ordem em que a área as faz: [`segunda_do_acorde`] (só com um Ctrl+K pendente e no prazo, antes
//! dos atalhos registrados) e [`atalho`]. A tecla Win não entra na comparação em nenhuma delas.
use crate::modelo::{Aba, Alvo};
use gpui::{Keystroke, Modifiers};

/// O que a tecla seguinte ao Ctrl+K pede, dentro do prazo.
#[derive(Debug, PartialEq)]
pub(super) enum Segunda {
    /// Outro Ctrl+K: o prazo recomeça.
    Renovar,
    /// Fecha as abas do grupo focado.
    FecharTodas,
    CopiarRelativo,
    AlternarFixa,
}

/// `None`: a tecla não é do acorde. Ela não faz nada, nem como atalho sem acorde, e segue adiante.
pub(super) fn segunda_do_acorde(k: &Keystroke) -> Option<Segunda> {
    let Modifiers { control, shift, alt, .. } = k.modifiers;
    Some(match (control, shift, alt, k.key.as_str()) {
        (true, false, false, "k") => Segunda::Renovar,
        (false, false, false, "w") => Segunda::FecharTodas,
        (true, true, false, "c") => Segunda::CopiarRelativo,
        (false, true, false, "enter") => Segunda::AlternarFixa,
        _ => return None,
    })
}

/// O que uma tecla pede sem acorde pendente. Em todos os casos ela é consumida.
#[derive(Debug, PartialEq)]
pub(super) enum Atalho {
    IniciarAcorde,
    NovoArquivo,
    /// O id da aba.
    Fechar(String),
    CopiarAbsoluto(Alvo),
    /// -1 para a aba anterior, 1 para a próxima.
    Navegar(i32),
    Reabrir,
    /// O id da aba.
    Dividir(String),
    AbrirRapido,
}

/// `None`: a tecla não é da área e segue adiante. Fechar, copiar o caminho e dividir só valem com uma aba focada.
pub(super) fn atalho(k: &Keystroke, focada: Option<&Aba>) -> Option<Atalho> {
    let Modifiers { control, shift, alt, .. } = k.modifiers;
    Some(match (control, shift, alt, k.key.as_str()) {
        (true, false, false, "k") => Atalho::IniciarAcorde,
        (true, false, false, "n") => Atalho::NovoArquivo,
        (true, false, false, "w" | "f4") => Atalho::Fechar(focada?.id.clone()),
        (false, true, true, "c") => Atalho::CopiarAbsoluto(focada?.alvo.clone()),
        (true, _, _, "tab") => Atalho::Navegar(if shift { -1 } else { 1 }),
        (true, true, _, "t") => Atalho::Reabrir,
        (true, _, _, "\\") => Atalho::Dividir(focada?.id.clone()),
        (true, false, false, "p") => Atalho::AbrirRapido,
        _ => return None,
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn k(tecla: &'static str) -> Keystroke {
        Keystroke::parse(tecla).unwrap()
    }

    #[test]
    fn modificador_a_mais_nao_e_atalho() {
        let aba = Aba { id: "1".into(), alvo: Alvo::arquivo("doc", "a.ts"), pinned: false, preview: false, view: None };
        for tecla in [
            "ctrl-shift-k", "ctrl-alt-k", "ctrl-shift-n", "ctrl-alt-n", "ctrl-shift-w", "ctrl-alt-w", "ctrl-shift-f4",
            "ctrl-alt-f4", "ctrl-shift-p", "ctrl-alt-p", "ctrl-alt-shift-c", "alt-c", "shift-c", "ctrl-t", "alt-shift-t",
            "shift-tab", "alt-\\",
        ] {
            assert_eq!(atalho(&k(tecla), Some(&aba)), None, "{tecla}");
        }
    }

    #[test]
    fn modificador_a_mais_nao_e_do_acorde() {
        for tecla in [
            "ctrl-shift-k", "ctrl-alt-k", "shift-w", "ctrl-w", "alt-w", "ctrl-c", "shift-c", "ctrl-alt-shift-c",
            "enter", "ctrl-shift-enter", "alt-shift-enter",
        ] {
            assert_eq!(segunda_do_acorde(&k(tecla)), None, "{tecla}");
        }
    }
}
