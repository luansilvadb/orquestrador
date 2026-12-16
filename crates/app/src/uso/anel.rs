//! O anel do rodapé: dois arcos concêntricos sobre os trilhos, do topo, no sentido horário, ou um círculo tracejado.
use crate::tema::cor;
use gpui_kit::{
    canvas, point, prelude::*, px, quad, size, transparent_black, Bounds, Hsla, PathBuilder, Pixels, Point, Window,
};
use std::f32::consts::{PI, TAU};

/// O que um anel mostra.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Desenho {
    /// Um círculo só, tracejado: sem o que mostrar (sem login, ou falha sem leitura).
    Tracejado,
    /// Os arcos de fora e de dentro, em fração de 0 a 1 e cor; `None` deixa só o trilho.
    Duplo { fora: Option<(f32, Hsla)>, dentro: Option<(f32, Hsla)> },
}

const LADO: f32 = 34.;
const RAIO_FORA: f32 = 15.;
const RAIO_DENTRO: f32 = 10.5;
const TRACO: f32 = 2.25;

pub(super) fn anel(desenho: Desenho) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| pintar(b, desenho, window)).size(px(LADO)).flex_none()
}

fn pintar(b: Bounds<Pixels>, desenho: Desenho, window: &mut Window) {
    let centro = b.center();
    match desenho {
        Desenho::Tracejado => {
            let mut traco = PathBuilder::stroke(px(TRACO)).dash_array(&[px(3.), px(3.)]);
            arco(&mut traco, centro, RAIO_FORA, 1.);
            if let Ok(caminho) = traco.build() {
                window.paint_path(caminho, cor::borda_botao_hover());
            }
        }
        Desenho::Duplo { fora, dentro } => {
            for (raio, valor) in [(RAIO_FORA, fora), (RAIO_DENTRO, dentro)] {
                // O trilho é a borda de um quadrado todo arredondado.
                let r = px(raio + TRACO / 2.);
                let caixa = Bounds::new(point(centro.x - r, centro.y - r), size(r * 2., r * 2.));
                window.paint_quad(quad(caixa, r, transparent_black(), px(TRACO), cor::fill_hover(), Default::default()));
                let Some((fracao, tinta)) = valor else { continue };
                let fracao = fracao.clamp(0., 1.);
                if fracao <= 0. {
                    continue;
                }
                let mut traco = PathBuilder::stroke(px(TRACO));
                arco(&mut traco, centro, raio, fracao);
                if let Ok(caminho) = traco.build() {
                    window.paint_path(caminho, tinta);
                }
                // As pontas arredondadas.
                for ponta in [0., fracao] {
                    let p = ponto(centro, raio, ponta);
                    let meio = px(TRACO / 2.);
                    let caixa = Bounds::new(point(p.x - meio, p.y - meio), size(meio * 2., meio * 2.));
                    window.paint_quad(gpui_kit::fill(caixa, tinta).corner_radii(meio));
                }
            }
        }
    }
}

/// O ponto do círculo a `fracao` de volta do topo, no sentido horário.
fn ponto(centro: Point<Pixels>, raio: f32, fracao: f32) -> Point<Pixels> {
    let angulo = fracao * TAU - PI / 2.;
    point(centro.x + px(raio * angulo.cos()), centro.y + px(raio * angulo.sin()))
}

/// Do topo até `fracao` de volta, em pedaços de no máximo um quarto: um arco só não fecha o círculo.
fn arco(traco: &mut PathBuilder, centro: Point<Pixels>, raio: f32, fracao: f32) {
    let pedacos = (fracao * 4.).ceil().max(1.) as u32;
    traco.move_to(ponto(centro, raio, 0.));
    for i in 1..=pedacos {
        let ate = ponto(centro, raio, fracao * i as f32 / pedacos as f32);
        traco.arc_to(point(px(raio), px(raio)), px(0.), false, true, ate);
    }
}
