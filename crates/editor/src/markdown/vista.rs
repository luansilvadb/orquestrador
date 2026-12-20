//! A vista do Preview de uma aba: o documento numa coluna rolável, a busca (Ctrl+F), o sumário dos títulos
//! (Ctrl+Shift+O) e o "voltar" depois de seguir uma âncora, uma nota ou um item do sumário (Alt+←). Só leitura.
use super::blocos::{self, paleta, Termo};
use super::{abrir_link, estilo, extras, fonte_imagem_viva, navegacao, tirar, Destino, Links};
use crate::area::AreaEditor;
use gpui::{
    actions, div, prelude::*, px, AnyElement, App, Bounds, Context, Entity, FocusHandle, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Point, ScrollHandle, SharedString, Subscription, WeakEntity, Window,
};
use gpui_kit::base::text::{MarkdownExtensions, RangeHighlight, RenderedText, TextView, TextViewState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::TestSupportExt as _;
use orquestrador_ui::barra;
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::TooltipTexto as _;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Contexto de teclado do Preview.
pub const CONTEXTO: &str = "PreviaMarkdown";

actions!(previa_markdown, [Buscar, ProximoAchado, AchadoAnterior, FecharBusca, Voltar, AlternarSumario]);

/// Atalhos do Preview.
pub fn registrar_atalhos(cx: &mut App) {
    let c = Some(CONTEXTO);
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Buscar, c),
        KeyBinding::new("f3", ProximoAchado, c),
        KeyBinding::new("shift-f3", AchadoAnterior, c),
        KeyBinding::new("escape", FecharBusca, c),
        KeyBinding::new("alt-left", Voltar, c),
        KeyBinding::new("ctrl-shift-o", AlternarSumario, c),
    ]);
}

/// O sumário fica aberto ou fechado para todos os Previews da sessão.
static SUMARIO: AtomicBool = AtomicBool::new(false);
/// Largura do sumário encaixado à direita.
const LARGURA_SUMARIO: f32 = 248.;
/// Folga acima do que se revela (título, nota, achado), para não colar na borda.
const FOLGA_REVELAR: f32 = 56.;

struct Busca {
    campo: Entity<InputState>,
    termo: String,
    achados: Vec<Range<usize>>,
    atual: Option<usize>,
    /// O texto em que os achados foram procurados; outro texto (ou termo) procura de novo.
    base: Option<RenderedText>,
    _sub: Subscription,
}

pub struct Previa {
    id: String,
    area: WeakEntity<AreaEditor>,
    fonte: SharedString,
    /// A fonte que o `TextView` desenha ([`navegacao::fonte_para_previa`]).
    texto: SharedString,
    caminho: String,
    titulos: Vec<navegacao::Titulo>,
    estado: Entity<TextViewState>,
    rolagem: ScrollHandle,
    rolagem_sumario: ScrollHandle,
    foco: FocusHandle,
    busca: Option<Busca>,
    voltar: Vec<Point<Pixels>>,
    /// O próximo `on_reveal` põe o alvo no alto (navegação) ou só o traz para a vista (busca).
    no_topo: Rc<Cell<bool>>,
}

impl Previa {
    pub fn new(id: impl Into<String>, area: WeakEntity<AreaEditor>, cx: &mut Context<Self>) -> Self {
        Previa {
            id: id.into(),
            area,
            fonte: SharedString::default(),
            texto: SharedString::default(),
            caminho: String::new(),
            titulos: Vec::new(),
            estado: cx.new(|cx| TextViewState::markdown("", cx)),
            rolagem: ScrollHandle::new(),
            rolagem_sumario: ScrollHandle::new(),
            foco: cx.focus_handle(),
            busca: None,
            voltar: Vec::new(),
            no_topo: Rc::new(Cell::new(true)),
        }
    }

    /// O texto atual do buffer e o caminho do `.md` (para links e imagens relativos).
    pub fn definir(&mut self, fonte: &str, caminho: String, cx: &mut Context<Self>) {
        self.caminho = caminho;
        if fonte == &*self.fonte {
            return;
        }
        self.fonte = fonte.to_string().into();
        self.texto = navegacao::fonte_para_previa(&self.fonte).into();
        self.titulos = navegacao::titulos(&self.texto);
        let texto = self.texto.clone();
        self.estado.update(cx, |s, cx| s.set_text(&texto, cx));
        cx.notify();
    }

    pub fn titulos(&self) -> &[navegacao::Titulo] {
        &self.titulos
    }

    pub fn sumario_aberto(&self) -> bool {
        SUMARIO.load(Ordering::Relaxed)
    }

    pub fn busca_aberta(&self) -> bool {
        self.busca.is_some()
    }

    /// Termo, achados e o atual da busca aberta.
    pub fn achados(&self) -> Option<(String, usize, Option<usize>)> {
        self.busca.as_ref().map(|b| (b.termo.clone(), b.achados.len(), b.atual))
    }

    pub fn pode_voltar(&self) -> bool {
        !self.voltar.is_empty()
    }

    pub fn alternar_sumario(&mut self, cx: &mut Context<Self>) {
        SUMARIO.fetch_xor(true, Ordering::Relaxed);
        cx.notify();
    }

    pub fn abrir_busca(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // O texto selecionado no Preview vira o termo, como no navegador e no VS Code.
        let selecionado = self.estado.read(cx).selected_text();
        let selecionado = selecionado.trim();
        let semente = (!selecionado.is_empty() && !selecionado.contains('\n') && selecionado.len() <= 200).then(|| selecionado.to_string());
        // A assinatura só vem com um campo novo.
        let (campo, novo) = match &self.busca {
            Some(b) => (b.campo.clone(), None),
            None => {
                let campo = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar no documento"));
                let sub = cx.subscribe_in(&campo, window, |p, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => p.procurar(cx),
                    InputEvent::PressEnter { shift, .. } => p.andar(if *shift { -1 } else { 1 }, window, cx),
                    _ => {}
                });
                (campo, Some(sub))
            }
        };
        campo.update(cx, |s, cx| {
            if let Some(t) = &semente {
                s.set_value(t.clone(), window, cx);
            }
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        if let Some(sub) = novo {
            self.busca = Some(Busca { campo, termo: String::new(), achados: Vec::new(), atual: None, base: None, _sub: sub });
            self.procurar(cx);
        }
    }

    /// Abre a busca já com `termo`.
    pub fn buscar(&mut self, termo: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.abrir_busca(window, cx);
        if let Some(campo) = self.busca.as_ref().map(|b| b.campo.clone()) {
            let t = termo.to_string();
            campo.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        self.procurar(cx);
    }

    pub fn fechar_busca(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busca.take().is_some() {
            self.estado.update(cx, |s, cx| s.clear_range_highlights(cx));
            window.focus(&self.foco, cx);
            cx.notify();
        }
    }

    /// Procura de novo quando o termo ou o texto mudou.
    fn procurar(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.busca.as_mut() else { return };
        let termo = b.campo.read(cx).value().to_string();
        let texto = self.estado.read(cx).rendered_text();
        let termo_novo = termo != b.termo;
        if !termo_novo && b.base.as_ref() == Some(&texto) {
            return;
        }
        b.achados = navegacao::ocorrencias(texto.as_str(), &termo);
        b.termo = termo;
        b.base = Some(texto);
        b.atual = if b.achados.is_empty() {
            None
        } else if termo_novo {
            Some(0)
        } else {
            b.atual.map(|a| a.min(b.achados.len() - 1))
        };
        self.pintar_achados(cx);
        if termo_novo {
            self.revelar_atual(cx);
        }
        cx.notify();
    }

    fn pintar_achados(&mut self, cx: &mut Context<Self>) {
        let Some(b) = &self.busca else { return };
        let mut realces: Vec<RangeHighlight> = b.achados.iter().map(|r| RangeHighlight::new(r.clone(), paleta::busca())).collect();
        if let Some(r) = b.atual.and_then(|a| b.achados.get(a)) {
            realces.push(RangeHighlight::new(r.clone(), paleta::busca_atual()));
        }
        self.estado.update(cx, |s, cx| {
            let _ = s.set_range_highlights(realces, cx);
        });
    }

    fn revelar_atual(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.busca.as_ref().and_then(|b| b.atual.and_then(|a| b.achados.get(a).cloned())) else { return };
        self.no_topo.set(false);
        self.estado.update(cx, |s, cx| {
            let _ = s.reveal_range(r, cx);
        });
    }

    /// Próximo (`1`) ou anterior (`-1`) achado, dando a volta.
    pub fn andar(&mut self, passo: isize, _window: &mut Window, cx: &mut Context<Self>) {
        self.procurar(cx);
        let Some(b) = self.busca.as_mut() else { return };
        let n = b.achados.len();
        if n == 0 {
            return;
        }
        let a = b.atual.map_or(0, |a| (a as isize + passo).rem_euclid(n as isize) as usize);
        b.atual = Some(a);
        self.pintar_achados(cx);
        self.revelar_atual(cx);
        cx.notify();
    }

    /// Rola até a faixa `fonte` (do texto desenhado), guardando a posição atual para o "voltar".
    fn ir_para(&mut self, fonte: Range<usize>, cx: &mut Context<Self>) {
        let o = self.rolagem.offset();
        if self.voltar.last() != Some(&o) {
            self.voltar.push(o);
            if self.voltar.len() > 50 {
                self.voltar.remove(0);
            }
        }
        self.no_topo.set(true);
        self.estado.update(cx, |s, cx| {
            if let Some(r) = s.rendered_text().range_for_source(fonte) {
                let _ = s.reveal_range(r.start..r.start, cx);
            }
        });
        cx.notify();
    }

    /// Vai ao título `i` do sumário.
    pub fn ir_para_titulo(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.titulos.get(i) {
            let faixa = t.faixa.clone();
            self.ir_para(faixa, cx);
        }
    }

    pub fn voltar(&mut self, cx: &mut Context<Self>) {
        if let Some(o) = self.voltar.pop() {
            self.rolagem.set_offset(o);
            cx.notify();
        }
    }

    fn navegar(&mut self, cx: &mut Context<Self>) {
        for d in tirar(&self.id) {
            let texto = self.texto.clone();
            let faixa = match &d {
                Destino::Ancora(a) => navegacao::titulo_em(&self.titulos, a),
                Destino::Nota(id) => navegacao::faixa_definicao(&texto, id),
                Destino::Referencia(id) => navegacao::faixa_referencia(&texto, id),
            };
            if let Some(f) = faixa {
                self.ir_para(f, cx);
            }
        }
    }

    fn extensoes(&self) -> MarkdownExtensions {
        let termo: Termo = self.busca.as_ref().filter(|b| !b.termo.is_empty()).map(|b| Arc::from(b.termo.as_str()));
        let id = self.id.clone();
        let (i1, t1) = (id.clone(), termo.clone());
        let (i2, t2) = (id.clone(), termo.clone());
        let (i3, t3) = (id.clone(), termo);
        let (i4, b4) = (id.clone(), self.caminho.clone());
        let i5 = id.clone();
        let (ent_img, base_img) = (self.area.clone(), self.caminho.clone());
        let mut ext = MarkdownExtensions::default()
            .parser_revision(2)
            .frontmatter()
            .block_parser(|no, cx| blocos::analisar(no).or_else(|| extras::analisar(no, cx)))
            .block_renderer(blocos::NOME_CODIGO, move |no, w, cx| blocos::desenhar_codigo(&i1, &t1, no, w, cx))
            .block_renderer(blocos::NOME_TABELA, move |no, w, cx| blocos::desenhar_tabela(&i2, &t2, no, w, cx))
            .block_renderer(blocos::NOME_TAREFAS, move |no, _, _| blocos::desenhar_tarefas(&i3, &t3, no))
            .block_renderer(blocos::NOME_IMAGENS, move |no, _, _| {
                blocos::desenhar_imagens(no, &|url| fonte_imagem_viva(ent_img.clone(), base_img.clone(), url.to_string()))
            })
            .block_renderer(extras::NOME_NOTA, move |no, w, cx| {
                extras::desenhar_nota(&i4, no, &|chave, md, w, cx| conteudo_aninhado(&i4, &b4, chave, md, w, cx), w, cx)
            })
            .block_renderer(extras::NOME_PROPRIEDADES, extras::desenhar_propriedades)
            .block_renderer(extras::NOME_FORMULA_BLOCO, move |no, w, cx| extras::desenhar_formula_bloco(&i5, no, w, cx))
            .block_surface("detalhes", extras::detalhes);
        for (nome, titulo, icone, c) in extras::ALERTAS {
            ext = ext.block_surface(nome, extras::alerta(titulo, icone, c));
        }
        ext.plugin(Links { id: id.clone(), base: self.caminho.clone() })
            .plugin(extras::RefNota { previa: id })
            .plugin(extras::FormulaEmLinha)
            .plugin(extras::HtmlEmLinha)
    }

    fn botao(id: impl Into<SharedString>, icone: &'static str, ligado: bool, dica: &'static str) -> gpui::Stateful<gpui::Div> {
        let id = id.into();
        div()
            .id(id.clone())
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.))
            .rounded(px(4.))
            .cursor_pointer()
            .when(ligado, |d| d.bg(cor::fill_hover()))
            .hover(|s| s.bg(cor::fill_hover()))
            .tooltip_texto(dica)
            .child(gpui::svg().path(icone).size(px(14.)).text_color(if ligado { cor::text_primary() } else { cor::text_secondary() }))
    }

    fn caixa_busca(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.busca.as_ref()?;
        let contador = match (b.termo.is_empty(), b.achados.len(), b.atual) {
            (true, _, _) => String::new(),
            (false, 0, _) => "Sem resultados".into(),
            (false, n, Some(a)) => format!("{} de {n}", a + 1),
            (false, n, None) => format!("{n}"),
        };
        let vazio = !b.termo.is_empty() && b.achados.is_empty();
        Some(
            div()
                .id("md-busca")
                .absolute()
                .top(px(10.))
                .right(px(18.))
                .flex()
                .items_center()
                .gap(px(4.))
                .py(px(4.))
                .pl(px(10.))
                .pr(px(4.))
                .rounded(tema::RAIO_SM)
                .border_1()
                .border_color(cor::hairline())
                .bg(cor::raised_black())
                .capture_key_down(cx.listener(|p, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        p.fechar_busca(window, cx);
                    }
                }))
                .child(gpui::svg().path("icons/search.svg").size(px(14.)).text_color(cor::text_secondary()))
                .child(div().w(px(200.)).child(Input::new(&b.campo).appearance(false).small()))
                .child(
                    div()
                        .min_w(px(84.))
                        .text_size(tema::TEXTO_LABEL)
                        .text_color(if vazio { cor::signal_error() } else { cor::text_secondary() })
                        .child(contador),
                )
                .child(Self::botao("md-busca-anterior", "icons/arrow-up.svg", false, "Anterior (Shift+Enter)").on_click(cx.listener(|p, _, w, cx| p.andar(-1, w, cx))).test_support())
                .child(Self::botao("md-busca-proximo", "icons/arrow-down.svg", false, "Próximo (Enter)").on_click(cx.listener(|p, _, w, cx| p.andar(1, w, cx))).test_support())
                .child(Self::botao("md-busca-fechar", "icons/x.svg", false, "Fechar (Esc)").on_click(cx.listener(|p, _, w, cx| p.fechar_busca(w, cx))).test_support())
                .into_any_element(),
        )
    }

    fn painel_sumario(&self, cx: &mut Context<Self>) -> AnyElement {
        let minimo = self.titulos.iter().map(|t| t.nivel).min().unwrap_or(1);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LARGURA_SUMARIO))
            .h_full()
            .border_l_1()
            .border_color(cor::hairline())
            .bg(paleta::fundo())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(36.))
                    .pl(px(16.))
                    .pr(px(8.))
                    .text_size(tema::TEXTO_LABEL)
                    .text_color(cor::text_secondary())
                    .child("Sumário")
                    .child(Self::botao("md-sumario-fechar", "icons/x.svg", false, "Fechar sumário (Ctrl+Shift+O)").on_click(cx.listener(|p, _, _, cx| p.alternar_sumario(cx)))),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("md-sumario-lista")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.rolagem_sumario)
                            .pb(px(16.))
                            .when(self.titulos.is_empty(), |d| {
                                d.child(div().px(px(16.)).text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary()).child("Nenhum título neste arquivo."))
                            })
                            .children(self.titulos.iter().enumerate().map(|(i, t)| {
                                div()
                                    .id(SharedString::from(format!("md-sumario-{i}")))
                                    .flex_none()
                                    .py(px(4.))
                                    .pr(px(12.))
                                    .pl(px(16. + 12. * (t.nivel.saturating_sub(minimo)) as f32))
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .text_color(if t.nivel <= minimo { cor::text_primary() } else { cor::text_secondary() })
                                    .when(t.nivel <= minimo, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cor::fill_muted()).text_color(cor::text_primary()))
                                    .child(div().truncate().child(t.texto.clone()))
                                    .on_click(cx.listener(move |p, _, _, cx| p.ir_para_titulo(i, cx)))
                                    .test_support()
                            })),
                    )
                    .child(barra::lista_vertical(&self.rolagem_sumario)),
            )
            .into_any_element()
    }
}

/// O Markdown de dentro de uma nota de rodapé, num `TextView` próprio (links clicáveis, código, ênfase).
fn conteudo_aninhado(previa: &str, base: &str, chave: &str, markdown: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let estado = window.use_keyed_state(SharedString::from(format!("{chave}-estado")), cx, |_, cx| TextViewState::markdown(markdown, cx));
    estado.update(cx, |s, cx| s.set_text(markdown, cx));
    let (id, b) = (previa.to_string(), base.to_string());
    let ext = MarkdownExtensions::default()
        .parser_revision(2)
        .plugin(Links { id: previa.to_string(), base: base.to_string() })
        .plugin(extras::FormulaEmLinha)
        .plugin(extras::HtmlEmLinha);
    TextView::new(&estado)
        .style(estilo(cx).with_foreground(paleta::texto_secundario()))
        .selectable(true)
        .markdown_extensions(ext)
        .on_link_click(move |url: &SharedString, _, window: &mut Window, _: &mut App| abrir_link(&id, &b, url, window))
        .into_any_element()
}

impl Render for Previa {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.navegar(cx);
        self.procurar(cx);
        let sumario = self.sumario_aberto();
        let id_previa = self.id.clone();
        let base = self.caminho.clone();
        let (ent_img, base_img) = (self.area.clone(), self.caminho.clone());
        let rolagem = self.rolagem.clone();
        let no_topo = self.no_topo.clone();
        let estilo = estilo(cx);
        let documento = div()
            .id(SharedString::from(format!("md-{}", self.id)))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.rolagem)
            .on_scroll(|_, _, _| blocos::marcar_rolagem_pagina())
            .child(
                div()
                    .mx_auto()
                    .max_w(px(780.))
                    .px(px(40.))
                    .pt(px(28.))
                    .pb(px(96.))
                    .text_size(px(blocos::FONTE))
                    .line_height(gpui::relative(blocos::LINHA))
                    .text_color(paleta::texto())
                    .child(
                        TextView::new(&self.estado)
                            .style(estilo)
                            .selectable(true)
                            .markdown_extensions(self.extensoes())
                            .image_source(move |uri| fonte_imagem_viva(ent_img.clone(), base_img.clone(), uri.to_string()))
                            .on_reveal(move |b: Bounds<Pixels>, _, _| {
                                let vista = rolagem.bounds();
                                let o = rolagem.offset();
                                let topo = no_topo.replace(true);
                                // A busca só traz o achado para a vista; a navegação o põe no alto.
                                if !topo && b.origin.y >= vista.origin.y + px(8.) && b.bottom() <= vista.bottom() - px(8.) {
                                    return;
                                }
                                let y = o.y - (b.origin.y - vista.origin.y) + px(FOLGA_REVELAR);
                                rolagem.set_offset(gpui::point(o.x, y.min(px(0.))));
                            })
                            .on_link_click(move |url: &SharedString, _, window: &mut Window, _: &mut App| abrir_link(&id_previa, &base, url, window)),
                    ),
            );
        let principal = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(documento)
            .child(barra::codigo_vertical(&self.rolagem))
            .children(self.caixa_busca(cx))
            .when(self.pode_voltar(), |d| {
                d.child(
                    div().absolute().left_0().right_0().bottom(px(16.)).flex().justify_center().child(
                        div()
                            .id("md-voltar")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(15.))
                            .border_1()
                            .border_color(cor::hairline())
                            .bg(cor::raised_black())
                            .text_size(tema::TEXTO_LABEL)
                            .text_color(cor::text_primary())
                            .cursor_pointer()
                            .hover(|s| s.bg(gpui::rgb(0x242424)))
                            .child(gpui::svg().path("icons/arrow-left.svg").size(px(14.)).text_color(cor::text_primary()))
                            .child("Voltar")
                            .child(div().text_color(cor::text_tertiary()).child("Alt+←"))
                            .on_click(cx.listener(|p, _, _, cx| p.voltar(cx)))
                            .test_support(),
                    ),
                )
            });
        div()
            .id(SharedString::from(format!("md-previa-{}", self.id)))
            .key_context(CONTEXTO)
            .track_focus(&self.foco)
            .on_action(cx.listener(|p, _: &Buscar, w, cx| p.abrir_busca(w, cx)))
            .on_action(cx.listener(|p, _: &ProximoAchado, w, cx| p.andar(1, w, cx)))
            .on_action(cx.listener(|p, _: &AchadoAnterior, w, cx| p.andar(-1, w, cx)))
            .on_action(cx.listener(|p, _: &FecharBusca, w, cx| p.fechar_busca(w, cx)))
            .on_action(cx.listener(|p, _: &Voltar, _, cx| p.voltar(cx)))
            .on_action(cx.listener(|p, _: &AlternarSumario, _, cx| p.alternar_sumario(cx)))
            // Um clique em qualquer ponto do Preview o põe em foco, para os atalhos valerem.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, _: &MouseDownEvent, window, cx| {
                    if !p.foco.contains_focused(window, cx) {
                        window.focus(&p.foco, cx);
                    }
                }),
            )
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(paleta::fundo())
            .child(principal)
            .when(sumario, |d| d.child(self.painel_sumario(cx)))
    }
}

/// Botões do Preview na linha do breadcrumb: busca e sumário.
pub fn botoes(previa: &Entity<Previa>, cx: &App) -> AnyElement {
    let p = previa.read(cx);
    let (b1, b2) = (previa.clone(), previa.clone());
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .child(
            Previa::botao("md-abrir-busca", "icons/search.svg", p.busca_aberta(), "Buscar no documento (Ctrl+F)")
                .size(px(18.))
                .on_click(move |_, window, cx| b1.update(cx, |p, cx| p.abrir_busca(window, cx)))
                .test_support(),
        )
        .child(
            Previa::botao("md-sumario", "icons/list-tree.svg", p.sumario_aberto(), "Sumário (Ctrl+Shift+O)")
                .size(px(18.))
                .on_click(move |_, _, cx| b2.update(cx, |p, cx| p.alternar_sumario(cx)))
                .test_support(),
        )
        .into_any_element()
}
