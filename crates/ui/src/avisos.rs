//! Avisos curtos: no alto e no meio da
//! janela, com o topo a 43 px, largura do texto até 560 px, fundo
//! `raised_black`, borda de 1 px, raio de 8 px, 8 px por 12 px de respiro e o ícone do tipo a 8 px do título de 13 px.
//! Os mais novos ficam embaixo, 8 px entre eles; cada um some no fim do tempo dele ou antes, com um clique, sem tomar o
//! foco. Um aviso pode levar um botão ([`Aviso::com_acao`]), como o "Desfazer". Qualquer tela chama [`mostrar`]; a
//! bancada desenha [`camada`] uma vez, por cima de tudo.
use crate::tema::{self, cor};
use crate::widgets::icone;
use gpui_kit::{div, prelude::*, px, AnyElement, App, FontWeight, Global, Hsla, SharedString, TestSupportExt, Window};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TipoAviso {
    Sucesso,
    Info,
    Alerta,
    Erro,
}

/// O botão de um aviso: o clique roda a ação e fecha o aviso.
#[derive(Clone)]
pub struct Acao {
    pub rotulo: SharedString,
    ao_clicar: Rc<dyn Fn(&mut App)>,
}

impl Acao {
    /// Faz o que o clique faz (para testes; o aviso continua à vista).
    pub fn rodar(&self, cx: &mut App) {
        (self.ao_clicar)(cx)
    }
}

impl std::fmt::Debug for Acao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Acao").field(&self.rotulo).finish()
    }
}

impl PartialEq for Acao {
    fn eq(&self, outra: &Acao) -> bool {
        self.rotulo == outra.rotulo && Rc::ptr_eq(&self.ao_clicar, &outra.ao_clicar)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Aviso {
    pub(crate) tipo: TipoAviso,
    pub titulo: SharedString,
    pub duracao: Duration,
    pub acao: Option<Acao>,
}

impl Aviso {
    pub(crate) fn new(tipo: TipoAviso, titulo: impl Into<SharedString>, ms: u64) -> Self {
        Aviso { tipo, titulo: titulo.into(), duracao: Duration::from_millis(ms), acao: None }
    }
    /// Acrescenta um botão ao lado do texto.
    pub fn com_acao(mut self, rotulo: impl Into<SharedString>, ao_clicar: impl Fn(&mut App) + 'static) -> Self {
        self.acao = Some(Acao { rotulo: rotulo.into(), ao_clicar: Rc::new(ao_clicar) });
        self
    }
    pub fn sucesso(titulo: impl Into<SharedString>, ms: u64) -> Self {
        Self::new(TipoAviso::Sucesso, titulo, ms)
    }
    pub fn info(titulo: impl Into<SharedString>, ms: u64) -> Self {
        Self::new(TipoAviso::Info, titulo, ms)
    }
    pub fn alerta(titulo: impl Into<SharedString>, ms: u64) -> Self {
        Self::new(TipoAviso::Alerta, titulo, ms)
    }
    pub fn erro(titulo: impl Into<SharedString>, ms: u64) -> Self {
        Self::new(TipoAviso::Erro, titulo, ms)
    }
}

#[derive(Default)]
struct Fila {
    proximo: u64,
    itens: Vec<(u64, Aviso)>,
}

impl Global for Fila {}

/// Mostra o aviso pelo tempo dele, em todas as janelas que desenham a [`camada`].
pub fn mostrar(aviso: Aviso, cx: &mut App) {
    let fila = cx.default_global::<Fila>();
    let id = fila.proximo;
    fila.proximo += 1;
    let duracao = aviso.duracao;
    fila.itens.push((id, aviso));
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(duracao).await;
        cx.update(|cx| fechar(id, cx));
    })
    .detach();
}

/// Tira o aviso antes do tempo (o clique nele); `id` é a ordem de chegada, desde 0.
pub fn fechar(id: u64, cx: &mut App) {
    cx.default_global::<Fila>().itens.retain(|(i, _)| *i != id);
    cx.refresh_windows();
}

/// Os avisos à vista, do mais antigo ao mais novo (para testes e para quem quiser conferir).
pub fn visiveis(cx: &App) -> Vec<Aviso> {
    cx.try_global::<Fila>().map(|f| f.itens.iter().map(|(_, a)| a.clone()).collect()).unwrap_or_default()
}

fn icone_e_cor(tipo: TipoAviso) -> (&'static str, Hsla) {
    match tipo {
        TipoAviso::Sucesso => ("icons/circle-check-big.svg", cor::signal_success()),
        TipoAviso::Info => ("icons/info.svg", cor::signal_info()),
        TipoAviso::Alerta => ("icons/triangle-alert.svg", cor::signal_warning()),
        TipoAviso::Erro => ("icons/circle-x.svg", cor::signal_error()),
    }
}

/// A camada dos avisos: posição absoluta sobre a janela inteira, sem pegar o ponteiro fora dos avisos.
pub fn camada(window: &mut Window, cx: &mut App) -> AnyElement {
    let itens: Vec<(u64, Aviso)> = cx.try_global::<Fila>().map(|f| f.itens.clone()).unwrap_or_default();
    if itens.is_empty() {
        return div().into_any_element();
    }
    let mut coluna = div().flex().flex_col().items_center().gap(px(8.)).w_full().max_w(px(560.));
    // A largura que sobra ao título: a coluna menos o respiro, a borda e o ícone com o vão.
    let largura = (560f32).min(f32::from(window.viewport_size().width) - 32.) - 24. - 2. - 16. - 8.;
    for (id, aviso) in itens {
        let (caminho, tom) = icone_e_cor(aviso.tipo);
        // O botão e o vão antes dele saem da largura do título.
        let do_botao = aviso.acao.as_ref().map_or(0., |a| {
            crate::widgets::largura_do_texto(&a.rotulo, tema::TEXTO_MENU, FontWeight::MEDIUM, window).ceil() + 8.
        });
        let largura = largura - do_botao;
        coluna = coluna.child(
            div()
                .id(("aviso", id as usize))
                // O clique é do aviso: sem isto o "Desfazer" acionava também o que está atrás (o "⋯" do editor).
                .occlude()
                .cursor_pointer()
                .on_click(move |_, _, cx| fechar(id, cx))
                .flex()
                .items_center()
                .gap(px(8.))
                .max_w_full()
                .px(px(12.))
                .py(px(8.))
                .rounded(tema::RAIO_MD)
                .bg(cor::raised_black())
                .border_1()
                .border_color(gpui_kit::rgba(0xffffff14))
                .text_size(tema::TEXTO_MENU)
                .line_height(px(20.))
                .text_color(cor::text_primary())
                .child(icone(caminho, 16., tom))
                .child({
                    let linhas = crate::widgets::linhas_pretty(&aviso.titulo, largura, tema::TEXTO_MENU, FontWeight::MEDIUM, window);
                    // Quebrado, o aviso ocupa a largura toda, como o `fit-content` do navegador.
                    let quebrou = linhas.contains('\n');
                    div().min_w_0().when(quebrou, |d| d.w(px(largura))).font_weight(FontWeight::MEDIUM).child(linhas)
                })
                .children(aviso.acao.map(|acao| {
                    div()
                        .id(("aviso-acao", id as usize))
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cor::signal_info())
                        .child(acao.rotulo.clone())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            fechar(id, cx);
                            acao.rodar(cx);
                        })
                        .test_support()
                })),
        );
    }
    div()
        .absolute()
        .top(px(43.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .px(px(16.))
        .child(coluna)
        .into_any_element()
}

#[cfg(test)]
mod testes {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{Context, MouseButton, Render, TestAppContext};
    use std::cell::Cell;

    /// A janela inteira reage ao botão do mouse, como o que fica atrás do aviso no app.
    struct Vista(Rc<Cell<usize>>);

    impl Render for Vista {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let cliques = self.0.clone();
            let atras = div().size_full().on_mouse_down(MouseButton::Left, move |_, _, _| cliques.set(cliques.get() + 1));
            div().relative().size_full().child(atras).child(camada(window, cx))
        }
    }

    #[gpui_kit::test]
    fn clique_no_botao_nao_atravessa_o_aviso(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            tema::aplicar(cx);
        });
        let atras = Rc::new(Cell::new(0));
        let contagem = atras.clone();
        let (_, vcx) = cx.add_window_view(move |_, _| Vista(contagem));
        let feito = Rc::new(Cell::new(false));
        let marca = feito.clone();
        vcx.update(|_, cx| mostrar(Aviso::sucesso("Pasta excluída.", 6000).com_acao("Desfazer", move |_| marca.set(true)), cx));
        vcx.run_until_parked();
        vcx.update(|w, cx| w.click(("aviso-acao", 0_usize), cx));
        assert!(feito.get(), "o botão roda a ação");
        assert_eq!(atras.get(), 0, "o que está atrás não recebe o clique");
    }
}
