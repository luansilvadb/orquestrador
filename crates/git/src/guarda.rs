//! Trava das operações Git que a UI dispara: uma por vez, mesmo entre a lateral e as abas
//! do editor. A bancada cria uma só e passa para todas as telas. Não cobre os executores vivos: isso é regra do backend.
use gpui_kit::{App, Window};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone, Default)]
pub struct GuardaGit(Rc<Cell<bool>>);

/// Libera a trava no `Drop` porque fechar a aba pode cancelar a tarefa antes de ela terminar.
#[must_use]
pub struct Vez(Rc<Cell<bool>>);

impl Drop for Vez {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl GuardaGit {
    pub fn new() -> Self {
        Self::default()
    }

    /// Começa uma operação. Se outra já está rodando, avisa e devolve `None`.
    pub fn entrar(&self, _: &mut Window, cx: &mut App) -> Option<Vez> {
        if self.0.get() {
            crate::comum::aviso("Espere a operação do Git em andamento terminar.", cx);
            return None;
        }
        self.0.set(true);
        Some(Vez(self.0.clone()))
    }

    pub fn ocupada(&self) -> bool {
        self.0.get()
    }
}
