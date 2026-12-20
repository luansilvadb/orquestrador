//! A barra de rolagem do editor, como a do VS Code: 14 px na borda direita da área, por cima do minimapa e das marcas
//! do Git. A barra embutida do Kit fica na borda do editor, que no editor central passa por baixo do minimapa
//! (`gutter_git::SOB_MINIMAPA`) e, no conflito do Git, termina antes dele: o renderer instalado no editor só guarda a
//! geometria do quadro, e a barra é o último filho da área.
use gpui::{canvas, point, prelude::*, size, Bounds, ElementId, Empty, Pixels, Point, Size};
use gpui_kit::base::input::EditorScrollbarContext;
use gpui_kit::base::ScrollbarHandle;
use gpui_kit::component::input::EditorState;
use orquestrador_ui::barra;
use std::cell::RefCell;
use std::rc::Rc;

/// A barra de um editor. Guarda a rolagem dele no último quadro, que [`BarraDoEditor::instalar`] recebe e
/// [`BarraDoEditor::camada`] desenha.
#[derive(Clone, Default)]
pub struct BarraDoEditor(Rc<RefCell<Option<EditorScrollbarContext>>>);

impl BarraDoEditor {
    /// Troca a barra embutida do editor por esta.
    pub fn instalar(&self, editor: &mut EditorState) {
        let rolagem = self.0.clone();
        editor.set_scrollbar_renderer(Some(Rc::new(move |contexto, _, _| {
            *rolagem.borrow_mut() = Some(contexto);
            Empty.into_any_element()
        })));
    }

    /// Último filho da área do editor (`relative`, com o minimapa dentro), para ficar por cima do resto. A visibilidade
    /// é guardada pelo `id`.
    pub fn camada(&self, id: impl Into<ElementId>) -> impl IntoElement {
        let (rolagem, id) = (self.clone(), id.into());
        // Montada no `prepaint`, depois do editor: a geometria é a deste quadro.
        canvas(
            move |area, window, cx| {
                // A largura é a da área, para a barra ficar na borda direita; a altura, a do texto, sem o painel de
                // busca que o Kit desenha acima dele (e a mesma das marcas do Git).
                let texto = rolagem.0.borrow().as_ref()?.viewport_bounds();
                let faixa = Bounds::new(point(area.left(), texto.top()), size(area.size.width, texto.size.height));
                // Só vertical: o editor quebra as linhas.
                let mut barra = barra::codigo_vertical(&rolagem).id(id).viewport_bounds(faixa).into_any_element();
                barra.prepaint_as_root(faixa.origin, faixa.size.into(), window, cx);
                Some(barra)
            },
            |_, barra, window, cx| {
                if let Some(mut barra) = barra {
                    barra.paint(window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl ScrollbarHandle for BarraDoEditor {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().as_ref().map_or_else(Bounds::default, |e| e.viewport_bounds())
    }

    fn offset(&self) -> Point<Pixels> {
        self.0.borrow().as_ref().map_or_else(Point::default, |e| e.offset())
    }

    fn set_offset(&self, posicao: Point<Pixels>) {
        if let Some(e) = self.0.borrow().as_ref() {
            e.set_offset(posicao);
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        self.0.borrow().as_ref().map_or_else(Size::default, |e| e.content_size())
    }
}
