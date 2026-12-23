//! Comparador do editor central: o arquivo inteiro no
//! comparador próprio (`crate::comparador`), lado a lado por padrão ou unificado, com o realce do editor e diferença
//! por palavra. No diff do índice, as ações por bloco (preparar, tirar do preparo, descartar) e descartar o arquivo; no
//! commit, só leitura.
use crate::comparador::{limitar_pct, Comparador, Corpo, Realce, RolagemComparador, COLUNA_REGUA, LARGURA_REGUA};
use crate::comparar::{self, BlocoPatch, TipoUnidade};
use crate::comum::{self, acao, botao, Alvo};
use crate::fonte::{Diff, Fonte, HunkRef, ReviewDiff};
use crate::guarda::GuardaGit;
use gpui_kit::TestSupportExt as _;
use orquestrador_core::ide::git::hash_curto;
use orquestrador_ui::sondagem::Sondagem;
use gpui_kit::base::ScrollbarMode;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    actions, canvas, div, prelude::*, px, rgb, App, Context, CursorStyle, DispatchPhase, Div, EventEmitter, FocusHandle,
    Focusable, HitboxBehavior, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ScrollHandle,
    SharedString, Stateful, Task, Window,
};
use orquestrador_ui::barra;
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::TooltipTexto as _;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

actions!(visao_diff, [ProximaMudanca, MudancaAnterior, Copiar, RolarAcima, RolarAbaixo, PaginaAcima, PaginaAbaixo, Inicio, Fim]);

/// Atalhos F8 e Shift+F8 (vale em toda a aba), a cópia da seleção e a rolagem pelo teclado.
pub(crate) fn init(cx: &mut App) {
    let c = Some("VisaoDiff");
    cx.bind_keys([
        KeyBinding::new("f8", ProximaMudanca, c),
        KeyBinding::new("shift-f8", MudancaAnterior, c),
        KeyBinding::new("ctrl-c", Copiar, c),
        KeyBinding::new("ctrl-insert", Copiar, c),
        KeyBinding::new("up", RolarAcima, c),
        KeyBinding::new("down", RolarAbaixo, c),
        KeyBinding::new("pageup", PaginaAcima, c),
        KeyBinding::new("pagedown", PaginaAbaixo, c),
        KeyBinding::new("home", Inicio, c),
        KeyBinding::new("end", Fim, c),
        KeyBinding::new("ctrl-home", Inicio, c),
        KeyBinding::new("ctrl-end", Fim, c),
    ]);
}

/// Intervalo da releitura do diff do índice (`POLL_MS`).
pub(crate) const RELEITURA: Duration = Duration::from_millis(2500);

/// Por que o descarte está desligado, na dica do botão, e a recusa de quem confirmou com o rascunho já aberto.
const RASCUNHO_DICA: &str = "Resolva o rascunho aberto deste arquivo antes de descartar.";
const RASCUNHO_BLOCO: &str = "Há um rascunho aberto deste arquivo. Salve ou descarte antes de descartar o bloco.";
const RASCUNHO_ARQUIVO: &str = "Há um rascunho aberto deste arquivo. Salve ou descarte antes de descartar as alterações.";

use crate::comparador::cores;

/// Lado a lado ou unificado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modo {
    LadoALado,
    Unificado,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventoDiff {
    /// Uma ação mudou o índice ou a pasta: a lateral relê o status.
    AtualizarGit,
    /// Abrir o arquivo na linha do bloco atual.
    AbrirLinha { caminho: String, linha: usize },
}

/// A comparação desenhada: o patch e o estado do comparador (o modelo traz as unidades).
struct Mostrado {
    /// Compartilhado com a releitura em segundo plano, que não realça de novo o patch já mostrado.
    patch: Arc<str>,
    estado: Rc<RefCell<Comparador>>,
    _realce: Task<()>,
}

pub struct VisaoDiff {
    fonte: Fonte,
    guarda: GuardaGit,
    alvo: Alvo,
    leitura: Option<Lido>,
    erro: String,
    lado: bool,
    atual: usize,
    ocupado: bool,
    travado: bool,
    rascunho: bool,
    ativa: bool,
    tarde: bool,
    mostrado: Option<Mostrado>,
    /// Blocos do patch do índice, contados ao receber a leitura (o render consulta várias vezes por quadro).
    blocos: usize,
    sondagem: Option<Sondagem>,
    foco: FocusHandle,
    foco_divisor: FocusHandle,
    /// Ponteiro parado sobre o divisor há 300 ms: a linha fica azul e larga.
    divisor_realce: bool,
    divisor_sobre: bool,
    /// O ponteiro passou pela régua e não saiu do comparador (ver `vigiar_regua`). O valor diz se a janela o reportava
    /// sobre ela na hora: só então a saída da janela, que no GPUI não move o mouse, conta como saída.
    barra_pela_regua: Option<bool>,
    /// A ação do Git em curso: uma por vez, guardada por `ocupado`.
    _acao: Option<Task<()>>,
    _tarefas: Vec<Task<()>>,
}

impl EventEmitter<EventoDiff> for VisaoDiff {}

impl Focusable for VisaoDiff {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl VisaoDiff {
    /// `alvo` é `Alvo::Diff` (índice, relido a cada 2,5 s com a aba ativa) ou `Alvo::Commit` (lido uma vez).
    pub fn new(fonte: Fonte, guarda: GuardaGit, alvo: Alvo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut v = VisaoDiff {
            fonte,
            guarda,
            alvo,
            leitura: None,
            erro: String::new(),
            lado: true,
            atual: 0,
            ocupado: false,
            travado: false,
            rascunho: false,
            ativa: false,
            tarde: false,
            mostrado: None,
            blocos: 0,
            sondagem: None,
            foco: cx.focus_handle(),
            foco_divisor: cx.focus_handle(),
            divisor_realce: false,
            divisor_sobre: false,
            barra_pela_regua: None,
            _acao: None,
            _tarefas: Vec::new(),
        };
        // "Lendo…" só aparece depois de 200 ms, para a leitura rápida não piscar.
        v._tarefas.push(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let _ = this.update(cx, |this, cx| {
                this.tarde = true;
                cx.notify();
            });
        }));
        if matches!(v.alvo, Alvo::Commit { .. }) {
            v.ler_commit(cx);
        }
        v.definir_ativa(true, window, cx);
        v
    }

    /// Aba visível e tela ativa: só então o diff do índice é relido. Ao voltar, relê na hora.
    pub fn definir_ativa(&mut self, ativa: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ativa = ativa;
        if !matches!(self.alvo, Alvo::Diff { .. }) {
            return;
        }
        if ativa && self.sondagem.is_none() {
            self.sondagem = Some(Sondagem::iniciar(RELEITURA, |this: &mut Self, _, cx| this.ler_indice(cx), window, cx));
        } else if !ativa {
            self.sondagem = None;
        }
    }

    /// Executores vivos: as mutações ficam desligadas.
    pub fn definir_travado(&mut self, travado: bool, cx: &mut Context<Self>) {
        self.travado = travado;
        cx.notify();
    }

    /// Há rascunho aberto deste arquivo no editor: descartar fica bloqueado.
    pub fn definir_rascunho(&mut self, rascunho: bool, cx: &mut Context<Self>) {
        self.rascunho = rascunho;
        cx.notify();
    }

    /// O modo pedido (arquivo novo é sempre desenhado unificado).
    pub fn modo(&self) -> Modo {
        if self.lado { Modo::LadoALado } else { Modo::Unificado }
    }

    pub fn alternar_modo(&mut self, cx: &mut Context<Self>) {
        self.lado = !self.lado;
        cx.notify();
    }

    /// Proporção do original no lado a lado (15 a 85); vale para a aba e sobrevive à troca de modo.
    pub fn proporcao(&self) -> f32 {
        self.mostrado.as_ref().map_or(50., |m| m.estado.borrow().pct)
    }

    pub fn definir_proporcao(&mut self, pct: f32, cx: &mut Context<Self>) {
        if let Some(m) = &self.mostrado {
            m.estado.borrow_mut().pct = limitar_pct(pct);
            cx.notify();
        }
    }

    /// Rolagem do corpo (o `scrollTop`).
    pub fn rolagem(&self) -> f32 {
        self.mostrado.as_ref().map_or(0., |m| m.estado.borrow().rolagem)
    }

    /// Faixa (topo, base) da unidade atual no palco, depois do primeiro desenho.
    pub fn faixa_atual(&self) -> Option<(f32, f32)> {
        let m = self.mostrado.as_ref()?;
        let e = m.estado.borrow();
        e.faixa(e.atual?)
    }

    /// Texto selecionado no comparador.
    pub fn selecao(&self) -> Option<String> {
        self.mostrado.as_ref().and_then(|m| m.estado.borrow().texto_selecionado())
    }

    /// Unidade atual (bloco no índice, trecho no commit), limitada à última.
    pub fn atual(&self) -> Option<usize> {
        let n = self.total_unidades();
        (n > 0).then(|| self.atual.min(n - 1))
    }

    /// Blocos do índice (o não rastreado não tem) ou trechos do commit.
    pub fn total_unidades(&self) -> usize {
        match &self.leitura {
            Some(Lido::Indice(_)) => self.blocos,
            Some(Lido::Commit(_)) => self.mostrado.as_ref().map_or(0, |m| m.estado.borrow().modelo.unidades.len()),
            None => 0,
        }
    }

    pub fn passo(&mut self, por: i32, cx: &mut Context<Self>) {
        let n = self.total_unidades();
        if n == 0 {
            return;
        }
        let cur = self.atual.min(n - 1) as i32;
        self.escolher((cur + por).clamp(0, n as i32 - 1) as usize, cx);
    }

    /// Escolhe a unidade; a rolagem vai a ela quando a unidade muda.
    pub fn escolher(&mut self, unidade: usize, cx: &mut Context<Self>) {
        self.atual = unidade;
        cx.notify();
    }

    fn rolar(&mut self, por: impl FnOnce(f32, f32) -> f32, cx: &mut Context<Self>) {
        if let Some(m) = &self.mostrado {
            let mut e = m.estado.borrow_mut();
            let alto = f32::from(e.caixa.size.height);
            let y = por(e.rolagem, alto);
            e.rolar_para(y);
            cx.notify();
        }
    }

    fn ler_indice(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if !matches!(self.alvo, Alvo::Diff { .. }) {
            return Task::ready(());
        }
        self.ler_e_aplicar(cx)
    }

    /// Lê o alvo no executor de fundo e aplica o resultado.
    fn ler_e_aplicar(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let leitura = self.ler(cx);
        cx.spawn(async move |this, cx| {
            let l = leitura.await;
            let _ = this.update(cx, |this, cx| this.aplicar(l, cx));
        })
    }

    /// Uma leitura nova do alvo, no executor de fundo.
    fn ler(&self, cx: &mut Context<Self>) -> Task<Leitura> {
        let (fonte, alvo) = (self.fonte.clone(), self.alvo.clone());
        let mostrado = self.mostrado.as_ref().map(|m| m.patch.clone());
        cx.background_spawn(async move { ler(&fonte, &alvo, mostrado.as_deref()) })
    }

    fn aplicar(&mut self, l: Leitura, cx: &mut Context<Self>) {
        match l.lido {
            Ok(lido) => {
                if matches!(lido, Lido::Indice(_)) {
                    self.erro.clear();
                }
                self.receber(lido, l.realce, cx);
            }
            Err(e) => self.erro = e,
        }
        cx.notify();
    }

    fn ler_commit(&mut self, cx: &mut Context<Self>) {
        let tarefa = self.ler_e_aplicar(cx);
        self._tarefas.push(tarefa);
    }

    /// Resposta nova: só refaz o comparador quando o patch mostrado mudou (o poll igual não rola nem pisca). Refeito, o
    /// comparador mantém a rolagem e a proporção, e só rola se a unidade atual mudar.
    fn receber(&mut self, leitura: Lido, realce: Option<(Realce, Realce)>, cx: &mut Context<Self>) {
        self.blocos = match &leitura {
            Lido::Indice(r) if !r.untracked => comparar::blocos_patch(&r.diff.patch).len(),
            _ => 0,
        };
        let leitura = self.leitura.insert(leitura);
        let Some(patch) = mostrar(leitura) else {
            self.mostrado = None;
            return;
        };
        if self.mostrado.as_ref().is_some_and(|m| *m.patch == *patch) {
            return;
        }
        let anterior = self.mostrado.take();
        self.mostrado = montar(patch, leitura, self.alvo.caminho(), anterior.as_ref(), realce, cx);
    }

    fn bloco_ref(&self, i: usize) -> Option<(HunkRef, BlocoPatch, String)> {
        let Some(Lido::Indice(r)) = &self.leitura else { return None };
        let blocos = comparar::blocos_patch(&r.diff.patch);
        let b = blocos.get(i)?.clone();
        Some((
            HunkRef { path: self.alvo.caminho().to_string(), index: i, header: b.cabecalho.clone(), revision: r.revision.clone() },
            b,
            comparar::cabecalho_arquivo(&r.diff.patch).to_string(),
        ))
    }

    /// Uma operação por vez; erro em aviso e relê de qualquer jeito.
    fn rodar(
        &mut self,
        trabalho: impl FnOnce(&dyn crate::FonteGit) -> Result<(), String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.livre() {
            return;
        }
        let Some(vez) = self.guarda.entrar(window, cx) else { return };
        self.ocupado = true;
        cx.notify();
        let fonte = self.fonte.clone();
        let tarefa = cx.background_spawn(async move { trabalho(&*fonte) });
        self._acao = Some(cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let releitura = this.update(cx, |this, cx| this.ler_indice(cx));
            if let Ok(t) = releitura {
                t.await;
            }
            let _ = this.update_in(cx, |this, _, cx| {
                this.ocupado = false;
                drop(vez);
                match r {
                    Ok(()) => cx.emit(EventoDiff::AtualizarGit),
                    Err(e) => comum::falha(e, cx),
                }
                cx.notify();
            });
        }));
    }

    /// Pode agir: sem executores vivos e sem outra ação desta aba em curso.
    fn livre(&self) -> bool {
        !self.travado && !self.ocupado
    }

    /// Descartar pede, além disso, que o arquivo não tenha rascunho aberto.
    pub fn pode_descartar(&self) -> bool {
        self.livre() && !self.rascunho
    }

    fn nao_rastreado(&self) -> bool {
        matches!(&self.leitura, Some(Lido::Indice(r)) if r.untracked)
    }

    pub fn preparar_bloco(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((r, _, _)) = self.bloco_ref(i) {
            self.rodar(move |f| f.stage_hunk(&r), window, cx);
        }
    }

    pub fn tirar_bloco(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((r, _, _)) = self.bloco_ref(i) {
            self.rodar(move |f| f.unstage_hunk(&r), window, cx);
        }
    }

    /// Confirma mostrando o bloco capturado agora; a confirmação usa este mesmo `HunkRef`.
    pub fn descartar_bloco(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((r, b, cab)) = self.bloco_ref(i) else { return };
        let this = cx.entity();
        confirmar(
            "Descartar este bloco?",
            format!("{cab}\n{}", b.texto),
            "Descartar",
            move |window, cx| {
                let r = r.clone();
                this.update(cx, |this, cx| this.descartar_bloco_confirmado(r, window, cx));
            },
            window,
            cx,
        );
    }

    /// O descarte depois da confirmação, com o bloco que ela mostrou. Rascunho aberto agora ainda bloqueia.
    pub fn descartar_bloco_confirmado(&mut self, r: HunkRef, window: &mut Window, cx: &mut Context<Self>) {
        if self.rascunho {
            comum::falha(RASCUNHO_BLOCO, cx);
            return;
        }
        self.rodar(move |f| f.discard_hunk(&r), window, cx);
    }

    /// O `HunkRef` do bloco `i` como está na tela agora (o que a confirmação captura).
    #[cfg(test)]
    pub(crate) fn bloco(&self, i: usize) -> Option<HunkRef> {
        self.bloco_ref(i).map(|(r, _, _)| r)
    }

    #[cfg(test)]
    pub(crate) fn tem_comparador(&self) -> bool {
        self.mostrado.is_some()
    }

    pub fn descartar_arquivo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Lido::Indice(r)) = &self.leitura else { return };
        let (patch, revisao) = (r.diff.patch.clone(), r.revision.clone());
        let caminho = self.alvo.caminho().to_string();
        let this = cx.entity();
        confirmar(
            "Descartar as alterações do arquivo?",
            patch,
            "Descartar",
            move |window, cx| {
                let (caminho, revisao) = (caminho.clone(), revisao.clone());
                this.update(cx, |this, cx| {
                    // Rascunho pode ter surgido durante a confirmação: a checagem vale agora.
                    if this.rascunho {
                        comum::falha(RASCUNHO_ARQUIVO, cx);
                        return;
                    }
                    this.rodar(move |f| f.discard_file(&caminho, &revisao), window, cx);
                });
            },
            window,
            cx,
        );
    }

    pub fn preparar_arquivo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let caminho = self.alvo.caminho().to_string();
        self.rodar(move |f| f.stage(&[caminho]), window, cx);
    }

    /// Diff das preparadas (o índice contra o HEAD).
    fn staged(&self) -> bool {
        matches!(self.alvo, Alvo::Diff { lado: crate::Lado::Preparadas, .. })
    }

    /// Preparar (alterações) ou tirar do preparo (preparadas) o bloco `c` de `n`, na barra ou no vão.
    fn acao_preparo(&self, vao: bool, c: usize, n: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let livre = self.livre();
        if self.staged() {
            acao(if vao { "vao-tirar" } else { "tirar-bloco" }, "icons/minus.svg", livre)
                .tooltip_texto(format!("Tirar o bloco {} de {n} do preparo", c + 1))
                .on_click(cx.listener(move |this, _, w, cx| this.tirar_bloco(c, w, cx)))
        } else {
            acao(if vao { "vao-preparar" } else { "preparar-bloco" }, "icons/plus.svg", livre)
                .tooltip_texto(format!("Preparar o bloco {} de {n}", c + 1))
                .on_click(cx.listener(move |this, _, w, cx| this.preparar_bloco(c, w, cx)))
        }
    }

    /// Descartar o bloco `c` de `n`. Rascunho aberto do arquivo desliga o botão; na barra, a dica diz por quê.
    fn acao_descartar(&self, vao: bool, c: usize, n: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let dica = if self.rascunho && !vao {
            RASCUNHO_DICA.to_string()
        } else {
            format!("Descartar o bloco {} de {n}", c + 1)
        };
        acao(if vao { "vao-descartar" } else { "descartar-bloco" }, "icons/arrow-right.svg", self.pode_descartar())
            .tooltip_texto(dica)
            .on_click(cx.listener(move |this, _, w, cx| {
                if this.pode_descartar() {
                    this.descartar_bloco(c, w, cx)
                }
            }))
    }

    /// O que a barra diz da comparação, ao lado do caminho.
    pub(crate) fn contador(&self) -> String {
        if let Alvo::Commit { hash, .. } = &self.alvo {
            return format!("commit {} · somente leitura", hash_curto(hash));
        }
        match self.atual() {
            _ if self.nao_rastreado() => "arquivo novo, não rastreado".into(),
            Some(c) => format!("bloco {} de {}", c + 1, self.total_unidades()),
            None if self.staged() => "preparadas".into(),
            None => "alterações".into(),
        }
    }

    /// Ir à unidade anterior e à seguinte à `c`, de `n`.
    fn acoes_passo(&self, c: usize, n: usize, cx: &mut Context<Self>) -> [Stateful<Div>; 2] {
        let (anterior, proximo) = match self.alvo {
            Alvo::Commit { .. } => ("Mudança anterior (Shift+F8)", "Próxima mudança (F8)"),
            _ => ("Bloco anterior (Shift+F8)", "Próximo bloco (F8)"),
        };
        [
            acao("anterior", "icons/chevron-up.svg", c > 0)
                .tooltip_texto(anterior)
                .on_click(cx.listener(|this, _, _, cx| this.passo(-1, cx))),
            acao("proximo", "icons/chevron-down.svg", c + 1 < n)
                .tooltip_texto(proximo)
                .on_click(cx.listener(|this, _, _, cx| this.passo(1, cx))),
        ]
    }

    /// Abrir o bloco `c` de `n` no arquivo.
    fn acao_abrir(&self, c: usize, n: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let linha = self.mostrado.as_ref().and_then(|m| m.estado.borrow().modelo.unidades.get(c).map(|u| u.linha)).unwrap_or(1);
        let caminho = self.alvo.caminho().to_string();
        acao("abrir-bloco", "icons/file-text.svg", true)
            .tooltip_texto(format!("Abrir o bloco {} de {n} no arquivo", c + 1))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(EventoDiff::AbrirLinha { caminho: caminho.clone(), linha })))
    }

    /// Trocar entre lado a lado e unificado.
    fn acao_modo(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (icone, dica) = match self.modo() {
            Modo::LadoALado => ("icons/rows-2.svg", "Unificado"),
            Modo::Unificado => ("icons/columns-2.svg", "Lado a lado"),
        };
        acao("modo", icone, true).tooltip_texto(dica).on_click(cx.listener(|this, _, _, cx| this.alternar_modo(cx)))
    }

    /// Descartar o arquivo inteiro. Rascunho aberto dele desliga o botão, e a dica diz por quê.
    fn acao_descartar_arquivo(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        acao("descartar-arquivo", "icons/undo-2.svg", self.pode_descartar())
            .tooltip_texto(if self.rascunho { RASCUNHO_DICA } else { "Descartar todas as alterações deste arquivo" })
            .on_click(cx.listener(|this, _, w, cx| {
                if this.pode_descartar() {
                    this.descartar_arquivo(w, cx)
                }
            }))
    }

    fn barra(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let caminho = self.alvo.caminho().to_string();
        let do_commit = matches!(self.alvo, Alvo::Commit { .. });
        // Só o que ainda não está preparado se prepara por inteiro e se descarta.
        let alteracoes = !do_commit && !self.staged();
        let novo = self.mostrado.as_ref().is_some_and(|m| m.estado.borrow().modelo.arquivo_novo);
        let n = self.total_unidades();
        let rotulo = |t: String| div().flex_none().whitespace_nowrap().text_size(px(11.)).text_color(cor::text_tertiary()).child(t);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(if do_commit { 6. } else { 2. }))
            .h(px(28.))
            .px(px(8.))
            .overflow_hidden()
            // A barra fica sobre o fundo da aba, não o do comparador.
            .bg(cor::pitch_black())
            .border_b_1()
            .border_color(cor::hairline())
            .child(
                div()
                    .id("caminho")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(tema::FONTE_MONO)
                    .text_size(tema::TEXTO_LABEL)
                    .text_color(cor::text_tertiary())
                    .tooltip_texto(caminho.clone())
                    .child(caminho),
            )
            .child(rotulo(self.contador()))
            .when_some(self.atual(), |d, c| {
                let d = d
                    .when(do_commit, |d| d.child(rotulo(format!("mudança {} de {n}", c + 1))))
                    .children(self.acoes_passo(c, n, cx).map(|a| a.test_support()));
                if do_commit {
                    return d;
                }
                d.child(self.acao_abrir(c, n, cx).test_support())
                    .child(self.acao_preparo(false, c, n, cx).test_support())
                    .when(alteracoes, |d| d.child(self.acao_descartar(false, c, n, cx).test_support()))
            })
            .when(alteracoes && self.nao_rastreado(), |d| {
                let preparar = botao("preparar-arquivo", "Preparar arquivo", self.livre());
                d.child(preparar.on_click(cx.listener(|this, _, w, cx| this.preparar_arquivo(w, cx))).test_support())
            })
            .when(!novo && self.mostrado.is_some(), |d| d.child(self.acao_modo(cx).test_support()))
            .when(alteracoes, |d| d.child(self.acao_descartar_arquivo(cx).test_support()))
    }

    /// Divisor do lado a lado: 8 px de pegada no vão, linha de 1 px; com o ponteiro parado 300 ms ou arrastando, 4 px azuis.
    fn divisor(&self, centro: f32, arrastando: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let forte = arrastando || self.divisor_realce;
        div()
            .id("divisor")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(centro - 4.))
            .w(px(8.))
            .cursor(CursorStyle::ResizeLeftRight)
            .track_focus(&self.foco_divisor)
            .block_mouse_except_scroll()
            .on_hover(cx.listener(|this, sobre: &bool, _, cx| {
                this.divisor_sobre = *sobre;
                if !*sobre {
                    this.divisor_realce = false;
                    cx.notify();
                    return;
                }
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.divisor_sobre {
                            this.divisor_realce = true;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.foco_divisor, cx);
                    let Some(m) = &this.mostrado else { return };
                    if ev.click_count >= 2 {
                        m.estado.borrow_mut().pct = 50.;
                    } else {
                        m.estado.borrow_mut().iniciar_divisor(f32::from(ev.position.x));
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let d = match ev.keystroke.key.as_str() {
                    "left" => -2.,
                    "right" => 2.,
                    _ => return,
                };
                let p = this.proporcao();
                this.definir_proporcao(p + d, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    // A linha de 1 px em x = 3,5 sai no Chromium em 2 px a meia força; o GPUI arredonda para 1 px cheio.
                    .left(px(if forte { 2. } else { 3. }))
                    .w(px(if forte { 4. } else { 2. }))
                    .bg(if forte { cores::atual() } else { gpui_kit::rgba(0x6e6e6e80).into() }),
            )
            .into_any_element()
    }

    /// As ações do bloco atual no vão, centradas na altura dele (rolam com o conteúdo).
    fn acoes_vao(&self, centro: f32, meio: f32, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let staged = self.staged();
        let (Some(c), Alvo::Diff { .. }) = (self.atual(), &self.alvo) else { return None };
        if self.nao_rastreado() {
            return None;
        }
        let n = self.total_unidades();
        // Ícone de 24 px, `padding` 2 e borda 1: 30 px de largura, e a altura de um ou dois ícones com 2 px entre eles.
        let alto = if staged { 30. } else { 56. };
        let mut caixa = div()
            .id("acoes-vao")
            .absolute()
            .left(px(centro - 15.))
            .top(px(meio - alto / 2.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(0x454545))
            .bg(rgb(0x292929))
            .block_mouse_except_scroll();
        if !staged {
            caixa = caixa.child(self.acao_descartar(true, c, n, cx));
        }
        Some(caixa.child(self.acao_preparo(true, c, n, cx)).into_any_element())
    }

    /// A área da barra acaba antes da coluna da régua, e ali o modo `HoverArea` a apagaria com o mouse ainda no
    /// comparador. Cobre o comparador inteiro sem tomar eventos de ninguém: do mouse na régua até sair do comparador, a
    /// barra fica à vista.
    fn vigiar_regua(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let vista = cx.entity();
        canvas(
            |caixa, window, _| window.insert_hitbox(caixa, HitboxBehavior::Normal),
            move |caixa, area, window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, fase, window, cx| {
                    if fase != DispatchPhase::Capture {
                        return;
                    }
                    // Como a barra: o divisor, as marcas e as ações do vão não tiram o mouse da área.
                    let dentro = area.should_handle_scroll(window);
                    let na_janela = window.is_window_hovered();
                    let na_regua = ev.position.x >= caixa.right() - px(COLUNA_REGUA);
                    vista.update(cx, |this, cx| {
                        let antes = this.barra_pela_regua;
                        let agora = (dentro && (na_regua || antes.is_some())).then(|| antes.unwrap_or(na_janela));
                        if agora != antes {
                            this.barra_pela_regua = agora;
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Faixa de visão geral à direita: uma marca por unidade, na posição dela no palco.
    fn regua(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut regua = div().absolute().top_0().right_0().bottom_0().w(px(LARGURA_REGUA));
        let Some(m) = &self.mostrado else { return regua };
        let e = m.estado.borrow();
        if e.geo_atual().is_none() {
            return regua;
        }
        let altura = e.altura_palco().max(1.);
        let cur = self.atual();
        let unidade = if matches!(self.alvo, Alvo::Commit { .. }) { "Mudança" } else { "Bloco" };
        let alto_regua = f32::from(e.caixa.size.height);
        for (i, u) in e.modelo.unidades.iter().enumerate() {
            let Some((topo, base)) = e.faixa(i) else { continue };
            let y = topo / altura * alto_regua;
            let h = ((base - topo) / altura * alto_regua).max(3.);
            let marca = div()
                .id(("marca", i))
                .absolute()
                .right_0()
                .w_full()
                .top(px(y))
                .h(px(h))
                .cursor_pointer()
                .block_mouse_except_scroll()
                .tooltip_texto(format!("{unidade} {}, linha {}", i + 1, u.linha))
                .on_click(cx.listener(move |this, _, _, cx| this.escolher(i, cx)));
            let marca = match u.tipo {
                TipoUnidade::Inclusao => marca.bg(rgb(0x9ccc2c)),
                TipoUnidade::Remocao => marca.bg(rgb(0xff4d4d)),
                TipoUnidade::Troca => marca.flex().flex_col().child(div().flex_1().bg(rgb(0xff4d4d))).child(div().flex_1().bg(rgb(0x9ccc2c))),
            };
            // A atual mantém a cor e ganha um contorno claro de 1 px por fora (`box-shadow: 0 0 0 1px #fff`).
            if cur == Some(i) {
                let contorno = div().absolute().right(px(-1.)).w(px(LARGURA_REGUA + 2.));
                regua = regua.child(contorno.top(px(y - 1.)).h(px(h + 2.)).bg(rgb(0xffffff)));
            }
            regua = regua.child(marca);
        }
        regua
    }
}

/// O que a leitura trouxe.
#[derive(Clone, Debug)]
enum Lido {
    Indice(ReviewDiff),
    Commit(Diff),
}

/// Resultado de uma leitura: o diff e, quando dá para comparar, o realce do patch mostrado.
struct Leitura {
    lido: Result<Lido, String>,
    realce: Option<(Realce, Realce)>,
}

/// Lê o alvo e calcula o realce do que a aba vai mostrar. O patch igual ao `mostrado` não é realçado de novo: a
/// releitura periódica quase sempre traz o mesmo, e `receber` o ignora. Bloqueia: roda no executor de fundo.
fn ler(fonte: &Fonte, alvo: &Alvo, mostrado: Option<&str>) -> Leitura {
    let lido = match alvo {
        Alvo::Diff { lado, caminho } => fonte.review_diff(caminho, lado.staged()).map(Lido::Indice),
        Alvo::Commit { hash, caminho } => fonte.commit_diff(hash, caminho).map(Lido::Commit),
        Alvo::Conflito { .. } => Err("conflito não tem diff".into()),
    };
    let realce = lido.as_ref().ok().and_then(|l| {
        let patch = mostrar(l).filter(|p| mostrado != Some(*p))?;
        realcar(patch, alvo.caminho())
    });
    Leitura { lido, realce }
}

/// Por que a aba não mostra o diff (binário, grande demais ou vazio).
fn nota(l: &Lido) -> Option<&'static str> {
    match l {
        Lido::Indice(r) if r.diff.binary => Some("Arquivo binário: o diff não é mostrado."),
        Lido::Indice(r) if r.diff.too_large || r.display.too_large => Some("Diff grande demais para mostrar aqui."),
        Lido::Indice(r) if r.diff.patch.is_empty() => Some("Não há alterações neste lado."),
        Lido::Commit(d) if d.binary => Some("Arquivo binário: o diff não é mostrado."),
        Lido::Commit(d) if d.too_large => Some("Diff grande demais para mostrar aqui."),
        Lido::Commit(d) if d.patch.is_empty() => Some("Este commit não altera o texto deste arquivo."),
        _ => None,
    }
}

/// O patch que a aba mostra; nenhum quando há [`nota`] ou o arquivo inteiro é binário.
fn mostrar(l: &Lido) -> Option<&str> {
    if nota(l).is_some() {
        return None;
    }
    match l {
        Lido::Indice(r) => (!r.display.binary).then_some(r.display.patch.as_str()),
        Lido::Commit(d) => Some(&d.patch),
    }
}

/// O realce precisa só das linhas: nem unidades, nem fileiras, nem o comparador.
fn realcar(patch: &str, caminho: &str) -> Option<(Realce, Realce)> {
    let linhas = comparar::ler(patch, None).linhas;
    if linhas.is_empty() {
        return None;
    }
    Some(Comparador::realcar(caminho, &linhas))
}

/// O comparador para um patch. `None` se o patch não tem blocos nem cabeçalho de arquivo
/// (renomeação pura, modo trocado e arquivo vazio dão comparador vazio). `anterior` é o da mesma aba antes da releitura: a
/// rolagem, a proporção e a unidade passam para o novo, e a rolagem só muda se a unidade mudar.
fn montar(
    patch: &str, lido: &Lido, caminho: &str, anterior: Option<&Mostrado>, realce: Option<(Realce, Realce)>,
    cx: &mut Context<VisaoDiff>,
) -> Option<Mostrado> {
    if !interpretavel(patch) {
        return None;
    }
    // Os blocos do Git definem as unidades; o não rastreado e o commit não os têm.
    let blocos = match lido {
        Lido::Indice(r) if !r.untracked => Some(comparar::intervalos(&r.diff.patch)),
        _ => None,
    };
    let mut c = Comparador::new(patch, blocos.as_deref());
    if let Some(a) = anterior {
        c.herdar_vista(&a.estado.borrow());
    }
    let estado = Rc::new(RefCell::new(c));
    let realce = match realce {
        // Realce calculado junto com a leitura: a aba abre colorida.
        Some((a, n)) => {
            estado.borrow_mut().definir_realce(a, n);
            Task::ready(())
        }
        // O realce chega depois: o diff aparece sem cores e ganha as cores em seguida.
        None => {
            let modelo = estado.borrow().modelo.clone();
            let cam = caminho.to_string();
            let tarefa = cx.background_spawn(async move { Comparador::realcar(&cam, &modelo.linhas) });
            let e2 = estado.clone();
            cx.spawn(async move |this, cx| {
                let (a, n) = tarefa.await;
                e2.borrow_mut().definir_realce(a, n);
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        }
    };
    Some(Mostrado { patch: patch.into(), estado, _realce: realce })
}

pub(crate) fn interpretavel(patch: &str) -> bool {
    patch.split('\n').any(|l| comparar::cabecalho(l).is_some()) || patch.lines().any(|l| l.starts_with("diff --git ") || l.starts_with("--- "))
}

/// Diálogo de confirmação com o texto em monoespaçado.
pub(crate) fn confirmar(
    titulo: &'static str,
    corpo: String,
    ok: &'static str,
    aceitar: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let aceitar = std::rc::Rc::new(aceitar);
    // O diálogo se redesenha a cada quadro: as linhas são separadas uma vez só.
    let linhas: Rc<[SharedString]> = corpo.lines().map(|l| if l.is_empty() { " ".into() } else { l.to_string().into() }).collect();
    let rolagem = ScrollHandle::new();
    window.open_alert_dialog(cx, move |alerta, _, _| {
        let aceitar = aceitar.clone();
        alerta
            .title(titulo)
            .description(
                div()
                    .relative()
                    .child(
                        div()
                            .id("corpo")
                            .max_h(px(256.))
                            .overflow_y_scroll()
                            .track_scroll(&rolagem)
                            .font_family(tema::FONTE_MONO)
                            .text_size(tema::TEXTO_LABEL)
                            .whitespace_nowrap()
                            .children(linhas.iter().map(|l| div().child(l.clone()))),
                    )
                    .child(barra::lista_vertical(&rolagem)),
            )
            .ok_text(ok)
            .ok_variant(ButtonVariant::Danger)
            .cancel_text("Cancelar")
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                aceitar(window, cx);
                true
            })
    });
}

impl Render for VisaoDiff {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let raiz = div()
            .key_context("VisaoDiff")
            .track_focus(&self.foco)
            .on_action(cx.listener(|this, _: &ProximaMudanca, _, cx| this.passo(1, cx)))
            .on_action(cx.listener(|this, _: &MudancaAnterior, _, cx| this.passo(-1, cx)))
            .on_action(cx.listener(|this, _: &Copiar, _, cx| {
                if let Some(m) = &this.mostrado {
                    m.estado.borrow().copiar(cx);
                }
            }))
            // Setas rolam 40 px e as páginas a altura menos uma faixa, como a rolagem do Chromium num elemento focado.
            .on_action(cx.listener(|this, _: &RolarAcima, _, cx| this.rolar(|y, _| y - 40., cx)))
            .on_action(cx.listener(|this, _: &RolarAbaixo, _, cx| this.rolar(|y, _| y + 40., cx)))
            .on_action(cx.listener(|this, _: &PaginaAcima, _, cx| this.rolar(|y, h| y - (h * 0.875).max(40.), cx)))
            .on_action(cx.listener(|this, _: &PaginaAbaixo, _, cx| this.rolar(|y, h| y + (h * 0.875).max(40.), cx)))
            .on_action(cx.listener(|this, _: &Inicio, _, cx| this.rolar(|_, _| 0., cx)))
            .on_action(cx.listener(|this, _: &Fim, _, cx| this.rolar(|_, _| f32::MAX, cx)))
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(cores::fundo())
            .text_color(cor::text_primary())
            .font_family(tema::FONTE);
        let commit = matches!(self.alvo, Alvo::Commit { .. });
        let Some(leitura) = &self.leitura else {
            if !self.erro.is_empty() {
                return raiz.child(comum::aviso_da_aba(self.erro.clone(), true));
            }
            let texto = if commit { "Lendo o commit…" } else { "Lendo as alterações…" };
            return raiz.when(self.tarde, |d| d.child(comum::aviso_da_aba(texto, false)));
        };
        if let Some(n) = nota(leitura) {
            return raiz.child(comum::aviso_da_aba(n, false));
        }
        let Some(m) = &self.mostrado else {
            return raiz.child(comum::aviso_da_aba("Não foi possível interpretar o diff.", true));
        };
        let estado = m.estado.clone();
        // O estado do comparador segue a vista: unidade atual e modo.
        {
            // `atual()` lê as unidades do próprio estado: antes do empréstimo mutável.
            let a = self.atual();
            let mut e = estado.borrow_mut();
            if e.atual != a {
                e.escolher(a);
            }
            e.definir_lado(self.lado);
        }
        let this = cx.entity().downgrade();
        let this2 = this.clone();
        let corpo = Corpo::new(
            estado.clone(),
            cx.entity_id(),
            move |u, _, cx| {
                let _ = this.update(cx, |this, cx| this.escolher(u, cx));
            },
            move |window, cx| {
                let _ = this2.update(cx, |this, cx| window.focus(&this.foco, cx));
            },
        );
        let sobre = {
            let e = estado.borrow();
            let mut v = Vec::new();
            if let Some(g) = e.geo_atual().filter(|_| e.lado) {
                let centro = g.colunas.centro;
                v.push(self.divisor(centro, e.arrastando_divisor(), cx));
                if let Some((topo, base)) = e.atual.and_then(|u| e.faixa(u)) {
                    let meio = (topo + base) / 2. - e.rolagem;
                    v.extend(self.acoes_vao(centro, meio, cx));
                }
            }
            v
        };
        let rolagem = RolagemComparador(estado);
        // Por cima do comparador, numa faixa própria à esquerda da régua.
        let mut barra_rolagem = barra::codigo_vertical(&rolagem);
        if self.barra_pela_regua.is_some_and(|na_janela| !na_janela || window.is_window_hovered()) {
            barra_rolagem = barra_rolagem.mode(ScrollbarMode::Always);
        }
        raiz.child(self.barra(cx)).child(
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(corpo)
                .child(self.vigiar_regua(cx))
                .child(barra_rolagem)
                .children(sobre)
                .child(self.regua(cx)),
        )
    }
}

#[cfg(test)]
mod testes_patch {
    use super::interpretavel;
    use crate::comparar::{ler, Tipo};
    use orquestrador_core::ide::git;
    use std::path::Path;
    use std::process::Command;

    fn g(dir: &Path, args: &[&str]) {
        let s = Command::new("git").current_dir(dir).args(args).output().expect("git");
        assert!(s.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&s.stderr));
    }

    /// Commit com só a mudança pedida e o diff de `caminho` nele.
    fn diff_de(nome: &str, antes: impl Fn(&Path), mudar: impl Fn(&Path), caminho: &str) -> git::Diff {
        let dir = std::env::temp_dir().join(format!("orq-git-patch-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        g(&dir, &["init", "-q", "-b", "main"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        g(&dir, &["config", "core.autocrlf", "false"]);
        g(&dir, &["config", "protocol.file.allow", "always"]);
        antes(&dir);
        g(&dir, &["add", "-A"]);
        g(&dir, &["commit", "-q", "--allow-empty", "-m", "a"]);
        g(&dir, &["config", "core.filemode", "false"]);
        mudar(&dir);
        g(&dir, &["add", "-A"]);
        // O Windows não guarda o bit de execução: o `chmod` vai direto ao índice, depois do `add`.
        if nome == "modo" {
            g(&dir, &["update-index", "--chmod=+x", caminho]);
        }
        g(&dir, &["commit", "-q", "-m", "b"]);
        let h = Command::new("git").current_dir(&dir).args(["rev-parse", "HEAD"]).output().unwrap();
        let d = git::commit_diff(&dir, String::from_utf8_lossy(&h.stdout).trim(), caminho).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        d
    }

    fn escrever(dir: &Path, p: &str, t: &[u8]) {
        std::fs::write(dir.join(p), t).unwrap();
    }

    const TEXTO: &[u8] = b"um\ndois\ntres\nquatro\ncinco\nseis\nsete\noito\n";

    #[test]
    fn renomeacao_pura_mostra_comparador_vazio() {
        let d = diff_de("ren", |d| escrever(d, "a.ts", TEXTO), |d| g(d, &["mv", "a.ts", "b.ts"]), "b.ts");
        assert!(d.patch.contains("rename from a.ts"), "{}", d.patch);
        assert!(interpretavel(&d.patch));
        assert!(ler(&d.patch, None).linhas.is_empty());
    }

    #[test]
    fn renomeacao_com_alteracao() {
        let d = diff_de(
            "ren-alt",
            |d| escrever(d, "a.ts", TEXTO),
            |d| {
                g(d, &["mv", "a.ts", "b.ts"]);
                escrever(d, "b.ts", &[TEXTO, b"nove\n"].concat());
            },
            "b.ts",
        );
        assert!(d.patch.contains("rename from a.ts"), "{}", d.patch);
        assert!(interpretavel(&d.patch));
        assert_eq!(ler(&d.patch, None).linhas.iter().filter(|l| l.tipo == Tipo::Incluida).count(), 1);
    }

    #[test]
    fn copia() {
        // `diff-tree -M` não detecta cópia: o arquivo copiado chega como novo, com as linhas.
        let d = diff_de("copia", |d| escrever(d, "a.ts", TEXTO), |d| escrever(d, "c.ts", TEXTO), "c.ts");
        assert!(interpretavel(&d.patch));
        assert_eq!(ler(&d.patch, None).linhas.len(), 8);
        assert!(ler(&d.patch, None).arquivo_novo);
    }

    #[test]
    fn modo_alterado() {
        let d = diff_de(
            "modo",
            |d| escrever(d, "x.sh", TEXTO),
            |_| {},
            "x.sh",
        );
        assert!(d.patch.contains("new mode 100755"), "{}", d.patch);
        assert!(interpretavel(&d.patch));
        assert!(ler(&d.patch, None).linhas.is_empty());
    }

    #[test]
    fn binario() {
        let d = diff_de("bin", |d| escrever(d, "i.bin", b"\0\x01"), |d| escrever(d, "i.bin", b"\0\x02"), "i.bin");
        assert!(d.binary);
    }

    #[test]
    fn submodulo() {
        let sub = std::env::temp_dir().join(format!("orq-git-patch-subrepo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sub);
        std::fs::create_dir_all(&sub).unwrap();
        g(&sub, &["init", "-q", "-b", "main"]);
        g(&sub, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "1"]);
        g(&sub, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "2"]);
        let url = sub.to_string_lossy().replace('\\', "/");
        let d = diff_de(
            "sub",
            |d| {
                g(d, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &url, "m"]);
                g(&d.join("m"), &["checkout", "-q", "HEAD~1"]);
            },
            |d| g(&d.join("m"), &["checkout", "-q", "main"]),
            "m",
        );
        let _ = std::fs::remove_dir_all(&sub);
        assert!(d.patch.contains("Subproject commit"), "{}", d.patch);
        assert!(interpretavel(&d.patch));
        assert_eq!(ler(&d.patch, None).linhas.len(), 2);
    }

    #[test]
    fn arquivo_vazio() {
        let d = diff_de("vazio", |_| {}, |d| escrever(d, "v.txt", b""), "v.txt");
        assert!(d.patch.contains("new file mode"), "{}", d.patch);
        assert!(interpretavel(&d.patch));
        let m = ler(&d.patch, None);
        assert!(m.linhas.is_empty() && m.arquivo_novo);
    }

    #[test]
    fn sem_cabecalho_nem_bloco_nao_interpreta() {
        assert!(!interpretavel("lixo\n"));
    }
}
