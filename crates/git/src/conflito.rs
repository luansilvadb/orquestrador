//! Aba de conflito de merge: escolha por trecho
//! (marcadores normais e diff3), restauração de um lado, aceite de remoção e o texto final editável. O rascunho é a fonte:
//! os trechos são lidos do texto dele a cada render, e a edição à mão vale junto com as escolhas.
use crate::comum::{self, botao, texto};
use crate::conflito_texto::{contar_blocos, ler_conflito, montar_conflito, tem_marcadores, Escolha};
use crate::fonte::{Conflict, Fonte};
use crate::guarda::GuardaGit;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{Editor, InputEvent};
use gpui_kit::component::{Sizable as _, WindowExt as _};
use orquestrador_editor::armazem::Buffer;
use orquestrador_editor::documento::{self, ComTemaDoEditor, Documento};
use orquestrador_editor::minimapa::Minimapa;
use orquestrador_editor::BarraDoEditor;
use gpui_kit::{
    actions, div, prelude::*, px, App, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, ScrollHandle,
    Subscription, Task, Window,
};
use gpui_kit::TestSupportExt as _;
use orquestrador_ui::barra;
use orquestrador_ui::tema::{self, cor};

actions!(visao_conflito, [Salvar]);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-s", Salvar, Some("VisaoConflito"))]);
}

/// O rascunho de um conflito: o texto carregado (`origem`), o atual e a revisão da pasta que a tela leu. A bancada pode
/// guardá-lo (recuperação) e devolvê-lo com [`VisaoConflito::restaurar`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RascunhoConflito {
    pub caminho: String,
    pub origem: String,
    pub texto: String,
    pub revisao: String,
}

impl RascunhoConflito {
    pub fn sujo(&self) -> bool {
        self.texto != self.origem
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventoConflito {
    /// O rascunho mudou (para a aba mostrar sujo e a recuperação guardar).
    Rascunho(RascunhoConflito),
    /// Gravou ou resolveu: a lateral relê o status.
    AtualizarGit,
    /// Resolvido ou removido: a aba fecha.
    Fechar,
}

pub struct VisaoConflito {
    fonte: Fonte,
    guarda: GuardaGit,
    caminho: String,
    conflito: Option<Conflict>,
    rascunho: Option<RascunhoConflito>,
    erro: String,
    ocupado: bool,
    marcando: bool,
    travado: bool,
    arquivo_sujo: bool,
    documento: Documento,
    /// A barra de rolagem do editor, desenhada por cima do minimapa.
    barra: BarraDoEditor,
    foco: FocusHandle,
    rolagem_trechos: ScrollHandle,
    _editor: Subscription,
    _tarefas: Vec<Task<()>>,
}

impl EventEmitter<EventoConflito> for VisaoConflito {}

impl Focusable for VisaoConflito {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl VisaoConflito {
    /// `rascunho` vem da recuperação (ou `None`): com ele, a leitura só confere a revisão.
    pub fn new(
        fonte: Fonte,
        guarda: GuardaGit,
        caminho: String,
        rascunho: Option<RascunhoConflito>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // O texto final no editor do app, com a mesma configuração do de arquivo (realce, calha, quebra, guias).
        let documento = Documento::novo(Buffer::do_disco(&format!("conflito:{caminho}"), &caminho, String::new(), false, false), window, cx);
        let sub = cx.subscribe(&documento.editor, |this: &mut Self, editor, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let texto = editor.read(cx).text().to_string();
                if let Some(r) = this.rascunho.as_mut() {
                    if r.texto != texto {
                        r.texto = texto;
                        cx.emit(EventoConflito::Rascunho(r.clone()));
                        cx.notify();
                    }
                }
            }
        });
        let barra = BarraDoEditor::default();
        documento.editor.update(cx, |e, _| barra.instalar(e));
        let mut v = VisaoConflito {
            fonte,
            guarda,
            caminho,
            conflito: None,
            rascunho,
            erro: String::new(),
            ocupado: false,
            marcando: false,
            travado: false,
            arquivo_sujo: false,
            documento,
            barra,
            foco: cx.focus_handle(),
            rolagem_trechos: ScrollHandle::new(),
            _editor: sub,
            _tarefas: Vec::new(),
        };
        if let Some(r) = v.rascunho.clone() {
            v.por_texto(&r.texto, window, cx);
        }
        v.carregar(false, window, cx);
        v
    }

    pub fn caminho(&self) -> &str {
        &self.caminho
    }

    pub fn rascunho(&self) -> Option<&RascunhoConflito> {
        self.rascunho.as_ref()
    }

    /// A pasta mudou desde o rascunho (a revisão lida não é a dele).
    pub fn velho(&self) -> bool {
        matches!((&self.conflito, &self.rascunho), (Some(c), Some(r)) if r.revisao != c.revision)
    }

    /// A revisão do conflito como a tela leu por último.
    pub fn revisao_lida(&self) -> Option<String> {
        self.conflito.as_ref().map(|c| c.revision.clone())
    }

    pub fn definir_travado(&mut self, travado: bool, cx: &mut Context<Self>) {
        self.travado = travado;
        self.aplicar_somente_leitura(cx);
        cx.notify();
    }

    /// O arquivo também está aberto no editor com alterações: gravar a resolução fica bloqueado.
    pub fn definir_arquivo_sujo(&mut self, sujo: bool, cx: &mut Context<Self>) {
        self.arquivo_sujo = sujo;
        cx.notify();
    }

    /// A aba voltou a ser a atual: relê a pasta (a revisão do rascunho pode ter ficado velha).
    pub fn mostrar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.carregar(false, window, cx);
    }

    /// Executores vivos ou uma gravação em andamento: nada mexe no rascunho nem na pasta.
    fn bloqueado(&self) -> bool {
        self.travado || self.ocupado
    }

    /// Guarda uma tarefa viva e solta as que já terminaram.
    fn guardar(&mut self, tarefa: Task<()>) {
        self._tarefas.retain(|t| !t.is_ready());
        self._tarefas.push(tarefa);
    }

    fn aplicar_somente_leitura(&mut self, cx: &mut Context<Self>) {
        let ro = self.travado || self.marcando;
        self.documento.editor.update(cx, |e, cx| e.set_readonly(ro, cx));
    }

    fn por_texto(&mut self, texto: &str, window: &mut Window, cx: &mut Context<Self>) {
        let texto = texto.to_string();
        self.documento.editor.update(cx, |e, cx| {
            if e.value().as_ref() != texto {
                e.set_value(texto, window, cx);
            }
        });
    }

    fn trocar_rascunho(&mut self, r: RascunhoConflito, window: &mut Window, cx: &mut Context<Self>) {
        self.por_texto(&r.texto, window, cx);
        self.rascunho = Some(r.clone());
        cx.emit(EventoConflito::Rascunho(r));
        cx.notify();
    }

    /// `reset` troca o rascunho pelo texto atual da pasta (só depois da confirmação).
    pub fn carregar(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let fonte = self.fonte.clone();
        let caminho = self.caminho.clone();
        let tarefa = cx.background_spawn(async move { fonte.conflict(&caminho) });
        self.guardar(cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Err(e) => this.erro = e,
                    Ok(c) => {
                        this.erro.clear();
                        if reset || this.rascunho.is_none() {
                            let texto = c.worktree.clone().unwrap_or_default();
                            let r = RascunhoConflito {
                                caminho: this.caminho.clone(),
                                origem: texto.clone(),
                                texto,
                                revisao: c.revision.clone(),
                            };
                            this.trocar_rascunho(r, window, cx);
                        }
                        this.conflito = Some(c);
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Escolhe o lado de um trecho do rascunho atual; os demais ficam com marcadores.
    pub fn escolher(&mut self, indice: usize, escolha: Escolha, window: &mut Window, cx: &mut Context<Self>) {
        if self.bloqueado() {
            return;
        }
        let Some(r) = self.rascunho.clone() else { return };
        let (pecas, malformado) = ler_conflito(&r.texto);
        if malformado || self.conflito.is_none() {
            return;
        }
        let escolhas: Vec<Escolha> =
            (0..contar_blocos(&pecas)).map(|i| if i == indice { escolha } else { Escolha::Pendente }).collect();
        self.trocar_rascunho(RascunhoConflito { texto: montar_conflito(&pecas, &escolhas), ..r }, window, cx);
    }

    /// Restaura a versão de um lado no rascunho. Não grava.
    pub fn restaurar_lado(&mut self, texto: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.bloqueado() {
            return;
        }
        if let Some(r) = &self.rascunho {
            let novo = RascunhoConflito { caminho: r.caminho.clone(), origem: r.origem.clone(), texto, revisao: r.revisao.clone() };
            self.trocar_rascunho(novo, window, cx);
        }
    }

    /// Grava a resolução; `marcar` tira do conflito (sem marcadores no texto).
    pub fn salvar(&mut self, marcar: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.rascunho else { return };
        if self.bloqueado() || (!r.sujo() && !marcar) {
            return;
        }
        if marcar && tem_marcadores(&r.texto) {
            comum::falha("Ainda há marcadores de conflito no texto. Remova-os antes de marcar como resolvido.", cx);
            return;
        }
        if self.arquivo_sujo {
            comum::falha("Salve ou descarte a edição aberta deste arquivo antes de gravar a resolução.", cx);
            return;
        }
        let Some(vez) = self.guarda.entrar(window, cx) else { return };
        // Uma cópia do texto vai para a gravação; a outra vira a base do rascunho quando ela volta.
        let (texto, enviado, revisao) = (r.texto.clone(), r.texto.clone(), r.revisao.clone());
        self.ocupado = true;
        self.marcando = marcar;
        self.aplicar_somente_leitura(cx);
        cx.notify();
        let fonte = self.fonte.clone();
        let caminho = self.caminho.clone();
        let tarefa = cx.background_spawn(async move {
            fonte.write_resolution(&caminho, &texto, &revisao, marcar)?;
            if marcar {
                Ok(None)
            } else {
                fonte.conflict(&caminho).map(Some)
            }
        });
        self.guardar(cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update_in(cx, |this, _, cx| {
                drop(vez);
                this.ocupado = false;
                this.marcando = false;
                this.aplicar_somente_leitura(cx);
                match r {
                    Err(e) => comum::falha(e, cx),
                    Ok(None) => {
                        cx.emit(EventoConflito::AtualizarGit);
                        cx.emit(EventoConflito::Fechar);
                    }
                    // Quem digitou durante a gravação continua com o texto: só a base e a revisão trocam.
                    Ok(Some(fresco)) => {
                        if let Some(atual) = this.rascunho.clone() {
                            let novo = RascunhoConflito { origem: enviado, revisao: fresco.revision.clone(), ..atual };
                            this.rascunho = Some(novo.clone());
                            cx.emit(EventoConflito::Rascunho(novo));
                        }
                        this.conflito = Some(fresco);
                        cx.emit(EventoConflito::AtualizarGit);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub fn aceitar_remocao(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bloqueado() {
            return;
        }
        let Some(c) = &self.conflito else { return };
        let revisao = c.revision.clone();
        let caminho = self.caminho.clone();
        let this = cx.entity();
        let corpo = format!("O arquivo {caminho} sai do projeto, conforme o lado que o apagou.");
        window.open_alert_dialog(cx, move |alerta, _, _| {
            let (this, revisao) = (this.clone(), revisao.clone());
            alerta
                .title("Aceitar a remoção do arquivo?")
                .description(corpo.clone())
                .ok_text("Aceitar remoção")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancelar")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let revisao = revisao.clone();
                    this.update(cx, |this, cx| this.remover_confirmado(revisao, window, cx));
                    true
                })
        });
    }

    /// Aceita a remoção depois da confirmação, com a revisão de quando a tela leu; pasta mudada é recusada pelo Git.
    pub fn remover_confirmado(&mut self, revisao: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.bloqueado() {
            return;
        }
        let Some(vez) = self.guarda.entrar(window, cx) else { return };
        self.ocupado = true;
        let fonte = self.fonte.clone();
        let caminho = self.caminho.clone();
        let tarefa = cx.background_spawn(async move { fonte.accept_deletion(&caminho, &revisao) });
        self.guardar(cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update_in(cx, |this, _, cx| {
                drop(vez);
                this.ocupado = false;
                match r {
                    Err(e) => comum::falha(e, cx),
                    Ok(()) => {
                        cx.emit(EventoConflito::AtualizarGit);
                        cx.emit(EventoConflito::Fechar);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn atualizar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.velho() {
            self.carregar(false, window, cx);
            return;
        }
        let this = cx.entity();
        window.open_alert_dialog(cx, move |alerta, _, _| {
            let this = this.clone();
            alerta
                .title("Recarregar do Git?")
                .description("O rascunho deste conflito será trocado pelo texto atual da pasta. As escolhas feitas aqui se perdem.")
                .ok_text("Recarregar")
                .cancel_text("Cancelar")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| this.carregar(true, window, cx));
                    true
                })
        });
    }
}

fn faixa() -> gpui_kit::Div {
    div().flex().flex_none().border_b_1().border_color(cor::hairline()).px(px(12.))
}

/// As partes de cima da aba; o `render` diz quais aparecem.
impl VisaoConflito {
    /// O caminho, os avisos do rascunho e os botões.
    fn topo(&self, pode_salvar: bool, pode_marcar: bool, cx: &mut Context<Self>) -> gpui_kit::Div {
        faixa()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .py(px(4.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(tema::FONTE_MONO)
                    .text_size(tema::TEXTO_LABEL)
                    .text_color(cor::text_tertiary())
                    .child(self.caminho.clone()),
            )
            .child(texto("conflito", cor::text_tertiary()))
            .when(self.velho(), |d| d.child(texto("A pasta mudou desde o seu rascunho.", cor::signal_error())))
            .when(!self.erro.is_empty(), |d| d.child(texto(self.erro.clone(), cor::signal_error())))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        botao("atualizar", if self.velho() { "Recarregar do Git" } else { "Atualizar" }, !self.ocupado)
                            .on_click(cx.listener(|this, _, w, cx| this.atualizar(w, cx))),
                    )
                    .child(botao("salvar", "Salvar", pode_salvar).on_click(cx.listener(move |this, _, w, cx| {
                        if pode_salvar {
                            this.salvar(false, w, cx)
                        }
                    })))
                    .child(botao("marcar", "Marcar como resolvido", pode_marcar).on_click(cx.listener(move |this, _, w, cx| {
                        if pode_marcar {
                            this.salvar(true, w, cx)
                        }
                    }))),
            )
    }

    /// As faixas entre o topo e o texto: o que impede ou orienta a resolução, e os `n` trechos a escolher.
    fn situacao(&self, c: &Conflict, malformado: bool, n: usize, cx: &mut Context<Self>) -> Vec<gpui_kit::Div> {
        let remocao = c.ours.is_none() || c.theirs.is_none();
        let ausente = c.worktree.is_none();
        let mut faixas = Vec::new();
        if self.arquivo_sujo {
            faixas.push(faixa().items_center().h(px(28.)).child(texto(
                "Este arquivo também está aberto no editor com alterações. Salve ou descarte antes de gravar a resolução.",
                cor::signal_error(),
            )));
        }
        if ausente {
            faixas.push(self.restauro(c, cx));
        } else if remocao {
            faixas.push(faixa().items_center().py(px(4.)).child(texto(
                "Um lado apagou o arquivo. Marcar como resolvido mantém o arquivo como está.",
                cor::text_tertiary(),
            )));
        }
        if remocao {
            faixas.push(
                faixa().items_center().py(px(4.)).child(
                    botao("aceitar-remocao", "Aceitar a remoção", !self.bloqueado())
                        .text_color(cor::signal_error())
                        .on_click(cx.listener(|this, _, w, cx| this.aceitar_remocao(w, cx))),
                ),
            );
        }
        if !ausente && malformado {
            faixas.push(faixa().py(px(6.)).child(texto(
                "Marcadores de conflito incompletos: edite o texto final à mão.",
                cor::text_tertiary(),
            )));
        } else if !ausente && n > 0 {
            faixas.push(self.trechos(n, cx));
        }
        faixas
    }

    /// O arquivo não existe na pasta: os botões que trazem de volta a versão de um lado.
    fn restauro(&self, c: &Conflict, cx: &mut Context<Self>) -> gpui_kit::Div {
        let bloq = self.bloqueado();
        let frase = if c.ours.is_none() || c.theirs.is_none() {
            "Um lado apagou o arquivo: aceite a remoção ou restaure a versão de um lado."
        } else {
            "Restaure a versão de um lado para editar e salvar."
        };
        faixa()
            .flex_col()
            .gap(px(6.))
            .py(px(6.))
            .child(texto(format!("O arquivo não existe na pasta. {frase}"), cor::text_tertiary()))
            .child(div().flex().flex_wrap().gap(px(6.)).children(
                [
                    ("restaurar-atual", "Restaurar versão atual", c.ours.clone()),
                    ("restaurar-recebida", "Restaurar versão recebida", c.theirs.clone()),
                ]
                .into_iter()
                .filter_map(|(id, rotulo, lado)| {
                    let t = lado?;
                    let restaurar = cx.listener(move |this: &mut Self, _, w, cx| this.restaurar_lado(t.clone(), w, cx));
                    Some(botao(id, rotulo, !bloq).on_click(restaurar).test_support())
                }),
            ))
    }

    /// Os `n` trechos com conflito, cada um com as três escolhas.
    fn trechos(&self, n: usize, cx: &mut Context<Self>) -> gpui_kit::Div {
        let bloq = self.bloqueado();
        let mut lista = div()
            .id("trechos")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .p(px(8.))
            .max_h(px(160.))
            .overflow_y_scroll()
            .track_scroll(&self.rolagem_trechos)
            .border_b_1()
            .border_color(cor::hairline())
            .child(texto(
                format!("{} no texto atual:", if n == 1 { "1 trecho com conflito".to_string() } else { format!("{n} trechos com conflito") }),
                cor::text_tertiary(),
            ));
        for i in 0..n {
            let mut linha = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().min_w_0().text_size(tema::TEXTO_LABEL).child(format!("Trecho {}", i + 1)));
            for e in [Escolha::Atual, Escolha::Recebida, Escolha::Ambas] {
                linha = linha.child(
                    botao(("escolha", i * 3 + e as usize), e.rotulo(), !bloq)
                        .on_click(cx.listener(move |this, _, w, cx| this.escolher(i, e, w, cx))),
                );
            }
            lista = lista.child(linha);
        }
        div().relative().flex().flex_col().flex_none().child(lista).child(barra::lista_vertical(&self.rolagem_trechos))
    }
}

impl Render for VisaoConflito {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let raiz = div()
            .key_context("VisaoConflito")
            .track_focus(&self.foco)
            .on_action(cx.listener(|this, _: &Salvar, w, cx| this.salvar(false, w, cx)))
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(cor::pitch_black())
            .text_color(cor::text_primary())
            .font_family(tema::FONTE);
        let (Some(c), Some(r)) = (&self.conflito, &self.rascunho) else {
            return raiz.child(if !self.erro.is_empty() {
                comum::aviso_da_aba(self.erro.clone(), true)
            } else {
                comum::aviso_da_aba("Lendo o conflito…", false)
            });
        };
        if c.binary {
            return raiz.child(comum::aviso_da_aba(
                "Conflito em arquivo binário: escolha um lado pelo Git; não há texto para resolver aqui.",
                false,
            ));
        }
        let (pecas, malformado) = ler_conflito(&r.texto);
        let n = contar_blocos(&pecas);
        let marcadores = tem_marcadores(&r.texto);
        let bloq = self.bloqueado();
        let pode_marcar = !malformado && !marcadores && !bloq && !self.arquivo_sujo;
        let pode_salvar = r.sujo() && !bloq && !self.arquivo_sujo;
        raiz.child(self.topo(pode_salvar, pode_marcar, cx)).children(self.situacao(c, malformado, n, cx)).child(
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .bg(documento::cor::fundo())
                .child(
                    div().flex_1().min_w_0().h_full().child(ComTemaDoEditor(Some(
                        // Sem o recuo vertical do Kit: a primeira linha encosta no topo.
                        Editor::new(&self.documento.editor)
                            .appearance(false)
                            .bordered(false)
                            .xsmall()
                            .h_full()
                            .font_family(documento::FONTE_EDITOR)
                            .text_size(documento::TAMANHO_EDITOR)
                            .line_height(documento::LINHA_EDITOR)
                            .into_any_element(),
                    ))),
                )
                .child(Minimapa::new(self.documento.editor.clone()))
                // Por último: o polegador passa por cima do minimapa.
                .child(self.barra.camada(("barra-conflito", self.documento.editor.entity_id()))),
        )
    }
}
