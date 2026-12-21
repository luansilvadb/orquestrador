//! Barra lateral do Git: abas Alterações e Histórico. Alterações tem a branch com ahead/behind,
//! a mensagem e o botão do commit (com o modo Commit ou Commit e Push), as seções Preparadas e Alterações (lista virtual,
//! stage/unstage por arquivo e em lote, Ctrl+clique marca) e o Grafo. Fora do modo `repo`, só o estado vazio. O status é
//! relido a cada 1,5 s com foco (10 s sem); cada ação relê na hora.
use crate::comum::{self, acao, acao_secao, cor_tipo, letra, palavra, Alvo, Lado};
use crate::fonte::{Branches, CommitDetail, CommitHoverDetail, Estado, Fonte, GitFile, GraphCommit, Kind, Status};
use crate::grafo::LinhaGrafo;
use crate::guarda::GuardaGit;
use orquestrador_ui::sondagem::{Sondagem, RITMO};
use gpui_kit::base::ScrollbarHandle;
use gpui_kit::component::input::{Enter, Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::Sizable as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::{
    anchored, deferred, div, point, prelude::*, px, list, size, ListAlignment, ListOffset, ListState, App, Bounds, ClickEvent,
    Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Hsla, MouseButton, Pixels, Point, ScrollHandle, SharedString,
    Size, Stateful, Subscription, Task, Window,
};
use orquestrador_ui::barra;
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::{self, icone, Medida, TooltipTexto as _};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Linha das listas (cabeçalho de seção, arquivo, commit do grafo).
pub(crate) const LINHA: f32 = 22.;
/// Commits por página, no histórico e no grafo.
pub(crate) const PAGINA: usize = 50;
/// Altura mínima do grafo aberto e da lista de arquivos ao arrastar o divisor; setas andam de 16 em 16.
pub(crate) const GRAFO_MIN: f32 = 96.;
pub(crate) const ARQUIVOS_MIN: f32 = 96.;

/// O que a tela pede à bancada.
#[derive(Clone, Debug, PartialEq)]
pub enum EventoGit {
    /// Clique abre em prévia; duplo clique abre de vez (`permanente`).
    AbrirAlvo { alvo: Alvo, permanente: bool },
    AbrirArquivo { caminho: String, permanente: bool },
    /// O estado do Git mudou (badge da navegação e barra de status). `None` enquanto não há leitura.
    Estado(Option<Estado>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vista {
    Alteracoes,
    Historico,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remoto {
    Fetch,
    Pull,
    Push,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ocupado {
    Remoto(Remoto),
    Commit,
    Stage,
    Branch,
}

impl Ocupado {
    fn texto(self) -> &'static str {
        match self {
            Ocupado::Remoto(Remoto::Fetch) => "Buscando…",
            Ocupado::Remoto(Remoto::Pull) => "Recebendo…",
            Ocupado::Remoto(Remoto::Push) => "Enviando…",
            Ocupado::Commit => "Commitando…",
            Ocupado::Stage => "Atualizando o preparo…",
            Ocupado::Branch => "Mudando de branch…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModoCommit {
    Commit,
    CommitPush,
}

impl ModoCommit {
    fn rotulo(self) -> &'static str {
        match self {
            ModoCommit::Commit => "Commit",
            ModoCommit::CommitPush => "Commit e Push",
        }
    }
}

/// Lista paginada de commits: a anterior fica até a nova chegar (grafo) ou some ao recarregar (histórico).
#[derive(Default)]
pub(crate) struct Paginada {
    pub itens: Option<Vec<GraphCommit>>,
    pub mais: bool,
    pub lendo: bool,
    pub erro: String,
    pub seq: u64,
    pub escopo: Option<String>,
}

impl Paginada {
    /// Os commits carregados (nenhum antes da primeira página).
    pub(crate) fn commits(&self) -> &[GraphCommit] {
        self.itens.as_deref().unwrap_or_default()
    }
}

/// O commit aberto (no histórico ou no grafo) e o detalhe dele.
#[derive(Default)]
pub(crate) struct Detalhe {
    pub aberto: Option<String>,
    pub pendente: Option<String>,
    pub detalhe: Option<CommitDetail>,
    pub erro: String,
    pub seq: u64,
}

impl Detalhe {
    /// Quantos arquivos do commit aberto já foram lidos (`None` sem commit aberto ou ainda lendo).
    fn arquivos_abertos(&self) -> Option<usize> {
        self.aberto.as_ref()?;
        self.detalhe.as_ref().map(|d| d.files.len())
    }
}

#[derive(Clone)]
pub(crate) enum EstadoHover {
    Lendo,
    Pronto(CommitHoverDetail),
    Erro(String),
}

/// Cartão de hover do grafo: um só, ancorado na linha ativa.
#[derive(Default)]
pub(crate) struct Hover {
    pub cartao: Option<String>,
    pub ativo: Option<String>,
    pub abrir: Option<Task<()>>,
    pub fechar: Option<Task<()>>,
    pub vizinhas: Option<Task<()>>,
    /// Rolagem da mensagem no cartão; volta ao topo quando ele fecha.
    pub rolagem: ScrollHandle,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Recolhido {
    preparadas: bool,
    alteracoes: bool,
    pub(crate) grafo: bool,
}

gpui_kit::actions!(tela_git, [MenuContexto]);

/// Shift+F10 e a tecla de menu abrem o menu de contexto da linha focada.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        gpui_kit::KeyBinding::new("shift-f10", MenuContexto, Some("TelaGit")),
        gpui_kit::KeyBinding::new("menu", MenuContexto, Some("TelaGit")),
    ]);
}

/// Uma linha da lista virtual de arquivos.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Cabecalho(Lado),
    Arquivo(Lado, usize),
    Vazio,
}

/// Altura do texto de "Nenhuma alteração." (um parágrafo de 12 px), sem os 4 px de cima e de baixo.
const TEXTO_VAZIO: f32 = 12. * 1.5715;

/// A rolagem da lista de arquivos para a barra. A lista virtual só mede as linhas que desenha e soma zero pelas outras: a
/// barra calculada pelo `ListState` sairia grande demais numa lista longa. As alturas são conhecidas, então saem daqui.
#[derive(Clone)]
struct RolagemArquivos {
    lista: ListState,
    /// Posição do "Nenhuma alteração.", a única linha com outra altura.
    vazio: Option<usize>,
}

impl RolagemArquivos {
    /// Onde começa a linha `n`: a altura das `n` primeiras.
    fn topo(&self, n: usize) -> Pixels {
        let sobra = if self.vazio.is_some_and(|v| v < n) { TEXTO_VAZIO + 8. - LINHA } else { 0. };
        px(n as f32 * LINHA + sobra)
    }
}

impl ScrollbarHandle for RolagemArquivos {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.lista.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        let topo = self.lista.logical_scroll_top();
        point(px(0.), -(self.topo(topo.item_ix) + topo.offset_in_item))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let y = (-offset.y).max(px(0.));
        // No fim, a própria lista encosta a última linha embaixo: a soma daqui não conta o arredondamento de cada linha
        // à grade de pixels.
        if y >= self.content_size().height - self.viewport_bounds().size.height {
            self.lista.scroll_to_end();
            return;
        }
        let mut item_ix = (f32::from(y) / LINHA) as usize;
        if self.topo(item_ix) > y {
            item_ix -= 1;
        }
        self.lista.scroll_to(ListOffset { item_ix, offset_in_item: y - self.topo(item_ix) });
    }

    fn content_size(&self) -> Size<Pixels> {
        size(self.viewport_bounds().size.width, self.topo(self.lista.item_count()))
    }
}

pub struct TelaGit {
    pub(crate) fonte: Fonte,
    pub(crate) guarda: GuardaGit,
    foco: FocusHandle,
    pub(crate) foco_divisor: FocusHandle,
    estado: Option<Estado>,
    erro: String,
    sondagem: Sondagem,
    ativa: bool,
    travado: bool,
    pub(crate) selecionado: Option<Alvo>,
    pub(crate) vista: Vista,
    pub(crate) ocupado: Option<Ocupado>,
    mensagem: Entity<TextareaState>,
    modo: ModoCommit,
    menu_modo: bool,
    pub(crate) recolhido: Recolhido,
    pub(crate) altura_grafo: Option<f32>,
    marcados: HashSet<(Lado, String)>,
    lista: ListState,
    /// Itens da última lista desenhada: mudando, as alturas são medidas de novo sem perder a rolagem.
    itens_lista: RefCell<Vec<Item>>,
    pub(crate) branch_aberto: bool,
    sobre_branch: orquestrador_ui::Gatilho,
    sobre_modo: orquestrador_ui::Gatilho,
    pub(crate) branches: Option<Branches>,
    rolagem_branches: ScrollHandle,
    erro_branch: String,
    nome_branch: Entity<InputState>,
    iniciando: bool,
    // Grafo.
    pub(crate) grafo: Paginada,
    pub(crate) grafo_linhas: Vec<Rc<LinhaGrafo>>,
    /// `None` pede a releitura do grafo na próxima carga.
    pub(crate) grafo_carimbo: Option<String>,
    pub(crate) grafo_detalhe: Detalhe,
    pub(crate) grafo_rolagem: ScrollHandle,
    pub(crate) hover: Hover,
    pub(crate) hovers: HashMap<String, EstadoHover>,
    /// Foco de cada linha com menu e onde ela foi desenhada, para o menu pelo teclado e o cartão de hover do grafo
    /// (chave `c:` + hash).
    focos_linha: RefCell<HashMap<String, FocusHandle>>,
    pub(crate) limites_linha: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    pub(crate) arrasto: Option<(f32, f32, f32)>,
    /// Alturas da lista de arquivos e do grafo (com o cabeçalho) no último desenho, para o divisor.
    pub(crate) medidas: Rc<Cell<(f32, f32)>>,
    // Histórico.
    pub(crate) historico: Paginada,
    pub(crate) historico_detalhe: Detalhe,
    /// Escopo do histórico ainda por carregar (`Some(None)`: o projeto inteiro); `None` quando já foi.
    pub(crate) pedido: Option<Option<String>>,
    pub(crate) historico_rolagem: ScrollHandle,
    pub(crate) detalhes: HashMap<String, CommitDetail>,
    pub(crate) lendo_detalhe: HashSet<String>,
    pub(crate) giro: HashMap<&'static str, std::time::Instant>,
    _subs: Vec<Subscription>,
    _tarefas: Vec<Task<()>>,
}

impl EventEmitter<EventoGit> for TelaGit {}

impl Focusable for TelaGit {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

/// Caminhos de um arquivo para preparar ou tirar: renomeado leva o nome antigo junto.
fn caminhos_de(f: &GitFile) -> Vec<String> {
    let mut v = vec![f.path.clone()];
    v.extend(f.orig_path.clone());
    v
}

fn tipo(f: &GitFile, lado: Lado) -> Option<Kind> {
    if lado.staged() {
        f.staged
    } else {
        f.unstaged
    }
}

/// Os arquivos que aparecem na seção do lado.
fn do_lado(s: &Status, lado: Lado) -> impl Iterator<Item = &GitFile> {
    s.files.iter().filter(move |f| tipo(f, lado).is_some())
}

impl TelaGit {
    pub fn new(fonte: Fonte, guarda: GuardaGit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mensagem = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 4).placeholder("Mensagem (Ctrl+Enter)"));
        let nome_branch = cx.new(|cx| InputState::new(window, cx).placeholder("Nova branch"));
        let subs = vec![
            cx.observe(&mensagem, |_, _, cx| cx.notify()),
            cx.subscribe_in(&nome_branch, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.criar_branch(window, cx);
                }
                cx.notify();
            }),
        ];
        let sondagem = Sondagem::iniciar(RITMO, |this: &mut Self, _, cx| this.atualizar(cx), window, cx);
        TelaGit {
            fonte,
            guarda,
            foco: cx.focus_handle(),
            foco_divisor: cx.focus_handle(),
            estado: None,
            erro: String::new(),
            sondagem,
            ativa: true,
            travado: false,
            selecionado: None,
            vista: Vista::Alteracoes,
            ocupado: None,
            mensagem,
            modo: ModoCommit::Commit,
            menu_modo: false,
            recolhido: Recolhido::default(),
            altura_grafo: None,
            marcados: HashSet::new(),
            lista: ListState::new(0, ListAlignment::Top, px(200.)),
            itens_lista: RefCell::default(),
            branch_aberto: false,
            sobre_branch: Default::default(),
            sobre_modo: Default::default(),
            branches: None,
            rolagem_branches: ScrollHandle::new(),
            erro_branch: String::new(),
            nome_branch,
            iniciando: false,
            grafo: Paginada::default(),
            grafo_linhas: Vec::new(),
            grafo_carimbo: None,
            grafo_detalhe: Detalhe::default(),
            grafo_rolagem: ScrollHandle::new(),
            hover: Hover::default(),
            hovers: HashMap::new(),
            focos_linha: RefCell::default(),
            limites_linha: Rc::default(),
            arrasto: None,
            medidas: Rc::default(),
            historico: Paginada::default(),
            historico_detalhe: Detalhe::default(),
            pedido: Some(None),
            historico_rolagem: ScrollHandle::new(),
            detalhes: HashMap::new(),
            lendo_detalhe: HashSet::new(),
            giro: HashMap::new(),
            _subs: subs,
            _tarefas: Vec::new(),
        }
    }

    // ---- API da bancada ----

    pub fn estado(&self) -> Option<&Estado> {
        self.estado.as_ref()
    }

    pub fn vista(&self) -> Vista {
        self.vista
    }

    /// A tela Git está aberta: sem isso, grafo e histórico não consultam o Git (o status continua, para o badge).
    pub fn definir_ativa(&mut self, ativa: bool, cx: &mut Context<Self>) {
        self.ativa = ativa;
        self.talvez_carregar(cx);
        cx.notify();
    }

    /// Executores vivos: Receber e trocar/criar branch explicam a recusa.
    pub fn definir_travado(&mut self, travado: bool, cx: &mut Context<Self>) {
        self.travado = travado;
        cx.notify();
    }

    /// Alvo aberto no editor: marca a linha de diff (do mesmo lado), de conflito ou do arquivo do commit.
    pub fn definir_selecionado(&mut self, alvo: Option<Alvo>, cx: &mut Context<Self>) {
        if self.selecionado != alvo {
            self.selecionado = alvo;
            cx.notify();
        }
    }

    /// Pedido de histórico: abre a aba Histórico no projeto (`None`) ou no arquivo.
    pub fn pedir_historico(&mut self, caminho: Option<String>, cx: &mut Context<Self>) {
        self.pedido = Some(caminho);
        self.vista = Vista::Historico;
        self.talvez_carregar(cx);
        cx.notify();
    }

    /// A mensagem do commit (como se digitada).
    pub fn definir_mensagem(&mut self, texto: &str, window: &mut Window, cx: &mut Context<Self>) {
        let t = texto.to_string();
        self.mensagem.update(cx, |m, cx| m.set_value(t, window, cx));
        cx.notify();
    }

    pub fn mensagem(&self, cx: &App) -> String {
        self.mensagem.read(cx).value().to_string()
    }

    /// Commits carregados no grafo, na ordem da tela.
    pub fn grafo_commits(&self) -> &[GraphCommit] {
        self.grafo.commits()
    }

    /// Largura (em faixas) de cada linha do grafo.
    pub fn grafo_larguras(&self) -> Vec<usize> {
        self.grafo_linhas.iter().map(|l| l.largura).collect()
    }

    pub fn historico_commits(&self) -> &[GraphCommit] {
        self.historico.commits()
    }

    /// Clique num commit do grafo: abre os arquivos dele ali; de novo, recolhe.
    pub fn alternar_commit_do_grafo(&mut self, hash: &str, cx: &mut Context<Self>) {
        self.alternar_commit(true, hash, cx);
    }

    /// Quantos arquivos do commit aberto no grafo estão na tela (`None` sem commit aberto ou ainda lendo).
    pub fn arquivos_abertos_no_grafo(&self) -> Option<usize> {
        self.grafo_detalhe.arquivos_abertos()
    }

    pub fn arquivos_abertos_no_historico(&self) -> Option<usize> {
        self.historico_detalhe.arquivos_abertos()
    }

    /// Abre um commit na aba Histórico (a lista dele, como o clique na linha).
    pub fn abrir_commit_do_historico(&mut self, hash: &str, cx: &mut Context<Self>) {
        self.vista = Vista::Historico;
        self.abrir_commit(false, hash, cx);
    }

    pub fn mostrar_vista(&mut self, vista: Vista, cx: &mut Context<Self>) {
        self.vista = vista;
        self.talvez_carregar(cx);
        cx.notify();
    }

    /// Evento de executor: rodada imediata do status, mesmo sem foco.
    pub fn cutucar(&self) {
        self.sondagem.cutucar();
    }

    /// Relê o status agora; a tarefa termina quando a resposta chegou.
    pub fn atualizar(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let fonte = self.fonte.clone();
        let tarefa = cx.background_spawn(async move {
            let mut r = fonte.estado();
            // O core ordena por bytes; aqui reordena por `localeCompare` pt-BR.
            if let Ok(Estado::Repo { status }) = &mut r {
                status.files.sort_by(|a, b| orquestrador_ui::colagem::comparar(&a.path, &b.path));
            }
            r
        });
        cx.spawn(async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update(cx, |this, cx| this.receber(r, cx));
        })
    }

    /// Resposta do status: só notifica quando mudou (o poll igual não redesenha nada).
    fn receber(&mut self, r: Result<Estado, String>, cx: &mut Context<Self>) {
        match r {
            Ok(e) => {
                let mudou = self.estado.as_ref() != Some(&e);
                let tinha_erro = !self.erro.is_empty();
                self.erro.clear();
                if mudou {
                    self.estado = Some(e);
                    self.limpar_marcados();
                    cx.emit(EventoGit::Estado(self.estado.clone()));
                    self.talvez_carregar(cx);
                }
                if mudou || tinha_erro {
                    cx.notify();
                }
            }
            Err(e) => {
                if self.estado.is_some() || self.erro != e {
                    self.estado = None;
                    self.erro = e;
                    cx.emit(EventoGit::Estado(None));
                    cx.notify();
                }
            }
        }
    }

    fn limpar_marcados(&mut self) {
        let Some(Estado::Repo { status }) = &self.estado else { return };
        self.marcados.retain(|(lado, p)| status.files.iter().any(|f| &f.path == p && tipo(f, *lado).is_some()));
    }

    pub(crate) fn status(&self) -> Option<&Status> {
        match &self.estado {
            Some(Estado::Repo { status }) => Some(status),
            _ => None,
        }
    }

    /// Carrega o grafo e o histórico quando estão visíveis e a chave mudou desde a última carga.
    pub(crate) fn talvez_carregar(&mut self, cx: &mut Context<Self>) {
        if !self.ativa {
            return;
        }
        let Some(s) = self.status() else { return };
        if self.vista == Vista::Alteracoes && !self.recolhido.grafo {
            let carimbo = format!("{}|{}|{}|{}", s.head, s.branch, s.ahead, s.behind);
            if self.grafo_carimbo.as_ref() != Some(&carimbo) {
                self.grafo_carimbo = Some(carimbo);
                self.recarregar_grafo(cx);
            }
        }
        if self.vista == Vista::Historico {
            if let Some(escopo) = self.pedido.take() {
                self.recarregar_historico(escopo, cx);
            }
        }
    }

    /// Guarda uma tarefa viva e solta as que já terminaram.
    pub(crate) fn guardar(&mut self, tarefa: Task<()>) {
        self._tarefas.retain(|t| !t.is_ready());
        self._tarefas.push(tarefa);
    }

    pub(crate) fn giro(&mut self, chave: &'static str) {
        self.giro.insert(chave, std::time::Instant::now());
    }

    // ---- Ações ----

    /// Uma operação por vez, com a trava compartilhada. Libera no fim, sucesso ou erro; o status é relido de qualquer jeito.
    fn com_ocupado<R: Send + 'static>(
        &mut self,
        tipo: Ocupado,
        trabalho: impl FnOnce(&dyn crate::FonteGit) -> Result<R, String> + Send + 'static,
        depois: impl FnOnce(&mut Self, Result<R, String>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ocupado.is_some() || !self.guarda.entrar(window, cx) {
            return;
        }
        self.ocupado = Some(tipo);
        cx.notify();
        let fonte = self.fonte.clone();
        let tarefa = cx.background_spawn(async move { trabalho(&*fonte) });
        self.guardar(cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.ocupado = None;
                this.guarda.sair();
                if let Err(e) = &r {
                    comum::falha(e.clone(), cx);
                }
                depois(this, r, window, cx);
                cx.notify();
            });
            if let Ok(t) = this.update(cx, |this, cx| this.atualizar(cx)) {
                t.await;
            }
        }));
    }

    pub fn remoto(&mut self, tipo: Remoto, window: &mut Window, cx: &mut Context<Self>) {
        if tipo == Remoto::Pull && self.travado {
            comum::aviso(comum::TRAVADO, cx);
            return;
        }
        let feito = match tipo {
            Remoto::Fetch => "Busca concluída",
            Remoto::Pull => "Commits recebidos",
            Remoto::Push => "Enviado",
        };
        self.com_ocupado(
            Ocupado::Remoto(tipo),
            move |f| match tipo {
                Remoto::Fetch => f.fetch(),
                Remoto::Pull => f.pull(),
                Remoto::Push => f.push(),
            },
            move |this, r, _, cx| {
                this.grafo_carimbo = None;
                if let Ok(saida) = r {
                    comum::sucesso(feito, &comum::ultima_linha(&saida), cx);
                }
            },
            window,
            cx,
        );
    }

    /// Commit só com mensagem, algo preparado e nenhuma operação em andamento.
    fn pode_com(&self, mensagem: &str, preparados: bool) -> bool {
        !mensagem.trim().is_empty() && preparados && self.ocupado.is_none()
    }

    fn pode_commitar(&self, cx: &App) -> bool {
        let preparados = self.status().is_some_and(|s| do_lado(s, Lado::Preparadas).next().is_some());
        self.pode_com(&self.mensagem(cx), preparados)
    }

    /// Commit, e depois o push. Commit feito limpa a mensagem (se ainda é a enviada) mesmo se o envio falhar.
    pub fn commitar(&mut self, modo: ModoCommit, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pode_commitar(cx) {
            return;
        }
        let enviado = self.mensagem(cx);
        let msg = enviado.trim().to_string();
        let com_push = modo == ModoCommit::CommitPush;
        self.com_ocupado(
            Ocupado::Commit,
            move |f| {
                f.commit(&msg)?;
                Ok(if com_push { Some(f.push()) } else { None })
            },
            move |this, r, window, cx| {
                this.grafo_carimbo = None;
                let Ok(push) = r else { return };
                if this.mensagem(cx) == enviado {
                    this.mensagem.update(cx, |m, cx| m.set_value("", window, cx));
                }
                match push {
                    None => comum::sucesso("Commit criado", "", cx),
                    Some(Ok(saida)) => comum::sucesso("Enviado", &comum::ultima_linha(&saida), cx),
                    Some(Err(e)) => {
                        comum::falha(e, cx);
                        comum::aviso_longo(
                            "Commit criado, mas o envio falhou",
                            "Use Enviar no gráfico para tentar de novo. Não precisa commitar outra vez.",
                            cx,
                        );
                    }
                }
            },
            window,
            cx,
        );
    }

    /// Preparar ou tirar do preparo: lista vazia vale para tudo. Deu certo, a marcação some.
    pub fn preparar(&mut self, caminhos: Vec<String>, tirar: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.com_ocupado(
            Ocupado::Stage,
            move |f| if tirar { f.unstage(&caminhos) } else { f.stage(&caminhos) },
            |this, r, _, _| {
                if r.is_ok() {
                    this.marcados.clear();
                }
            },
            window,
            cx,
        );
    }

    /// Prepara (ou tira) a linha; marcada junto com outras, age sobre todas as marcadas da seção.
    pub fn preparar_linha(&mut self, f: &GitFile, lado: Lado, window: &mut Window, cx: &mut Context<Self>) {
        let lote = self.lote(f, lado);
        let escolhidos: Vec<String> = if lote.len() > 1 { lote.into_iter().flat_map(caminhos_de).collect() } else { caminhos_de(f) };
        self.preparar(escolhidos, lado.staged(), window, cx);
    }

    /// Os marcados do lado quando `f` é um deles; senão, nenhum.
    fn lote(&self, f: &GitFile, lado: Lado) -> Vec<&GitFile> {
        if !self.marcados.contains(&(lado, f.path.clone())) {
            return Vec::new();
        }
        let marcado = |x: &&GitFile| self.marcados.contains(&(lado, x.path.clone()));
        self.status().map(|s| do_lado(s, lado).filter(marcado).collect()).unwrap_or_default()
    }

    fn alvo_de(f: &GitFile, lado: Lado) -> Alvo {
        if tipo(f, lado) == Some(Kind::Conflicted) {
            Alvo::Conflito { caminho: f.path.clone() }
        } else {
            Alvo::Diff { lado, caminho: f.path.clone() }
        }
    }

    pub fn escolher_linha(&mut self, f: &GitFile, lado: Lado, ctrl: bool, cx: &mut Context<Self>) {
        let chave = (lado, f.path.clone());
        if ctrl {
            if !self.marcados.remove(&chave) {
                self.marcados.insert(chave);
            }
            cx.notify();
            return;
        }
        self.marcados = HashSet::from([chave]);
        cx.emit(EventoGit::AbrirAlvo { alvo: Self::alvo_de(f, lado), permanente: false });
        cx.notify();
    }

    fn iniciar_repositorio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.iniciando {
            return;
        }
        self.iniciando = true;
        cx.notify();
        let fonte = self.fonte.clone();
        let tarefa = cx.background_spawn(async move { fonte.init() });
        self.guardar(cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update_in(cx, |_, _, cx| {
                if let Err(e) = r {
                    comum::falha(e, cx);
                }
            });
            if let Ok(t) = this.update(cx, |this, cx| this.atualizar(cx)) {
                t.await;
            }
            let _ = this.update(cx, |this, cx| {
                this.iniciando = false;
                cx.notify();
            });
        }));
    }

    // ---- Branch ----

    fn abrir_branches(&mut self, abrir: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.branch_aberto = abrir;
        if abrir {
            // A lista reaberta começa no topo.
            self.rolagem_branches = ScrollHandle::new();
            self.branches = None;
            self.erro_branch.clear();
            self.nome_branch.update(cx, |i, cx| i.set_value("", window, cx));
            let fonte = self.fonte.clone();
            let tarefa = cx.background_spawn(async move { fonte.branches() });
            self.guardar(cx.spawn(async move |this, cx| {
                let r = tarefa.await;
                let _ = this.update(cx, |this, cx| {
                    if this.branch_aberto {
                        match r {
                            Ok(b) => this.branches = Some(b),
                            Err(e) => this.erro_branch = e,
                        }
                        cx.notify();
                    }
                });
            }));
        }
        cx.notify();
    }

    fn trocar_branch(&mut self, nome: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.branches.as_ref().is_some_and(|b| b.current == nome) {
            return;
        }
        self.mudar_branch(move |f| f.switch(&nome), window, cx);
    }

    fn criar_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nome = self.nome_branch.read(cx).value().trim().to_string();
        if nome.is_empty() {
            return;
        }
        self.mudar_branch(move |f| f.create_branch(&nome), window, cx);
    }

    /// Troca ou cria a branch; executores vivos explicam a recusa. Deu certo, o popup fecha.
    fn mudar_branch<R: Send + 'static>(
        &mut self,
        trabalho: impl FnOnce(&dyn crate::FonteGit) -> Result<R, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ocupado.is_some() {
            return;
        }
        if self.travado {
            comum::aviso(comum::TRAVADO, cx);
            return;
        }
        self.com_ocupado(Ocupado::Branch, trabalho, |this, r, _, _| {
            if r.is_ok() {
                this.branch_aberto = false;
            }
        }, window, cx);
    }

    // ---- Desenho ----

    fn abas(&self, contagem: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement {
        let aba = |id: &'static str, vista: Vista, rotulo: &'static str, extra: Option<String>, cx: &mut Context<Self>| {
            let ativa = self.vista == vista;
            div()
                .id(id)
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .px(px(8.))
                .cursor_pointer()
                .text_size(tema::TEXTO_BODY)
                .when(ativa, |d| d.text_color(cor::text_primary()).font_weight(gpui_kit::FontWeight::MEDIUM))
                .when(!ativa, |d| d.text_color(cor::text_secondary()).hover(|s| s.text_color(cor::text_primary())))
                .child(rotulo)
                .when_some(extra, |d, e| d.child(div().text_size(px(12.6)).opacity(0.7).child(e)))
                .when(ativa, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(cor::ink_white())))
                .on_click(cx.listener(move |this, _, _, cx| this.mostrar_vista(vista, cx)))
                .test_support()
        };
        div()
            .relative()
            .flex()
            .flex_none()
            .h(tema::FAIXA)
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(cor::hairline()))
            .child(aba("aba-alteracoes", Vista::Alteracoes, "Alterações", contagem.map(|n| format!("({n})")), cx))
            .child(aba("aba-historico", Vista::Historico, "Histórico", None, cx))
    }

    fn vazio(&self, estado: &Estado, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let texto = match estado {
            Estado::NoRepo => "A pasta aberta não tem um repositório Git. Inicialize um para usar os recursos do Git aqui: alterações, commits, branches e histórico.".to_string(),
            Estado::NoGit => "O Git não foi encontrado neste computador. Instale o Git e abra o app de novo.".to_string(),
            Estado::RepoAbove { root } => format!("Esta pasta está dentro do repositório {root}, que não é a raiz do projeto. O painel Git só funciona com a raiz do repositório aberta como projeto."),
            Estado::Repo { .. } => String::new(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .child(widgets::texto_pretty("git-vazio", texto, tema::TEXTO_LABEL, gpui_kit::FontWeight::NORMAL, window, cx).line_height(px(19.)).text_color(cor::text_tertiary()))
            .when(matches!(estado, Estado::NoRepo), |d| {
                d.child(
                    div()
                        .id("inicializar")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .h(tema::CAMPO)
                        .w_full()
                        .rounded(tema::RAIO_SM)
                        .bg(cor::ink_white())
                        .text_color(cor::pitch_black())
                        .text_size(tema::TEXTO_BODY)
                        .when(self.iniciando, |d| d.opacity(0.6).child(icone("icons/loader-circle.svg", 14., cor::pitch_black())))
                        .when(!self.iniciando, |d| d.cursor_pointer().hover(|s| s.bg(cor::ink_white_hover())))
                        .child("Inicializar repositório")
                        .on_click(cx.listener(|this, _, w, cx| this.iniciar_repositorio(w, cx)))
                        .test_support(),
                )
            })
    }

    /// A última animação pedida ao botão `chave`; passado o tempo dela, `icone_animado` desenha o ícone parado.
    pub(crate) fn anim(&self, chave: &'static str, tipo: comum::Animacao) -> Option<(comum::Animacao, std::time::Instant)> {
        self.giro.get(chave).map(|t| (tipo, *t))
    }

    /// O botão de atualizar, com o ícone na animação de `chave`; o clique fica com quem chama.
    pub(crate) fn botao_atualizar(&self, id: &'static str, chave: &'static str, medida: Medida, window: &mut Window) -> Stateful<Div> {
        let giro = self.anim(chave, comum::Animacao::Giro);
        let svg = comum::icone_animado("icons/refresh-cw.svg", 14., cor::text_tertiary(), giro, window);
        widgets::botao_icone(id, svg, medida, true)
    }

    fn cabecalho_branch(&self, s: &Status, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let titulo = format!("{} a enviar, {} a receber", comum::commits(s.ahead), comum::commits(s.behind));
        let seta = |c: &'static str| icone(c, 12., cor::text_tertiary());
        let botao_branch = self.sobre_branch.marcar(div()
            .id("branch")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .h(px(24.))
            .px(px(8.))
            .rounded(tema::RAIO_SM)
            .cursor_pointer()
            .hover(|d| d.bg(cor::fill_muted()))
            .child(icone("icons/git-branch.svg", 14., cor::text_primary()))
            .child(div().min_w_0().truncate().font_family(tema::FONTE_MONO).text_size(px(13.)).child(s.branch.clone()))
            .tooltip_texto(format!("Branch atual: {}. Trocar ou criar uma branch", s.branch))
            .on_click(cx.listener(|this, _, w, cx| {
                let abrir = !this.branch_aberto;
                this.abrir_branches(abrir, w, cx)
            })));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(12.))
            .pt(px(6.))
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(botao_branch)
                            .when(self.branch_aberto, |d| {
                                d.child(deferred(anchored().anchor(gpui_kit::Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(self.popup_branch(cx))).with_priority(1))
                            }),
                    )
                    .child(
                        div()
                            .id("ahead-behind")
                            .flex()
                            .flex_none()
                            .items_center()
                            .text_size(tema::TEXTO_LABEL)
                            .text_color(cor::text_tertiary())
                            .tooltip_texto(titulo)
                            .child(seta("icons/arrow-up.svg"))
                            .child(s.ahead.to_string())
                            .child(div().w(px(4.)))
                            .child(seta("icons/arrow-down.svg"))
                            .child(s.behind.to_string()),
                    )
                    .child(
                        self.botao_atualizar("atualizar-status", "status", Medida::Pequena, window)
                            .tooltip_texto("Atualizar status do Git")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.giro("status");
                                let t = this.atualizar(cx);
                                this.guardar(t);
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.ocupado.filter(|o| !matches!(o, Ocupado::Remoto(_))), |d, o| {
                d.child(comum::texto(o.texto(), cor::text_tertiary()))
            })
    }

    fn popup_branch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let desligado = self.ocupado.is_some();
        let mut corpo = comum::flutuante("popup-branch")
            .w(px(256.))
            .mt(px(4.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| {
                if !this.sobre_branch.sobre() {
                    this.abrir_branches(false, w, cx)
                }
            }));
        let texto = |t: String, c: Hsla| comum::texto(t, c).px(px(4.));
        if let Some(o) = self.ocupado {
            corpo = corpo.child(texto(o.texto().into(), cor::text_tertiary()));
        }
        if !self.erro_branch.is_empty() {
            corpo = corpo.child(texto(self.erro_branch.clone(), cor::signal_error()));
        }
        match &self.branches {
            None if self.erro_branch.is_empty() => corpo = corpo.child(texto("Lendo as branches…".into(), cor::text_tertiary())),
            None => {}
            Some(b) => {
                let mut lista = div()
                    .id("lista-branches")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .track_scroll(&self.rolagem_branches);
                for (i, nome) in b.local.iter().enumerate() {
                    let atual = *nome == b.current;
                    let nome2 = nome.clone();
                    lista = lista.child(
                        div()
                            .id(("branch-item", i))
                            .flex()
                            // Sem isto as linhas encolhem antes de a lista rolar.
                            .flex_none()
                            .items_center()
                            .gap(px(8.))
                            .h(px(24.))
                            .px(px(7.))
                            .rounded(tema::RAIO_XS)
                            .font_family(tema::FONTE_MONO)
                            .text_size(tema::TEXTO_LABEL)
                            .when(!desligado, |d| d.cursor_pointer().hover(|s| s.bg(cor::fill_hover())))
                            .when(desligado, |d| d.opacity(0.4))
                            .child(div().w(px(14.)).flex_none().when(atual, |d| d.child(icone("icons/check.svg", 14., cor::text_primary()))))
                            .child(div().min_w_0().truncate().child(nome.clone()))
                            .tooltip_texto(match self.ocupado {
                                Some(o) => o.texto().to_string(),
                                None if atual => "Branch atual".to_string(),
                                None => format!("Trocar para {nome}"),
                            })
                            .on_click(cx.listener(move |this, _, w, cx| this.trocar_branch(nome2.clone(), w, cx))),
                    );
                }
                corpo = corpo.child(div().relative().child(lista).child(barra::lista_vertical(&self.rolagem_branches)));
            }
        }
        let pode_criar = !desligado && !self.nome_branch.read(cx).value().trim().is_empty();
        corpo.child(
            div()
                .flex()
                .gap(px(4.))
                .child(div().flex_1().min_w_0().font_family(tema::FONTE_MONO).child(Input::new(&self.nome_branch).small().disabled(desligado)))
                .child(
                    div()
                        .id("criar-branch")
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(tema::RAIO_XS)
                        .bg(cor::ink_white())
                        .text_color(cor::pitch_black())
                        .text_size(tema::TEXTO_LABEL)
                        .when(!pode_criar, |d| d.opacity(0.4))
                        .when(pode_criar, |d| d.cursor_pointer())
                        .tooltip_texto("Cria a branch e troca para ela")
                        .child("Criar")
                        .on_click(cx.listener(|this, _, w, cx| this.criar_branch(w, cx))),
                ),
        )
    }

    fn bloco_commit(&self, s: &Status, cx: &mut Context<Self>) -> impl IntoElement {
        let preparados = do_lado(s, Lado::Preparadas).count();
        let texto = self.mensagem(cx);
        let pode = self.pode_com(&texto, preparados > 0);
        let dica = if preparados == 0 {
            "Prepare arquivos para commitar"
        } else if texto.trim().is_empty() {
            "Escreva a mensagem do commit"
        } else {
            ""
        };
        let (fundo, frente, hover) = if pode {
            (cor::ink_white(), cor::pitch_black(), cor::ink_white_hover())
        } else {
            (cor::fill_hover(), cor::text_secondary(), gpui_kit::rgba(0xffffff26).into())
        };
        let commitando = self.ocupado == Some(Ocupado::Commit);
        let modo = self.modo;
        let campo = div()
            .capture_action(cx.listener(|this, a: &Enter, w, cx| {
                if a.secondary {
                    cx.stop_propagation();
                    let m = this.modo;
                    this.commitar(m, w, cx);
                }
            }))
            .child(
                Textarea::new(&self.mensagem)
                    .bordered(false)
                    .appearance(false)
                    .aria_label(format!("Mensagem do commit (Ctrl+Enter: {})", modo.rotulo()))
                    .rounded(tema::RAIO_XS)
                    .bg(cor::fill_muted())
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .min_h(px(28.))
                    .xsmall()
                    .px(px(2.))
                    .py(px(5.)),
            );
        let botao = div()
            .relative()
            .flex()
            .h(px(28.))
            .rounded(px(2.))
            .overflow_hidden()
            .bg(fundo)
            .text_color(frente)
            .child(
                div()
                    .id("commit")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .px(px(4.))
                    .text_size(px(13.))
                    .when(pode && !commitando, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                    .child(icone(if commitando { "icons/loader-circle.svg" } else { "icons/check.svg" }, 16., frente))
                    .child(div().truncate().child(modo.rotulo()))
                    .tooltip_texto(if dica.is_empty() { modo.rotulo() } else { dica })
                    .on_click(cx.listener(move |this, _, w, cx| this.commitar(modo, w, cx))),
            )
            .child(div().my(px(5.)).w(px(1.)).bg(frente).opacity(0.4))
            .child(self.sobre_modo.marcar(
                div()
                    .id("modo-commit")
                    .flex()
                    .flex_none()
                    .w(px(26.))
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(icone("icons/chevron-down.svg", 16., frente))
                    .tooltip_texto("Escolher a ação do commit")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_modo = !this.menu_modo;
                        cx.notify();
                    })),
            ));
        let menu = self.menu_modo.then(|| {
            let item = |m: ModoCommit, cx: &mut Context<Self>| {
                div()
                    .id(m.rotulo())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(tema::ITEM_MENU)
                    .px(px(8.))
                    .rounded(tema::RAIO_MENU)
                    .text_size(tema::TEXTO_MENU)
                    .cursor_pointer()
                    .hover(|s| s.bg(cor::fill_hover()))
                    .child(div().w(px(14.)).when(self.modo == m, |d| d.child(icone("icons/check.svg", 14., cor::text_primary()))))
                    .child(m.rotulo())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.modo = m;
                        this.menu_modo = false;
                        cx.notify();
                    }))
            };
            deferred(
                anchored().anchor(gpui_kit::Anchor::TopRight).child(
                    comum::flutuante("menu-modo")
                        .mt(px(4.))
                        .p(px(4.))
                        .min_w(px(160.))
                        .flex()
                        .flex_col()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            if !this.sobre_modo.sobre() {
                                this.menu_modo = false;
                                cx.notify();
                            }
                        }))
                        .child(item(ModoCommit::Commit, cx))
                        .child(item(ModoCommit::CommitPush, cx)),
                ),
            )
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .px(px(12.))
            .py(px(4.))
            .child(campo)
            .child(div().flex().flex_col().items_end().child(div().w_full().child(botao)).children(menu))
            .when(preparados == 0, |d| d.child(comum::texto(dica, cor::text_tertiary())))
    }

    fn itens(&self, s: &Status) -> Vec<Item> {
        let mut v = Vec::new();
        let indices = |lado: Lado| -> Vec<usize> {
            s.files.iter().enumerate().filter(|(_, f)| tipo(f, lado).is_some()).map(|(i, _)| i).collect()
        };
        let (preparadas, alteracoes) = (indices(Lado::Preparadas), indices(Lado::Alteracoes));
        if !preparadas.is_empty() {
            v.push(Item::Cabecalho(Lado::Preparadas));
            if !self.recolhido.preparadas {
                v.extend(preparadas.iter().map(|&i| Item::Arquivo(Lado::Preparadas, i)));
            }
        }
        v.push(Item::Cabecalho(Lado::Alteracoes));
        if !self.recolhido.alteracoes {
            if alteracoes.is_empty() {
                v.push(Item::Vazio);
            }
            v.extend(alteracoes.iter().map(|&i| Item::Arquivo(Lado::Alteracoes, i)));
        }
        v
    }

    fn cabecalho_secao(&self, lado: Lado, n: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let staged = lado.staged();
        let recolhida = if staged { self.recolhido.preparadas } else { self.recolhido.alteracoes };
        let rotulo = if staged { "Tirar todas do preparo" } else { "Preparar todas" };
        let habilitada = self.ocupado.is_none() && n > 0;
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(LINHA))
            .pr(px(8.))
            .child(
                comum::titulo_secao(
                    if staged { "secao-preparadas" } else { "secao-alteracoes" },
                    if staged { "Preparadas" } else { "Alterações" },
                    !recolhida,
                )
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .rounded_full()
                            .bg(cor::fill_hover())
                            .px(px(5.))
                            .text_size(px(11.))
                            .line_height(px(18.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(n.to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if staged {
                            this.recolhido.preparadas = !this.recolhido.preparadas;
                        } else {
                            this.recolhido.alteracoes = !this.recolhido.alteracoes;
                        }
                        cx.notify();
                    })),
            )
            .child(
                acao_secao(if staged { "tirar-todas" } else { "preparar-todas" }, if staged { "icons/minus.svg" } else { "icons/plus.svg" }, habilitada)
                    .tooltip_texto(rotulo)
                    .on_click(cx.listener(move |this, _, w, cx| this.preparar(Vec::new(), staged, w, cx))),
            )
            .into_any_element()
    }

    fn linha_arquivo(
        &self,
        f: &GitFile,
        lado: Lado,
        i: usize,
        marcados_do_lado: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let Some(k) = tipo(f, lado) else { return div().into_any_element() };
        let staged = lado.staged();
        let completo = comum::caminho_completo(&f.path, f.orig_path.as_deref());
        let aberta = match &self.selecionado {
            Some(Alvo::Conflito { caminho }) => *caminho == f.path && k == Kind::Conflicted,
            Some(Alvo::Diff { lado: l, caminho }) => *l == lado && *caminho == f.path,
            _ => false,
        };
        let marcado = self.marcados.contains(&(lado, f.path.clone()));
        let marcados_aqui = if marcado { marcados_do_lado } else { 0 };
        let lote = marcados_aqui > 1;
        let rotulo_menu = format!("{}{}", if staged { "Tirar do preparo" } else { "Preparar" }, if lote { format!(" ({marcados_aqui})") } else { String::new() });
        let ocupado = self.ocupado.is_some();
        let c = cor_tipo(k);
        let grupo: SharedString = format!("linha-{}-{i}", if staged { "p" } else { "a" }).into();
        let arquivo = Rc::new(f.clone());
        let (f2, f3, f4, menu_f) = (arquivo.clone(), arquivo.clone(), arquivo.clone(), arquivo);
        let entidade = cx.entity();
        let chave_foco = format!("{}:{}", if staged { "p" } else { "a" }, f.path);
        let (linha, foco_l) = self.linha_com_menu(div().id((if staged { "arquivo-p" } else { "arquivo-a" }, i)), chave_foco, cx);
        let focado = foco_l.is_focused(window);
        linha
            .group(grupo.clone())
            .w_full()
            .flex()
            .items_center()
            .h(px(LINHA))
            .pr(px(8.))
            .relative()
            .hover(|d| d.bg(cor::fill_muted()))
            .when(aberta, comum::marca_aberta)
            .when(marcado, |d| d.border_1().border_color(gpui_kit::rgba(0x6f6f6f66)))
            .context_menu(move |menu, _, _| {
                let (e1, e2, e3) = (entidade.clone(), entidade.clone(), entidade.clone());
                let (fa, fb, fc) = (menu_f.clone(), menu_f.clone(), menu_f.clone());
                let menu = menu.item(
                    PopupMenuItem::new(if k == Kind::Conflicted { "Resolver conflito" } else { "Revisar alterações" }).on_click(
                        move |_, _, cx| e1.update(cx, |_, cx| cx.emit(EventoGit::AbrirAlvo { alvo: TelaGit::alvo_de(&fa, lado), permanente: true })),
                    ),
                );
                let menu = if k == Kind::Deleted {
                    menu
                } else {
                    menu.item(PopupMenuItem::new("Abrir arquivo").on_click(move |_, _, cx| {
                        e2.update(cx, |_, cx| cx.emit(EventoGit::AbrirArquivo { caminho: fb.path.clone(), permanente: true }))
                    }))
                };
                menu.item(PopupMenuItem::new(rotulo_menu.clone()).disabled(ocupado).on_click(move |_, w, cx| {
                    e3.update(cx, |this, cx| this.preparar_linha(&fc, lado, w, cx))
                }))
            })
            .child(
                div()
                    .id("abrir")
                    .cursor_pointer()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(20.))
                    .pr(px(4.))
                    .text_size(px(13.))
                    .tooltip_texto(format!("{completo}: {}. Ver alterações (duplo clique abre de vez; Ctrl+clique marca)", palavra(k)))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&foco_l, cx))
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        if e.click_count() >= 2 {
                            cx.emit(EventoGit::AbrirAlvo { alvo: TelaGit::alvo_de(&f2, lado), permanente: true });
                        } else {
                            this.escolher_linha(&f2, lado, e.modifiers().control || e.modifiers().platform, cx);
                        }
                    }))
                    .children(comum::nome_e_pasta(&f.path, c)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(px(48.))
                    .justify_end()
                    .items_center()
                    .invisible()
                    .group_hover(grupo, |s| s.visible())
                    // `group-focus-within`: com a linha focada, as ações aparecem como no hover.
                    .when(focado, |d| d.visible())
                    .when(k != Kind::Deleted, |d| {
                        d.child(acao("abrir-editor", "icons/square-arrow-out-up-right.svg", true).tooltip_texto("Abrir no editor").on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(EventoGit::AbrirArquivo { caminho: f3.path.clone(), permanente: true })),
                        ))
                    })
                    .child(
                        acao("stage-linha", if staged { "icons/minus.svg" } else { "icons/plus.svg" }, !ocupado)
                            .tooltip_texto(if staged { "Tirar do preparo" } else { "Preparar" })
                            .on_click(cx.listener(move |this, _, w, cx| this.preparar_linha(&f4, lado, w, cx))),
                    ),
            )
            .child(
                div()
                    .id("letra")
                    .w(px(16.))
                    .flex_none()
                    .text_center()
                    .text_size(tema::TEXTO_LABEL)
                    .text_color(c)
                    .tooltip_texto(palavra(k))
                    .child(letra(k)),
            )
            .into_any_element()
    }

    /// Foco da linha `chave` (entra na ordem do Tab).
    fn foco_linha(&self, chave: &str, cx: &mut App) -> FocusHandle {
        if let Some(f) = self.focos_linha.borrow().get(chave) {
            return f.clone();
        }
        self.focos_linha.borrow_mut().entry(chave.to_string()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    /// Liga numa linha o foco, o menu pelo teclado e o registro de onde ela foi desenhada.
    pub(crate) fn linha_com_menu(
        &self,
        linha: Stateful<Div>,
        chave: String,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, FocusHandle) {
        let foco = self.foco_linha(&chave, cx);
        let (registro, chave_limites) = (self.limites_linha.clone(), chave.clone());
        let linha = linha
            .track_focus(&foco)
            .on_action(cx.listener(move |this, _: &MenuContexto, window, cx| this.menu_pelo_teclado(&chave, window, cx)))
            .child(comum::medir(move |b, _, _| {
                registro.borrow_mut().insert(chave_limites, b);
            }));
        (linha, foco)
    }

    /// O menu de contexto da linha focada pelo teclado: o Chromium abre o `contextmenu` no centro do elemento focado, e o
    /// menu do Kit abre num clique direito, então o clique é simulado ali.
    fn menu_pelo_teclado(&self, chave: &str, window: &mut Window, cx: &mut App) {
        let Some(b) = self.limites_linha.borrow().get(chave).copied() else { return };
        let centro = b.center();
        window.defer(cx, move |window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                    button: MouseButton::Right,
                    position: centro,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        });
    }

    fn lista_arquivos(&self, s: &Status, cx: &mut Context<Self>) -> impl IntoElement {
        let itens = Rc::new(self.itens(s));
        let n = itens.len();
        {
            let mut antes = self.itens_lista.borrow_mut();
            if *antes != *itens {
                self.lista.splice(0..antes.len(), n);
                *antes = (*itens).clone();
            }
        }
        // (arquivos, marcados) de cada lado, contados uma vez por quadro: por linha seria quadrático.
        let [preparadas, alteracoes] = [Lado::Preparadas, Lado::Alteracoes].map(|lado| {
            let marcados = do_lado(s, lado).filter(|f| self.marcados.contains(&(lado, f.path.clone()))).count();
            (do_lado(s, lado).count(), marcados)
        });
        let medidas = self.medidas.clone();
        let rolagem = RolagemArquivos { lista: self.lista.clone(), vazio: itens.iter().position(|i| *i == Item::Vazio) };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .flex_basis(px(0.))
            .min_h(px(0.))
            .child(
                // Lista virtual com alturas próprias: as linhas têm 22 px e o "Nenhuma alteração." a altura de um
                // parágrafo (12 px com `line-height` 1,5715 e 4 px em cima e embaixo).
                list(
                    self.lista.clone(),
                    cx.processor(move |this, i: usize, window, cx| {
                        let Some(s) = this.status() else { return div().into_any_element() };
                        let do_quadro = |l: Lado| if l.staged() { preparadas } else { alteracoes };
                        match itens.get(i).copied() {
                            Some(Item::Cabecalho(l)) => this.cabecalho_secao(l, do_quadro(l).0, cx),
                            Some(Item::Arquivo(l, i)) => this.linha_arquivo(&s.files[i], l, i, do_quadro(l).1, window, cx),
                            Some(Item::Vazio) => div()
                                .w_full()
                                .px(px(20.))
                                .py(px(4.))
                                .text_size(tema::TEXTO_LABEL)
                                .line_height(px(TEXTO_VAZIO))
                                .text_color(cor::text_tertiary())
                                .child("Nenhuma alteração.")
                                .into_any_element(),
                            None => div().into_any_element(),
                        }
                    }),
                )
                .size_full(),
            )
            .child(comum::medir(move |b, _, _| {
                let (_, g) = medidas.get();
                medidas.set((f32::from(b.size.height), g));
            }))
            .child(barra::lista_vertical(&rolagem))
    }
}

impl Render for TelaGit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.conteudo(window, cx).test_support()
    }
}

impl TelaGit {
    fn conteudo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let raiz = div()
            .id("tela-git")
            .key_context("TelaGit")
            .track_focus(&self.foco)
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(cor::pitch_black())
            .text_color(cor::text_primary())
            .font_family(tema::FONTE)
            .when(self.arrasto.is_some(), |d| {
                d.cursor_row_resize()
                    .on_mouse_move(cx.listener(|this, e: &gpui_kit::MouseMoveEvent, _, cx| this.mover_divisor(f32::from(e.position.y), cx)))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.arrasto = None;
                        cx.notify();
                    }))
            });
        if let Some(e) = &self.estado {
            if !matches!(e, Estado::Repo { .. }) {
                return raiz.child(self.vazio(e, window, cx));
            }
        }
        let contagem = self.status().map(|s| s.files.len());
        let raiz = raiz.child(self.abas(contagem, cx));
        if self.vista == Vista::Historico {
            return raiz.child(self.historico(window, cx));
        }
        let Some(s) = self.status() else {
            let texto = if self.erro.is_empty() { "Lendo o Git…".to_string() } else { self.erro.clone() };
            return raiz.child(comum::nota(texto, !self.erro.is_empty()).py(px(12.)));
        };
        raiz.child(self.cabecalho_branch(s, window, cx))
            .child(self.bloco_commit(s, cx))
            .child(self.lista_arquivos(s, cx))
            .children(self.secao_grafo(s, window, cx))
            .children(self.cartao_hover(cx))
    }
}
