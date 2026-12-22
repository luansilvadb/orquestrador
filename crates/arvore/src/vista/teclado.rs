//! O que cada tecla da árvore pede: só a decisão, sem janela e sem mexer em nada. Quem executa é o `Explorador`.
//!
//! São três consultas, na ordem em que a tela as faz: [`atalho_da_arvore`], [`segunda_do_acorde`] (só com um Ctrl+K
//! pendente) e [`atalho_de_arquivo`].
use super::Acao;
use crate::modelo::Linha;
use gpui_kit::{Keystroke, Modifiers};
use orquestrador_ui::caminhos::{dividir, TipoCopia};

/// As combinações de modificadores que um atalho reconhece.
#[derive(Clone, Copy, PartialEq)]
enum Combinacao {
    Nenhum,
    Ctrl,
    CtrlShift,
    AltShift,
    Outra,
}

fn combinacao(m: Modifiers) -> Combinacao {
    match (m.control, m.alt, m.platform, m.shift) {
        (false, false, false, false) => Combinacao::Nenhum,
        (true, false, false, false) => Combinacao::Ctrl,
        (true, false, false, true) => Combinacao::CtrlShift,
        (false, true, false, true) => Combinacao::AltShift,
        _ => Combinacao::Outra,
    }
}

/// Atalhos decididos antes do acorde do Ctrl+K: não o retiram.
#[derive(Debug, PartialEq)]
pub(super) enum DaArvore {
    SelecionarTudo,
    Menu,
    /// Anda pela árvore, e a tecla acaba aí.
    Navegar(Passo),
    /// Clica na linha do cursor e segue para as outras consultas: num arquivo, ainda o abre fixo.
    Enter,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Passo {
    Abaixo,
    Acima,
    Inicio,
    Fim,
    Esquerda,
    Direita,
    Espaco,
    AbrirIrmas,
}

pub(super) fn atalho_da_arvore(k: &Keystroke, tem_linhas: bool) -> Option<DaArvore> {
    let m = k.modifiers;
    let tecla = k.key.as_str();
    if combinacao(m) == Combinacao::Ctrl && tecla == "a" {
        return Some(DaArvore::SelecionarTudo);
    }
    if (m.shift && tecla == "f10") || matches!(tecla, "menu" | "contextmenu" | "apps") {
        return Some(DaArvore::Menu);
    }
    // A navegação aceita Shift, mas não Ctrl, Alt nem Win.
    if m.control || m.alt || m.platform || !tem_linhas {
        return None;
    }
    Some(DaArvore::Navegar(match tecla {
        "down" => Passo::Abaixo,
        "up" => Passo::Acima,
        "home" => Passo::Inicio,
        "end" => Passo::Fim,
        "left" => Passo::Esquerda,
        "right" => Passo::Direita,
        "space" => Passo::Espaco,
        _ if k.key_char.as_deref() == Some("*") || tecla == "*" => Passo::AbrirIrmas,
        "enter" => return Some(DaArvore::Enter),
        _ => return None,
    }))
}

/// O que a tecla seguinte ao Ctrl+K pede, dentro do prazo.
#[derive(Debug, PartialEq)]
pub(super) enum Segunda {
    /// Outro Ctrl+K: o prazo recomeça.
    Renovar,
    CopiarRelativo,
    /// Sem ação no acorde: é engolida, e segue adiante sem `stop_propagation`.
    Engolir,
}

pub(super) fn segunda_do_acorde(k: &Keystroke) -> Segunda {
    match (combinacao(k.modifiers), k.key.as_str()) {
        (Combinacao::Ctrl, "k") => Segunda::Renovar,
        (Combinacao::CtrlShift, "c") => Segunda::CopiarRelativo,
        _ => Segunda::Engolir,
    }
}

/// A linha do cursor: o caminho e se é pasta. Sem cursor, as ações valem para a raiz.
#[derive(Clone, Copy)]
pub(super) struct Cursor<'a> {
    pub caminho: &'a str,
    pub pasta: bool,
}

/// Onde se cola e se pesquisa: a pasta do cursor, ou a que contém o arquivo; sem cursor, a raiz.
fn pasta_de(cursor: Option<Cursor>) -> String {
    match cursor {
        Some(c) if c.pasta => c.caminho.to_string(),
        Some(c) => dividir(c.caminho).0.to_string(),
        None => String::new(),
    }
}

/// O que uma tecla sobre os arquivos pede. Em todos os casos ela é consumida e o cursor entra na seleção.
#[derive(Debug, PartialEq)]
pub(super) enum Pedido {
    IniciarAcorde,
    /// A mesma ação do menu de contexto.
    Executar(Acao),
    AbrirFixo(String),
    /// Não há o que fazer além disso.
    Nada,
}

/// Com o cursor numa linha, a ação vale para a seleção; se a linha não está nela, só para a linha.
pub(super) fn alvos(cursor: &str, selecao: &[String]) -> Vec<String> {
    if selecao.iter().any(|s| s == cursor) {
        selecao.to_vec()
    } else {
        vec![cursor.to_string()]
    }
}

/// As teclas sobre os arquivos. `None`: a tecla não é da árvore e segue adiante.
pub(super) fn atalho_de_arquivo(k: &Keystroke, cursor: Option<Cursor>, selecao: &[String], linhas: &[Linha]) -> Option<Pedido> {
    use Combinacao::{AltShift, Ctrl, Nenhum};
    let dos = |c: Cursor| alvos(c.caminho, selecao);
    let acao = match (combinacao(k.modifiers), k.key.as_str(), cursor) {
        (Ctrl, "k", _) => return Some(Pedido::IniciarAcorde),
        (Ctrl, "v", _) => Acao::Colar(pasta_de(cursor)),
        (Ctrl, "x", Some(c)) => Acao::Recortar(dos(c)),
        (Ctrl, "c", Some(c)) => Acao::Copiar(dos(c)),
        (Nenhum, "f2", Some(c)) => Acao::Renomear(c.caminho.to_string()),
        (Nenhum, "delete", Some(c)) => Acao::Excluir(dos(c)),
        // Sem cursor (depois do Ctrl+A, por exemplo), só o selecionado que está à vista.
        (Nenhum, "delete", None) if !selecao.is_empty() => {
            let a_vista: Vec<String> = linhas.iter().map(|l| &l.chave).filter(|c| selecao.contains(c)).cloned().collect();
            if a_vista.is_empty() {
                return Some(Pedido::Nada);
            }
            Acao::Excluir(a_vista)
        }
        (Nenhum, "enter", Some(c)) if !c.pasta => return Some(Pedido::AbrirFixo(c.caminho.to_string())),
        (AltShift, "r", _) => {
            Acao::Revelar(cursor.map_or_else(String::new, |c| c.caminho.to_string()), cursor.is_none_or(|c| c.pasta))
        }
        (AltShift, "f", _) => Acao::Pesquisar(pasta_de(cursor)),
        (AltShift, "c", _) => Acao::CopiarCaminhos(TipoCopia::Absoluto, cursor.map_or_else(|| vec![String::new()], dos)),
        // Qualquer outro Enter, com ou sem modificador, também é da árvore.
        (_, "enter", _) => return Some(Pedido::Nada),
        _ => return None,
    };
    Some(Pedido::Executar(acao))
}

#[cfg(test)]
mod testes {
    use super::*;

    fn k(tecla: &'static str) -> Keystroke {
        Keystroke::parse(tecla).unwrap()
    }

    fn acao(tecla: &'static str, cursor: Option<Cursor>, selecao: &[String]) -> Option<Acao> {
        match atalho_de_arquivo(&k(tecla), cursor, selecao, &[])? {
            Pedido::Executar(a) => Some(a),
            outro => panic!("{tecla}: {outro:?}"),
        }
    }

    fn textos(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn sem_cursor_as_acoes_valem_para_a_raiz() {
        let raiz = |tecla| acao(tecla, None, &[]);
        assert_eq!(raiz("ctrl-v"), Some(Acao::Colar(String::new())));
        assert_eq!(raiz("alt-shift-r"), Some(Acao::Revelar(String::new(), true)));
        assert_eq!(raiz("alt-shift-f"), Some(Acao::Pesquisar(String::new())));
        assert_eq!(raiz("alt-shift-c"), Some(Acao::CopiarCaminhos(TipoCopia::Absoluto, textos(&[""]))));
        for tecla in ["ctrl-x", "ctrl-c", "f2", "delete"] {
            assert_eq!(raiz(tecla), None, "{tecla}");
        }
    }

    #[test]
    fn com_cursor_a_acao_leva_a_selecao_dele_ou_so_ele() {
        let selecao = textos(&["a/um.txt", "c.txt"]);
        let arquivo = |caminho| Some(Cursor { caminho, pasta: false });
        let dentro = arquivo("a/um.txt");
        assert_eq!(acao("ctrl-v", dentro, &selecao), Some(Acao::Colar("a".into())));
        assert_eq!(acao("ctrl-x", dentro, &selecao), Some(Acao::Recortar(selecao.clone())));
        assert_eq!(acao("ctrl-c", dentro, &selecao), Some(Acao::Copiar(selecao.clone())));
        assert_eq!(acao("delete", dentro, &selecao), Some(Acao::Excluir(selecao.clone())));
        assert_eq!(acao("ctrl-x", arquivo("d.txt"), &selecao), Some(Acao::Recortar(textos(&["d.txt"]))));
        let pasta = Some(Cursor { caminho: "a/b", pasta: true });
        assert_eq!(acao("ctrl-v", pasta, &selecao), Some(Acao::Colar("a/b".into())));
    }

    /// Só aqui, sem janela: se um destes passasse a agir, o teste pela tela mexeria no clipboard de quem o roda.
    #[test]
    fn modificador_a_mais_nao_e_atalho_de_arquivo() {
        let cursor = Some(Cursor { caminho: "c.txt", pasta: false });
        for tecla in ["ctrl-shift-v", "ctrl-shift-x", "ctrl-shift-c", "ctrl-alt-v", "ctrl-win-x", "shift-ctrl-k", "v", "x"] {
            assert_eq!(atalho_de_arquivo(&k(tecla), cursor, &[], &[]), None, "{tecla}");
        }
    }

    #[test]
    fn atalhos_da_arvore_e_segunda_tecla_do_acorde() {
        assert_eq!(atalho_da_arvore(&k("shift-down"), true), Some(DaArvore::Navegar(Passo::Abaixo)));
        assert_eq!(atalho_da_arvore(&k("ctrl-down"), true), None);
        assert_eq!(atalho_da_arvore(&k("down"), false), None, "sem linhas não há por onde andar");
        assert_eq!(atalho_da_arvore(&k("ctrl-a"), false), Some(DaArvore::SelecionarTudo));
        assert_eq!(atalho_da_arvore(&k("ctrl-shift-f10"), false), Some(DaArvore::Menu));
        assert_eq!(atalho_da_arvore(&k("shift-8->*"), true), Some(DaArvore::Navegar(Passo::AbrirIrmas)));
        assert_eq!(segunda_do_acorde(&k("ctrl-k")), Segunda::Renovar);
        assert_eq!(segunda_do_acorde(&k("ctrl-shift-c")), Segunda::CopiarRelativo);
        for tecla in ["ctrl-c", "ctrl-shift-k", "ctrl-alt-shift-c", "c"] {
            assert_eq!(segunda_do_acorde(&k(tecla)), Segunda::Engolir, "{tecla}");
        }
    }
}
