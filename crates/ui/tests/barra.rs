//! As barras de `orquestrador_ui::barra` numa janela de teste, pelo que elas pintam: o tema gravado por `tema::aplicar`
//! e a regra de visibilidade `HoverArea` do Kit vendorizado, com o relógio simulado do GPUI.
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::{ScrollbarHandle, ScrollbarMode};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, point, px, size, Bounds, Context, Entity, Hsla, Modifiers, MouseButton, Pixels, Point, Size, TestAppContext,
    VisualTestContext, Window,
};
use orquestrador_ui::barra;
use orquestrador_ui::tema::{self, cor, tema_barra};

/// Uma área de 100 × 100 com 500 de conteúdo.
#[derive(Clone, Default)]
struct Rolagem {
    origem: Point<Pixels>,
    posicao: Rc<Cell<Point<Pixels>>>,
    /// `Some` liga o `scroll_activity`, como no terminal.
    atividade: Option<Rc<Cell<u64>>>,
}

impl ScrollbarHandle for Rolagem {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(self.origem, size(px(100.), px(100.)))
    }
    fn offset(&self) -> Point<Pixels> {
        self.posicao.get()
    }
    fn set_offset(&self, posicao: Point<Pixels>) {
        self.posicao.set(posicao);
    }
    fn content_size(&self) -> Size<Pixels> {
        size(px(100.), px(500.))
    }
    fn scroll_activity(&self) -> Option<u64> {
        self.atividade.as_ref().map(|a| a.get())
    }
}

/// Áreas lado a lado, cada uma com a sua barra montada pelo mesmo trecho de código.
struct Tela {
    areas: Vec<Rolagem>,
    estreita: bool,
}

impl Render for Tela {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let estreita = self.estreita;
        let area = |r: &Rolagem| {
            let barra = if estreita { barra::lista_vertical(r) } else { barra::codigo_vertical(r) };
            div().relative().size(px(100.)).child(div().size_full()).child(barra)
        };
        let mut tela = div().flex();
        for (i, r) in self.areas.iter().enumerate() {
            // Um laço monta várias barras do mesmo lugar: o `id` do elemento em volta as separa.
            tela = tela.child(div().id(i).child(area(r)));
        }
        tela
    }
}

/// `auto_ocultar`: a opção do Windows (a plataforma de teste sempre diz que não esconde).
fn abrir(
    cx: &mut TestAppContext,
    auto_ocultar: bool,
    areas: Vec<Rolagem>,
    estreita: bool,
) -> (Entity<Tela>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tema::aplicar(cx);
        gpui_kit::base::Theme::global_mut(cx).scrollbar = tema_barra(auto_ocultar);
    });
    let (v, cx) = cx.add_window_view(move |_, _| Tela { areas, estreita });
    quadro(cx);
    (v, cx)
}

fn quadro(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn passar(cx: &mut VisualTestContext, ms: u64) {
    quadro(cx);
    cx.executor().advance_clock(Duration::from_millis(ms));
    quadro(cx);
}

fn mouse(cx: &mut VisualTestContext, x: f32, y: f32, botao: Option<MouseButton>) {
    cx.simulate_mouse_move(point(px(x), px(y)), botao, Modifiers::default());
    quadro(cx);
}

struct Polegador {
    cor: Hsla,
    esquerda: f32,
    largura: f32,
    raio_zero: bool,
}

/// Os polegadores à vista: os quads pintados numa das três cores dele, com alguma opacidade.
fn polegadores(cx: &mut VisualTestContext) -> Vec<Polegador> {
    cx.update(|window, _| {
        let escala = window.scale_factor();
        let cores = [cor::barra_polegador(), cor::barra_polegador_hover(), cor::barra_polegador_arrastando()];
        window
            .painted_quads()
            .into_iter()
            .filter_map(|q| {
                let pintada = q.background.as_solid()?;
                let do_polegador = cores.iter().any(|c| (c.h, c.s, c.l) == (pintada.h, pintada.s, pintada.l));
                (do_polegador && pintada.a > 0.0).then(|| Polegador {
                    cor: pintada,
                    esquerda: q.bounds.origin.x.as_f32() / escala,
                    largura: q.bounds.size.width.as_f32() / escala,
                    raio_zero: q.corner_radii == Default::default(),
                })
            })
            .collect()
    })
}

fn polegador(cx: &mut VisualTestContext) -> Option<Polegador> {
    polegadores(cx).into_iter().next()
}

/// Cor do polegador à vista, ou `None` se a barra está escondida.
fn cor_pintada(cx: &mut VisualTestContext) -> Option<Hsla> {
    polegador(cx).map(|p| p.cor)
}

fn rolar(cx: &mut VisualTestContext, v: &Entity<Tela>, r: &Rolagem, y: f32) {
    r.set_offset(point(px(0.), px(y)));
    v.update(cx, |_, cx| cx.notify());
    quadro(cx);
}

/// A saída começa agora: aos 400 ms ainda à vista e já mais fraca (antes da espera de 500 ms), aos 800 ms sumiu.
fn apaga_a_partir_de_agora(cx: &mut VisualTestContext, cheia: Hsla) {
    passar(cx, 400);
    let meio = cor_pintada(cx).expect("ainda apagando");
    assert!(meio.a < cheia.a, "o fade já começou: {} de {}", meio.a, cheia.a);
    passar(cx, 400);
    assert_eq!(cor_pintada(cx), None, "apagada aos 800 ms");
}

#[gpui_kit::test]
fn o_modo_segue_a_opcao_do_windows(cx: &mut TestAppContext) {
    assert_eq!(tema_barra(true).mode(), ScrollbarMode::HoverArea);
    assert_eq!(tema_barra(false).mode(), ScrollbarMode::Always);
    cx.update(|cx| {
        gpui_kit::init(cx);
        tema::aplicar(cx);
        assert!(!cx.should_auto_hide_scrollbars());
        assert_eq!(gpui_kit::base::Theme::global(cx).scrollbar.mode(), ScrollbarMode::Always);
    });
}

#[gpui_kit::test]
fn aplicar_grava_os_tempos_na_base(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tema::aplicar(cx);
        let tempos = gpui_kit::base::Theme::global(cx).scrollbar.motion();
        assert_eq!(tempos.idle(), Duration::from_millis(500));
        assert_eq!(tempos.enter(), Duration::from_millis(100));
        assert_eq!(tempos.exit(), Duration::from_millis(800));
        assert_eq!(tempos.expand(), Duration::ZERO);
    });
}

fn confere_estilos(cx: &mut TestAppContext, estreita: bool, largura: f32) {
    let (_, cx) = abrir(cx, false, vec![Rolagem::default()], estreita);
    let confere = |cx: &mut VisualTestContext, cor: Hsla| {
        let p = polegador(cx).expect("sempre à vista");
        assert_eq!(p.cor, cor);
        assert_eq!((p.esquerda, p.largura), (100. - largura, largura), "na faixa inteira");
        assert!(p.raio_zero);
    };
    confere(cx, cor::barra_polegador());
    mouse(cx, 95., 10., None);
    confere(cx, cor::barra_polegador_hover());
    cx.simulate_mouse_down(point(px(95.), px(10.)), MouseButton::Left, Modifiers::default());
    quadro(cx);
    confere(cx, cor::barra_polegador_arrastando());
}

#[gpui_kit::test]
fn polegador_de_codigo_do_vs_code(cx: &mut TestAppContext) {
    confere_estilos(cx, false, 14.);
}

#[gpui_kit::test]
fn polegador_de_lista_tem_10_px(cx: &mut TestAppContext) {
    confere_estilos(cx, true, 10.);
}

#[gpui_kit::test]
fn mouse_na_area_revela_e_sair_apaga_na_hora(cx: &mut TestAppContext) {
    let (_, cx) = abrir(cx, true, vec![Rolagem::default()], false);
    assert_eq!(cor_pintada(cx), None, "escondida sem mouse nem rolagem");

    mouse(cx, 30., 70., None);
    passar(cx, 50);
    assert!(cor_pintada(cx).is_some_and(|c| c.a < cor::barra_polegador().a), "entrando");
    passar(cx, 50);
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador()));
    passar(cx, 5000);
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador()), "fica enquanto o mouse está na área");

    mouse(cx, 300., 70., None);
    apaga_a_partir_de_agora(cx, cor::barra_polegador());
}

#[gpui_kit::test]
fn sair_pela_faixa_tambem_apaga_na_hora(cx: &mut TestAppContext) {
    let (_, cx) = abrir(cx, true, vec![Rolagem::default()], false);
    mouse(cx, 95., 10., None);
    passar(cx, 5000);
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador_hover()), "com o mouse no polegador não some");
    mouse(cx, 300., 10., None);
    passar(cx, 400);
    assert!(cor_pintada(cx).is_some_and(|c| c.a < cor::barra_polegador().a));
    passar(cx, 400);
    assert_eq!(cor_pintada(cx), None);
}

#[gpui_kit::test]
fn rolagem_revela_e_apaga_meio_segundo_depois(cx: &mut TestAppContext) {
    let r = Rolagem::default();
    let (v, cx) = abrir(cx, true, vec![r.clone()], false);
    rolar(cx, &v, &r, -100.);
    passar(cx, 100);
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador()));
    passar(cx, 399);
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador()), "499 ms depois ainda cheia");
    passar(cx, 1);
    apaga_a_partir_de_agora(cx, cor::barra_polegador());
}

#[gpui_kit::test]
fn com_atividade_so_a_rolagem_do_usuario_revela(cx: &mut TestAppContext) {
    let atividade = Rc::new(Cell::new(0));
    let r = Rolagem { atividade: Some(atividade.clone()), ..Default::default() };
    // Nem o offset inicial diferente de zero revela.
    r.set_offset(point(px(0.), px(-50.)));
    let (v, cx) = abrir(cx, true, vec![r.clone()], false);
    passar(cx, 100);
    assert_eq!(cor_pintada(cx), None);

    rolar(cx, &v, &r, -100.);
    passar(cx, 100);
    assert_eq!(cor_pintada(cx), None, "o offset mudou sozinho (saída nova)");

    atividade.set(1);
    rolar(cx, &v, &r, -200.);
    passar(cx, 100);
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador()));
    passar(cx, 400);
    apaga_a_partir_de_agora(cx, cor::barra_polegador());
}

fn confere_arrasto(cx: &mut TestAppContext, atividade: Option<Rc<Cell<u64>>>) {
    let r = Rolagem { atividade, ..Default::default() };
    let (_, cx) = abrir(cx, true, vec![r.clone()], false);
    mouse(cx, 50., 50., None);
    passar(cx, 100);
    cx.simulate_mouse_down(point(px(95.), px(10.)), MouseButton::Left, Modifiers::default());
    quadro(cx);
    mouse(cx, 300., 30., Some(MouseButton::Left));
    passar(cx, 3000);
    assert!(r.offset().y < px(0.), "o arrasto rolou");
    assert_eq!(cor_pintada(cx), Some(cor::barra_polegador_arrastando()), "fora da área, arrastando");

    // O último passo vem no próprio soltar.
    cx.simulate_mouse_up(point(px(300.), px(40.)), MouseButton::Left, Modifiers::default());
    quadro(cx);
    apaga_a_partir_de_agora(cx, cor::barra_polegador());
}

#[gpui_kit::test]
fn o_arrasto_segura_a_barra_e_soltar_fora_apaga_na_hora(cx: &mut TestAppContext) {
    confere_arrasto(cx, None);
}

#[gpui_kit::test]
fn o_arrasto_com_atividade_tambem(cx: &mut TestAppContext) {
    confere_arrasto(cx, Some(Rc::new(Cell::new(0))));
}

#[gpui_kit::test]
fn cada_area_tem_a_sua_barra(cx: &mut TestAppContext) {
    let vizinha = Rolagem { origem: point(px(100.), px(0.)), ..Default::default() };
    let (_, cx) = abrir(cx, true, vec![Rolagem::default(), vizinha], false);
    mouse(cx, 150., 50., None);
    passar(cx, 100);
    let a_vista = polegadores(cx);
    assert_eq!(a_vista.len(), 1);
    assert_eq!(a_vista[0].esquerda, 186.);
}
