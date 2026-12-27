//! A tela Concluídos, na lateral: os lotes que terminaram, com os que não entraram na pasta do projeto em cima. O que ainda roda
//! ou espera fica nas abas dos executores, à direita. Tudo vem do core (`Core::esteira`), igual com o Claude e com o Codex e sem
//! gastar token. Só mostra: quem mexe nos lotes é o orquestrador.
use crate::paineis::cabecalho;
use crate::tema::{self, cor};
use gpui_kit::base::TestTextExt;
use gpui_kit::{div, prelude::*, px, AnyElement, Context, FontWeight, Hsla, ScrollHandle, SharedString, Task, Window};
use orquestrador_core::core::esteira::{duracao, Etapa, LoteDaEsteira, Situacao};
use orquestrador_core::core::Core;
use orquestrador_ui::barra;
use orquestrador_ui::widgets::{icone, TooltipTexto as _};
use std::time::Duration;

/// De quanto em quanto tempo a tela relê os lotes. Só redesenha se o texto mudou.
const TIQUE: Duration = Duration::from_secs(2);
const VAZIA: &str = "O que os executores terminarem aparece aqui.";
const NAO_ENTRARAM: &str = "Não entraram";
const CONCLUIDOS: &str = "Concluídos";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Marca {
    NaoEntrou,
    Entregue,
    SemMudancas,
    /// Parado ou descartado.
    Encerrado,
}

/// Um lote como aparece na lista.
#[derive(Clone, Debug, PartialEq)]
struct Linha {
    marca: Marca,
    nome: String,
    titulo: String,
    detalhe: String,
}

impl Linha {
    fn secao(&self) -> &'static str {
        if self.marca == Marca::NaoEntrou { NAO_ENTRARAM } else { CONCLUIDOS }
    }
}

/// `None` para o lote que ainda não terminou.
fn linha(l: LoteDaEsteira) -> Option<Linha> {
    let (marca, estado) = match l.etapa {
        Etapa::Andando(_) | Etapa::NaFila => return None,
        Etapa::Guardado(motivo) => (Marca::NaoEntrou, motivo),
        Etapa::Terminado(s) => {
            let marca = match s {
                Situacao::Entregue => Marca::Entregue,
                Situacao::SemMudancas => Marca::SemMudancas,
                Situacao::Parado | Situacao::Descartado => Marca::Encerrado,
            };
            (marca, s.em_palavras().into())
        }
    };
    // Em minutos: um relógio de segundos redesenharia a janela sem parar.
    let ha = if l.ha < Duration::from_secs(60) { "agora".into() } else { format!("há {}", duracao(l.ha)) };
    let tarefas = match (l.tarefas, marca) {
        (0 | 1, _) => String::new(),
        (n, Marca::NaoEntrou) => format!(" · {} de {n} tarefas", l.feitas),
        (n, _) => format!(" · {n} tarefas"),
    };
    Some(Linha { marca, nome: l.nome, titulo: l.titulo, detalhe: format!("{estado}{tarefas} · {ha}") })
}

pub struct TelaConcluidos {
    linhas: Vec<Linha>,
    rolagem: ScrollHandle,
    _tarefa: Task<()>,
}

impl TelaConcluidos {
    pub fn new(core: Core, cx: &mut Context<Self>) -> Self {
        let tarefa = cx.spawn(async move |this, cx| loop {
            let core = core.clone();
            // O lock do core pode estar ocupado: fora da thread da interface.
            let lotes = cx.background_spawn(async move { core.esteira() }).await;
            let feito = this.update(cx, |t: &mut Self, cx| {
                if let Ok(lotes) = lotes {
                    t.receber(lotes, cx);
                }
            });
            if feito.is_err() {
                break;
            }
            cx.background_executor().timer(TIQUE).await;
        });
        TelaConcluidos { linhas: Vec::new(), rolagem: ScrollHandle::new(), _tarefa: tarefa }
    }

    fn receber(&mut self, lotes: Vec<LoteDaEsteira>, cx: &mut Context<Self>) {
        let linhas: Vec<Linha> = lotes.into_iter().filter_map(linha).collect();
        if linhas != self.linhas {
            self.linhas = linhas;
            cx.notify();
        }
    }

    /// Quantos lotes não entraram na pasta do projeto: o número na navegação.
    pub fn nao_entraram(&self) -> usize {
        self.linhas.iter().filter(|l| l.marca == Marca::NaoEntrou).count()
    }
}

fn aparencia(marca: Marca) -> (&'static str, Hsla) {
    match marca {
        Marca::NaoEntrou => ("icons/triangle-alert.svg", cor::signal_warning()),
        Marca::Entregue => ("icons/circle-check.svg", cor::medidor_externo()),
        Marca::SemMudancas => ("icons/circle-check.svg", cor::text_tertiary()),
        Marca::Encerrado => ("icons/circle-x.svg", cor::text_tertiary()),
    }
}

fn titulo_da_secao(nome: &'static str, quantos: usize) -> AnyElement {
    let texto = SharedString::from(format!("{nome} {quantos}"));
    div()
        .px(px(12.))
        .pt(px(14.))
        .pb(px(4.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cor::text_tertiary())
        .child(div().child(texto.clone()).test_text(texto))
        .into_any_element()
}

fn desenhar(i: usize, l: &Linha) -> AnyElement {
    let (caminho, tinta) = aparencia(l.marca);
    let texto = |t: SharedString| div().min_w_0().truncate().child(t.clone()).test_text(t);
    div()
        .id(("concluido", i))
        .flex()
        .gap(px(8.))
        .px(px(12.))
        .py(px(5.))
        .hover(|s| s.bg(cor::fill_muted()))
        .tooltip_texto(format!("{} · {}\n{}", l.nome, l.titulo, l.detalhe))
        .child(div().flex_none().pt(px(4.)).child(icone(caminho, 14., tinta)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(texto(l.titulo.clone().into()).text_size(tema::TEXTO_BODY).text_color(cor::text_primary()))
                .child(texto(format!("{} · {}", l.nome, l.detalhe).into()).text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary())),
        )
        .into_any_element()
}

impl Render for TelaConcluidos {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut itens = Vec::new();
        for (i, l) in self.linhas.iter().enumerate() {
            if i == 0 || self.linhas[i - 1].secao() != l.secao() {
                itens.push(titulo_da_secao(l.secao(), self.linhas.iter().filter(|o| o.secao() == l.secao()).count()));
            }
            itens.push(desenhar(i, l));
        }
        let vazia = itens.is_empty();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(cabecalho(CONCLUIDOS))
            .when(vazia, |d| d.child(div().p(px(12.)).text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary()).child(div().child(VAZIA).test_text(VAZIA))))
            .when(!vazia, |d| {
                d.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(div().id("concluidos-lista").size_full().overflow_y_scroll().track_scroll(&self.rolagem).pb(px(12.)).children(itens))
                        .child(barra::lista_vertical(&self.rolagem)),
                )
            })
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn lote(nome: &str, etapa: Etapa, tarefas: usize, feitas: usize, min: u64) -> LoteDaEsteira {
        LoteDaEsteira { nome: nome.into(), titulo: format!("Tarefa de {nome}"), tarefas, feitas, etapa, ha: Duration::from_secs(min * 60), executores: Vec::new() }
    }

    #[test]
    fn so_o_que_terminou_aparece_e_diz_como() {
        assert_eq!(linha(lote("L3", Etapa::Andando("trabalhando"), 5, 2, 12)), None, "o que roda fica nas abas");
        assert_eq!(linha(lote("L4", Etapa::NaFila, 1, 0, 0)), None);
        let ver = |l| linha(l).map(|l| (l.secao(), l.marca, l.detalhe)).unwrap();
        assert_eq!(ver(lote("L2", Etapa::Guardado("a validação falhou".into()), 2, 1, 65)), (NAO_ENTRARAM, Marca::NaoEntrou, "a validação falhou · 1 de 2 tarefas · há 1 h 05 min".into()));
        assert_eq!(ver(lote("L1", Etapa::Terminado(Situacao::Entregue), 3, 3, 3)), (CONCLUIDOS, Marca::Entregue, "entregue · 3 tarefas · há 3 min".into()));
        assert_eq!(ver(lote("L5", Etapa::Terminado(Situacao::Descartado), 1, 1, 0)), (CONCLUIDOS, Marca::Encerrado, "descartado · agora".into()));
    }
}
