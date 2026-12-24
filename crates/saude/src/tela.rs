//! A tela Saúde: o cabeçalho com "Copiar tudo" e a lista de tarefas, uma por linha, na ordem em que se limpa. O clique abre o
//! arquivo; o único botão é o de copiar. A análise roda no motor do core, fora da thread da interface, a cada rodada da
//! sondagem, e só com a rota aberta. As ferramentas (`Ferramenta`) demoram mais e rodam à parte, sozinhas.
use crate::logica::{self, Estado, Linha, Pedido};
use gpui_kit::base::TestTextExt;
use gpui_kit::{
    div, prelude::*, px, relative, rgb, uniform_list, AnyElement, ClickEvent, Context, Div, EventEmitter, FontWeight, MouseButton, SharedString, Task,
    TestSupportExt, UniformListScrollHandle, WeakEntity, Window,
};
use orquestrador_core::ide::saude::{em_ordem, texto_para_chat, Achados, Analisador, Etapa, Ferramenta, Item, Partida, Resultado};
use orquestrador_ui::barra;
use orquestrador_ui::sondagem::{Sondagem, RITMO, SEM_FOCO};
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::{botao_icone, icone, Medida, TooltipTexto};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const COPIAR: &str = "icons/copy.svg";

/// A altura de cada linha, a mesma para a etapa e para o item: a lista só desenha as que estão à vista.
const ALTURA: f32 = 42.;

/// O que a bancada trata.
#[derive(Clone, Debug, PartialEq)]
pub enum EventoSaude {
    /// Abre o arquivo na linha (a partir de 1). Clique simples pede prévia; duplo, aba permanente.
    AbrirArquivo { caminho: String, linha: u32, permanente: bool },
    /// O texto a pôr na área de transferência, e o registro da cópia para o core (`Core::registrar_saude`).
    Copiar { texto: String, partida: Partida },
}

/// Quem roda uma ferramenta: `Ferramenta::rodar`, ou o que o teste puser no lugar.
type Rodar = Arc<dyn Fn(Ferramenta, &Path, &[String]) -> Achados + Send + Sync>;

pub struct TelaSaude {
    raiz: PathBuf,
    /// Fica fora daqui enquanto uma rodada o usa; guarda o estado entre elas.
    analisador: Option<Analisador>,
    resultado: Option<Rc<Resultado>>,
    pedidos: Vec<Pedido>,
    /// As ferramentas em curso; largada, a resposta não chega.
    em_curso: HashMap<Ferramenta, Task<()>>,
    rodar: Rodar,
    /// O que o motor e as ferramentas acharam, na ordem das etapas.
    itens: Vec<Item>,
    erro: Option<String>,
    andamento: Option<(usize, usize)>,
    /// Nasce quando a rota abre pela primeira vez e vive enquanto o projeto é o ativo.
    sondagem: Option<Sondagem>,
    /// Sem ela, nenhuma análise começa.
    rota_aberta: bool,
    rolagem: UniformListScrollHandle,
}

impl EventEmitter<EventoSaude> for TelaSaude {}

impl TelaSaude {
    /// `raiz` é a pasta do projeto. Nada é analisado antes de [`definir_ativa`](Self::definir_ativa).
    pub fn new(raiz: PathBuf, _: &mut Context<Self>) -> Self {
        TelaSaude {
            raiz,
            analisador: None,
            resultado: None,
            pedidos: Vec::new(),
            em_curso: HashMap::new(),
            rodar: Arc::new(Ferramenta::rodar),
            itens: Vec::new(),
            erro: None,
            andamento: None,
            sondagem: None,
            rota_aberta: false,
            rolagem: UniformListScrollHandle::new(),
        }
    }

    // ---------- API da bancada ----------

    /// `projeto_ativo`: a análise é do projeto à vista; ao trocar, o estado dela é descartado.
    /// `rota_aberta`: a tela está na faixa lateral. Abri-la analisa na hora, com o resultado anterior à vista até o novo
    /// chegar; daí em diante as análises seguem o relógio. Fechada, nenhuma começa, e a que está em curso termina e
    /// guarda o resultado.
    pub fn definir_ativa(&mut self, projeto_ativo: bool, rota_aberta: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !projeto_ativo {
            self.descartar(cx);
            return;
        }
        let abriu = rota_aberta && !self.rota_aberta;
        self.rota_aberta = rota_aberta;
        if abriu {
            // O que faltou da outra vez (a rede, um programa) pode já estar aí.
            self.pedidos.retain(|p| p.rodando || !matches!(p.feita, Some((_, Err(_)))));
        }
        match &self.sondagem {
            // Fechada a rota, a sondagem fica, espaçada e sem analisar: largá-la perderia o analisador de uma rodada em
            // curso.
            Some(s) => {
                s.definir_ritmo(if rota_aberta { RITMO } else { SEM_FOCO });
                if abriu {
                    s.cutucar();
                }
            }
            None if rota_aberta => self.sondagem = Some(Sondagem::iniciar(RITMO, |this: &mut Self, _, cx| this.rodada(cx), window, cx)),
            None => {}
        }
    }

    /// Lote terminado ou arquivo salvo: uma rodada já. Com a rota fechada ela não analisa; abri-la é que o faz.
    pub fn cutucar(&self) {
        if let Some(s) = &self.sondagem {
            s.cutucar();
        }
    }

    // ---------- análise ----------

    fn descartar(&mut self, cx: &mut Context<Self>) {
        // Largar a sondagem cancela a rodada em curso, e o analisador dela vai junto.
        if self.sondagem.take().is_none() {
            return;
        }
        self.analisador = None;
        self.resultado = None;
        self.pedidos.clear();
        self.em_curso.clear();
        self.itens.clear();
        self.erro = None;
        self.andamento = None;
        self.rota_aberta = false;
        cx.notify();
    }

    fn rodada(&mut self, cx: &mut Context<Self>) -> Task<()> {
        // Toda análise passa por aqui, venha a rodada do relógio, do foco ou de `cutucar`.
        if !self.rota_aberta {
            return Task::ready(());
        }
        let mut analisador = self.analisador.take().unwrap_or_else(|| Analisador::novo(self.raiz.clone()));
        let (envio, recebo) = async_channel::unbounded();
        let analise = cx.background_spawn(async move {
            let resultado = analisador.analisar(|feitos, total| {
                let _ = envio.try_send((feitos, total));
            });
            drop(envio);
            (analisador, resultado)
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            // O canal fecha quando a análise acaba.
            while let Ok(mut passo) = recebo.recv().await {
                while let Ok(mais) = recebo.try_recv() {
                    passo = mais;
                }
                if this.update(cx, |this, cx| this.avancar(passo, cx)).is_err() {
                    return;
                }
            }
            let (analisador, resultado) = analise.await;
            let _ = this.update(cx, |this, cx| this.receber(analisador, resultado, cx));
        })
    }

    fn avancar(&mut self, passo: (usize, usize), cx: &mut Context<Self>) {
        self.andamento = Some(passo);
        // Com resultado na tela, o andamento não aparece.
        if self.resultado.is_none() {
            cx.notify();
        }
    }

    fn receber(&mut self, analisador: Analisador, resposta: Result<Resultado, String>, cx: &mut Context<Self>) {
        self.analisador = Some(analisador);
        self.andamento = None;
        match resposta {
            Ok(novo) => {
                let ressalvas = |r: &Resultado| (r.linguagem_suportada(), r.ressalvas.clone());
                let mudou = self.erro.take().is_some() || self.resultado.as_ref().is_none_or(|a| ressalvas(a) != ressalvas(&novo));
                self.resultado = Some(Rc::new(novo));
                let comecou = self.verificar(cx);
                if self.juntar() || mudou || comecou {
                    cx.notify();
                }
            }
            Err(e) => {
                if self.erro.as_ref() != Some(&e) {
                    self.erro = Some(e);
                    cx.notify();
                }
            }
        }
    }

    /// Começa as ferramentas que têm o que verificar de novo. Diz se alguma começou.
    fn verificar(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(resultado) = self.resultado.clone() else { return false };
        self.pedidos.retain(|p| resultado.ferramentas.iter().any(|(f, _)| *f == p.ferramenta));
        let mut comecou = false;
        for &(ferramenta, assinatura) in &resultado.ferramentas {
            let i = self.pedidos.iter().position(|p| p.ferramenta == ferramenta).unwrap_or_else(|| {
                self.pedidos.push(Pedido::novo(ferramenta));
                self.pedidos.len() - 1
            });
            if !self.pedidos[i].deve_rodar(assinatura) {
                continue;
            }
            self.pedidos[i].rodando = true;
            comecou = true;
            let (rodar, raiz, arquivos) = (self.rodar.clone(), self.raiz.clone(), resultado.arquivos.clone());
            let resposta = cx.background_spawn(async move { rodar(ferramenta, &raiz, &arquivos) });
            let tarefa = cx.spawn(async move |this: WeakEntity<Self>, cx| {
                let achados = resposta.await;
                let _ = this.update(cx, |this, cx| this.responder(ferramenta, assinatura, achados, cx));
            });
            self.em_curso.insert(ferramenta, tarefa);
        }
        comecou
    }

    fn responder(&mut self, ferramenta: Ferramenta, assinatura: u64, achados: Achados, cx: &mut Context<Self>) {
        let Some(pedido) = self.pedidos.iter_mut().find(|p| p.ferramenta == ferramenta) else { return };
        pedido.rodando = false;
        pedido.feita = Some((assinatura, achados));
        self.juntar();
        cx.notify();
    }

    /// Refaz a lista com o que se sabe agora e diz se ela mudou.
    fn juntar(&mut self) -> bool {
        let do_motor = self.resultado.iter().flat_map(|r| &r.itens);
        let itens = em_ordem(do_motor.chain(self.pedidos.iter().flat_map(Pedido::itens)));
        let mudou = itens != self.itens;
        self.itens = itens;
        mudou
    }

    // ---------- ações ----------

    /// Copia a tarefa em `qual`, ou a lista inteira (`None`).
    fn copiar(&mut self, qual: Option<usize>, cx: &mut Context<Self>) {
        let Some(resultado) = &self.resultado else { return };
        let copiados: Vec<Item> = match qual {
            Some(i) => self.itens.get(i).cloned().into_iter().collect(),
            None => self.itens.clone(),
        };
        if copiados.is_empty() {
            return;
        }
        let texto = texto_para_chat(&copiados, resultado.tem_testes);
        let respondeu = |p: &&Pedido| matches!(p.feita, Some((_, Ok(_))));
        let verificadas = self.pedidos.iter().filter(respondeu).map(|p| p.ferramenta).collect();
        let partida = Partida { copiados, todos: self.itens.clone(), verificadas, decisoes: resultado.decisoes };
        cx.emit(EventoSaude::Copiar { texto, partida });
    }

    // ---------- desenho ----------

    fn cabecalho(&self, cx: &mut Context<Self>) -> Div {
        let titulo = div().flex_1().min_w_0().truncate().text_size(tema::TEXTO_LABEL).font_weight(FontWeight::MEDIUM).text_color(cor::text_secondary());
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(tema::FAIXA)
            .pl(px(12.))
            .pr(px(6.))
            .border_b_1()
            .border_color(cor::hairline())
            .child(titulo.child("Saúde"))
            .when(!self.itens.is_empty() && self.erro.is_none(), |d| {
                d.child(
                    botao_icone("saude-tudo", icone(COPIAR, 15., cor::text_secondary()), Medida::Secao, true)
                        .tooltip_texto("Copiar tudo")
                        .on_click(cx.listener(|this, _, _, cx| this.copiar(None, cx)))
                        .test_support(),
                )
            })
    }

    fn lista(&self, cx: &mut Context<Self>) -> Div {
        let linhas = logica::linhas(&self.itens);
        let lista = uniform_list(
            "saude-linhas",
            linhas.len(),
            cx.processor(move |this, faixa: std::ops::Range<usize>, _, cx| {
                let desenhar = |i: usize| match *linhas.get(i)? {
                    Linha::Etapa(etapa, quantos) => Some(linha_da_etapa(etapa, quantos)),
                    Linha::Item(i) => Some(linha_do_item(i, this.itens.get(i)?, cx)),
                };
                faixa.filter_map(desenhar).collect::<Vec<_>>()
            }),
        );
        div().relative().flex_1().min_h_0().child(lista.size_full().track_scroll(&self.rolagem)).child(barra::lista_vertical(&self.rolagem))
    }

    /// O que não se verificou, e por quê: sem isto, a lista pareceria completa.
    fn observacoes(&self) -> Option<Div> {
        let do_motor = self.resultado.iter().flat_map(|r| r.ressalvas.iter().cloned());
        let mut textos: Vec<String> = do_motor.chain(self.pedidos.iter().filter_map(Pedido::observacao)).collect();
        // Duas ferramentas podem cuidar do mesmo assunto.
        textos.dedup();
        let linha = |texto: String| {
            let texto = SharedString::from(texto);
            div().child(texto.clone()).test_text(texto)
        };
        (!textos.is_empty()).then(|| nota("").flex_none().flex().flex_col().gap(px(4.)).border_t_1().border_color(cor::hairline()).children(textos.into_iter().map(linha)))
    }
}

fn linha_da_etapa(etapa: Etapa, quantos: usize) -> AnyElement {
    let texto = SharedString::from(format!("{} {quantos}", etapa.nome()));
    div()
        .flex()
        .items_end()
        .h(px(ALTURA))
        .px(px(12.))
        .pb(px(6.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cor::text_tertiary())
        .child(div().child(texto.clone()).test_text(texto))
        .into_any_element()
}

/// O nome e, abaixo, onde e por quê. O clique abre o primeiro lugar.
fn linha_do_item(i: usize, item: &Item, cx: &mut Context<TelaSaude>) -> AnyElement {
    let (titulo, resumo) = (SharedString::from(item.titulo()), SharedString::from(item.resumo()));
    let texto = |texto: SharedString| div().min_w_0().truncate().child(texto.clone()).test_text(texto);
    let onde = item.lugares.first().cloned();
    // O clique no botão não é o da linha.
    let botao = div().flex_none().opacity(0.).group_hover("saude-item", |s| s.opacity(1.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
        botao_icone(("saude-copiar", i), icone(COPIAR, 14., cor::text_secondary()), Medida::Secao, true)
            .tooltip_texto("Copiar")
            .on_click(cx.listener(move |this, _, _, cx| this.copiar(Some(i), cx)))
            .test_support(),
    );
    div()
        .id(("saude-item", i))
        .group("saude-item")
        .flex()
        .items_center()
        .gap(px(6.))
        .w_full()
        .h(px(ALTURA))
        .px(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(cor::fill_muted()))
        .tooltip_texto(item.linha())
        .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
            if let Some(onde) = &onde {
                cx.emit(EventoSaude::AbrirArquivo { caminho: onde.arquivo.clone(), linha: onde.linha, permanente: ev.click_count() >= 2 });
            }
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(texto(titulo).text_size(tema::TEXTO_MENU).font_weight(FontWeight::MEDIUM).text_color(cor::aba_ativa_texto()))
                .child(texto(resumo).text_size(tema::TEXTO_LABEL).text_color(cor::text_secondary())),
        )
        .child(botao)
        .test_support()
        .into_any_element()
}

/// Um texto no lugar da lista ou abaixo dela.
fn nota(texto: impl Into<SharedString>) -> Div {
    let texto = texto.into();
    let nota = div().px(px(12.)).py(px(10.)).text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary());
    if texto.is_empty() { nota } else { nota.child(div().child(texto.clone()).test_text(texto)) }
}

impl Render for TelaSaude {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rodando = self.pedidos.iter().any(|p| p.rodando);
        let vazio = || div().flex_1().min_h_0();
        let (area, com_observacoes) = match logica::estado(self.resultado.as_deref(), &self.itens, rodando, self.erro.as_deref(), self.andamento) {
            Estado::Aguardando => (vazio(), false),
            Estado::Analisando(feitos, total) => {
                let cheio = div().h_full().w(relative(feitos as f32 / total as f32)).bg(rgb(0x555555));
                (vazio().child(nota(logica::progresso(feitos, total)).child(div().mt(px(8.)).h(px(2.)).bg(cor::fill_muted()).child(cheio))), false)
            }
            Estado::Erro(e) => (vazio().child(nota(e.to_string()).text_color(cor::signal_error())), false),
            Estado::NaoSuportada => (vazio().child(nota(logica::NAO_SUPORTADA)), false),
            Estado::Verificando => (vazio(), true),
            Estado::Limpo => (vazio().child(nota(logica::LIMPO)), true),
            Estado::Lista => (self.lista(cx), true),
        };
        div()
            .id("saude")
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .font_family(tema::FONTE)
            .text_color(cor::text_primary())
            .child(self.cabecalho(cx))
            .child(area)
            .children(self.observacoes().filter(|_| com_observacoes))
    }
}

#[cfg(test)]
mod testes;
