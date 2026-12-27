//! A tela Esteira, na lateral: o que o orquestrador tem em andamento, na fila, guardado e concluído, sem precisar perguntar a
//! ele. Tudo vem do core (`Core::esteira`), igual com o Claude e com o Codex e sem gastar token. Só mostra: quem mexe nos lotes
//! é o orquestrador.
use crate::paineis::cabecalho;
use crate::tema::{self, cor};
use gpui_kit::base::TestTextExt;
use gpui_kit::{div, prelude::*, px, AnyElement, Context, FontWeight, Hsla, ScrollHandle, SharedString, Task, Window};
use orquestrador_core::core::esteira::{duracao, Etapa, LoteDaEsteira, Situacao};
use orquestrador_core::core::Core;
use orquestrador_ui::barra;
use orquestrador_ui::widgets::{girando, icone, laco_giro, TooltipTexto as _};
use std::time::Duration;

/// De quanto em quanto tempo a tela relê a esteira. Só redesenha se o texto mudou.
const TIQUE: Duration = Duration::from_secs(2);
const VAZIA: &str = "Nada na esteira. O que você combinar com o orquestrador aparece aqui.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Marca {
    Andando,
    Alerta,
    NaFila,
    Guardado,
    Entregue,
    SemMudancas,
    /// Parado ou descartado.
    Encerrado,
}

/// Um lote como aparece na lista.
#[derive(Clone, Debug, PartialEq)]
struct Linha {
    secao: &'static str,
    marca: Marca,
    nome: String,
    titulo: String,
    detalhe: String,
}

fn linha(l: LoteDaEsteira) -> Linha {
    // Em minutos: um relógio de segundos redesenharia a janela sem parar.
    let ha = if l.ha < Duration::from_secs(60) { "agora".into() } else { format!("há {}", duracao(l.ha)) };
    let mudos = l.executores.iter().filter(|e| e.travado).count();
    let (secao, marca, estado) = match l.etapa {
        Etapa::Andando(_) if mudos > 0 => ("Em andamento", Marca::Alerta, "executor parece travado".into()),
        Etapa::Andando(fase) => ("Em andamento", Marca::Andando, fase.into()),
        Etapa::NaFila => ("Na fila", Marca::NaFila, "espera a vez".into()),
        Etapa::Guardado(motivo) => ("Guardados", Marca::Guardado, motivo),
        Etapa::Terminado(s) => {
            let marca = match s {
                Situacao::Entregue => Marca::Entregue,
                Situacao::SemMudancas => Marca::SemMudancas,
                Situacao::Parado | Situacao::Descartado => Marca::Encerrado,
            };
            ("Concluídos", marca, s.em_palavras().into())
        }
    };
    let tarefas = match (l.tarefas, secao) {
        (0 | 1, _) => String::new(),
        (n, "Concluídos" | "Na fila") => format!(" · {n} tarefas"),
        (n, _) => format!(" · {} de {n} tarefas", l.feitas),
    };
    Linha { secao, marca, nome: l.nome, titulo: l.titulo, detalhe: format!("{estado}{tarefas} · {ha}") }
}

pub struct TelaEsteira {
    linhas: Vec<Linha>,
    rolagem: ScrollHandle,
    /// O giro dos lotes em andamento: só anda com a tela à vista.
    giro: Option<Task<()>>,
    desenhada: bool,
    _tarefa: Task<()>,
}

impl TelaEsteira {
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
        TelaEsteira { linhas: Vec::new(), rolagem: ScrollHandle::new(), giro: None, desenhada: false, _tarefa: tarefa }
    }

    fn receber(&mut self, lotes: Vec<LoteDaEsteira>, cx: &mut Context<Self>) {
        let linhas: Vec<Linha> = lotes.into_iter().map(linha).collect();
        if linhas != self.linhas {
            self.linhas = linhas;
            cx.notify();
        }
    }

    /// Quantos lotes estão em andamento ou na fila: o número na navegação.
    pub fn abertos(&self) -> usize {
        self.linhas.iter().filter(|l| matches!(l.marca, Marca::Andando | Marca::Alerta | Marca::NaFila)).count()
    }
}

fn aparencia(marca: Marca) -> (&'static str, Hsla) {
    match marca {
        Marca::Andando => ("icons/loader-circle.svg", cor::signal_info()),
        Marca::Alerta => ("icons/triangle-alert.svg", cor::signal_warning()),
        Marca::NaFila => ("icons/clock.svg", cor::text_tertiary()),
        Marca::Guardado => ("icons/triangle-alert.svg", cor::signal_warning()),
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
    let sinal = icone(caminho, 14., tinta);
    let sinal = if l.marca == Marca::Andando { girando(sinal) } else { sinal };
    let texto = |t: SharedString| div().min_w_0().truncate().child(t.clone()).test_text(t);
    div()
        .id(("esteira-lote", i))
        .flex()
        .gap(px(8.))
        .px(px(12.))
        .py(px(5.))
        .hover(|s| s.bg(cor::fill_muted()))
        .tooltip_texto(format!("{} · {}\n{}", l.nome, l.titulo, l.detalhe))
        .child(div().flex_none().pt(px(4.)).child(sinal))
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

impl Render for TelaEsteira {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.desenhada = true;
        if self.giro.is_none() && self.linhas.iter().any(|l| l.marca == Marca::Andando) {
            self.giro = Some(laco_giro(cx, |t, cx| {
                // Fora da vista ninguém desenha, e o giro para; o próximo desenho o recomeça.
                let segue = std::mem::take(&mut t.desenhada) && t.linhas.iter().any(|l| l.marca == Marca::Andando);
                if segue {
                    cx.notify();
                } else {
                    t.giro = None;
                }
                segue
            }));
        }
        let mut itens = Vec::new();
        for (i, l) in self.linhas.iter().enumerate() {
            if i == 0 || self.linhas[i - 1].secao != l.secao {
                itens.push(titulo_da_secao(l.secao, self.linhas.iter().filter(|o| o.secao == l.secao).count()));
            }
            itens.push(desenhar(i, l));
        }
        let vazia = itens.is_empty();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(cabecalho("Esteira"))
            .when(vazia, |d| d.child(div().p(px(12.)).text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary()).child(div().child(VAZIA).test_text(VAZIA))))
            .when(!vazia, |d| {
                d.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(div().id("esteira-lista").size_full().overflow_y_scroll().track_scroll(&self.rolagem).pb(px(12.)).children(itens))
                        .child(barra::lista_vertical(&self.rolagem)),
                )
            })
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use orquestrador_core::core::esteira::ExecutorDaEsteira;
    use orquestrador_core::core::NodeState;

    fn lote(nome: &str, etapa: Etapa, tarefas: usize, feitas: usize, min: u64) -> LoteDaEsteira {
        LoteDaEsteira { nome: nome.into(), titulo: format!("Tarefa de {nome}"), tarefas, feitas, etapa, ha: Duration::from_secs(min * 60), executores: Vec::new() }
    }

    #[test]
    fn cada_lote_diz_onde_esta_e_ha_quanto_tempo() {
        let detalhe = |l| linha(l).detalhe;
        assert_eq!(detalhe(lote("L3", Etapa::Andando("trabalhando"), 5, 2, 12)), "trabalhando · 2 de 5 tarefas · há 12 min");
        assert_eq!(detalhe(lote("L4", Etapa::NaFila, 1, 0, 0)), "espera a vez · agora");
        assert_eq!(detalhe(lote("L2", Etapa::Guardado("a validação falhou".into()), 1, 1, 65)), "a validação falhou · há 1 h 05 min");
        assert_eq!(detalhe(lote("L1", Etapa::Terminado(Situacao::Entregue), 3, 3, 3)), "entregue · 3 tarefas · há 3 min");
        let mut travado = lote("L5", Etapa::Andando("trabalhando"), 1, 0, 9);
        let executor = ExecutorDaEsteira { id: "exec-1".into(), titulo: "t".into(), estado: NodeState::Running, silencio: Some(Duration::from_secs(400)), travado: true };
        travado.executores.push(executor);
        assert_eq!(linha(travado).marca, Marca::Alerta);
    }
}
