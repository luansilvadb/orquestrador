//! Confirmação de fechamento da janela e do projeto (o `Modal` de `closeAsk` no App.tsx): alterações não salvas
//! (salvar, descartar ou cancelar) e terminais trabalhando (encerrar ou cancelar).
use crate::bancada::Bancada;
use crate::tema::{self, cor};
use gpui_kit::{
    anchored, deferred, div, point, prelude::*, px, rgba, App, Context, Entity, FocusHandle, KeyDownEvent, MouseButton,
    Window,
};
use gpui_kit::TestSupportExt;
use orquestrador_core::core::projects::ProjectSnapshot;
use orquestrador_editor::AreaEditor;
use orquestrador_ui::avisos::{self, Aviso};
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
pub enum Escopo {
    Janela,
    Projeto(String),
}

pub struct Fechamento {
    pub escopo: Escopo,
    /// Arquivos não salvos; os de outro projeto levam "pasta: " na frente.
    pub arquivos: Vec<String>,
    /// Há terminais em execução (janela) ou trabalho no projeto.
    pub terminais: bool,
    pub trabalho: Option<ProjectSnapshot>,
    /// Gravações de editores em curso no "Salvar" e se todas deram certo.
    aguardando: usize,
    tudo_salvo: bool,
    pub foco: FocusHandle,
    /// Botão com o foco, na ordem do rodapé; nasce no Cancelar.
    pub focado: Resposta,
    /// Houve Tab no diálogo: só então o anel aparece, como o `:focus-visible`.
    pub teclado: bool,
}

impl Fechamento {
    /// O "Salvar" em curso: há gravação de editor por terminar.
    pub fn salvando(&self) -> bool {
        self.aguardando > 0
    }

    /// Os botões do rodapé, na ordem em que aparecem.
    fn rodape(&self) -> &'static [Resposta] {
        if self.arquivos.is_empty() {
            &[Resposta::Cancelar, Resposta::Fechar]
        } else {
            &[Resposta::Cancelar, Resposta::Descartar, Resposta::Salvar]
        }
    }

    /// Os botões do rodapé, na ordem do Tab; os desativados (salvando) ficam fora, como no navegador.
    pub fn botoes(&self) -> Vec<Resposta> {
        self.rodape().iter().copied().filter(|b| !self.salvando() || *b == Resposta::Salvar).collect()
    }

    /// O que o botão de `r` diz neste fechamento.
    pub(crate) fn rotulo(&self, r: Resposta) -> &'static str {
        match r {
            Resposta::Cancelar => "Cancelar",
            Resposta::Descartar if self.terminais => "Descartar e encerrar todos",
            Resposta::Descartar => "Descartar",
            Resposta::Salvar if self.salvando() => "Salvando…",
            Resposta::Salvar if self.terminais => "Salvar e encerrar todos",
            Resposta::Salvar => "Salvar",
            Resposta::Fechar if self.trabalho.is_some() => "Fechar projeto e encerrar",
            Resposta::Fechar => "Fechar e encerrar todos",
        }
    }

    /// O título e os parágrafos do diálogo. Havendo o que salvar, é disso que ele fala.
    pub(crate) fn textos(&self) -> (&'static str, Vec<String>) {
        let lista = match &self.arquivos[..] {
            [] => {
                return match &self.trabalho {
                    Some(t) => ("Fechar o projeto?", vec![texto_do_trabalho(t)]),
                    None => ("Fechar o Orquestrador?", vec![
                        "Todos os terminais serão encerrados, inclusive os shells. O trabalho dos executores para no meio.".into(),
                    ]),
                }
            }
            [um] => format!("em {um}"),
            varios => format!("em {} arquivos: {}", varios.len(), varios.join(", ")),
        };
        let mut paragrafos = vec![
            format!("Há alterações não salvas {lista}."),
            "Salvar grava os arquivos. Descartar joga a edição fora.".into(),
        ];
        if self.terminais {
            paragrafos.push(
                "Encerrar fecha os terminais em execução, inclusive os shells: o trabalho dos executores para no meio.".into(),
            );
        }
        ("Fechar com alterações não salvas?", paragrafos)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resposta {
    Cancelar,
    Descartar,
    Salvar,
    Fechar,
}

impl Resposta {
    /// O id e o estilo do botão.
    fn botao(self) -> (&'static str, Tom) {
        match self {
            Resposta::Cancelar => ("fechar-cancelar", Tom::Padrao),
            Resposta::Descartar => ("fechar-descartar", Tom::Perigo),
            Resposta::Salvar => ("fechar-salvar", Tom::Preenchido),
            Resposta::Fechar => ("fechar-encerrar", Tom::Perigo),
        }
    }
}

/// O estilo de um botão do rodapé.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tom {
    Padrao,
    /// Perigo suave: borda e texto vermelhos.
    Perigo,
    Preenchido,
}

/// O parágrafo do diálogo quando o projeto tem trabalho e nada a salvar.
pub(crate) fn texto_do_trabalho(t: &ProjectSnapshot) -> String {
    let mut s = String::new();
    if t.orchestrator_open {
        s.push_str("O orquestrador aberto será encerrado. ");
    }
    if t.executors_running > 0 {
        let _ = write!(s, "{} executores em execução serão encerrados. ", t.executors_running);
    }
    if t.executors_queued > 0 {
        let _ = write!(s, "{} executores na fila não vão começar. ", t.executors_queued);
    }
    if t.executors_running > 0 || t.executors_queued > 0 {
        s.push_str("O trabalho deles fica guardado, e o orquestrador continua dali quando você reabrir. ");
    }
    s.push_str("Os shells deste projeto também serão fechados.");
    s
}

fn tem_trabalho(s: &ProjectSnapshot) -> bool {
    s.orchestrator_open || s.executors_running > 0 || s.executors_queued > 0
}

impl Bancada {
    /// Os editores que o fechamento considera, com o prefixo dos arquivos.
    fn editores(&self, escopo: &Escopo) -> Vec<(Entity<AreaEditor>, String)> {
        match escopo {
            Escopo::Projeto(id) => self.telas.get(id).map(|t| (t.editor.clone(), String::new())).into_iter().collect(),
            Escopo::Janela => {
                let mut v: Vec<(Entity<AreaEditor>, String)> = self.solto.iter().map(|e| (e.clone(), String::new())).collect();
                for a in &self.abas {
                    if let Some(t) = self.telas.get(&a.id) {
                        let prefixo = if self.ativa.as_deref() == Some(a.id.as_str()) {
                            String::new()
                        } else {
                            format!("{}: ", crate::backend::nome_da_pasta(&a.caminho))
                        };
                        v.push((t.editor.clone(), prefixo));
                    }
                }
                v
            }
        }
    }

    fn nao_salvos(&self, escopo: &Escopo, cx: &App) -> Vec<String> {
        self.editores(escopo)
            .into_iter()
            .flat_map(|(e, p)| e.read(cx).nao_salvos().into_iter().map(move |c| format!("{p}{c}")))
            .collect()
    }

    fn gravar_recuperacoes(&self, escopo: &Escopo, cx: &mut Context<Self>) {
        for (e, _) in self.editores(escopo) {
            e.update(cx, |e, cx| e.gravar_recuperacao(cx));
        }
    }

    pub(crate) fn perguntar(&mut self, escopo: Escopo, arquivos: Vec<String>, terminais: bool, trabalho: Option<ProjectSnapshot>, window: &mut Window, cx: &mut Context<Self>) {
        let foco = cx.focus_handle();
        window.focus(&foco, cx);
        self.fechamento = Some(Fechamento {
            escopo,
            arquivos,
            terminais,
            trabalho,
            aguardando: 0,
            tudo_salvo: true,
            foco,
            focado: Resposta::Cancelar,
            teclado: false,
        });
        cx.notify();
    }

    pub(crate) fn pedir_fechar_projeto(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let escopo = Escopo::Projeto(id.to_string());
        let trabalho = self.backend.projetos.snapshot(id).ok().filter(tem_trabalho);
        let ocupado = trabalho.is_some();
        let arquivos = self.nao_salvos(&escopo, cx);
        if !arquivos.is_empty() || ocupado {
            self.perguntar(escopo, arquivos, ocupado, trabalho, window, cx);
        } else {
            self.fechar_confirmado(id, cx);
        }
    }

    /// `on_window_should_close`: `true` libera; senão abre a pergunta e o fluxo fecha a janela depois.
    pub fn pode_fechar_janela(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.janela_liberada {
            return true;
        }
        if self.fechamento.is_some() {
            return false;
        }
        let escopo = Escopo::Janela;
        let arquivos = self.nao_salvos(&escopo, cx);
        let rodando = self.backend.projetos.has_running();
        if arquivos.is_empty() && !rodando {
            self.gravar_recuperacoes(&escopo, cx);
            self.janela_liberada = true;
            return true;
        }
        self.perguntar(escopo, arquivos, rodando, None, window, cx);
        false
    }

    pub fn responder_fechamento(&mut self, r: Resposta, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.fechamento.as_mut() else { return };
        // Com o salvar em curso, nenhuma resposta vale: quem fecha o diálogo é o fluxo.
        if f.salvando() {
            return;
        }
        let escopo = f.escopo.clone();
        match r {
            Resposta::Cancelar => {
                self.fechamento = None;
                window.focus(&self.foco.clone(), cx);
            }
            Resposta::Descartar => {
                for (e, _) in self.editores(&escopo) {
                    e.update(cx, |e, cx| e.descartar_tudo(window, cx));
                }
                self.concluir_fechamento(escopo, window, cx);
            }
            Resposta::Fechar => self.concluir_fechamento(escopo, window, cx),
            Resposta::Salvar => {
                let editores = self.editores(&escopo);
                let f = self.fechamento.as_mut().expect("fechamento");
                f.aguardando = editores.len();
                f.tudo_salvo = true;
                if editores.is_empty() {
                    self.salvo_um(true, window, cx);
                }
                let eu = cx.weak_entity();
                for (e, _) in editores {
                    let eu = eu.clone();
                    e.update(cx, |e, cx| {
                        e.salvar_tudo(window, cx, move |_, ok, window, cx| {
                            let eu = eu.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = eu.update(cx, |b, cx| b.salvo_um(ok, window, cx));
                            });
                        })
                    });
                }
            }
        }
        cx.notify();
    }

    fn salvo_um(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.fechamento.as_mut() else { return };
        f.aguardando = f.aguardando.saturating_sub(1);
        f.tudo_salvo &= ok;
        if f.aguardando > 0 {
            return;
        }
        let escopo = f.escopo.clone();
        let tudo = f.tudo_salvo;
        let restam = self.nao_salvos(&escopo, cx);
        if tudo && restam.is_empty() {
            self.concluir_fechamento(escopo, window, cx);
            return;
        }
        avisos::mostrar(Aviso::erro("Não foi possível salvar tudo. Nada foi fechado.", 7000), cx);
        if restam.is_empty() {
            self.fechamento = None;
        } else {
            self.fechamento.as_mut().expect("fechamento").arquivos = restam;
        }
        cx.notify();
    }

    fn concluir_fechamento(&mut self, escopo: Escopo, window: &mut Window, cx: &mut Context<Self>) {
        self.fechamento = None;
        match escopo {
            // A recuperação do projeto é gravada pelo `fechar_confirmado`.
            Escopo::Projeto(id) => {
                self.fechar_confirmado(&id, cx);
                window.focus(&self.foco.clone(), cx);
            }
            Escopo::Janela => {
                self.gravar_recuperacoes(&escopo, cx);
                self.janela_liberada = true;
                window.remove_window();
            }
        }
        cx.notify();
    }

    /// O foco fica preso no diálogo (o focus trap do Modal do antd): Tab e Shift+Tab dão a volta nos botões.
    pub(crate) fn mover_foco_fechamento(&mut self, adiante: bool, cx: &mut Context<Self>) {
        let Some(f) = self.fechamento.as_mut() else { return };
        let botoes = f.botoes();
        let n = botoes.len();
        if n == 0 {
            return;
        }
        let prox = match (botoes.iter().position(|b| *b == f.focado), adiante) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        f.focado = botoes[prox];
        f.teclado = true;
        cx.notify();
    }

    fn tecla_fechamento(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.fechamento.as_ref() else { return };
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.responder_fechamento(Resposta::Cancelar, window, cx);
            }
            "tab" if !k.modifiers.control && !k.modifiers.alt => {
                cx.stop_propagation();
                self.mover_foco_fechamento(!k.modifiers.shift, cx);
            }
            // Enter e espaço acionam o botão focado; o Salvar em andamento (loading) não responde (`responder_fechamento`).
            "enter" | "space" => {
                cx.stop_propagation();
                let b = f.focado;
                if f.botoes().contains(&b) {
                    self.responder_fechamento(b, window, cx);
                }
            }
            _ => {}
        }
    }

    /// O diálogo, por cima de tudo, com a máscara escura (clique nela cancela).
    pub(crate) fn dialogo_fechamento(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let f = self.fechamento.as_ref()?;
        let (titulo, paragrafos) = f.textos();
        let corpo = div().flex().flex_col().gap(px(8.)).pt(px(6.)).children(paragrafos.into_iter().enumerate().map(|(i, t)| {
            orquestrador_ui::widgets::texto_pretty(("fechar-paragrafo", i + 1), t, tema::TEXTO_BODY, window, cx)
                .line_height(px(22.4))
                .text_color(cor::text_secondary())
        }));
        let salvando = f.salvando();
        let anel = f.teclado.then_some(f.focado);
        let botao = |resposta: Resposta| {
            let (id, tipo) = resposta.botao();
            let preenchido = tipo == Tom::Preenchido;
            let borda = if preenchido { 0. } else { 1. };
            div()
                .relative()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .h(tema::CAMPO)
                .px(px(12.))
                .rounded(tema::RAIO_SM)
                .text_size(tema::TEXTO_BODY)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .when(tipo == Tom::Padrao, |d| {
                    d.bg(cor::pitch_black())
                        .border_1()
                        .border_color(cor::hairline())
                        .text_color(cor::text_primary())
                        .hover(|s| s.border_color(cor::borda_botao_hover()))
                })
                .when(tipo == Tom::Perigo, |d| {
                    d.bg(cor::pitch_black())
                        .border_1()
                        .border_color(cor::signal_error())
                        .text_color(cor::signal_error())
                        .hover(|s| s.bg(cor::signal_error().opacity(0.1)))
                })
                .when(preenchido, |d| d.bg(cor::fill_hover()).text_color(cor::text_primary()).hover(|s| s.bg(rgba(0xffffff26))))
                .when(salvando && !preenchido, |d| d.opacity(0.4))
                .when(!(salvando && !preenchido), |d| d.cursor_pointer())
                // O anel de foco do antd: contorno de 2 px afastado 2 px da borda, fora do layout.
                .when(anel == Some(resposta), |d| {
                    let fora = px(-(4. + borda));
                    d.child(
                        div()
                            .id("fechar-anel")
                            .absolute()
                            .top(fora)
                            .left(fora)
                            .right(fora)
                            .bottom(fora)
                            .rounded(tema::RAIO_SM + px(4.))
                            .border_2()
                            .border_color(gpui_kit::rgb(0x59a2e9))
                            .test_support(),
                    )
                })
                .child(f.rotulo(resposta))
                .test_support()
                .on_click(cx.listener(move |this, _, w, cx| this.responder_fechamento(resposta, w, cx)))
        };
        let rodape = div().flex().flex_wrap().justify_end().gap(px(8.)).pt(px(24.)).children(f.rodape().iter().map(|&r| botao(r)));
        let caixa = div()
            .id("fechar-confirmacao")
            .track_focus(&f.foco)
            .on_key_down(cx.listener(Self::tecla_fechamento))
            // O Tab global (árvore) chega como ação antes do `on_key_down`.
            .on_action(cx.listener(|this, _: &orquestrador_arvore::FocarProximo, _, cx| this.mover_foco_fechamento(true, cx)))
            .on_action(cx.listener(|this, _: &orquestrador_arvore::FocarAnterior, _, cx| this.mover_foco_fechamento(false, cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .occlude()
            .w(px(420.))
            .p(px(20.))
            .rounded(tema::RAIO_MD)
            .border_1()
            .border_color(cor::hairline())
            .bg(cor::raised_black())
            .shadow_lg()
            .text_color(cor::text_primary())
            .child(div().text_size(tema::TEXTO_TITLE).font_weight(gpui_kit::FontWeight::SEMIBOLD).line_height(px(22.4)).child(titulo))
            .child(corpo)
            .child(rodape)
            .test_support();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    orquestrador_ui::widgets::mascara("fechar-mascara", window)
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.responder_fechamento(Resposta::Cancelar, w, cx)),
                        )
                        .child(caixa),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
