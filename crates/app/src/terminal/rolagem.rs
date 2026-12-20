//! A barra de rolagem do terminal: o histórico do motor visto como a área rolável do `Scrollbar` do Kit. O offset segue
//! a convenção do `ScrollHandle` do GPUI (`y` é zero no topo do histórico e negativo para baixo) e o conteúdo é o
//! terminal inteiro mais o histórico, de modo que o intervalo de rolagem são as linhas do histórico. A tela alternativa
//! não tem histórico: o conteúdo cabe e a barra some.
use super::motor::Motor;
use alacritty_terminal::grid::{Dimensions, Scroll};
use gpui_kit::base::ScrollbarHandle;
use gpui_kit::{point, px, size, Bounds, Pixels, Point, Size};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// O que a barra sabe pela vista; o histórico ela lê do motor.
#[derive(Default)]
pub(super) struct Medidas {
    /// O terminal inteiro, no último desenho: o mouse nele revela a barra, que fica na borda direita.
    pub(super) area: Cell<Bounds<Pixels>>,
    /// Altura de uma linha da grade, no último desenho.
    pub(super) linha: Cell<Pixels>,
    /// Rolagens do usuário feitas fora da barra (`ScrollbarHandle::scroll_activity`).
    pub(super) rolagens: Cell<u64>,
    /// O histórico que a barra viu ao se desenhar: o fim do trilho dela.
    historico_visto: Cell<Option<usize>>,
}

#[derive(Clone)]
pub struct RolagemTerminal {
    pub(super) motor: Arc<Motor>,
    pub(super) medidas: Rc<Medidas>,
}

impl RolagemTerminal {
    /// Linhas no histórico e quantas delas estão abaixo da vista (`display_offset`; 0 no fim).
    fn posicao(&self) -> (usize, usize) {
        let e = self.motor.travar();
        let g = e.term.grid();
        (g.history_size(), g.display_offset())
    }
}

impl ScrollbarHandle for RolagemTerminal {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.medidas.area.get()
    }

    fn offset(&self) -> Point<Pixels> {
        let (historico, abaixo) = self.posicao();
        point(px(0.), -(self.medidas.linha.get() * historico.saturating_sub(abaixo) as f32))
    }

    /// Arrasto do polegador e clique no trilho: rolam em linhas inteiras.
    fn set_offset(&self, offset: Point<Pixels>) {
        let altura = f32::from(self.medidas.linha.get());
        if altura <= 0. {
            return;
        }
        // Linhas contadas do topo: a saída que chega no meio do arrasto não desloca o texto mostrado.
        let do_topo = (-f32::from(offset.y) / altura).round().max(0.) as usize;
        // O fim do trilho é o fim do terminal, mesmo que o histórico tenha crescido depois do desenho.
        let no_fim = self.medidas.historico_visto.get().is_some_and(|h| do_topo >= h);
        let mut e = self.motor.travar();
        let g = e.term.grid();
        let abaixo = if no_fim { 0 } else { g.history_size().saturating_sub(do_topo) };
        let delta = abaixo as i32 - g.display_offset() as i32;
        if delta != 0 {
            e.term.scroll_display(Scroll::Delta(delta));
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let (historico, _) = self.posicao();
        self.medidas.historico_visto.set(Some(historico));
        let area = self.medidas.area.get().size;
        size(area.width, area.height + self.medidas.linha.get() * historico as f32)
    }

    /// Só a rolagem do usuário revela a barra: a saída nova muda o histórico sem contar aqui.
    fn scroll_activity(&self) -> Option<u64> {
        Some(self.medidas.rolagens.get())
    }
}
