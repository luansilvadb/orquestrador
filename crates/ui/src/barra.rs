//! Barras de rolagem no estilo do VS Code Dark Modern: o `Scrollbar` do Kit nas duas larguras do app.
//!
//! - `codigo*` ([`LARGURA_CODIGO`], a do tema): editor de código e terminais.
//! - `lista*` ([`LARGURA_LISTA`]): listas, painéis e diálogos.
//!
//! A barra fica por cima do conteúdo, sem reservar espaço: ponha-a como último filho de um `div().relative()` em volta
//! da área rolável (ela cobre o viewport do handle). O `id` padrão é o lugar da chamada; passe `.id(…)` quando o mesmo
//! lugar do código montar mais de uma barra no mesmo elemento (um laço, por exemplo).
//!
//! Aparência, tempos e modo vêm do tema da base ([`crate::tema::tema_barra`]). Quem muda o offset sozinho, como o
//! terminal com a saída nova, implementa `ScrollbarHandle::scroll_activity` para a barra não piscar.

use gpui_kit::base::{Scrollbar, ScrollbarHandle};
use gpui_kit::{px, Pixels};

/// Faixa do editor de código e dos terminais; a régua de marcas do editor mede a mesma.
pub const LARGURA_CODIGO: Pixels = px(14.);
/// Faixa das listas, painéis e diálogos.
pub const LARGURA_LISTA: Pixels = px(10.);

/// Vertical e horizontal, de 14 px (o canto é da vertical).
#[track_caller]
pub fn codigo<H: ScrollbarHandle + Clone>(rolagem: &H) -> Scrollbar {
    Scrollbar::new(rolagem)
}

/// Vertical, de 14 px.
#[track_caller]
pub fn codigo_vertical<H: ScrollbarHandle + Clone>(rolagem: &H) -> Scrollbar {
    Scrollbar::vertical(rolagem)
}

/// Horizontal, de 14 px.
#[track_caller]
pub fn codigo_horizontal<H: ScrollbarHandle + Clone>(rolagem: &H) -> Scrollbar {
    Scrollbar::horizontal(rolagem)
}

/// Vertical e horizontal, de 10 px (o canto é da vertical).
#[track_caller]
pub fn lista<H: ScrollbarHandle + Clone>(rolagem: &H) -> Scrollbar {
    estreita(Scrollbar::new(rolagem))
}

/// Vertical, de 10 px.
#[track_caller]
pub fn lista_vertical<H: ScrollbarHandle + Clone>(rolagem: &H) -> Scrollbar {
    estreita(Scrollbar::vertical(rolagem))
}

/// Horizontal, de 10 px.
#[track_caller]
pub fn lista_horizontal<H: ScrollbarHandle + Clone>(rolagem: &H) -> Scrollbar {
    estreita(Scrollbar::horizontal(rolagem))
}

/// Faixa e polegador de 10 px; a largura do polegador vale também no hover e no arrasto.
fn estreita(barra: Scrollbar) -> Scrollbar {
    barra.styles(|s| s.track(|t| t.width(LARGURA_LISTA)).thumb(|t| t.width(LARGURA_LISTA)))
}
