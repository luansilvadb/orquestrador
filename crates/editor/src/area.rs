//! A coluna central do editor: até dois grupos de abas lado a lado, cada
//! aba um arquivo (editor do Kit), um rascunho sem caminho, um Markdown com Preview ou um conteúdo de outro tipo (diff,
//! commit, conflito, mídia) que a bancada fornece por [`FabricaConteudo`]. Buffers e rascunhos são do documento
//! (`doc_id`), não da aba. API pública e eventos em `README.md`.
use crate::armazem::{
    self, chave_conflito, codificar_recuperacao, decodificar_recuperacao, ler_recuperacao, normalizar_quebras, para_disco,
    ArquivoChaves, Buffer, BufferRecuperado, Chaves, RascunhoConflito, Recuperacao, Rolagem,
};
use crate::barra_rolagem::BarraDoEditor;
use crate::caminhos::{absoluto_no_projeto, Cursor};
use orquestrador_ui::caminhos::{self, dividir, eh_absoluto, mesmo_caminho, nome_arquivo, relativo_a, resto_sob, trocar_base, TipoCopia};
use crate::documento::{self, Comando, ComTemaDoEditor, Documento};
use crate::linguagem::eh_markdown;
use crate::modelo::{self as m, Alvo, Escopo, Grupo, Vista, Workspace};
use crate::{abrir_rapido, formatar, migalhas, minimapa};
use gpui::{
    anchored, deferred, div, prelude::*, px, AnyElement, AnyView, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, SharedString, Subscription, Task,
    WeakEntity, Window,
};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Editor, EditorState, Input, InputEvent, InputState, RopeExt as _};
use gpui_kit::component::Sizable as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use orquestrador_core::ide::files;
use orquestrador_ui::avisos::{self, Aviso};
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::{self, icone, item_menu, TooltipTexto};
use orquestrador_ui::{icone_arquivo, Aba, EstadoFaixa, EstadoLista, FaixaAbas, ItemLista, ListaAbas, MoverAba};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

mod git;
mod pre;
mod teclado;
use teclado::{Atalho, Segunda};

/// Intervalo da consulta ao disco das abas ativas.
pub const CONSULTA: Duration = Duration::from_millis(2500);
const PROPORCAO_PADRAO: f32 = 0.5;
/// Começo do aviso com os arquivos que o Salvar Tudo (ou o fechar) não salvou.
const FALHA_AO_SALVAR: &str = "Não foi possível salvar:";
/// A faixa do rascunho sujo com outra versão no disco.
const MUDOU_NO_DISCO: &str = "O arquivo mudou no disco e você tem alterações.";
/// Novas tentativas de gravar um arquivo em uso por outro programa (cerca de 1 s).
const TENTATIVAS_EM_USO: usize = 10;
const ESPERA_EM_USO: Duration = Duration::from_millis(100);
const ESPERA_RECUPERACAO: Duration = Duration::from_millis(400);
/// Quanto a tecla seguinte ao Ctrl+K ainda é do acorde.
const PRAZO_ACORDE: Duration = Duration::from_millis(1500);

/// Marca no `App` que os atalhos do editor e do Preview, que são globais, já foram registrados.
struct AtalhosRegistrados;
impl gpui::Global for AtalhosRegistrados {}

/// Onde os editores de [`AreaEditor::new`] guardam a recuperação.
struct ArquivoDeRecuperacao(Option<PathBuf>);
impl gpui::Global for ArquivoDeRecuperacao {}

/// Diz em que arquivo os editores de [`AreaEditor::new`] guardam a recuperação (`None`: só em memória). Quem monta o app
/// escolhe: sem um arquivo padrão aqui, um teste não tem como cair nos dados reais do usuário.
pub fn instalar_recuperacao(arquivo: Option<PathBuf>, cx: &mut App) {
    cx.set_global(ArquivoDeRecuperacao(arquivo));
}

/// Avisos para a bancada.
#[derive(Clone, Debug, PartialEq)]
pub enum EventoEditor {
    /// Alvo da aba ativa no grupo focado mudou (a barra do Git marca o diff aberto).
    AbaAtiva(Option<Alvo>),
    /// Gravação no disco feita pelo editor (Ctrl+S, salvar tudo, comparação, resolução).
    Salvo,
    /// Uma operação mexeu em arquivos do repositório: a bancada atualiza o Git.
    AtualizarGit,
    /// "Revelar no Explorer" da aba.
    RevelarNoExplorer(String),
    /// Quantos grupos existem (1 ou 2).
    Grupos(usize),
    /// Layout da bancada guardado na recuperação, entregue uma vez na montagem.
    RestaurarLayout(String),
}

/// Opções de abertura (`OpenOptions`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Abertura {
    pub permanente: bool,
    pub linha: Option<u64>,
    pub coluna: Option<u64>,
    pub lado: Option<Grupo>,
}

/// Conteúdo de uma aba que não é texto (diff, commit, conflito, mídia): a bancada devolve a vista para o alvo, ou
/// `None` quando não é dela. Chamada uma vez por aba; a vista fica guardada enquanto a aba existir.
pub type FabricaConteudo = Rc<dyn Fn(&Alvo, &mut Window, &mut App) -> Option<AnyView>>;

/// Chamado quando o editor descarta o rascunho de um conflito (descartar no "fechar com não salvos" ou tudo): a vista
/// do conflito relê o arquivo (`VisaoConflito::carregar(true, ..)`).
pub type AoDescartarConflito = Rc<dyn Fn(&str, &mut Window, &mut App)>;

type AoSalvar = Box<dyn FnOnce(&mut AreaEditor, bool, &mut Window, &mut Context<AreaEditor>)>;

/// Por que a leitura não trouxe texto para o editor.
#[derive(Clone, Debug, PartialEq)]
enum Situacao {
    Erro(String),
    Binario,
    Grande,
}

impl Situacao {
    /// O arquivo lido, se é texto que se mostra; senão, por que não.
    fn do_lido(r: Result<files::Content, String>) -> Result<files::Content, Situacao> {
        match r.map_err(Situacao::Erro)? {
            f if f.binary => Err(Situacao::Binario),
            f if f.too_large => Err(Situacao::Grande),
            f => Ok(f),
        }
    }
}

/// Versão do disco diferente de um rascunho sujo: a tela oferece comparar, nunca troca sozinha.
#[derive(Clone, Debug, PartialEq)]
struct VersaoDisco {
    texto: String,
    bom: bool,
    somente_leitura: bool,
}

/// Tudo o que a área guarda de um documento (`doc_id`), num lugar só: sai junto com a aba.
#[derive(Default)]
struct EstadoDoc {
    /// Texto e editor; sem ele, o arquivo está sendo lido ou não tem texto para mostrar.
    doc: Option<Documento>,
    situacao: Option<Situacao>,
    disco: Option<VersaoDisco>,
    /// Última gravação recusada. Fica até salvar ou até não haver o que salvar; a releitura do disco não apaga.
    erro_gravacao: Option<String>,
    /// Gravação em curso (ou o diálogo do rascunho aberto) e quem pediu para salvar durante ela.
    gravando: Option<Vec<AoSalvar>>,
    cursor: Option<Cursor>,
    rolagem: Option<Rolagem>,
    git: crate::gutter_git::EstadoGit,
    assinatura: Option<Subscription>,
    /// A barra de rolagem do editor, desenhada por cima do minimapa.
    barra: BarraDoEditor,
}

impl EstadoDoc {
    /// Texto e disco voltaram a concordar: saem a faixa de comparação, a nota de leitura e o erro de gravação.
    fn alinhado_ao_disco(&mut self) {
        self.disco = None;
        self.situacao = None;
        self.erro_gravacao = None;
    }

    /// O texto da faixa de avisos no alto da aba, e se nele há um erro. O erro de leitura entra quando ainda há o texto de
    /// antes; sem ele, quem o diz é a nota no lugar do editor.
    fn notas(&self) -> Option<(String, bool)> {
        let de_leitura = match &self.situacao {
            Some(Situacao::Erro(e)) => Some(e.as_str()),
            _ => None,
        };
        let erros: Vec<&str> = de_leitura.into_iter().chain(self.erro_gravacao.as_deref()).collect();
        let somente_leitura = self.doc.as_ref().is_some_and(|d| d.buffer.read_only());
        let mut notas = Vec::from_iter(somente_leitura.then_some("Arquivo não está em UTF-8; somente leitura."));
        notas.extend(&erros);
        (!notas.is_empty()).then(|| (notas.join(" "), !erros.is_empty()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ModoComparacao {
    Manter,
    Usar,
}

struct Comparacao {
    doc_id: String,
    caminho: String,
    modo: ModoComparacao,
    disco: VersaoDisco,
    rascunho: String,
    /// Disco contra rascunho, calculado ao abrir.
    linhas: Vec<(crate::comparar::Linha, SharedString)>,
    rolagem: gpui::ScrollHandle,
}

type Resposta = Box<dyn FnOnce(&mut AreaEditor, Option<&'static str>, &mut Window, &mut Context<AreaEditor>)>;

struct Pergunta {
    titulo: SharedString,
    corpo: SharedString,
    acoes: Vec<(&'static str, &'static str, bool)>,
    resposta: Option<Resposta>,
}

struct IrPara {
    campo: Entity<InputState>,
    erro: Option<String>,
    doc_id: String,
    _sub: Subscription,
}

/// A coluna central do editor.
pub struct AreaEditor {
    projeto: String,
    ativo: bool,
    ws: Workspace,
    docs: HashMap<String, EstadoDoc>,
    conflitos: std::collections::BTreeMap<String, RascunhoConflito>,
    conteudos: HashMap<String, AnyView>,
    /// O Preview de cada aba de Markdown (por id da aba): busca, sumário e rolagem sobrevivem à troca de vista.
    previas: HashMap<String, Entity<crate::markdown::Previa>>,
    fabrica: Option<FabricaConteudo>,
    fonte_git: Option<std::sync::Arc<dyn crate::gutter_git::FonteGutter>>,
    pre_leituras: HashMap<String, pre::PreLeitura>,
    ao_descartar_conflito: Option<AoDescartarConflito>,
    proporcao: f32,
    /// O texto do aviso e se ele é o de falha ao salvar, que um salvamento sem falhas retira.
    aviso: Option<(String, bool)>,
    layout: Option<String>,
    faixas: [EstadoFaixa; 2],
    listas: [EstadoLista; 2],
    pergunta: Option<Pergunta>,
    comparacao: Option<Comparacao>,
    ir_para: Option<IrPara>,
    abrir_rapido: Option<(Entity<abrir_rapido::AbrirRapido>, Subscription)>,
    migalha: Option<migalhas::Seletor>,
    arrasto_divisor: Option<(f32, f32, f32)>,
    largura: f32,
    acorde: Option<std::time::Instant>,
    /// A tecla em curso é a segunda de um acorde, já resolvida antes dos atalhos: em [`Self::tecla`] não vale de novo.
    segunda_em_curso: bool,
    armazenamento: Rc<RefCell<dyn Chaves>>,
    intocado: bool,
    ultimo_alvo: Option<Option<Alvo>>,
    ultimo_grupos: usize,
    revelado: [Option<(String, usize)>; 2],
    arrasto_aba: Option<(Grupo, String)>,
    caixas_faixa: [Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>; 2],
    ponteiro: gpui::Point<gpui::Pixels>,
    pub foco: FocusHandle,
    tarefa_recuperacao: Option<Task<()>>,
    _consulta: Task<()>,
    _interceptador: Subscription,
}

impl EventEmitter<EventoEditor> for AreaEditor {}

impl Focusable for AreaEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

fn idx(g: Grupo) -> usize {
    match g {
        Grupo::A => 0,
        Grupo::B => 1,
    }
}

fn novo_doc_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("doc-{t:x}-{}", N.fetch_add(1, Ordering::Relaxed))
}

/// Mesmo nome em pastas diferentes: a pasta vira o detalhe da aba.
fn detalhes(caminhos: &[&str]) -> HashMap<String, String> {
    let mut conta: HashMap<&str, usize> = HashMap::new();
    for c in caminhos {
        *conta.entry(nome_arquivo(c)).or_default() += 1;
    }
    caminhos
        .iter()
        .map(|c| {
            let d = if conta[nome_arquivo(c)] > 1 {
                let (pasta, _) = dividir(c);
                if pasta.is_empty() { "raiz".to_string() } else { pasta.to_string() }
            } else {
                String::new()
            };
            (c.to_string(), d)
        })
        .collect()
}

/// Nome curto nos avisos.
fn nome_de(a: &Alvo) -> String {
    match a {
        Alvo::Draft { num, .. } => m::nome_rascunho(*num),
        a => nome_arquivo(a.caminho().unwrap_or("")).to_string(),
    }
}

fn rotulo_lado(side: m::Lado) -> &'static str {
    if side == m::Lado::Staged { "preparadas" } else { "alterações" }
}

fn hash_curto(hash: &str) -> &str {
    &hash[..hash.len().min(7)]
}

/// Texto da aba na lista e na dica.
pub fn rotulo(a: &Alvo) -> String {
    match a {
        Alvo::File { path, .. } => path.clone(),
        Alvo::Diff { side, path } => format!("{path} ({})", rotulo_lado(*side)),
        Alvo::Commit { hash, path } => format!("{path} @ {}", hash_curto(hash)),
        Alvo::Conflict { path } => format!("{path} (conflito)"),
        Alvo::Draft { num, .. } => m::nome_rascunho(*num),
    }
}

/// Título curto da aba.
pub fn titulo(a: &Alvo) -> String {
    match a {
        Alvo::Draft { num, .. } => m::nome_rascunho(*num),
        Alvo::File { path, .. } => nome_arquivo(path).to_string(),
        Alvo::Diff { side, path } => format!("{} · {}", nome_arquivo(path), rotulo_lado(*side)),
        Alvo::Commit { hash, path } => format!("{} · {}", hash_curto(hash), nome_arquivo(path)),
        Alvo::Conflict { path } => format!("{} · conflito", nome_arquivo(path)),
    }
}

/// X de 20 px à direita da aba, visível na ativa e com o ponteiro sobre a aba (`grupo`); com alteração não salva, o ponto
/// fica no lugar dele até o ponteiro chegar. O ● da Inter é maior que ~6 px, então o ponto é desenhado.
fn fechar_ou_modificado(
    id: impl Into<gpui::ElementId>, grupo: impl Into<SharedString>, ativa: bool, modificado: bool,
    ao_fechar: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let grupo: SharedString = grupo.into();
    div().absolute().right(px(4.)).top_0().bottom_0().flex().items_center().child(
        div()
            .relative()
            .size(px(20.))
            .when(modificado, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .group_hover(grupo.clone(), |s| s.opacity(0.))
                        .child(div().mt(px(2.)).size(px(6.5)).rounded_full().bg(cor::text_primary())),
                )
            })
            .child(
                div()
                    .id(id)
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(tema::RAIO_MENU)
                    .cursor_pointer()
                    .hover(|s| s.bg(cor::fill_hover()))
                    .when(!ativa || modificado, |d| d.opacity(0.))
                    .group_hover(grupo, |s| s.opacity(1.))
                    .tooltip_texto("Fechar (Ctrl+F4)")
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |e, w, cx| {
                        cx.stop_propagation();
                        ao_fechar(e, w, cx);
                    })
                    .child(icone(orquestrador_ui::recursos::icone::FECHAR, 16., cor::text_secondary())),
            ),
    )
}

fn icone_alvo(a: &Alvo, tamanho: f32) -> AnyElement {
    match a {
        Alvo::Draft { .. } => icone(orquestrador_ui::recursos::icone::ARQUIVOS, tamanho, cor::text_secondary())
            .path("icons/file-text.svg")
            .into_any_element(),
        a => gpui::img(icone_arquivo(a.caminho().unwrap_or(""), false, false)).size(px(tamanho)).flex_none().into_any_element(),
    }
}

/// Alfinete na aba fixada; senão, o ícone do alvo.
fn icone_aba(t: &m::Aba) -> AnyElement {
    if t.pinned { icone("icons/pin.svg", 16., cor::text_secondary()).into_any_element() } else { icone_alvo(&t.alvo, 16.) }
}

/// O detalhe da aba em [`detalhes`]; vazio quando não há.
fn detalhe_de(det: &HashMap<String, String>, a: &Alvo) -> String {
    a.caminho().and_then(|p| det.get(p)).cloned().unwrap_or_default()
}

/// Item de menu que roda `f` na área; desabilitado, fica sem o atalho.
fn item_de_menu(
    ent: &WeakEntity<AreaEditor>, rotulo: &'static str, atalho: &'static str, ok: bool,
    f: impl Fn(&mut AreaEditor, &mut Window, &mut Context<AreaEditor>) + 'static,
) -> PopupMenuItem {
    let e = ent.clone();
    PopupMenuItem::element(item_menu(rotulo, if ok { atalho } else { "" })).disabled(!ok).on_click(move |_, window, cx| {
        let _ = e.update(cx, |a, cx| f(a, window, cx));
    })
}

impl AreaEditor {
    /// `projeto`: raiz absoluta (vazia sem projeto), chave da recuperação. Exige [`instalar_recuperacao`] antes.
    pub fn new(projeto: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let instalado = cx.try_global::<ArquivoDeRecuperacao>().expect("chame instalar_recuperacao antes de criar o editor");
        // Cada editor abre o seu `ArquivoChaves`: o mapa em memória não é compartilhado entre eles.
        let armazenamento = Rc::new(RefCell::new(ArquivoChaves::abrir(instalado.0.clone())));
        Self::com_armazenamento(projeto, armazenamento, window, cx)
    }

    /// Como [`AreaEditor::new`], com a recuperação noutro armazenamento (testes).
    pub fn com_armazenamento(
        projeto: impl Into<String>, armazenamento: Rc<RefCell<dyn Chaves>>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        if !cx.has_global::<AtalhosRegistrados>() {
            documento::registrar_atalhos(cx);
            crate::markdown::registrar_atalhos(cx);
            cx.set_global(AtalhosRegistrados);
        }
        crate::markdown::instalar_realce_de_codigo(cx);
        let projeto = projeto.into();
        let consulta = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(CONSULTA).await;
            let Ok(()) = this.update_in(cx, |a, window, cx| a.consultar_disco(window, cx)) else { break };
        });
        let eu = cx.weak_entity();
        let interceptador = cx.intercept_keystrokes(move |e, window, cx| {
            let _ = eu.update(cx, |a, cx| a.antes_dos_atalhos(&e.keystroke, window, cx));
        });
        let mut a = AreaEditor {
            projeto: String::new(),
            ativo: true,
            ws: Workspace::default(),
            docs: HashMap::new(),
            conflitos: Default::default(),
            conteudos: HashMap::new(),
            previas: HashMap::new(),
            fabrica: None,
            fonte_git: None,
            pre_leituras: HashMap::new(),
            ao_descartar_conflito: None,
            proporcao: PROPORCAO_PADRAO,
            aviso: None,
            layout: None,
            faixas: [EstadoFaixa::new(), EstadoFaixa::new()],
            listas: [EstadoLista::new(cx), EstadoLista::new(cx)],
            pergunta: None,
            comparacao: None,
            ir_para: None,
            abrir_rapido: None,
            migalha: None,
            arrasto_divisor: None,
            largura: 0.,
            acorde: None,
            segunda_em_curso: false,
            armazenamento,
            intocado: false,
            ultimo_alvo: None,
            ultimo_grupos: 1,
            revelado: [None, None],
            arrasto_aba: None,
            caixas_faixa: [Rc::default(), Rc::default()],
            ponteiro: Default::default(),
            foco: cx.focus_handle(),
            tarefa_recuperacao: None,
            _consulta: consulta,
            _interceptador: interceptador,
        };
        a.carregar_projeto(projeto, window, cx);
        a
    }

    // ---- Estado público ----

    pub fn projeto(&self) -> &str {
        &self.projeto
    }

    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    /// Troca o projeto: grava a recuperação do atual e restaura a do novo.
    pub fn definir_projeto(&mut self, projeto: impl Into<String>, window: &mut Window, cx: &mut Context<Self>) {
        let projeto = projeto.into();
        if projeto == self.projeto {
            return;
        }
        self.gravar_recuperacao(cx);
        self.carregar_projeto(projeto, window, cx);
    }

    /// Área à vista (a do projeto ativo, ou a sem projeto): liga a consulta ao disco e o acorde do Ctrl+K.
    pub fn definir_ativo(&mut self, ativo: bool) {
        self.ativo = ativo;
    }

    /// Layout opaco da bancada, guardado junto da recuperação.
    pub fn definir_layout(&mut self, layout: Option<String>, cx: &mut Context<Self>) {
        self.layout = layout;
        self.agendar_recuperacao(cx);
    }

    /// Conteúdo das abas de diff, commit, conflito e mídia.
    pub fn definir_fabrica_conteudo(&mut self, f: FabricaConteudo) {
        self.fabrica = Some(f);
    }

    /// Estado do editor do documento aberto em `caminho` (relativo ou absoluto), para decorações.
    pub fn editor_de(&self, caminho: &str) -> Option<Entity<EditorState>> {
        self.doc_em(caminho).map(|d| d.editor.clone())
    }

    /// As caixas do par de colchetes sob o cursor no documento aberto em `caminho`.
    pub fn pares_sob_cursor(&self, caminho: &str, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.doc_em(caminho).map(|d| d.pares.get_ranges(cx)).unwrap_or_default()
    }

    /// Colchetes sob o cursor sem par (em vermelho) no documento aberto em `caminho`.
    pub fn colchetes_sem_par(&self, caminho: &str) -> Vec<std::ops::Range<usize>> {
        self.doc_em(caminho).map(|d| d.ligacao.sem_par.borrow().clone()).unwrap_or_default()
    }

    /// O estado do documento aberto em `caminho` (relativo ou absoluto).
    fn estado_em(&self, caminho: &str) -> Option<&EstadoDoc> {
        self.docs.values().find(|e| e.doc.as_ref().is_some_and(|d| mesmo_caminho(&d.buffer.path, caminho)))
    }

    fn doc_em(&self, caminho: &str) -> Option<&Documento> {
        self.estado_em(caminho)?.doc.as_ref()
    }

    fn doc(&self, doc_id: &str) -> Option<&Documento> {
        self.docs.get(doc_id)?.doc.as_ref()
    }

    fn doc_mut(&mut self, doc_id: &str) -> Option<&mut Documento> {
        self.docs.get_mut(doc_id)?.doc.as_mut()
    }

    fn estado(&mut self, doc_id: &str) -> &mut EstadoDoc {
        self.docs.entry(doc_id.to_string()).or_default()
    }

    /// Já tem texto, ou a leitura já disse por que não tem.
    fn lido(&self, doc_id: &str) -> bool {
        self.docs.get(doc_id).is_some_and(|e| e.doc.is_some() || e.situacao.is_some())
    }

    fn projeto_rec(&self) -> String {
        if self.projeto.is_empty() { armazem::SEM_PROJETO.to_string() } else { self.projeto.clone() }
    }

    // ---- Abrir ----

    /// A aba tem alteração não salva (o texto do documento ou o rascunho do conflito): a regra única da sujeira.
    fn sujo(&self, alvo: &Alvo) -> bool {
        match alvo {
            Alvo::File { doc_id, .. } | Alvo::Draft { doc_id, .. } => self.doc(doc_id).is_some_and(Documento::sujo),
            Alvo::Conflict { path } => self.conflitos.get(&chave_conflito(path)).is_some_and(RascunhoConflito::sujo),
            _ => false,
        }
    }

    /// Os alvos das abas sujas, cada um uma vez, na ordem das abas.
    fn abas_sujas(&self) -> Vec<Alvo> {
        let mut vistos = HashSet::new();
        self.ws.abas().filter(|t| self.sujo(&t.alvo) && vistos.insert(t.alvo.chave())).map(|t| t.alvo.clone()).collect()
    }

    fn com_grupo(&self, g: Grupo) -> Workspace {
        let mut s = self.ws.clone();
        if s.grupo(g).is_none() && s.groups.len() < m::MAX_GRUPOS {
            s.groups.push(m::GrupoAbas { id: g, tabs: vec![], active: None });
        }
        s
    }

    fn definir_ws(&mut self, ws: Workspace, cx: &mut Context<Self>) {
        if ws == self.ws {
            return;
        }
        self.ws = ws;
        self.intocado = false;
        self.podar();
        self.avisar_mudancas(cx);
        self.agendar_recuperacao(cx);
        cx.notify();
    }

    fn avisar_mudancas(&mut self, cx: &mut Context<Self>) {
        let alvo = self.ws.aba_focada().map(|t| &t.alvo);
        if self.ultimo_alvo.as_ref().is_none_or(|u| u.as_ref() != alvo) {
            let alvo = alvo.cloned();
            self.ultimo_alvo = Some(alvo.clone());
            cx.emit(EventoEditor::AbaAtiva(alvo));
        }
        if self.ultimo_grupos != self.ws.groups.len() {
            self.ultimo_grupos = self.ws.groups.len();
            cx.emit(EventoEditor::Grupos(self.ultimo_grupos));
        }
    }

    fn doc_id_para(&self, caminho: &str) -> String {
        if let Some(d) = self.doc_em(caminho) {
            return d.buffer.doc_id.clone();
        }
        self.ws
            .abas()
            .find_map(|t| match &t.alvo {
                Alvo::File { doc_id, path } if mesmo_caminho(path, caminho) => Some(doc_id.clone()),
                _ => None,
            })
            .unwrap_or_else(novo_doc_id)
    }

    /// Abre o arquivo (relativo ao projeto ou absoluto). Sem `permanente`, vira prévia. Linha e coluna (1-based) revelam.
    pub fn abrir_arquivo(&mut self, caminho: &str, op: Abertura, window: &mut Window, cx: &mut Context<Self>) {
        let caminho = caminho.replace('\\', "/");
        let caminho = if eh_absoluto(&caminho) {
            relativo_a(&self.projeto, &caminho).unwrap_or_else(|| caminho.clone())
        } else {
            caminho
        };
        if !m::caminho_arquivo_seguro(&caminho) {
            return;
        }
        let doc_id = self.doc_id_para(&caminho);
        let alvo = Alvo::arquivo(doc_id.clone(), caminho.clone());
        self.abrir_alvo(alvo, op, window, cx);
        if self.doc(&doc_id).is_none() && !self.eh_conteudo(&doc_id) {
            let revelar = op.linha.map(|l| (l, op.coluna.unwrap_or(1)));
            if !self.usar_pre_leitura(&doc_id, &caminho, revelar, window, cx) {
                self.ler_arquivo(&doc_id, &caminho, revelar, window, cx);
            }
        } else if let (Some(l), Some(d)) = (op.linha, self.doc(&doc_id)) {
            d.revelar(l, op.coluna.unwrap_or(1), window, cx);
        }
    }

    /// Abre à direita: com dois grupos, o segundo; com um, o outro id.
    pub fn abrir_ao_lado(&mut self, caminho: &str, mut op: Abertura, window: &mut Window, cx: &mut Context<Self>) {
        op.lado = Some(if self.ws.groups.len() >= 2 { self.ws.groups[1].id } else { self.ws.groups[0].id.outro() });
        self.abrir_arquivo(caminho, op, window, cx);
    }

    /// Abre um alvo do modelo (diff, commit, conflito ou arquivo com `doc_id`).
    pub fn abrir_alvo(&mut self, alvo: Alvo, op: Abertura, window: &mut Window, cx: &mut Context<Self>) {
        let g = op.lado.unwrap_or(self.ws.focus);
        let base = self.com_grupo(g);
        let novo = if op.permanente { m::abrir_permanente(&base, g, alvo) } else { m::abrir_previa(&base, g, alvo, &|a| self.sujo(a)) };
        self.definir_ws(novo, cx);
        self.criar_conteudos(window, cx);
        self.focar_ativo(window, cx);
    }

    fn eh_conteudo(&self, doc_id: &str) -> bool {
        self.ws.abas().any(|t| t.alvo.doc_id() == Some(doc_id) && self.conteudos.contains_key(&t.id))
    }

    /// Vistas de conteúdo das abas novas que não são texto.
    fn criar_conteudos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.fabrica.clone() else { return };
        let faltam: Vec<(String, Alvo)> = self
            .ws
            .abas()
            .filter(|t| !self.conteudos.contains_key(&t.id) && !matches!(t.alvo, Alvo::Draft { .. }))
            .filter(|t| !matches!(&t.alvo, Alvo::File { doc_id, .. } if self.lido(doc_id)))
            .map(|t| (t.id.clone(), t.alvo.clone()))
            .collect();
        for (id, alvo) in faltam {
            if let Some(v) = f(&alvo, window, cx) {
                self.conteudos.insert(id, v);
            }
        }
    }

    fn instalar_documento(&mut self, b: Buffer, window: &mut Window, cx: &mut Context<Self>) {
        let doc_id = b.doc_id.clone();
        let d = Documento::novo(b, window, cx);
        let editor = d.editor.clone();
        let id = doc_id.clone();
        let sub = cx.subscribe_in(&editor, window, move |a, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => a.ao_editar(&id, cx),
            InputEvent::Focus => a.ao_focar_documento(&id, cx),
            _ => {}
        });
        let e = self.estado(&doc_id);
        e.assinatura = Some(sub);
        editor.update(cx, |s, _| e.barra.instalar(s));
        // Restaura cursor e rolagem guardados.
        if let Some(c) = e.cursor {
            d.revelar(c.line, c.col, window, cx);
        }
        if let Some(r) = e.rolagem {
            editor.update(cx, |s, cx| s.set_scroll_offset(gpui::point(px(-r.left as f32), px(-r.top as f32)), cx));
        }
        e.doc = Some(d);
        self.git_carregar(&doc_id, cx);
    }

    fn ao_editar(&mut self, doc_id: &str, cx: &mut Context<Self>) {
        let Some(e) = self.docs.get_mut(doc_id) else { return };
        let Some(d) = e.doc.as_mut() else { return };
        if !d.sincronizar(cx) {
            e.erro_gravacao = None;
        }
        let (l, c) = d.cursor(cx);
        e.cursor = Some(Cursor { line: l, col: c });
        // Depois de `sincronizar`: o Git lê o `draft`.
        self.git_ao_editar(doc_id, cx);
        // Editar torna a aba permanente.
        let previas: Vec<String> = self.ws.abas().filter(|t| t.alvo.doc_id() == Some(doc_id) && t.preview).map(|t| t.id.clone()).collect();
        self.intocado = false;
        if !previas.is_empty() {
            let ws = previas.iter().fold(self.ws.clone(), |ws, id| m::marcar_editada(&ws, id));
            self.definir_ws(ws, cx);
        }
        self.agendar_recuperacao(cx);
        cx.notify();
    }

    fn ao_focar_documento(&mut self, doc_id: &str, cx: &mut Context<Self>) {
        if let Some(g) = self.ws.groups.iter().find_map(|g| (g.ativa()?.alvo.doc_id() == Some(doc_id)).then_some(g.id)) {
            self.focar_grupo(g, cx);
        }
    }

    fn focar_grupo(&mut self, g: Grupo, cx: &mut Context<Self>) {
        if self.ws.focus != g && self.ws.grupo(g).is_some() {
            let mut ws = self.ws.clone();
            ws.focus = g;
            self.definir_ws(ws, cx);
        }
    }

    /// Rascunho novo ("Sem título-N"), permanente, ativo e com o foco no texto.
    pub fn novo_arquivo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.ws.focus;
        self.novo_rascunho(g, window, cx);
    }

    fn novo_rascunho(&mut self, g: Grupo, window: &mut Window, cx: &mut Context<Self>) {
        let doc_id = novo_doc_id();
        self.instalar_documento(Buffer::vazio(&doc_id), window, cx);
        let base = self.com_grupo(g);
        self.definir_ws(m::abrir_rascunho(&base, g, &doc_id), cx);
        self.focar_doc(&doc_id, window, cx);
    }

    // ---- Fechar ----

    /// Fecha com a decisão de rascunho antes (Salvar, Descartar, Cancelar).
    pub fn fechar(&mut self, escopo: Escopo, _window: &mut Window, cx: &mut Context<Self>) {
        let plano = m::planejar_fechamento(&self.ws, &escopo, &|a| self.sujo(a));
        if plano.abas.is_empty() {
            return;
        }
        let fechando: HashSet<&String> = plano.abas.iter().collect();
        let ficam: HashSet<String> = self.ws.abas().filter(|t| !fechando.contains(&t.id)).map(|t| t.alvo.chave()).collect();
        let nao_salvas: Vec<(String, Alvo)> = plano
            .nao_salvas
            .iter()
            .filter_map(|id| self.ws.localizar(id).map(|(_, t)| (t.id.clone(), t.alvo.clone())))
            .filter(|(_, a)| !ficam.contains(&a.chave()))
            .collect();
        if nao_salvas.is_empty() {
            self.concluir_fechamento(escopo, HashSet::new(), cx);
            return;
        }
        let nomes = nao_salvas.iter().map(|(_, a)| nome_de(a)).collect::<Vec<_>>().join(", ");
        self.perguntar(
            "Fechar com alterações não salvas?",
            format!("Há alterações não salvas em {nomes}. Salvar antes de fechar, descartar ou cancelar?"),
            vec![("discard", "Descartar", true), ("save", "Salvar", false)],
            move |a, escolha, window, cx| match escolha {
                Some("discard") => {
                    let descartadas: HashSet<String> = nao_salvas.iter().map(|(id, _)| id.clone()).collect();
                    for (_, alvo) in &nao_salvas {
                        a.descartar_alvo(alvo, window, cx);
                    }
                    a.concluir_fechamento(escopo.clone(), descartadas, cx);
                }
                Some("save") => {
                    let alvos: Vec<Alvo> = nao_salvas.iter().map(|(_, a)| a.clone()).collect();
                    a.salvar_varios(alvos, " Nada foi fechado.", window, cx, move |a, ok, _window, cx| {
                        if ok {
                            a.concluir_fechamento(escopo.clone(), HashSet::new(), cx);
                        }
                    });
                }
                _ => {}
            },
            cx,
        );
    }

    fn concluir_fechamento(&mut self, escopo: Escopo, descartadas: HashSet<String>, cx: &mut Context<Self>) {
        let de_novo = m::planejar_fechamento(&self.ws, &escopo, &|a| self.sujo(a));
        let pendentes: Vec<String> = de_novo
            .abas
            .iter()
            .filter_map(|id| self.ws.localizar(id).map(|(_, t)| t))
            .filter(|t| self.sujo(&t.alvo) && !descartadas.contains(&t.id))
            .filter(|t| !self.ws.abas().any(|o| !de_novo.abas.contains(&o.id) && o.alvo.chave() == t.alvo.chave()))
            .map(|t| nome_de(&t.alvo))
            .collect();
        if !pendentes.is_empty() {
            self.aviso = Some((format!("Ainda há alterações não salvas em {}. Nada foi fechado.", pendentes.join(", ")), false));
            cx.notify();
            return;
        }
        let novo = m::fechar_abas(&self.ws, &de_novo.abas);
        self.definir_ws(novo, cx);
    }

    fn descartar_alvo(&mut self, alvo: &Alvo, window: &mut Window, cx: &mut Context<Self>) {
        match alvo {
            Alvo::File { doc_id, .. } | Alvo::Draft { doc_id, .. } => {
                if let Some(d) = self.doc_mut(doc_id) {
                    d.descartar(window, cx);
                }
            }
            Alvo::Conflict { path } => {
                if let Some(c) = self.conflitos.get_mut(&chave_conflito(path)) {
                    c.draft = c.origin.clone();
                }
                if let Some(f) = self.ao_descartar_conflito.clone() {
                    f(path, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Buffers, conteúdos e a comparação sem aba (ou de outro caminho) saem; o rascunho aberto mantém o buffer.
    fn podar(&mut self) {
        let vivos = m::docs_vivos(&self.ws);
        let ids: HashSet<String> = self.ws.abas().map(|t| t.id.clone()).collect();
        let conflitos: HashSet<String> = self
            .ws
            .abas()
            .filter_map(|t| match &t.alvo {
                Alvo::Conflict { path } => Some(chave_conflito(path)),
                _ => None,
            })
            .collect();
        self.podar_docs(|id| vivos.contains(id));
        self.conteudos.retain(|k, _| ids.contains(k));
        self.conflitos.retain(|k, _| conflitos.contains(k));
        if self.comparacao.as_ref().is_some_and(|c| self.doc(&c.doc_id).is_none_or(|d| d.buffer.path != c.caminho)) {
            self.comparacao = None;
        }
    }

    /// Tira o estado dos documentos que `fica` recusa; de uma gravação em curso fica só quem espera por ela.
    fn podar_docs(&mut self, fica: impl Fn(&str) -> bool) {
        self.docs.retain(|id, e| {
            if fica(id) {
                return true;
            }
            *e = EstadoDoc { gravando: e.gravando.take(), ..Default::default() };
            e.gravando.is_some()
        });
    }

    // ---- Salvar ----

    /// Por que a última gravação do arquivo aberto em `caminho` foi recusada.
    pub fn erro_gravacao(&self, caminho: &str) -> Option<&str> {
        self.estado_em(caminho)?.erro_gravacao.as_deref()
    }

    /// O aviso no alto da área.
    pub fn aviso(&self) -> Option<&str> {
        self.aviso.as_ref().map(|(t, _)| t.as_str())
    }

    fn aba_focada(&self) -> Option<m::Aba> {
        self.ws.aba_focada().cloned()
    }

    /// O `doc_id` da aba focada.
    fn doc_id_focado(&self) -> Option<&str> {
        self.ws.aba_focada()?.alvo.doc_id()
    }

    /// Ctrl+S na aba ativa do grupo focado.
    pub fn salvar_ativa(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.aba_focada() {
            self.salvar_alvo(t.alvo, window, cx, |_, _, _, _| {});
        }
    }

    /// Salvar como na aba ativa.
    pub fn salvar_ativa_como(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc_id) = self.doc_id_focado().map(str::to_string) {
            self.salvar_em_novo(doc_id, window, cx, |_, _, _, _| {});
        }
    }

    /// Salva arquivos e rascunhos de conflito; rascunho sem caminho abre o "Salvar como" um por um. `ao_fim` recebe se
    /// tudo ficou limpo.
    pub fn salvar_tudo(&mut self, window: &mut Window, cx: &mut Context<Self>, ao_fim: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static) {
        let alvos = self.abas_sujas();
        self.salvar_varios(alvos, "", window, cx, move |a, ok, window, cx| {
            let limpo = ok && a.nao_salvos().is_empty();
            ao_fim(a, limpo, window, cx)
        });
    }

    /// Salva todos os que der; um que falha não prende os outros. O aviso lista os que ficaram, com o motivo, e `nota`
    /// completa o texto. `ao_fim` recebe se todos foram salvos.
    fn salvar_varios(
        &mut self, mut alvos: Vec<Alvo>, nota: &'static str, window: &mut Window, cx: &mut Context<Self>,
        ao_fim: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        // Os rascunhos, que abrem diálogo, ficam para o fim.
        alvos.sort_by_key(|a| matches!(a, Alvo::Draft { .. }));
        self.salvar_fila(alvos.into(), Vec::new(), window, cx, move |a, falhas, window, cx| {
            if !falhas.is_empty() {
                a.aviso = Some((format!("{FALHA_AO_SALVAR} {}.{nota}", falhas.join(", ")), true));
            } else if a.aviso.as_ref().is_some_and(|(_, de_falha)| *de_falha) {
                a.aviso = None;
            }
            cx.notify();
            ao_fim(a, falhas.is_empty(), window, cx);
        });
    }

    fn salvar_fila(
        &mut self, mut fila: VecDeque<Alvo>, mut falhas: Vec<String>, window: &mut Window, cx: &mut Context<Self>,
        ao_fim: impl FnOnce(&mut Self, Vec<String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(alvo) = fila.pop_front() else { return ao_fim(self, falhas, window, cx) };
        self.salvar_alvo(alvo.clone(), window, cx, move |a, ok, window, cx| {
            if !ok {
                falhas.push(a.falha_de(&alvo));
                // Cancelou um "Salvar como": os outros rascunhos, os únicos depois dele, não perguntam.
                if matches!(alvo, Alvo::Draft { .. }) {
                    falhas.extend(fila.drain(..).map(|r| a.falha_de(&r)));
                }
            }
            a.salvar_fila(fila, falhas, window, cx, ao_fim);
        });
    }

    /// Nome e motivo de um alvo que acabou de não ser salvo.
    fn falha_de(&self, alvo: &Alvo) -> String {
        let e = alvo.doc_id().and_then(|d| self.docs.get(d));
        let motivo = match alvo {
            Alvo::Draft { .. } => "ainda sem arquivo",
            Alvo::Conflict { .. } => "salve na aba do conflito",
            Alvo::File { .. } if e.and_then(|e| e.doc.as_ref()).is_some_and(|d| d.buffer.read_only()) => "somente leitura",
            Alvo::File { .. } if e.is_some_and(|e| e.disco.is_some()) => "mudou no disco; compare na aba",
            Alvo::File { .. } => e.and_then(|e| e.erro_gravacao.as_deref()).map_or("não gravado", |m| m.trim_end_matches('.')),
            _ => "não gravado",
        };
        format!("{} ({motivo})", nome_de(alvo))
    }

    fn salvar_alvo(
        &mut self, alvo: Alvo, window: &mut Window, cx: &mut Context<Self>,
        ao_fim: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        match alvo {
            Alvo::File { doc_id, .. } => self.salvar_buffer(doc_id, window, cx, ao_fim),
            Alvo::Draft { doc_id, .. } => self.salvar_em_novo(doc_id, window, cx, ao_fim),
            // A gravação da resolução é do crate de conflito (via conteúdo); aqui só o texto do rascunho.
            a @ Alvo::Conflict { .. } => {
                let ok = !self.sujo(&a);
                ao_fim(self, ok, window, cx)
            }
            _ => ao_fim(self, true, window, cx),
        }
    }

    fn salvar_buffer(
        &mut self, doc_id: String, window: &mut Window, cx: &mut Context<Self>,
        ao_fim: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(EstadoDoc { doc: Some(d), erro_gravacao, gravando, .. }) = self.docs.get_mut(&doc_id) else {
            return ao_fim(self, true, window, cx);
        };
        // Quem pede durante uma gravação, mesmo já sem nada a salvar, espera por ela e salva depois o que ainda difere do
        // disco; se ela falhou, falha junto.
        if let Some(espera) = gravando {
            espera.push(Box::new(move |a, ok, w, cx| {
                if ok { a.salvar_buffer(doc_id, w, cx, ao_fim) } else { ao_fim(a, false, w, cx) }
            }));
            return;
        }
        if !d.sincronizar(cx) {
            return ao_fim(self, true, window, cx);
        }
        if d.buffer.read_only() {
            *erro_gravacao = Some("A edição não pode ser gravada aqui.".into());
            cx.notify();
            return ao_fim(self, false, window, cx);
        }
        let (b, raiz) = (d.buffer.clone(), PathBuf::from(&self.projeto));
        *gravando = Some(Vec::new());
        let relogio = cx.background_executor().clone();
        let tarefa = cx.background_spawn(async move {
            let mut r = gravar_buffer(&raiz, &b);
            for _ in 0..TENTATIVAS_EM_USO {
                if !matches!(&r, Err(e) if e == files::EM_USO) {
                    break;
                }
                relogio.timer(ESPERA_EM_USO).await;
                r = gravar_buffer(&raiz, &b);
            }
            let releitura = reler_se_falhou(&raiz, &b, &mut r);
            (r, releitura, b.path)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (r, releitura, lido) = tarefa.await;
            let _ = this.update_in(cx, |a, window, cx| {
                let espera = a.tirar_espera(&doc_id);
                let ok = a.concluir_salvar_buffer(&doc_id, &lido, r, releitura, window, cx);
                ao_fim(a, ok, window, cx);
                for f in espera {
                    f(a, ok, window, cx);
                }
            });
        })
        .detach();
    }

    fn tirar_espera(&mut self, doc_id: &str) -> Vec<AoSalvar> {
        let Some(e) = self.docs.get_mut(doc_id) else { return Vec::new() };
        let espera = e.gravando.take().unwrap_or_default();
        if e.doc.is_none() && self.caminho_da_aba(doc_id).is_none() {
            self.docs.remove(doc_id);
        }
        espera
    }

    /// `lido` é o caminho gravado e relido.
    fn concluir_salvar_buffer(
        &mut self, doc_id: &str, lido: &str, r: Result<(String, bool), String>, releitura: Option<Result<files::Content, String>>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        match r {
            Ok(gravado) => self.gravou(doc_id, None, gravado, window, cx),
            Err(motivo) => {
                if let Some(EstadoDoc { doc: Some(d), erro_gravacao, .. }) = self.docs.get_mut(doc_id) {
                    *erro_gravacao = Some(motivo);
                    if let Some(r) = releitura {
                        let raw = d.buffer.raw().to_string();
                        self.aplicar_leitura(doc_id, (lido, r), Some(raw), None, window, cx);
                    }
                    cx.notify();
                }
                return false;
            }
        }
        true
    }

    /// A gravação anterior do documento ainda não terminou: avisa e recusa.
    fn ocupado(&self, doc_id: &str, cx: &mut App) -> bool {
        let ocupado = self.docs.get(doc_id).is_some_and(|e| e.gravando.is_some());
        if ocupado {
            avisos::mostrar(Aviso::info("O arquivo ainda está sendo gravado. Tente de novo.", 5000), cx);
        }
        ocupado
    }

    /// Outra aba de arquivo aberta em `caminho`: o id dela e o `doc_id`.
    fn outra_aba(&self, caminho: &str, doc_id: &str) -> Option<(String, String)> {
        self.ws.abas().find_map(|t| match &t.alvo {
            Alvo::File { doc_id: x, path } if mesmo_caminho(path, caminho) && x != doc_id => Some((t.id.clone(), x.clone())),
            _ => None,
        })
    }

    /// "Salvar como" escolhe o caminho antes de capturar, gravar e promover o documento na mesma atualização.
    fn salvar_em_novo(
        &mut self, doc_id: String, window: &mut Window, cx: &mut Context<Self>,
        ao_fim: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let rascunho = self.ws.abas().find_map(|t| match &t.alvo {
            Alvo::Draft { doc_id: x, num } if *x == doc_id => Some(m::nome_rascunho(*num)),
            _ => None,
        });
        let Some(d) = self.doc(&doc_id) else { return ao_fim(self, false, window, cx) };
        let projeto = self.projeto.clone();
        let caminho = &d.buffer.path;
        let pasta = if !projeto.is_empty() {
            PathBuf::from(&projeto)
        } else if eh_absoluto(caminho) {
            PathBuf::from(dividir(&caminho.replace('\\', "/")).0)
        } else {
            std::env::current_dir().unwrap_or_default()
        };
        let eh_rascunho = rascunho.is_some();
        let nome = rascunho.unwrap_or_else(|| nome_arquivo(caminho).to_string());
        if eh_rascunho {
            let e = self.estado(&doc_id);
            if e.gravando.is_some() {
                return ao_fim(self, false, window, cx);
            }
            e.gravando = Some(Vec::new());
        }
        let escolha = cx.prompt_for_new_path(&pasta, Some(&nome));
        cx.spawn_in(window, async move |this, cx| {
            let escolhido = escolha.await.ok().and_then(Result::ok).flatten();
            let _ = this.update_in(cx, |a, window, cx| {
                // Quem pediu para salvar com o diálogo do rascunho aberto recebe o mesmo resultado.
                let espera = if eh_rascunho { a.tirar_espera(&doc_id) } else { Vec::new() };
                let ao_fim = move |a: &mut Self, ok: bool, window: &mut Window, cx: &mut Context<Self>| {
                    ao_fim(a, ok, window, cx);
                    espera.into_iter().for_each(|f| f(a, ok, window, cx));
                };
                let Some(p) = escolhido.filter(|_| a.projeto == projeto) else { return ao_fim(a, false, window, cx) };
                let abs = p.to_string_lossy().replace('\\', "/");
                let novo = relativo_a(&projeto, &abs).unwrap_or(abs);
                // O próprio caminho é o Ctrl+S: entra na fila de uma gravação em curso e tenta de novo com o arquivo em uso.
                if a.doc(&doc_id).is_some_and(|d| mesmo_caminho(&d.buffer.path, &novo)) {
                    return a.salvar_buffer(doc_id, window, cx, ao_fim);
                }
                if a.ocupado(&doc_id, cx) {
                    return ao_fim(a, false, window, cx);
                }
                let r = a.gravar_em_novo_caminho(&doc_id, &novo, window, cx);
                if let Err(m) = &r {
                    avisos::mostrar(Aviso::erro(m.clone(), 7000), cx);
                }
                ao_fim(a, r.is_ok(), window, cx);
            });
        })
        .detach();
    }

    fn gravar_em_novo_caminho(&mut self, doc_id: &str, caminho: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if !m::caminho_arquivo_seguro(caminho) {
            return Err("Caminho inválido.".into());
        }
        if self.outra_aba(caminho, doc_id).is_some_and(|(_, x)| self.doc(&x).is_some_and(Documento::sujo)) {
            return Err(format!("Salve ou descarte a edição aberta de {} antes de salvar por cima dele.", nome_arquivo(caminho)));
        }
        let d = self.doc_mut(doc_id).ok_or("Documento fechado.")?;
        d.sincronizar(cx);
        let enviado = d.buffer.para_gravar(d.buffer.raw());
        let (enviado, bom) = gravar_novo(Path::new(&self.projeto), caminho, enviado)?;
        // A base é o que a leitura verá: num arquivo sem BOM, o U+FEFF do começo é o BOM.
        let base = match enviado.strip_prefix('\u{FEFF}') {
            Some(resto) if !bom => (resto.to_string(), true),
            _ => (enviado, bom),
        };
        self.gravou(doc_id, Some(caminho), base, window, cx);
        Ok(())
    }

    /// O texto enviado vira a base; Salvar como redireciona as vistas da origem ou reaproveita o destino aberto.
    fn gravou(&mut self, doc_id: &str, destino: Option<&str>, (enviado, bom): (String, bool), window: &mut Window, cx: &mut Context<Self>) {
        if let Some((aba, x)) = destino.and_then(|c| self.outra_aba(c, doc_id)) {
            let fonte: Vec<String> = self.ws.abas().filter(|t| t.alvo.doc_id() == Some(doc_id)).map(|t| t.id.clone()).collect();
            let ws = m::ativar(&m::fechar_abas(&self.ws, &fonte), &aba);
            self.definir_ws(ws, cx);
            self.recarregar_doc(&x, window, cx);
        } else if let Some(e) = self.docs.get_mut(doc_id) {
            e.alinhado_ao_disco();
            if let Some(d) = e.doc.as_mut() {
                d.buffer.gravado(enviado, bom);
                if let Some(caminho) = destino {
                    d.definir_caminho(caminho, cx);
                    self.definir_ws(m::redirecionar_doc(&self.ws, doc_id, caminho), cx);
                }
                self.git_carregar(doc_id, cx);
            }
        }
        cx.emit(EventoEditor::AtualizarGit);
        cx.emit(EventoEditor::Salvo);
        self.agendar_recuperacao(cx);
        cx.notify();
    }

    // ---- Disco ----

    fn caminho_da_aba(&self, doc_id: &str) -> Option<String> {
        self.ws.abas().find_map(|t| match &t.alvo {
            Alvo::File { doc_id: x, path } if x == doc_id => Some(path.clone()),
            _ => None,
        })
    }

    /// Relê o arquivo da aba, se não está sendo gravado.
    fn recarregar_doc(&mut self, doc_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(caminho) = self.caminho_da_aba(doc_id) else { return };
        if !self.docs.get(doc_id).is_some_and(|e| e.gravando.is_some()) && !self.eh_conteudo(doc_id) {
            let revelar = self.cancelar_pre_leitura(doc_id, &caminho);
            self.ler_arquivo(doc_id, &caminho, revelar, window, cx);
        }
    }

    fn ler_arquivo(&mut self, doc_id: &str, caminho: &str, revelar: Option<(u64, u64)>, window: &mut Window, cx: &mut Context<Self>) {
        let raw_antes = self.doc(doc_id).map(|d| d.buffer.raw().to_string());
        let (raiz, rel) = (PathBuf::from(&self.projeto), caminho.to_string());
        let leitura = cx.background_spawn(async move { ler_conteudo(&raiz, &rel) });
        let (doc_id, lido) = (doc_id.to_string(), caminho.to_string());
        cx.spawn_in(window, async move |this, cx| {
            let r = leitura.await;
            let _ = this.update_in(cx, |a, window, cx| a.aplicar_leitura(&doc_id, (&lido, r), raw_antes, revelar, window, cx));
        })
        .detach();
    }

    /// O disco respondeu `r` sobre `lido` (`raw_antes` era a base quando a leitura começou). Se a resposta ainda vale e é
    /// texto, a aba sem documento o abre, e a que já tem o confronta.
    pub(super) fn aplicar_leitura(
        &mut self, doc_id: &str, (lido, r): (&str, Result<files::Content, String>), raw_antes: Option<String>,
        revelar: Option<(u64, u64)>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        // Aba fechada ou com outro caminho: a resposta é de outro arquivo; a aba ainda sem texto lê o caminho de agora.
        let Some(caminho) = self.caminho_da_aba(doc_id) else { return };
        if !mesmo_caminho(&caminho, lido) {
            if self.doc(doc_id).is_none() { self.ler_arquivo(doc_id, &caminho, revelar, window, cx) }
            return;
        }
        // Gravação durante a leitura: a resposta pode ser de antes dela.
        let e = self.estado(doc_id);
        if e.gravando.is_some() || e.doc.as_ref().map(|d| d.buffer.raw()) != raw_antes.as_deref() {
            return;
        }
        let f = match Situacao::do_lido(r) {
            Ok(f) => f,
            Err(s) => {
                if e.disco.take().is_some() || e.situacao.as_ref() != Some(&s) {
                    e.situacao = Some(s);
                    cx.notify();
                }
                return;
            }
        };
        if e.situacao.take().is_some() {
            cx.notify();
        }
        if e.doc.is_some() {
            return self.confrontar_disco(doc_id, f, window, cx);
        }
        self.instalar_documento(Buffer::do_disco(doc_id, &caminho, f.text, f.bom, f.read_only), window, cx);
        if let (Some((l, col)), Some(d)) = (revelar, self.doc(doc_id)) {
            d.revelar(l, col, window, cx);
        }
        cx.notify();
    }

    /// O disco tem o texto `f` e a aba já tem documento. Com o mesmo texto, o rascunho e o erro de gravação ficam; limpo,
    /// troca o texto; sujo e diferente, oferece comparar.
    fn confrontar_disco(&mut self, doc_id: &str, f: files::Content, window: &mut Window, cx: &mut Context<Self>) {
        let e = self.estado(doc_id);
        let Some(d) = e.doc.as_mut() else { return };
        if d.buffer.mesmo_texto(&f.text, f.bom) {
            let adotou = d.adotar_disco(f.text, f.read_only, cx);
            if e.disco.take().is_some() || adotou {
                cx.notify();
            }
            if adotou {
                self.agendar_recuperacao(cx);
            }
            return;
        }
        if !d.sujo() {
            d.aplicar_disco(f.text, f.bom, f.read_only, window, cx);
            e.alinhado_ao_disco();
            self.git_carregar(doc_id, cx);
            return cx.notify();
        }
        let v = VersaoDisco { texto: f.text, bom: f.bom, somente_leitura: f.read_only };
        // A faixa de comparação explica a recusa.
        e.erro_gravacao = None;
        if e.disco.as_ref() != Some(&v) {
            e.disco = Some(v);
            cx.notify();
        }
    }

    /// Consulta periódica das abas de arquivo ativas (detecção de arquivo alterado no disco).
    fn consultar_disco(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ativo {
            return;
        }
        // O mesmo documento ativo nos dois grupos é consultado uma vez.
        let mut vistos = HashSet::new();
        let ativos: Vec<String> = self
            .ws
            .groups
            .iter()
            .filter_map(|g| match &g.ativa()?.alvo {
                Alvo::File { doc_id, .. } => Some(doc_id.clone()),
                _ => None,
            })
            .filter(|d| vistos.insert(d.clone()))
            .collect();
        for d in ativos {
            self.recarregar_doc(&d, window, cx);
            self.git_carregar(&d, cx);
        }
    }

    /// Atualização explícita dos arquivos abertos, direto do disco.
    pub fn atualizar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .ws
            .abas()
            .filter_map(|t| match &t.alvo {
                Alvo::File { doc_id, .. } => Some(doc_id.clone()),
                _ => None,
            })
            .collect();
        for d in ids {
            self.recarregar_doc(&d, window, cx);
        }
    }

    fn abrir_comparacao(&mut self, doc_id: &str, modo: ModoComparacao, cx: &mut Context<Self>) {
        let Some(EstadoDoc { doc: Some(d), disco: Some(v), .. }) = self.docs.get(doc_id) else { return };
        if !d.sujo() {
            return;
        }
        if modo == ModoComparacao::Manter && v.somente_leitura {
            avisos::mostrar(Aviso::erro("Arquivo somente leitura: a edição não pode ser gravada aqui.", 5000), cx);
            return;
        }
        let rascunho = d.buffer.draft().to_string();
        self.comparacao = Some(Comparacao {
            doc_id: doc_id.into(),
            caminho: d.buffer.path.clone(),
            modo,
            linhas: crate::comparar::linhas(&v.texto, &rascunho),
            disco: v.clone(),
            rascunho,
            rolagem: gpui::ScrollHandle::new(),
        });
        cx.notify();
    }

    fn confirmar_comparacao(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.comparacao.take() else { return };
        cx.notify();
        if c.modo == ModoComparacao::Usar {
            let Some(e) = self.docs.get_mut(&c.doc_id) else { return };
            let Some(d) = e.doc.as_mut().filter(|d| d.buffer.path == c.caminho && d.sujo()) else { return };
            let disco = if e.disco.as_ref() == Some(&c.disco) {
                c.disco
            } else if e.disco.is_none() && e.situacao.is_none() {
                // O disco voltou à base: ela é a versão do disco que o usuário escolheu, e o rascunho sai sem aviso.
                VersaoDisco { texto: d.buffer.raw().to_string(), bom: d.buffer.bom(), somente_leitura: d.buffer.read_only() }
            } else {
                // A consulta já viu outra versão, ou que o arquivo sumiu: o rascunho fica, a faixa ou a nota mostram o disco
                // de agora e o aviso diz por que nada mudou.
                let motivo = match &e.situacao { Some(Situacao::Erro(m)) => m.clone(), _ => MUDOU_NO_DISCO.into() };
                return avisos::mostrar(Aviso::info(motivo, 5000), cx);
            };
            d.aplicar_disco(disco.texto, disco.bom, disco.somente_leitura, window, cx);
            e.alinhado_ao_disco();
            return self.git_carregar(&c.doc_id, cx);
        }
        if self.ocupado(&c.doc_id, cx) {
            return;
        }
        let Some(d) = self.doc(&c.doc_id).filter(|d| d.buffer.path == c.caminho) else { return };
        // A edição vai com o fim de linha da base, como no Ctrl+S; a versão do disco só confere que nada mudou.
        let enviado = para_disco(&c.rascunho, d.buffer.quebra_sobre(d.buffer.raw()));
        let raiz = Path::new(&self.projeto);
        match gravar_verificado(raiz, &c.caminho, enviado, &c.disco.texto, c.disco.bom) {
            Ok(gravado) => self.gravou(&c.doc_id, None, gravado, window, cx),
            Err(e) => {
                avisos::mostrar(Aviso::erro(e, 7000), cx);
                let raw = d.buffer.raw().to_string();
                let r = ler_conteudo(raiz, &c.caminho);
                self.aplicar_leitura(&c.doc_id, (&c.caminho, r), Some(raw), None, window, cx);
            }
        }
    }

    // ---- Formatação ----

    fn formatar_documento(&mut self, doc_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.doc(doc_id) else { return };
        if d.buffer.path.is_empty() || d.buffer.read_only() {
            let t = if d.buffer.path.is_empty() { "Salve o arquivo para formatar." } else { "O arquivo é somente leitura." };
            avisos::mostrar(Aviso::info(t, 3000), cx);
            return;
        }
        let abs = absoluto_no_projeto(&self.projeto, &d.buffer.path);
        let fonte = d.texto(cx);
        let cursor = d.editor.read(cx).cursor();
        let tarefa = cx.background_spawn({
            let fonte = fonte.clone();
            async move { formatar::formatar(Path::new(&abs), &fonte) }
        });
        let doc_id = doc_id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update_in(cx, |a, window, cx| match r {
                Err(formatar::Falha::Indisponivel(m)) => avisos::mostrar(Aviso::info(m, 3000), cx),
                Err(formatar::Falha::Erro(m)) => avisos::mostrar(Aviso::erro(m, 7000), cx),
                Ok(f) => {
                    let Some(d) = a.doc_mut(&doc_id) else { return };
                    let formatado = normalizar_quebras(&f.texto);
                    if d.texto(cx) != fonte || formatado == fonte {
                        return;
                    }
                    let novo_cursor = documento::mapear(&fonte, &formatado, cursor);
                    d.editor.update(cx, |s, cx| {
                        s.select_all(window, cx);
                        s.replace(formatado.clone(), window, cx);
                        s.set_selected_range(novo_cursor..novo_cursor, cx);
                    });
                    if let Some(q) = f.quebra {
                        d.buffer.escolher_quebra(q);
                    }
                    d.sincronizar(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- Operações de aba ----

    pub fn ativar(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ws = m::ativar(&self.ws, id);
        self.definir_ws(ws, cx);
        self.focar_ativo(window, cx);
    }

    fn focar_ativo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.doc_id_focado() {
            self.focar_doc(d, window, cx);
        }
    }

    /// Leva o foco ao editor do documento, se ele já tem um.
    fn focar_doc(&self, doc_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.doc(doc_id) {
            d.editor.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn copiar_caminho(&mut self, tipo: TipoCopia, alvo: &Alvo, cx: &mut Context<Self>) {
        let Some(c) = alvo.caminho() else { return };
        let cursor = alvo.doc_id().and_then(|d| self.docs.get(d)?.cursor);
        if let Some(t) = caminhos::texto_caminho(tipo, c, &self.projeto, cursor.map(|k: Cursor| (k.line, k.col))) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
            avisos::mostrar(Aviso::sucesso("Caminho copiado", 2000), cx);
        }
    }

    pub fn reabrir_fechada(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = m::reabrir_fechada(&self.ws, |t| match t {
            Alvo::File { path, .. } => {
                let doc = self.doc_em(path).map(|d| d.buffer.doc_id.clone()).unwrap_or_else(novo_doc_id);
                Alvo::arquivo(doc, path.clone())
            }
            t => t.clone(),
        });
        self.definir_ws(ws, cx);
        self.ler_faltantes(window, cx);
        self.criar_conteudos(window, cx);
    }

    /// Lê os arquivos com aba e sem documento.
    fn ler_faltantes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let faltam: Vec<(String, String)> = self
            .ws
            .abas()
            .filter_map(|t| match &t.alvo {
                Alvo::File { doc_id, path } if !self.lido(doc_id) && !self.conteudos.contains_key(&t.id) => {
                    Some((doc_id.clone(), path.clone()))
                }
                _ => None,
            })
            .collect();
        let mut vistos = HashSet::new();
        for (d, p) in faltam {
            if vistos.insert(d.clone()) && !self.usar_pre_leitura(&d, &p, None, window, cx) {
                self.ler_arquivo(&d, &p, None, window, cx);
            }
        }
    }

    pub fn dividir(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ws = m::dividir_aba(&self.ws, id);
        self.definir_ws(ws, cx);
        self.criar_conteudos(window, cx);
    }

    fn mover_para_outro(&mut self, id: &str, cx: &mut Context<Self>) {
        let para = self.ws.localizar(id).map(|(g, _)| g.id.outro()).unwrap_or(Grupo::B);
        let base = self.com_grupo(para);
        self.definir_ws(m::mover_aba(&base, id, para, None), cx);
    }

    pub fn unir_grupos(&mut self, cx: &mut Context<Self>) {
        let ws = m::unir_grupos(&self.ws);
        self.definir_ws(ws, cx);
    }

    // ---- Renomear e excluir (chamados pela bancada depois da operação de arquivo) ----

    /// Depois de renomear ou mover: troca o caminho de abas e documentos, sem remontar buffer.
    pub fn remapear(&mut self, de: &str, para: &str, cx: &mut Context<Self>) {
        let ws = m::remapear(&self.ws, de, para);
        // Só quem mudou de caminho tem outra base no Git.
        let mut movidos = Vec::new();
        for (doc_id, e) in &mut self.docs {
            e.situacao = None;
            let Some(d) = e.doc.as_mut().filter(|d| !d.buffer.path.is_empty()) else { continue };
            if let Some(novo) = trocar_base(de, para, &d.buffer.path) {
                d.definir_caminho(&novo, cx);
                movidos.push(doc_id.clone());
            }
        }
        if m::caminho_arquivo_seguro(de) && m::caminho_arquivo_seguro(para) {
            self.conflitos = std::mem::take(&mut self.conflitos)
                .into_values()
                .map(|mut c| {
                    if let Some(novo) = trocar_base(de, para, &c.path) {
                        c.path = novo;
                    }
                    (chave_conflito(&c.path), c)
                })
                .collect();
        }
        self.definir_ws(ws, cx);
        for d in movidos {
            self.git_carregar(&d, cx);
        }
    }

    /// Depois de excluir: fecha as abas e descarta os buffers (quem chama já decidiu).
    pub fn remover(&mut self, caminhos: &[String], cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .ws
            .abas()
            .filter(|t| !matches!(t.alvo, Alvo::Commit { .. } | Alvo::Draft { .. }))
            .filter(|t| t.alvo.caminho().is_some_and(|p| caminhos.iter().any(|b| resto_sob(b, p).is_some())))
            .map(|t| t.id.clone())
            .collect();
        let ws = m::fechar_abas(&self.ws, &ids);
        self.definir_ws(ws, cx);
    }

    /// Caminhos (e nomes de rascunho) com alteração não salva, na ordem das abas, para perguntar antes de fechar a janela.
    pub fn nao_salvos(&self) -> Vec<String> {
        self.abas_sujas().iter().map(|a| a.caminho().map_or_else(|| nome_de(a), str::to_string)).collect()
    }

    /// Há alteração não salva em `caminho` na aba de arquivo ou no rascunho da aba de conflito.
    /// Rascunhos sem arquivo não têm caminho.
    pub fn caminho_nao_salvo(&self, caminho: &str) -> bool {
        self.abas_sujas().iter().any(|a| a.caminho().is_some_and(|p| mesmo_caminho(p, caminho)))
    }

    /// Há alteração não salva na aba de arquivo de `caminho` (sem diferença de caixa).
    /// Para incluir o rascunho da aba de conflito, use [`Self::caminho_nao_salvo`].
    pub fn arquivo_nao_salvo(&self, caminho: &str) -> bool {
        self.docs.values().filter_map(|e| e.doc.as_ref()).any(|d| d.sujo() && mesmo_caminho(&d.buffer.path, caminho))
    }

    /// Descarta todos os rascunhos (volta ao texto do disco).
    pub fn descartar_tudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for alvo in self.abas_sujas() {
            self.descartar_alvo(&alvo, window, cx);
        }
        self.agendar_recuperacao(cx);
        cx.notify();
    }

    /// Caminhos de todas as abas, para checar colisão antes de criar ou mover.
    pub fn caminhos_abertos(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for t in self.ws.abas() {
            if let Some(p) = t.alvo.caminho() {
                if !v.contains(&p.to_string()) {
                    v.push(p.to_string());
                }
            }
        }
        v
    }

    /// Seleção principal (ou a palavra sob o cursor) no arquivo ativo; vazio se tem quebra de linha ou não há.
    pub fn texto_selecionado(&self, cx: &App) -> String {
        let Some(d) = self.doc_id_focado().and_then(|d| self.doc(d)) else { return String::new() };
        let s = d.editor.read(cx);
        let t = s.text().to_string();
        let r = s.selected_range();
        let r = if r.is_empty() { documento::palavra_em(&t, r.start, |c| c.is_alphanumeric() || c == '_') } else { r };
        let sel = t.get(r).unwrap_or("");
        if sel.contains('\n') { String::new() } else { sel.to_string() }
    }

    /// Abertura rápida (Ctrl+P).
    pub fn abrir_rapido(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raiz = PathBuf::from(&self.projeto);
        let v = cx.new(|cx| abrir_rapido::AbrirRapido::new(raiz, window, cx));
        let sub = cx.subscribe_in(&v, window, |a, _, ev: &abrir_rapido::Evento, window, cx| {
            match ev {
                abrir_rapido::Evento::Fechar => {}
                abrir_rapido::Evento::Abrir { caminho, permanente, lado } => {
                    let op = Abertura { permanente: *permanente, ..Default::default() };
                    if *lado {
                        a.abrir_ao_lado(caminho, op, window, cx);
                    } else {
                        a.abrir_arquivo(caminho, op, window, cx);
                    }
                }
            }
            a.abrir_rapido = None;
            cx.notify();
        });
        v.update(cx, |v, cx| v.focar(window, cx));
        self.abrir_rapido = Some((v, sub));
        cx.notify();
    }

    // ---- Pergunta (modal) ----

    fn perguntar(
        &mut self, titulo: &str, corpo: String, acoes: Vec<(&'static str, &'static str, bool)>,
        resposta: impl FnOnce(&mut AreaEditor, Option<&'static str>, &mut Window, &mut Context<AreaEditor>) + 'static, cx: &mut Context<Self>,
    ) {
        if self.pergunta.is_some() {
            return;
        }
        self.pergunta = Some(Pergunta { titulo: titulo.to_string().into(), corpo: corpo.into(), acoes, resposta: Some(Box::new(resposta)) });
        cx.notify();
    }

    fn responder(&mut self, chave: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut p) = self.pergunta.take() {
            if let Some(r) = p.resposta.take() {
                r(self, chave, window, cx);
            }
        }
        cx.notify();
    }

    // ---- Recuperação ----

    fn carregar_projeto(&mut self, projeto: String, window: &mut Window, cx: &mut Context<Self>) {
        self.projeto = projeto;
        self.podar_docs(|_| false);
        self.conteudos.clear();
        self.conflitos.clear();
        // A pré-leitura é do projeto que saiu: o mesmo caminho relativo é outro arquivo no novo.
        self.pre_leituras.clear();
        let lido = {
            let mut a = self.armazenamento.borrow_mut();
            ler_recuperacao(&mut *a, &self.projeto)
        };
        let Some(texto) = lido else {
            self.ws = Workspace::default();
            self.proporcao = PROPORCAO_PADRAO;
            self.aviso = None;
            self.avisar_mudancas(cx);
            cx.notify();
            return;
        };
        let projeto_rec = self.projeto_rec();
        let (rec, mut notas) = decodificar_recuperacao(&texto, &projeto_rec);
        let ws = match rec.workspace.as_deref().map(|w| m::carregar(w, true)) {
            Some(c) => {
                notas.extend(c.notas);
                c.estado
            }
            None => Workspace::default(),
        };
        let rascunhos: HashSet<String> = ws
            .abas()
            .filter_map(|t| match &t.alvo {
                Alvo::Draft { doc_id, .. } => Some(doc_id.clone()),
                _ => None,
            })
            .collect();
        self.ws = ws;
        for d in &rascunhos {
            self.instalar_documento(Buffer::vazio(d), window, cx);
        }
        for b in rec.buffers {
            let e = self.estado(&b.doc_id);
            e.cursor = b.cursor;
            e.rolagem = b.scroll;
            if let Some(s) = b.dirty.filter(|_| !b.path.is_empty() || rascunhos.contains(&b.doc_id)) {
                self.instalar_documento(Buffer::recuperado(&b.doc_id, &b.path, s), window, cx);
            }
        }
        for c in rec.conflicts {
            self.conflitos.insert(chave_conflito(&c.path), c);
        }
        self.proporcao = rec.split.map(|s| s as f32).unwrap_or(PROPORCAO_PADRAO);
        if let Some(l) = rec.layout {
            self.layout = Some(l.clone());
            cx.emit(EventoEditor::RestaurarLayout(l));
        }
        self.aviso = (!notas.is_empty()).then(|| (notas.join(" "), false));
        self.intocado = true;
        self.ler_faltantes(window, cx);
        self.criar_conteudos(window, cx);
        self.avisar_mudancas(cx);
        cx.notify();
    }

    fn agendar_recuperacao(&mut self, cx: &mut Context<Self>) {
        self.tarefa_recuperacao = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ESPERA_RECUPERACAO).await;
            let _ = this.update(cx, |a, cx| a.gravar_recuperacao(cx));
        }));
    }

    /// Grava a recuperação agora (antes de fechar o app).
    pub fn gravar_recuperacao(&mut self, cx: &mut Context<Self>) {
        if self.intocado {
            return;
        }
        let mut buffers: Vec<BufferRecuperado> = Vec::new();
        let mut vistos = HashSet::new();
        for t in self.ws.abas() {
            let (doc_id, caminho, rascunho) = match &t.alvo {
                Alvo::File { doc_id, path } => (doc_id, path.as_str(), false),
                Alvo::Draft { doc_id, .. } => (doc_id, "", true),
                _ => continue,
            };
            if !vistos.insert(doc_id.clone()) {
                continue;
            }
            let e = self.docs.entry(doc_id.clone()).or_default();
            if let Some(d) = &e.doc {
                let (l, c) = d.cursor(cx);
                e.cursor = Some(Cursor { line: l, col: c });
                let o = d.editor.read(cx).scroll_offset();
                e.rolagem = Some(Rolagem { top: -f64::from(f32::from(o.y)), left: -f64::from(f32::from(o.x)) });
            }
            buffers.push(BufferRecuperado {
                doc_id: doc_id.clone(),
                path: caminho.to_string(),
                cursor: e.cursor,
                scroll: e.rolagem,
                dirty: e.doc.as_ref().filter(|d| rascunho || d.sujo()).map(|d| d.buffer.sujeira()),
            });
        }
        let conflitos: Vec<RascunhoConflito> = self.conflitos.values().filter(|c| c.sujo()).cloned().collect();
        let tem = self.ws.abas().next().is_some() || !conflitos.is_empty() || self.layout.is_some();
        let chave = armazem::chave_recuperacao(&self.projeto);
        let mut a = self.armazenamento.borrow_mut();
        if !tem {
            a.apagar(&chave);
            return;
        }
        let rec = Recuperacao {
            workspace: serde_json::to_string(&self.ws).ok(),
            layout: self.layout.clone(),
            split: Some(f64::from(self.proporcao)),
            buffers,
            conflicts: conflitos,
        };
        let projeto_rec = self.projeto_rec();
        let (texto, notas) = codificar_recuperacao(&projeto_rec, &rec);
        if let Err(e) = a.gravar(&chave, &texto) {
            a.apagar(&chave);
            self.aviso = Some((format!("Não foi possível guardar a recuperação ({e}). A edição continua, mas não será recuperada."), false));
        } else if !notas.is_empty() {
            self.aviso = Some((notas.join(" "), false));
        }
        drop(a);
        cx.notify();
    }

    // ---- Teclado ----

    /// O que cada tecla pede está em [`teclado`]. A tecla atendida não segue para o resto da tela.
    fn tecla(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.segunda_em_curso {
            return;
        }
        let Some(atalho) = teclado::atalho(&ev.keystroke, self.ws.aba_focada()) else { return };
        cx.stop_propagation();
        match atalho {
            Atalho::IniciarAcorde => self.acorde = Some(cx.background_executor().now()),
            Atalho::NovoArquivo => self.novo_arquivo(window, cx),
            Atalho::Fechar(id) => self.fechar(Escopo::Uma(id), window, cx),
            Atalho::CopiarAbsoluto(alvo) => self.copiar_caminho(TipoCopia::Absoluto, &alvo, cx),
            Atalho::Navegar(passo) => {
                let ws = m::navegar(&self.ws, passo);
                self.definir_ws(ws, cx);
                self.focar_ativo(window, cx);
            }
            Atalho::Reabrir => self.reabrir_fechada(window, cx),
            Atalho::Dividir(id) => self.dividir(&id, window, cx),
            Atalho::AbrirRapido => self.abrir_rapido(window, cx),
        }
    }

    /// Todo interceptador roda antes dos atalhos registrados, e estes antes de [`Self::tecla`]: só daqui o acorde vê a
    /// tecla que tem atalho próprio (o Shift+Enter quebraria a linha). Ele ouve o app inteiro, e há uma área por projeto:
    /// só age com um Ctrl+K pendente, no prazo, esta à vista e o foco nela. O foco sozinho não basta: a área que saiu da
    /// tela continua com ele.
    fn antes_dos_atalhos(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        self.segunda_em_curso = false;
        let Some(inicio) = self.acorde else { return };
        let vencido = cx.background_executor().now().duration_since(inicio) >= PRAZO_ACORDE;
        // Um modificador apertado e solto sozinho também chega aqui.
        if !self.ativo || vencido || k.is_modifier_key() || !self.foco.contains_focused(window, cx) {
            return;
        }
        let segunda = teclado::segunda_do_acorde(k);
        // O outro Ctrl+K segue até `tecla`, que recomeça o prazo. A bancada também precisa dele, para o acorde dela.
        if segunda == Some(Segunda::Renovar) {
            return;
        }
        self.acorde = None;
        self.segunda_em_curso = true;
        // A que não é do acorde só o encerra, e segue para o atalho próprio dela ou para o texto.
        if segunda.is_some() {
            cx.stop_propagation();
        }
        match segunda {
            Some(Segunda::FecharTodas) => self.fechar(Escopo::Todas(self.ws.focus), window, cx),
            Some(Segunda::CopiarRelativo) => {
                if let Some(f) = self.aba_focada() {
                    self.copiar_caminho(TipoCopia::Relativo, &f.alvo, cx);
                }
            }
            Some(Segunda::AlternarFixa) => {
                if let Some(f) = self.aba_focada() {
                    let ws = m::alternar_fixa(&self.ws, &f.id);
                    self.definir_ws(ws, cx);
                }
            }
            Some(Segunda::Renovar) | None => {}
        }
    }

    fn comando(&mut self, cmd: Comando, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.doc_id_focado().and_then(|d| self.doc(d)) else { return };
        let caminho = d.buffer.path.clone();
        d.editor.update(cx, |s, cx| documento::executar(s, cmd, &caminho, window, cx));
    }

    fn abrir_ir_para(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc_id) = self.doc_id_focado().map(str::to_string) else { return };
        let campo = cx.new(|cx| InputState::new(window, cx).placeholder("ex.: 42:3"));
        let sub = cx.subscribe_in(&campo, window, |a, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => a.confirmar_ir_para(window, cx),
            InputEvent::Change => {
                if let Some(i) = a.ir_para.as_mut() {
                    i.erro = None;
                }
                cx.notify();
            }
            _ => {}
        });
        campo.update(cx, |s, cx| s.focus(window, cx));
        self.ir_para = Some(IrPara { campo, erro: None, doc_id, _sub: sub });
        cx.notify();
    }

    fn confirmar_ir_para(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = &self.ir_para else { return };
        let Some(d) = self.doc(&i.doc_id) else { return };
        let valor = i.campo.read(cx).value().to_string();
        let texto = d.editor.read(cx).text().to_string();
        let linhas: Vec<&str> = texto.split('\n').collect();
        match documento::ler_ir_para(&valor, linhas.len(), |l| linhas[l - 1].encode_utf16().count()) {
            Ok((l, c)) => {
                d.revelar(l, c, window, cx);
                self.ir_para = None;
            }
            Err(e) => {
                if let Some(i) = self.ir_para.as_mut() {
                    i.erro = Some(e);
                }
            }
        }
        cx.notify();
    }

    fn fechar_ir_para(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ir_para = None;
        self.focar_ativo(window, cx);
        cx.notify();
    }
}

/// Só o fim de linha do arquivo mudou e ele segue gravável: a base pode acompanhar o disco.
fn adotavel(b: &Buffer, f: &files::Content) -> bool {
    !f.binary && !f.too_large && !f.read_only && b.raw() != f.text && b.mesmo_texto(&f.text, f.bom)
}

/// Leitura do arquivo relativo ao projeto ou absoluto.
pub fn ler_conteudo(raiz: &Path, caminho: &str) -> Result<files::Content, String> {
    if eh_absoluto(caminho) {
        files::read_at(Path::new(caminho))
    } else {
        files::read(raiz, caminho)
    }
}

fn gravar_verificado(raiz: &Path, caminho: &str, texto: String, base: &str, bom: bool) -> Result<(String, bool), String> {
    if eh_absoluto(caminho) {
        files::write_checked_at(Path::new(caminho), &texto, base, bom)?;
    } else {
        files::write_checked(raiz, caminho, &texto, base, bom)?;
    }
    Ok((texto, bom))
}

fn gravar_buffer(raiz: &Path, b: &Buffer) -> Result<(String, bool), String> {
    gravar_verificado(raiz, &b.path, b.para_gravar(b.raw()), b.raw(), b.bom())
}

fn reler_se_falhou(raiz: &Path, b: &Buffer, r: &mut Result<(String, bool), String>) -> Option<Result<files::Content, String>> {
    if r.is_ok() {
        return None;
    }
    let releitura = ler_conteudo(raiz, &b.path);
    // Se só mudou o fim de linha no disco, grava seguindo a versão nova.
    if let Ok(f) = &releitura {
        if adotavel(b, f) {
            *r = gravar_verificado(raiz, &b.path, b.para_gravar(&f.text), &f.text, f.bom);
            return r.is_err().then(|| ler_conteudo(raiz, &b.path));
        }
    }
    Some(releitura)
}

/// `writeNewFile`: cria o arquivo (ou, se já existe e o diálogo confirmou a sobrescrita, grava sobre a versão atual).
/// Devolve o texto e o BOM gravados.
fn gravar_novo(raiz: &Path, caminho: &str, texto: String) -> Result<(String, bool), String> {
    // O que já existe no caminho vira a base da gravação; o absoluto que não existe é gravado sobre o vazio.
    let existente = if eh_absoluto(caminho) {
        files::read_at(Path::new(caminho)).ok()
    } else {
        match files::create_written(raiz, caminho, &texto) {
            Ok(()) => return Ok((texto, false)),
            Err(files::FalhaNovo::Existe(_)) => Some(files::read(raiz, caminho)?),
            Err(files::FalhaNovo::Criar(e) | files::FalhaNovo::Gravar(e)) => return Err(e),
        }
    };
    let (base, bom) = match existente {
        Some(c) if c.binary || c.too_large => return Err(format!("{} não é texto: não dá para salvar por cima dele.", nome_arquivo(caminho))),
        Some(c) => (c.text, c.bom),
        None => (String::new(), false),
    };
    gravar_verificado(raiz, caminho, texto, &base, bom)
}

// ---- Desenho ----

const ALTURA_FAIXA: f32 = 30.;

fn fundo_faixa() -> gpui::Hsla {
    cor::pitch_black()
}
fn fundo_container() -> gpui::Hsla {
    cor::panel_black()
}
fn cor_primaria() -> gpui::Hsla {
    // `--ant-color-primary` do Lobe escuro.
    gpui::rgb(0xffffff).into()
}

impl AreaEditor {
    fn faixa(&mut self, g: Grupo, det: &HashMap<String, String>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(grupo) = self.ws.grupo(g) else { return div().into_any_element() };
        let ent = cx.entity().downgrade();
        let focado = self.ws.focus == g;
        let ativa = grupo.active.clone();
        // A faixa só rola até a ativa depois de medida: na primeira vez, revela de novo no quadro seguinte.
        let chave = ativa.clone().map(|a| (a, grupo.tabs.len()));
        if self.revelado[idx(g)] != chave {
            self.revelado[idx(g)] = chave;
            let estado = self.faixas[idx(g)].clone();
            let vista = cx.entity_id();
            window.on_next_frame(move |_, cx| {
                estado.revelar(None, None);
                cx.notify(vista);
            });
        }
        let mut abas = Vec::new();
        for t in &grupo.tabs {
            let e_ativa = Some(&t.id) == ativa.as_ref();
            let suja = self.sujo(&t.alvo);
            let detalhe = detalhe_de(det, &t.alvo);
            let gid = SharedString::from(format!("aba-{}", t.id));
            let (id1, id2, ent1, ent2) = (t.id.clone(), t.id.clone(), ent.clone(), ent.clone());
            let seletor = gid.to_string();
            let el = div()
                .id(gid.clone())
                .debug_selector(move || seletor.clone())
                .group(gid.clone())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h_full()
                .max_w(px(224.))
                .gap(px(6.))
                .pl(px(10.))
                .pr(px(28.))
                .border_r_1()
                .border_color(cor::hairline())
                .text_size(tema::TEXTO_MENU)
                .text_color(if e_ativa { cor::text_primary() } else { cor::text_secondary() })
                .when(e_ativa, |d| d.bg(fundo_container()))
                .cursor_pointer()
                .when(!e_ativa, |d| d.hover(|s| s.bg(fundo_container())))
                .tooltip_texto(rotulo(&t.alvo))
                .on_click(move |_, window, cx| {
                    let _ = ent1.update(cx, |a, cx| a.ativar(&id1, window, cx));
                })
                .when(e_ativa, |d| {
                    d.child(div().absolute().left_0().right_0().top_0().h(px(1.)).bg(if focado { cor_primaria() } else { cor::text_tertiary() }))
                        .child(div().absolute().left_0().right_0().bottom(px(-1.)).h(px(1.)).bg(fundo_container()))
                })
                .child(icone_aba(t))
                .child(div().min_w_0().truncate().child(titulo(&t.alvo)))
                .when(!detalhe.is_empty(), |d| d.child(div().min_w_0().truncate().text_size(tema::TEXTO_LABEL).text_color(cor::text_secondary()).child(detalhe)))
                .child(fechar_ou_modificado(SharedString::from(format!("fechar-{}", t.id)), gid, e_ativa, suja, move |_, window, cx| {
                    let _ = ent2.update(cx, |a, cx| a.fechar(Escopo::Uma(id2.clone()), window, cx));
                }));
            let menu_ent = ent.clone();
            let menu_aba = t.clone();
            abas.push(
                Aba::new(t.id.clone(), el)
                    .fixada(t.pinned)
                    .previa(t.preview)
                    .menu_contexto(move |menu, window, cx| {
                        let Some(e) = menu_ent.upgrade() else { return menu };
                        e.update(cx, |a, cx| a.menu_aba(menu, &menu_aba, window, cx))
                    }),
            );
        }
        let ent_mover = ent.clone();
        let ent_iniciar = ent.clone();
        let ids: Vec<String> = grupo.tabs.iter().map(|t| t.id.clone()).collect();
        let ids_iniciar = ids.clone();
        let faixa = FaixaAbas::new(SharedString::from(format!("faixa-{g:?}")), &self.faixas[idx(g)])
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_stretch()
            .abas(abas)
            .ativa(ativa.clone())
            .ao_mover(move |mv: &MoverAba, _window, cx| {
                let id = ids[mv.de].clone();
                let _ = ent_mover.update(cx, |a, cx| {
                    // Solta sobre a faixa do outro grupo: quem move é o soltar da área.
                    if a.destino_arrasto().is_some() {
                        return;
                    }
                    let ws = m::reordenar_aba(&a.ws, &id, mv.para);
                    a.definir_ws(ws, cx);
                });
            })
            .ao_iniciar(move |i: &usize, window, cx| {
                let id = ids_iniciar[*i].clone();
                let _ = ent_iniciar.update(cx, |a, cx| {
                    a.arrasto_aba = Some((g, id.clone()));
                    a.ativar(&id, window, cx);
                });
            });
        let ent_dbl = ent.clone();
        let faixa = div()
            .id(SharedString::from(format!("faixa-vazia-{g:?}")))
            .debug_selector(move || format!("faixa-vazia-{g:?}"))
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_click(move |ev: &ClickEvent, window, cx| {
                // Duplo clique fora das abas: rascunho novo neste grupo.
                if ev.click_count() == 2 {
                    let _ = ent_dbl.update(cx, |a, cx| a.novo_rascunho(g, window, cx));
                }
            })
            .child(faixa);
        let ferramentas = self.ferramentas(g, grupo, det, window, cx);
        let caixa = self.caixas_faixa[idx(g)].clone();
        let alvo_arrasto = self.destino_arrasto() == Some(g);
        div()
            .relative()
            .flex()
            .flex_none()
            .h(px(ALTURA_FAIXA))
            .bg(if alvo_arrasto { gpui::rgba(0xffffff14).into() } else { fundo_faixa() })
            .child(gpui::canvas(move |b, _, _| caixa.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(cor::hairline()))
            .child(faixa)
            .child(ferramentas)
            .into_any_element()
    }

    fn ferramentas(
        &self, g: Grupo, grupo: &m::GrupoAbas, det: &HashMap<String, String>, _window: &mut Window, cx: &mut Context<Self>,
    ) -> AnyElement {
        let ent = cx.entity().downgrade();
        let itens: Vec<ItemLista> = grupo
            .tabs
            .iter()
            .map(|t| {
                let (id1, id2, e1, e2) = (t.id.clone(), t.id.clone(), ent.clone(), ent.clone());
                let detalhe = detalhe_de(det, &t.alvo);
                let icone_el = icone_aba(t);
                let rotulo_el = div()
                    .flex()
                    .items_center()
                    .child(titulo(&t.alvo))
                    .when(!detalhe.is_empty(), |d| d.child(div().text_size(tema::TEXTO_LABEL).text_color(cor::text_secondary()).child(format!("\u{2002}{detalhe}"))));
                ItemLista::new(t.id.clone(), icone_el, rotulo_el, move |window, cx| {
                    let _ = e1.update(cx, |a, cx| a.ativar(&id1, window, cx));
                })
                .modificado(self.sujo(&t.alvo))
                .ao_fechar(move |window, cx| {
                    let _ = e2.update(cx, |a, cx| a.fechar(Escopo::Uma(id2.clone()), window, cx));
                })
            })
            .collect();
        let ativa = grupo.active.clone();
        let tem = !grupo.tabs.is_empty();
        let (e_div, e_menu) = (ent.clone(), ent.clone());
        let ativa_div = ativa.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .pr(px(8.))
            .pl(px(4.))
            .when(tem, |d| {
                d.child(ListaAbas::new(SharedString::from(format!("lista-{g:?}")), &self.listas[idx(g)], itens).ativa(ativa.unwrap_or_default()))
            })
            .child(
                orquestrador_ui::widgets::acao(SharedString::from(format!("dividir-{g:?}")), "icons/columns-2.svg", ativa_div.is_some())
                    .tooltip_texto("Dividir o Editor à Direita (Ctrl+\\)")
                    .on_click(move |_, window, cx| {
                        if let Some(id) = &ativa_div {
                            let _ = e_div.update(cx, |a, cx| a.dividir(id, window, cx));
                        }
                    }),
            )
            .child(
                div().child(
                    gpui_kit::component::button::Button::new(SharedString::from(format!("mais-{g:?}")))
                        .ghost()
                        .xsmall()
                        .size(px(24.))
                        .child(icone("icons/ellipsis.svg", 14., cor::text_secondary()))
                        .tooltip("Mais Ações...")
                        .dropdown_menu(move |menu, window, cx| {
                            let Some(e) = e_menu.upgrade() else { return menu };
                            e.update(cx, |a, cx| a.menu_grupo(menu, g, window, cx))
                        }),
                ),
            )
            .into_any_element()
    }

    fn menu_grupo(&mut self, menu: PopupMenu, g: Grupo, _window: &mut Window, cx: &mut Context<Self>) -> PopupMenu {
        let ent = cx.entity().downgrade();
        let livres: Vec<&m::Aba> = self.ws.grupo(g).map(|x| x.tabs.iter().filter(|t| !t.pinned).collect()).unwrap_or_default();
        let salvas = livres.iter().any(|t| !self.sujo(&t.alvo));
        menu.item(item_de_menu(&ent, "Fechar Todas", "Ctrl+K W", !livres.is_empty(), move |a, w, cx| a.fechar(Escopo::Todas(g), w, cx)))
            .item(item_de_menu(&ent, "Fechar Salvas", "", salvas, move |a, w, cx| a.fechar(Escopo::Salvas(g), w, cx)))
            .separator()
            .item(item_de_menu(&ent, "Salvar Tudo", "", true, |a, w, cx| a.salvar_tudo(w, cx, |_, _, _, _| {})))
            .item(item_de_menu(&ent, "Reabrir Fechada", "Ctrl+Shift+T", !self.ws.closed.is_empty(), |a, w, cx| a.reabrir_fechada(w, cx)))
            .item(item_de_menu(&ent, "Unir Grupos", "", self.ws.groups.len() == 2, |a, _, cx| a.unir_grupos(cx)))
    }

    fn menu_aba(&mut self, menu: PopupMenu, aba: &m::Aba, _window: &mut Window, cx: &mut Context<Self>) -> PopupMenu {
        let ent = cx.entity().downgrade();
        let alvo = aba.alvo.clone();
        let suja = self.sujo(&alvo);
        let grupo = self.ws.localizar(&aba.id).map(|(g, _)| g);
        let (outras, direita, salvas, todas) = grupo.map_or((false, false, false, false), |g| {
            let at = g.tabs.iter().position(|t| t.id == aba.id).unwrap_or(0);
            (
                g.tabs.iter().any(|t| t.id != aba.id && !t.pinned),
                g.tabs[at + 1..].iter().any(|t| !t.pinned),
                g.tabs.iter().any(|t| !t.pinned && !self.sujo(&t.alvo)),
                g.tabs.iter().any(|t| !t.pinned),
            )
        });
        let gid = grupo.map(|g| g.id).unwrap_or(Grupo::A);
        let somente_leitura = alvo.doc_id().and_then(|d| self.doc(d)).is_some_and(|d| d.buffer.read_only());
        let rascunho = matches!(alvo, Alvo::Draft { .. });
        let tem_texto = matches!(alvo, Alvo::File { .. } | Alvo::Conflict { .. } | Alvo::Draft { .. });
        let pode_salvar = tem_texto && (rascunho || suja) && !somente_leitura;
        let fora = matches!(&alvo, Alvo::File { path, .. } if eh_absoluto(path) && relativo_a(&self.projeto, path).is_none());
        let tem_cursor = matches!(&alvo, Alvo::File { doc_id, .. } if self.docs.get(doc_id).is_some_and(|e| e.cursor.is_some() || e.doc.is_some()));
        let id = aba.id.clone();
        let (a1, a2, a3, a4, a5) = (alvo.clone(), alvo.clone(), alvo.clone(), alvo.clone(), alvo.clone());
        let (i1, i2, i3, i4, i5, i6) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        menu.min_w(px(320.))
            .item(item_de_menu(&ent, "Salvar", "Ctrl+S", pode_salvar, move |a, w, cx| a.salvar_alvo(a1.clone(), w, cx, |_, _, _, _| {})))
            .item(item_de_menu(&ent, "Salvar Tudo", "", true, |a, w, cx| a.salvar_tudo(w, cx, |_, _, _, _| {})))
            .separator()
            .item(item_de_menu(&ent, "Fechar", "Ctrl+F4", true, move |a, w, cx| a.fechar(Escopo::Uma(i1.clone()), w, cx)))
            .item(item_de_menu(&ent, "Fechar Outras", "", outras, move |a, w, cx| a.fechar(Escopo::Outras(i2.clone()), w, cx)))
            .item(item_de_menu(&ent, "Fechar à Direita", "", direita, move |a, w, cx| a.fechar(Escopo::Direita(i3.clone()), w, cx)))
            .item(item_de_menu(&ent, "Fechar Salvas", "", salvas, move |a, w, cx| a.fechar(Escopo::Salvas(gid), w, cx)))
            .item(item_de_menu(&ent, "Fechar Todas", "Ctrl+K W", todas, move |a, w, cx| a.fechar(Escopo::Todas(gid), w, cx)))
            .separator()
            .item(item_de_menu(&ent, "Copiar Caminho Relativo", "Ctrl+K Ctrl+Shift+C", !rascunho, move |a, _, cx| a.copiar_caminho(TipoCopia::Relativo, &a2, cx)))
            .item(item_de_menu(&ent, "Copiar o Caminho", "Shift+Alt+C", !rascunho, move |a, _, cx| a.copiar_caminho(TipoCopia::Absoluto, &a3, cx)))
            .item(item_de_menu(&ent, "Copiar Caminho de Navegação", "", tem_cursor, move |a, _, cx| a.copiar_caminho(TipoCopia::Navegacao, &a4, cx)))
            .separator()
            .item(item_de_menu(&ent, "Dividir à Direita", "Ctrl+\\", true, move |a, w, cx| a.dividir(&i4, w, cx)))
            .item(item_de_menu(&ent, "Mover para o Outro Grupo", "", true, move |a, _, cx| a.mover_para_outro(&i5, cx)))
            .item(item_de_menu(&ent, "Unir Grupos", "", self.ws.groups.len() == 2, |a, _, cx| a.unir_grupos(cx)))
            .item(item_de_menu(&ent, "Reabrir Fechada", "Ctrl+Shift+T", !self.ws.closed.is_empty(), |a, w, cx| a.reabrir_fechada(w, cx)))
            .separator()
            .item(item_de_menu(&ent, if aba.pinned { "Desafixar" } else { "Fixar" }, "Ctrl+K Shift+Enter", true, move |a, _, cx| {
                let ws = m::alternar_fixa(&a.ws, &i6);
                a.definir_ws(ws, cx);
            }))
            .item(item_de_menu(&ent, "Revelar no Explorer", "", !rascunho && !fora, move |_, _, cx| {
                if let Some(p) = a5.caminho() {
                    cx.emit(EventoEditor::RevelarNoExplorer(p.to_string()));
                }
            }))
    }

    fn ir_para_alteracao(&mut self, passo: i32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.doc_id_focado().filter(|d| self.com_alteracoes(d)) {
            let d = d.to_string();
            self.git_ir(&d, passo, window, cx);
        }
    }

    /// Menu de contexto do texto (`editItems` de file-view.tsx).
    fn menu_editor(&mut self, menu: PopupMenu, doc_id: &str, _window: &mut Window, cx: &mut Context<Self>) -> PopupMenu {
        use gpui_kit::component::input as kit;
        let Some(d) = self.doc(doc_id) else { return menu };
        let leitura = d.buffer.read_only();
        let selecao = !d.editor.read(cx).selected_range().is_empty();
        let sem_caminho = d.buffer.path.is_empty();
        let foco = d.editor.read(cx).focus_handle(cx);
        let alteracoes = self.com_alteracoes(doc_id);
        // `sempre`: o atalho aparece mesmo com o item desabilitado.
        let it = |m: PopupMenu, rotulo: &'static str, atalho: &'static str, acao: Box<dyn gpui::Action>, ok: bool, sempre: bool| {
            m.menu_element_with_disabled(acao, !ok, item_menu(rotulo, if ok || sempre { atalho } else { "" }))
        };
        let m = menu.action_context(foco).min_w(px(300.));
        let m = it(m, "Desfazer", "Ctrl+Z", Box::new(kit::Undo), !leitura, false);
        let m = it(m, "Refazer", "Ctrl+Y", Box::new(kit::Redo), !leitura, false).separator();
        let m = it(m, "Cortar", "Ctrl+X", Box::new(kit::Cut), !leitura && selecao, false);
        let m = it(m, "Copiar", "Ctrl+C", Box::new(kit::Copy), selecao, false);
        let m = it(m, "Colar", "Ctrl+V", Box::new(kit::Paste), !leitura, false);
        let m = it(m, "Selecionar Tudo", "Ctrl+A", Box::new(kit::SelectAll), true, false);
        let m = it(m, "Selecionar Próxima Ocorrência", "Ctrl+D", Box::new(documento::SelecionarProxima), true, false).separator();
        let m = it(m, "Comentar", "Ctrl+/", Box::new(documento::Comentar), !leitura, false);
        let m = it(m, "Mover Linha para Cima", "Alt+↑", Box::new(documento::MoverLinhaAcima), !leitura, false);
        let m = it(m, "Mover Linha para Baixo", "Alt+↓", Box::new(documento::MoverLinhaAbaixo), !leitura, false);
        let m = it(m, "Duplicar Linha", "Shift+Alt+↓", Box::new(documento::CopiarLinhaAbaixo), !leitura, false);
        let m = it(m, "Excluir Linha", "Ctrl+Shift+K", Box::new(documento::ExcluirLinha), !leitura, false);
        let m = it(m, "Formatar Documento", "Shift+Alt+F", Box::new(documento::Formatar), !leitura && !sem_caminho, true).separator();
        let m = it(m, "Localizar", "Ctrl+F", Box::new(kit::Search), true, false);
        let m = it(m, "Substituir", "Ctrl+H", Box::new(kit::Replace), !leitura, false);
        let m = it(m, "Ir para a Linha", "Ctrl+G", Box::new(documento::IrParaLinha), true, false).separator();
        let m = it(m, "Próxima Alteração", "Alt+F5", Box::new(documento::ProximaAlteracao), alteracoes, false);
        it(m, "Alteração Anterior", "Shift+Alt+F5", Box::new(documento::AlteracaoAnterior), alteracoes, false)
    }

    /// O Preview da aba `id`, criado na primeira vez.
    fn previa_de(&mut self, id: &str, cx: &mut Context<Self>) -> Entity<crate::markdown::Previa> {
        let area = cx.entity().downgrade();
        self.previas.entry(id.to_string()).or_insert_with(|| cx.new(|cx| crate::markdown::Previa::new(id, area, cx))).clone()
    }

    /// O Preview da aba focada, se ela estiver no Preview.
    pub fn previa_ativa(&self) -> Option<Entity<crate::markdown::Previa>> {
        let aba = self.ws.aba_focada()?;
        (aba.view == Some(Vista::Preview)).then(|| self.previas.get(&aba.id).cloned()).flatten()
    }

    fn corpo(&mut self, g: Grupo, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(grupo) = self.ws.grupo(g) else { return div().into_any_element() };
        let Some(aba) = grupo.ativa().cloned() else { return grupo_vazio(g, cx).into_any_element() };
        if let Some(v) = self.conteudos.get(&aba.id) {
            return div().flex().flex_col().flex_1().min_h_0().child(v.clone()).into_any_element();
        }
        let Some(doc_id) = aba.alvo.doc_id().map(str::to_string) else {
            return nota("Sem visualização para esta aba.", false, window, cx).into_any_element();
        };
        let estado = self.docs.get(&doc_id);
        let erro = match estado.and_then(|e| e.situacao.as_ref()) {
            Some(Situacao::Binario) => return nota("Arquivo binário: não há texto para mostrar aqui.", false, window, cx).into_any_element(),
            Some(Situacao::Grande) => return nota("Arquivo grande demais para mostrar aqui.", false, window, cx).into_any_element(),
            Some(Situacao::Erro(e)) => Some(e.clone()),
            None => None,
        };
        let Some((e, d)) = estado.and_then(|e| Some((e, e.doc.as_ref()?))) else {
            return match erro {
                Some(e) => nota_de_erro(&e, doc_id, window, cx).into_any_element(),
                None => nota("Lendo o arquivo…", false, window, cx).into_any_element(),
            };
        };
        let mudou_no_disco = d.sujo() && e.disco.is_some();
        let col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(e.notas().map(|(texto, perigo)| faixa_de_notas(texto, perigo)))
            .children(mudou_no_disco.then(|| faixa_do_disco(&doc_id, cx)));
        let markdown = matches!(&aba.alvo, Alvo::File { path, .. } if eh_markdown(path));
        if markdown && aba.view == Some(Vista::Preview) {
            let p = self.previa_de(&aba.id, cx);
            // `previa_de` pede `&mut self`: o documento é buscado de novo para emprestar o texto.
            if let Some(d) = self.doc(&doc_id) {
                p.update(cx, |p, cx| p.definir(d.buffer.draft(), d.buffer.path.clone(), cx));
            }
            return col.child(p).into_any_element();
        }
        col.child(self.editor_da_aba(&doc_id, d.editor.clone(), cx)).into_any_element()
    }

    /// O editor de texto da aba, com os comandos dele, e o que se desenha por cima: o minimapa, as marcas do Git e a barra de
    /// rolagem.
    fn editor_da_aba(&self, doc_id: &str, editor: Entity<EditorState>, cx: &mut Context<Self>) -> impl IntoElement {
        let camada_git = self.git_camada(doc_id, &editor, cx);
        let barra = self.docs.get(doc_id).map(|e| e.barra.camada(("barra-editor", editor.entity_id())));
        let id_doc = doc_id.to_string();
        let ent_k = cx.entity().downgrade();
        div()
            .key_context(documento::CONTEXTO)
            .on_action(cx.listener(|a, _: &documento::Salvar, w, cx| a.salvar_ativa(w, cx)))
            .on_action(cx.listener(move |a, _: &documento::Formatar, w, cx| {
                if let Some(d) = a.doc_id_focado().map(str::to_string) {
                    a.formatar_documento(&d, w, cx);
                }
            }))
            .on_action(cx.listener(|a, _: &documento::IrParaLinha, w, cx| a.abrir_ir_para(w, cx)))
            .on_action(cx.listener(|a, _: &documento::Comentar, w, cx| a.comando(Comando::Comentar, w, cx)))
            .on_action(cx.listener(|a, _: &documento::MoverLinhaAcima, w, cx| a.comando(Comando::MoverLinhaAcima, w, cx)))
            .on_action(cx.listener(|a, _: &documento::MoverLinhaAbaixo, w, cx| a.comando(Comando::MoverLinhaAbaixo, w, cx)))
            .on_action(cx.listener(|a, _: &documento::CopiarLinhaAbaixo, w, cx| a.comando(Comando::CopiarLinhaAbaixo, w, cx)))
            .on_action(cx.listener(|a, _: &documento::CopiarLinhaAcima, w, cx| a.comando(Comando::CopiarLinhaAcima, w, cx)))
            .on_action(cx.listener(|a, _: &documento::ExcluirLinha, w, cx| a.comando(Comando::ExcluirLinha, w, cx)))
            .on_action(cx.listener(|a, _: &documento::SelecionarProxima, w, cx| a.comando(Comando::SelecionarProxima, w, cx)))
            .on_action(cx.listener(|a, _: &documento::SelecionarLinha, w, cx| a.comando(Comando::SelecionarLinha, w, cx)))
            .on_action(cx.listener(|a, _: &documento::InserirLinhaAbaixo, w, cx| a.comando(Comando::InserirLinhaAbaixo, w, cx)))
            .on_action(cx.listener(|a, _: &documento::IrParaPar, w, cx| a.comando(Comando::IrParaPar, w, cx)))
            .on_action(cx.listener(|a, _: &documento::ProximaAlteracao, w, cx| a.ir_para_alteracao(1, w, cx)))
            .on_action(cx.listener(|a, _: &documento::AlteracaoAnterior, w, cx| a.ir_para_alteracao(-1, w, cx)))
            // O Esc fecha o bloco do Git antes de qualquer atalho do editor.
            .capture_key_down(cx.listener({
                let id = doc_id.to_string();
                move |a, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" && a.git_fechar(&id, cx) {
                        cx.stop_propagation();
                    }
                }
            }))
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(documento::cor::fundo())
            .child(
                // O texto quebra na borda do minimapa e o Kit reserva 10 px à
                // direita; o editor passa por baixo do minimapa, desenhado por cima (`gutter_git::SOB_MINIMAPA`).
                div().flex_1().min_w_0().h_full().mr(-px(crate::gutter_git::SOB_MINIMAPA)).child(ComTemaDoEditor(Some(
                    Editor::new(&editor)
                        .appearance(false)
                        .bordered(false)
                        .h_full()
                        // O tamanho XSmall tira os 8 px de cima e deixa 4 px nas laterais; mais 2 px à esquerda completam o recuo.
                        .with_size(gpui_kit::component::Size::XSmall)
                        .pl(px(2.))
                        .font_family(documento::FONTE_EDITOR)
                        .text_size(documento::TAMANHO_EDITOR)
                        .line_height(documento::LINHA_EDITOR)
                        .into_any_element(),
                ))),
            )
            .context_menu(move |menu, window, cx| {
                let Some(e) = ent_k.upgrade() else { return menu };
                e.update(cx, |a, cx| a.menu_editor(menu, &id_doc, window, cx))
            })
            .child({
                // Sem base do Git não há faixa no minimapa, e o texto começa na borda.
                let mini = minimapa::Minimapa::new(editor.clone());
                match self.docs.get(doc_id).map(|e| &e.git).filter(|e| e.base.is_some()) {
                    Some(e) => mini.com_git(crate::gutter_git::faixa_minimapa(&e.blocos)),
                    None => mini,
                }
            })
            // Depois do minimapa: a régua fica por cima dele.
            .children(camada_git)
            // Por último: o polegador passa por cima do minimapa e das marcas, como no VS Code.
            .children(barra)
    }

    fn grupo(&mut self, g: Grupo, det: &HashMap<String, String>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ent = cx.entity().downgrade();
        let ativa = self.ws.grupo(g).and_then(|gr| gr.ativa().cloned());
        let faixa = self.faixa(g, det, window, cx);
        let migalha = match &ativa {
            Some(t) if matches!(t.alvo, Alvo::File { .. }) => {
                let caminho = t.alvo.caminho().unwrap_or("").to_string();
                let extra = eh_markdown(&caminho).then(|| {
                    let (id, ent) = (t.id.clone(), ent.clone());
                    let previa = t.view == Some(Vista::Preview);
                    let botoes = previa.then(|| self.previas.get(&t.id).map(|p| crate::markdown::botoes(p, cx))).flatten();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(botoes)
                        .child(crate::markdown::seletor(previa, move |previa, _window, cx| {
                            let _ = ent.update(cx, |a, cx| {
                                let ws = m::definir_vista(&a.ws, &id, previa.then_some(Vista::Preview));
                                a.definir_ws(ws, cx);
                            });
                        }))
                        .into_any_element()
                });
                Some(migalhas::barra(&caminho, g, self.migalha.as_ref(), extra, ent.clone()).into_any_element())
            }
            _ => None,
        };
        let corpo = self.corpo(g, window, cx);
        div()
            .id(SharedString::from(format!("grupo-{g:?}")))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .on_mouse_down(MouseButton::Left, cx.listener(move |a, _: &MouseDownEvent, _, cx| a.focar_grupo(g, cx)))
            .child(faixa)
            .children(migalha)
            .child(div().relative().flex().flex_col().flex_1().min_h_0().child(corpo))
            .into_any_element()
    }

    /// Esc (ou a janela sem foco) cancela o arrasto na faixa de origem; sem isto, soltar sobre a outra faixa ainda moveria a aba.
    fn conferir_arrasto_cancelado(&mut self) {
        if let Some((origem, _)) = &self.arrasto_aba {
            if self.faixas[idx(*origem)].arrasto().is_none() {
                self.arrasto_aba = None;
            }
        }
    }

    /// Grupo de destino quando a aba arrastada está sobre a faixa do outro grupo.
    fn destino_arrasto(&self) -> Option<Grupo> {
        let (origem, _) = self.arrasto_aba.as_ref()?;
        let outro = origem.outro();
        self.ws.grupo(outro)?;
        self.caixas_faixa[idx(outro)].get().contains(&self.ponteiro).then_some(outro)
    }

    /// O mouse andou com uma aba presa: só redesenha quando ela entra na faixa do outro grupo ou sai dela.
    fn arrastar_aba(&mut self, ponteiro: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let antes = self.destino_arrasto();
        self.conferir_arrasto_cancelado();
        self.ponteiro = ponteiro;
        if self.destino_arrasto() != antes {
            cx.notify();
        }
    }

    /// O mouse andou até `x` com o divisor preso. Nenhum dos grupos fica com menos de 15%.
    fn arrastar_divisor(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some((x0, p0, largura)) = self.arrasto_divisor.filter(|&(_, _, largura)| largura > 0.) else { return };
        self.proporcao = (p0 + (x - x0) / largura).clamp(0.15, 0.85);
        cx.notify();
    }

    /// Soltar a aba arrastada sobre a faixa do outro grupo: entra antes da primeira aba cujo meio fica à direita.
    fn soltar_aba(&mut self, cx: &mut Context<Self>) {
        let destino = self.destino_arrasto();
        let Some((_, id)) = self.arrasto_aba.take() else { return };
        let Some(para) = destino else { return };
        let n = self.ws.grupo(para).map_or(0, |g| g.tabs.len());
        let x = self.ponteiro.x;
        let indice = (0..n)
            .filter(|&i| self.faixas[idx(para)].rolagem().bounds_for_item(i).is_some_and(|b| b.origin.x + b.size.width / 2. < x))
            .count();
        let ws = m::mover_aba(&self.ws, &id, para, Some(indice));
        self.definir_ws(ws, cx);
    }

    pub(crate) fn abrir_seletor_migalha(
        &mut self, g: Grupo, indice: usize, caminho: &str, clique: gpui::Point<gpui::Pixels>, window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let partes: Vec<&str> = caminho.split('/').filter(|s| !s.is_empty()).collect();
        let pasta = partes[..indice].join("/");
        let marcado = partes[..=indice].join("/");
        // Abaixo do item (a barra tem 22 px): o ponteiro está no meio dela.
        let ancora = gpui::point(clique.x - px(8.), clique.y + px(12.));
        self.migalha = Some(migalhas::Seletor::new(g, indice, pasta.clone(), marcado, ancora));
        self.ler_pasta_migalha(pasta, window, cx);
        cx.notify();
    }

    pub(crate) fn ler_pasta_migalha(&mut self, pasta: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.migalha.as_mut() {
            s.pasta = pasta.clone();
            s.leitura = None;
        }
        let raiz = PathBuf::from(&self.projeto);
        let p = pasta.clone();
        let t = cx.background_spawn(async move { files::list(&raiz, &p) });
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update(cx, |a, cx| {
                if let Some(s) = a.migalha.as_mut().filter(|s| s.pasta == pasta) {
                    s.leitura = Some(r);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn fechar_migalha(&mut self, cx: &mut Context<Self>) {
        self.migalha = None;
        cx.notify();
    }

    fn modal_pergunta(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.pergunta.as_ref()?;
        let mut rodape = div().flex().flex_wrap().justify_end().gap(px(8.)).child(
            orquestrador_ui::widgets::botao("pergunta-cancelar", "Cancelar", orquestrador_ui::widgets::Variante::Padrao, false)
                .on_click(cx.listener(|a, _, w, cx| a.responder(None, w, cx)))
                .test_support(),
        );
        for (chave, rotulo_acao, perigo) in &p.acoes {
            let chave: &'static str = chave;
            let variante = if *perigo { orquestrador_ui::widgets::Variante::Padrao } else { orquestrador_ui::widgets::Variante::Primario };
            let mut b = orquestrador_ui::widgets::botao(chave, *rotulo_acao, variante, false).on_click(cx.listener(move |a, _, w, cx| a.responder(Some(chave), w, cx)));
            if *perigo {
                b = b.text_color(cor::signal_error()).border_color(cor::signal_error());
            }
            rodape = rodape.child(b.test_support());
        }
        Some(modal(
            "pergunta",
            480.,
            p.titulo.clone(),
            widgets::texto_pretty("pergunta-corpo", p.corpo.clone(), tema::TEXTO_BODY, window, cx)
                .line_height(px(22.4))
                .text_color(cor::text_secondary())
                .into_any_element(),
            rodape.into_any_element(),
            window,
            cx.listener(|a, _: &MouseDownEvent, w, cx| a.responder(None, w, cx)),
        ))
    }

    fn modal_comparacao(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.comparacao.as_ref()?;
        let usar = c.modo == ModoComparacao::Usar;
        let titulo_m = if usar { "Usar a versão do disco?" } else { "Salvar sua edição sobre o disco?" };
        let corpo = crate::comparar::vista(&c.caminho, &c.linhas, usar, &c.rolagem);
        let rodape = div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(orquestrador_ui::widgets::botao("cmp-cancelar", "Cancelar", orquestrador_ui::widgets::Variante::Padrao, false).on_click(cx.listener(|a, _, _, cx| a.fechar_comparacao(cx))))
            .child(
                orquestrador_ui::widgets::botao(
                    "cmp-confirmar",
                    if usar { "Descartar minha edição e usar o disco" } else { "Salvar minha edição sobre o disco" },
                    if usar { orquestrador_ui::widgets::Variante::Padrao } else { orquestrador_ui::widgets::Variante::Primario },
                    false,
                )
                .when(usar, |b| b.text_color(cor::signal_error()).border_color(cor::signal_error()))
                .on_click(cx.listener(|a, _, w, cx| a.confirmar_comparacao(w, cx)))
                .test_support(),
            );
        Some(modal("comparacao", 960., titulo_m.into(), corpo, rodape.into_any_element(), window, cx.listener(|a, _: &MouseDownEvent, _, cx| a.fechar_comparacao(cx))))
    }

    fn fechar_comparacao(&mut self, cx: &mut Context<Self>) {
        self.comparacao = None;
        cx.notify();
    }

    fn painel_ir_para(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let i = self.ir_para.as_ref()?;
        Some(
            div()
                .absolute()
                .top(px(8.))
                .right(px(16.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .p(px(8.))
                .rounded(tema::RAIO_SM)
                .border_1()
                .border_color(cor::hairline())
                .bg(cor::raised_black())
                .on_key_down(cx.listener(|a, ev: &KeyDownEvent, w, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        a.fechar_ir_para(w, cx);
                    }
                }))
                .child(div().text_size(tema::TEXTO_LABEL).text_color(cor::text_secondary()).child("Linha:coluna"))
                .child(div().w(px(112.)).child(Input::new(&i.campo).small()))
                .child(orquestrador_ui::widgets::botao_pequeno("ir-para").child("Ir").on_click(cx.listener(|a, _, w, cx| a.confirmar_ir_para(w, cx))))
                .children(i.erro.clone().map(|e| div().w_full().text_size(tema::TEXTO_LABEL).text_color(cor::signal_error()).child(e)))
                .into_any_element(),
        )
    }
}

/// Marca d'água do grupo vazio: a marca do app a 6%.
fn marca_dagua() -> impl IntoElement {
    gpui::svg().path(orquestrador_ui::recursos::icone::MARCA_MONO).size(px(240.)).text_color(cor::marca_dagua())
}

/// O grupo sem aba: o duplo clique abre um rascunho.
fn grupo_vazio(g: Grupo, cx: &mut Context<AreaEditor>) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("vazio-{g:?}")))
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .bg(cor::pitch_black())
        .on_click(cx.listener(move |a, ev: &ClickEvent, window, cx| {
            if ev.click_count() == 2 {
                a.novo_rascunho(g, window, cx);
            }
        }))
        .child(marca_dagua())
        .test_support()
}

/// A área sem projeto e sem aba: o duplo clique abre um arquivo novo.
fn inicio(cx: &mut Context<AreaEditor>) -> impl IntoElement {
    div()
        .id("inicio")
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .on_click(cx.listener(|a, ev: &ClickEvent, window, cx| {
            if ev.click_count() == 2 {
                a.novo_arquivo(window, cx);
            }
        }))
        .child(marca_dagua())
}

/// Entre os dois grupos: arrastar muda a largura deles.
fn divisor_de_grupos(cx: &mut Context<AreaEditor>) -> impl IntoElement {
    div()
        .id("divisor-grupos")
        .w(px(4.))
        .flex_none()
        .h_full()
        .cursor_col_resize()
        .hover(|s| s.bg(cor::hairline()))
        .on_mouse_down(MouseButton::Left, cx.listener(|a, ev: &MouseDownEvent, _, cx| {
            a.arrasto_divisor = Some((f32::from(ev.position.x), a.proporcao, a.largura));
            cx.notify();
        }))
}

/// O aviso no alto da área, com o botão que o fecha.
fn faixa_de_aviso(texto: String, cx: &mut Context<AreaEditor>) -> gpui::Div {
    let fechar = widgets::acao("fechar-aviso", orquestrador_ui::recursos::icone::FECHAR, true).on_click(cx.listener(|a, _, _, cx| {
        a.aviso = None;
        cx.notify();
    }));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .min_h(px(28.))
        .px(px(12.))
        .py(px(4.))
        .border_b_1()
        .border_color(cor::hairline())
        .child(div().min_w_0().text_size(tema::TEXTO_LABEL).text_color(cor::text_secondary()).child(texto))
        .child(div().ml_auto().child(fechar))
}

/// A faixa de avisos no alto da aba.
fn faixa_de_notas(texto: String, perigo: bool) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .min_h(px(32.))
        .px(px(12.))
        .py(px(4.))
        .border_b_1()
        .border_color(cor::hairline())
        .text_size(tema::TEXTO_LABEL)
        .text_color(if perigo { cor::signal_error() } else { cor::text_secondary() })
        .child(div().min_w_0().child(texto))
}

/// O arquivo mudou no disco com edição não salva: as duas saídas passam pela comparação.
fn faixa_do_disco(doc_id: &str, cx: &mut Context<AreaEditor>) -> gpui::Div {
    let comparar = |modo: ModoComparacao| {
        let id = doc_id.to_string();
        cx.listener(move |a, _, _, cx| a.abrir_comparacao(&id, modo, cx))
    };
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .min_h(px(32.))
        .px(px(12.))
        .border_b_1()
        .border_color(cor::hairline())
        .child(div().text_size(tema::TEXTO_LABEL).text_color(cor::signal_error()).child(MUDOU_NO_DISCO))
        .child(widgets::botao_pequeno("usar-disco").child("Comparar e usar o disco").on_click(comparar(ModoComparacao::Usar)).test_support())
        .child(
            widgets::botao_pequeno("manter-edicao")
                .child("Comparar e salvar minha edição")
                .on_click(comparar(ModoComparacao::Manter))
                .test_support(),
        )
}

/// O arquivo que não se leu, com o motivo e o botão que tenta de novo.
fn nota_de_erro(motivo: &str, doc_id: String, window: &mut Window, cx: &mut Context<AreaEditor>) -> gpui::Div {
    let tentar = cx.listener(move |a, _, window, cx| {
        a.estado(&doc_id).situacao = None;
        a.ler_faltantes(window, cx);
    });
    nota(motivo, true, window, cx).child(widgets::botao_pequeno("tentar-de-novo").child("Tentar de novo").on_click(tentar).test_support())
}

/// Nota no lugar do editor (`Note` de media-view.tsx): texto cinza a 16 px da borda.
fn nota(texto: &str, perigo: bool, window: &mut Window, cx: &mut App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(8.))
        .p(px(16.))
        .bg(cor::pitch_black())
        .text_size(tema::TEXTO_BODY)
        .line_height(px(22.))
        .text_color(if perigo { cor::signal_error() } else { cor::text_tertiary() })
        .child(widgets::texto_pretty("nota", texto.to_string(), tema::TEXTO_BODY, window, cx))
}

/// Modal do Lobe UI: a máscara comum, cartão `raised_black` com borda e raio de 8 px.
fn modal(
    id: &'static str, largura: f32, titulo: SharedString, corpo: AnyElement, rodape: AnyElement, window: &Window,
    fora: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    deferred(
        anchored().position(gpui::point(px(0.), px(0.))).child(
            widgets::mascara(id, window)
                .flex()
                .items_start()
                .justify_center()
                .pt(px(100.))
                .child(
                    div()
                        .id("modal-cartao")
                        .occlude()
                        .w(px(largura))
                        .max_w(gpui::relative(0.9))
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .p(px(20.))
                        .rounded(tema::RAIO_MD)
                        .bg(cor::raised_black())
                        .border_1()
                        .border_color(gpui::rgba(0xffffff26))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(div().text_size(tema::TEXTO_TITLE).font_weight(gpui::FontWeight::SEMIBOLD).child(titulo))
                        .child(corpo)
                        .child(rodape),
                )
                .on_mouse_down(MouseButton::Left, fora),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

impl Render for AreaEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.avisar_mudancas(cx);
        self.conferir_arrasto_cancelado();
        if !self.previas.is_empty() {
            let ws = &self.ws;
            self.previas.retain(|id, _| ws.localizar(id).is_some());
        }
        let dois = self.ws.groups.len() == 2;
        let mostrar_inicio = self.projeto.is_empty() && self.ws.groups.iter().all(|g| g.tabs.is_empty());
        let grupos: Vec<Grupo> = self.ws.groups.iter().map(|g| g.id).collect();
        let mut linha = div().id("grupos").relative().flex().flex_1().min_h_0().h_full();
        if mostrar_inicio {
            linha = linha.child(inicio(cx));
        } else {
            // O detalhe depende de todas as abas do workspace: um só para os dois grupos.
            let caminhos: Vec<&str> = self.ws.abas().filter_map(|t| t.alvo.caminho()).collect();
            let det = detalhes(&caminhos);
            for (i, g) in grupos.iter().enumerate() {
                if i == 1 {
                    linha = linha.child(divisor_de_grupos(cx));
                }
                let fr = match i {
                    _ if !dois => 1.,
                    0 => self.proporcao,
                    _ => 1. - self.proporcao,
                };
                let el = self.grupo(*g, &det, window, cx);
                linha = linha.child(div().flex().min_w_0().min_h_0().h_full().flex_grow(1.).flex_shrink(1.).flex_basis(gpui::relative(fr)).child(el));
            }
        }
        if self.arrasto_aba.is_some() {
            linha = linha
                .on_mouse_move(cx.listener(|a, ev: &MouseMoveEvent, _, cx| a.arrastar_aba(ev.position, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|a, _: &MouseUpEvent, _, cx| {
                    a.soltar_aba(cx);
                    cx.notify();
                }));
        }
        if self.arrasto_divisor.is_some() {
            linha = linha
                .on_mouse_move(cx.listener(|a, ev: &MouseMoveEvent, _, cx| a.arrastar_divisor(ev.position.x.into(), cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|a, _: &MouseUpEvent, _, cx| {
                    a.arrasto_divisor = None;
                    a.agendar_recuperacao(cx);
                    cx.notify();
                }));
        }
        let ent = cx.entity().downgrade();
        linha = linha.child(
            gpui::canvas(
                move |b, _, cx| {
                    let _ = ent.update(cx, |a, _| a.largura = f32::from(b.size.width));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        let aviso = self.aviso.clone().map(|(texto, _)| faixa_de_aviso(texto, cx));
        let pergunta = self.modal_pergunta(window, cx);
        let comparacao = self.modal_comparacao(window, cx);
        let ir_para = self.painel_ir_para(cx);
        let migalha = self.migalha.as_ref().map(|s| migalhas::seletor(s, cx.entity().downgrade()));
        for alvo in crate::markdown::pedidos() {
            // Link relativo clicado no Preview.
            cx.defer_in(window, move |a, w, cx| a.abrir_arquivo(&alvo, Abertura::default(), w, cx));
        }
        div()
            .id("area-editor")
            .track_focus(&self.foco)
            .key_context("AreaEditor")
            .capture_key_down(cx.listener(|a, ev: &KeyDownEvent, w, cx| a.tecla(ev, w, cx)))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(cor::pitch_black())
            .font_family(tema::FONTE)
            .text_color(cor::text_primary())
            .children(aviso)
            .child(linha)
            .children(ir_para)
            .children(self.abrir_rapido.as_ref().map(|(v, _)| deferred(v.clone()).with_priority(2)))
            .children(migalha)
            .children(pergunta)
            .children(comparacao)
    }
}


#[cfg(test)]
mod testes {
    use super::*;
    use gpui_kit::TestAppContext;

    fn montar(cx: &mut TestAppContext) -> gpui::WindowHandle<AreaEditor> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            orquestrador_ui::tema::aplicar(cx);
        });
        cx.add_window(|w, cx| AreaEditor::com_armazenamento("", Rc::new(RefCell::new(ArquivoChaves::abrir(None))), w, cx))
    }

    #[gpui_kit::test]
    fn gravacao_terminada_remove_estado_de_aba_fechada(cx: &mut TestAppContext) {
        let j = montar(cx);
        let arquivo = std::env::temp_dir().join(format!("{}.txt", novo_doc_id()));
        std::fs::write(&arquivo, "base").unwrap();
        let caminho = arquivo.to_string_lossy().replace('\\', "/");
        j.update(cx, |a, w, cx| {
            a.abrir_arquivo(&caminho, Abertura::default(), w, cx);
        }).unwrap();
        cx.run_until_parked();
        let id = j.update(cx, |a, w, cx| {
            let id = a.ws.aba_focada().unwrap().alvo.doc_id().unwrap().to_string();
            a.doc_mut(&id).unwrap().trocar_texto("editado", w, cx);
            a.salvar_ativa(w, cx);
            a.remover(&[caminho], cx);
            assert!(a.docs[&id].gravando.is_some());
            id
        }).unwrap();
        cx.run_until_parked();
        let salvo = std::fs::read_to_string(&arquivo).unwrap();
        std::fs::remove_file(arquivo).unwrap();
        assert_eq!(salvo, "editado");
        j.update(cx, |a, _, _| assert!(!a.docs.contains_key(&id))).unwrap();
    }

    /// Quem entra na espera do documento com o "Salvar como" do rascunho aberto recebe o resultado dele.
    #[gpui_kit::test]
    fn espera_do_salvar_como_do_rascunho_recebe_o_resultado(cx: &mut TestAppContext) {
        let j = montar(cx);
        let destino = std::env::temp_dir().join(format!("{}.txt", novo_doc_id()));
        let id = j.update(cx, |a, w, cx| {
            a.novo_arquivo(w, cx);
            let id = a.ws.aba_focada().unwrap().alvo.doc_id().unwrap().to_string();
            a.doc_mut(&id).unwrap().trocar_texto("rascunho", w, cx);
            a.salvar_ativa(w, cx);
            id
        }).unwrap();
        let fim = Rc::new(std::cell::Cell::new(None));
        let f = fim.clone();
        j.update(cx, |a, w, cx| a.salvar_buffer(id, w, cx, move |_, ok, _, _| f.set(Some(ok)))).unwrap();
        let d = destino.clone();
        cx.simulate_new_path_selection(move |_| Some(d));
        cx.run_until_parked();
        let salvo = std::fs::read_to_string(&destino).unwrap();
        std::fs::remove_file(&destino).unwrap();
        assert_eq!(salvo, "rascunho");
        assert_eq!(fim.get(), Some(true));
    }

    #[gpui_kit::test]
    fn nao_salvos_calcula_uma_chave_por_aba_suja_e_preserva_a_ordem(cx: &mut TestAppContext) {
        let j = montar(cx);
        j.update(cx, |a, _, _| {
            let caminhos: Vec<_> = (0..12).rev().map(|n| format!("{n}.txt")).collect();
            for (i, p) in caminhos.iter().chain(caminhos.iter()).enumerate() {
                let alvo = Alvo::Conflict { path: p.clone() };
                a.ws.groups[0].tabs.push(m::Aba {
                    id: i.to_string(), alvo, pinned: false, preview: false, view: None,
                });
                a.conflitos.insert(chave_conflito(p), RascunhoConflito {
                    path: p.clone(), origin: "base".into(), draft: "editado".into(), revision: "r1".into(),
                });
            }
            m::CALCULOS_CHAVE.set(0);
            assert_eq!(a.nao_salvos(), caminhos);
            assert!(m::CALCULOS_CHAVE.get() <= a.ws.abas().count());
        }).unwrap();
    }
}
