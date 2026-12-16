//! Os cartões dos anéis: o do plano de um CLI (uma linha por janela) e o da máquina.
use super::{cor_do_resto, cor_do_uso, PainelUso, Qual, Situacao};
use crate::recursos::icone as ic;
use crate::tema::{self, cor};
use chrono::TimeZone;
use gpui_kit::base::TestTextExt;
use gpui_kit::TestSupportExt;
use gpui_kit::{div, prelude::*, px, relative, AnyElement, Context, FontWeight, HoverListenerMode, Hsla, SharedString};
use orquestrador_core::clis::Cli;
use orquestrador_core::core::maquina;
use orquestrador_core::uso::{formatar_reset, Janela, TipoJanela};
use orquestrador_ui::widgets::{botao_icone, girando, icone, Medida, TooltipTexto as _};

const LARGURA: f32 = 280.;

/// Um texto do cartão; os testes leem o que foi desenhado.
fn texto(s: impl Into<SharedString>) -> gpui_kit::base::ObservedTextElement<gpui_kit::Div> {
    let s = s.into();
    div().child(s.clone()).test_text(s)
}

/// Uma linha em texto secundário.
fn aviso(s: impl Into<SharedString>) -> AnyElement {
    texto(s).text_color(cor::text_secondary()).into_any_element()
}

/// A barra fina de um percentual, de 0 a 100; sem valor, só o trilho.
fn barra(pct: Option<f32>, tinta: Hsla) -> impl IntoElement {
    let fracao = pct.unwrap_or(0.).clamp(0., 100.) / 100.;
    div()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(cor::fill_hover())
        .child(div().h_full().w(relative(fracao)).rounded_full().bg(tinta))
}

/// A hora local, "HH:MM".
fn hora(segundos_unix: i64) -> String {
    chrono::Local.timestamp_opt(segundos_unix, 0).single().map_or_else(String::new, |d| d.format("%H:%M").to_string())
}

/// Uma janela do plano: o que resta em destaque, o rótulo, o reset à direita e a barra.
fn linha_da_janela(j: &Janela, agora: i64) -> AnyElement {
    let normal = if j.tipo == TipoJanela::Sessao { cor::medidor_externo() } else { cor::medidor_interno() };
    let restante = j.restante();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            // Com um rótulo comprido, o reset desce para a linha de baixo.
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(6.))
                .child(
                    texto(format!("{}%", restante.round()))
                        .text_size(tema::TEXTO_MENU)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(texto(format!("{} restante", j.rotulo)).text_color(cor::text_secondary()))
                .when_some(j.reset, |d, reset| {
                    d.child(
                        texto(format!("Redefinição em {}", formatar_reset(reset - agora)))
                            .ml_auto()
                            .text_color(cor::text_tertiary()),
                    )
                }),
        )
        .child(barra(Some(restante), cor_do_resto(restante, normal)))
        .into_any_element()
}

/// Uma medida da máquina: nome, percentual, barra e o detalhe.
fn medida(nome: &'static str, pct: Option<f32>, normal: Hsla, detalhe: String) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .justify_between()
                .child(texto(nome))
                .child(texto(pct.map_or_else(|| "—".into(), |p| format!("{}%", p.round()))).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(barra(pct, pct.map_or_else(cor::fill_hover, |p| cor_do_uso(p, normal))))
        .child(texto(detalhe).text_color(cor::text_tertiary()))
        .into_any_element()
}

impl PainelUso {
    pub(super) fn cartao(&self, qual: Qual, agora: i64, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, partes) = match qual {
            Qual::Maquina => ("uso-cartao-maquina", self.corpo_da_maquina()),
            Qual::Claude => ("uso-cartao-claude", self.corpo_do_plano(Cli::Claude, agora, cx)),
            Qual::Codex => ("uso-cartao-codex", self.corpo_do_plano(Cli::Codex, agora, cx)),
        };
        div()
            .id(id)
            .occlude()
            .cursor_default()
            .flex()
            .flex_col()
            .gap(px(10.))
            .w(px(LARGURA))
            .p(px(12.))
            .rounded(tema::RAIO_MD)
            .bg(cor::raised_black())
            .border_1()
            .border_color(cor::hairline())
            // Desenhado à parte (deferred), o cartão não herda a tipografia da janela.
            .font_family(tema::FONTE)
            .text_size(tema::TEXTO_LABEL)
            .line_height(px(16.))
            .text_color(cor::text_primary())
            .on_hover(cx.listener(|p, dentro: &bool, _, cx| p.passou_no_cartao(*dentro, cx)))
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            // Na captura, antes dos ouvintes de foco dos filhos: um filho com foco próprio o tomaria antes de um
            // `prevent_default` do cartão na subida do evento.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_down_out(cx.listener(|p, _, _, cx| p.clicou_fora(cx)))
            .children(partes)
            .test_support()
    }

    fn corpo_do_plano(&self, cli: Cli, agora: i64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (logo, tinta, nome) = match cli {
            Cli::Claude => (ic::CLAUDE, cor::marca_claude(), "Claude"),
            Cli::Codex => (ic::CODEX, cor::ink_white(), "Codex"),
        };
        let situacao = self.do_cli(cli).situacao(agora);
        let conta: Option<SharedString> = match &situacao {
            Situacao::Numeros { leitura, .. } => leitura.conta.clone().map(SharedString::from),
            _ => None,
        };
        let atualizar = icone(ic::SINCRONIZAR, 14., cor::text_secondary());
        let atualizar = if self.do_cli(cli).lendo { girando(atualizar) } else { atualizar };
        let cabecalho = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(icone(logo, 14., tinta))
            .child(texto(nome).flex_none().text_size(tema::TEXTO_MENU).font_weight(FontWeight::SEMIBOLD))
            .child(div().flex_1().min_w_0().when_some(conta, |d, conta| {
                d.child(
                    div()
                        .id("uso-conta")
                        .truncate()
                        .text_color(cor::text_tertiary())
                        .tooltip_texto(conta.clone())
                        .child(conta.clone())
                        .test_support()
                        .test_text(conta),
                )
            }))
            .child(
                botao_icone("uso-atualizar", atualizar, Medida::Secao, true)
                    .tooltip_texto("Atualizar")
                    .on_click(cx.listener(move |p, _, _, cx| p.atualizar(cli, cx)))
                    .test_support(),
            )
            .into_any_element();
        let mut partes = vec![cabecalho];
        match situacao {
            Situacao::Ausente => {}
            Situacao::SemLogin => partes.push(aviso(format!("Entre no {nome} pelo terminal para ver o uso"))),
            Situacao::Falha => partes.push(aviso("Não foi possível ler o uso")),
            Situacao::Numeros { leitura, falhou } => {
                let mut janelas: Vec<&Janela> = leitura.janelas.iter().collect();
                // Sessão, semana e as semanas por modelo, nesta ordem.
                janelas.sort_by_key(|j| match j.tipo {
                    TipoJanela::Sessao => 0,
                    TipoJanela::Semana => 1,
                    TipoJanela::SemanaModelo => 2,
                });
                if janelas.is_empty() {
                    partes.push(aviso("Aguardando a próxima leitura"));
                }
                partes.extend(janelas.into_iter().map(|j| linha_da_janela(j, agora)));
                if falhou {
                    let rodape = format!("Última leitura às {} · não foi possível atualizar", hora(leitura.lida_em));
                    partes.push(texto(rodape).text_color(cor::text_tertiary()).into_any_element());
                }
            }
        }
        partes
    }

    fn corpo_da_maquina(&self) -> Vec<AnyElement> {
        let Some(r) = &self.recursos else { return Vec::new() };
        let nome: SharedString = if r.nome.is_empty() { "Este computador".into() } else { r.nome.clone().into() };
        let nucleos = if r.nucleos == 1 { "1 núcleo".to_string() } else { format!("{} núcleos", r.nucleos) };
        vec![
            texto(nome).truncate().text_size(tema::TEXTO_MENU).font_weight(FontWeight::SEMIBOLD).into_any_element(),
            medida(
                "Memória",
                r.memoria_pct(),
                cor::medidor_externo(),
                maquina::formatar_memoria(r.memoria_usada, r.memoria_total),
            ),
            medida("CPU", r.cpu, cor::medidor_interno(), nucleos),
        ]
    }
}
