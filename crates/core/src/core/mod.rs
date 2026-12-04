//! O estado do app: o orquestrador, os lotes delegados, a fila e os executores. Não conhece a
//! interface: os eventos saem por `Emit`, que os testes trocam por um canal.
pub mod capacity;
pub mod frame;
pub mod projects;
pub mod pty;

use crate::agents::cli::{self, Exes};
use crate::agents::delegate;
use crate::agents::hook;
use crate::agents::session::{self, Places, Session};
use crate::config::{self, Choice, Options};
use crate::core::capacity::{Global, Grant, Resources};
use crate::core::pty::{write_to, Buffer, Shared, Term, WeakWriter};
use crate::ide::files;
use crate::ide::git;
use crate::proc;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;
/// Saída dos terminais, fora do `Emit` (que é JSON): `(id, seq, bytes)`, na ordem de cada terminal.
pub type TermOut = Arc<dyn Fn(&str, u64, &[u8]) + Send + Sync>;
/// Entrada dos terminais por id, fora do lock do `Core`: escrever uma tecla não espera o laço da sessão.
type Writers = Arc<Mutex<HashMap<String, WeakWriter>>>;

pub const ORCHESTRATOR: &str = "orchestrator";
/// Os ids de shell são `shell-<n>`, gerados pelo frontend. Não colidem com `exec-<n>` nem com `orchestrator`.
pub const SHELL_PREFIX: &str = "shell-";
const EXECUTOR_SIZE: (u16, u16) = (110, 30);
const SEM_PROJETO: &str = "Escolha a pasta do projeto primeiro.";
pub const INTERNAL_ERROR: &str = "Este projeto parou com um erro interno. Feche a aba e abra de novo.";
/// Acima disto o prompt não vai na linha de comando (o limite do Windows é 32767 caracteres).
const PROMPT_ARG_MAX: usize = 20_000;

/// Se `id` é de um shell do usuário.
pub fn is_shell(id: &str) -> bool {
    id.starts_with(SHELL_PREFIX)
}

/// Se `id` é de um terminal com teclado (o orquestrador ou um shell): saída com agrupamento curto e envio urgente.
pub fn is_interactive(id: &str) -> bool {
    id == ORCHESTRATOR || is_shell(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NodeState {
    AwaitingChoice,
    Queued,
    Running,
    Done,
    Stopped,
    Failed,
}

impl NodeState {
    fn is_final(self) -> bool {
        matches!(self, NodeState::Done | NodeState::Stopped | NodeState::Failed)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ExecutorNode {
    pub id: String,
    pub batch: String,
    pub index: usize,
    pub title: String,
    pub state: NodeState,
    pub choice: Option<Choice>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub seq: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreSnapshot {
    pub orchestrator_open: bool,
    pub executors_running: usize,
    pub executors_queued: usize,
}

/// Como uma tarefa terminou, do jeito que volta ao orquestrador.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub text: String,
    pub exit: String,
    pub ok: bool,
}

impl Outcome {
    /// O estado final do nó que terminou a rodada com este resultado.
    fn state(&self) -> NodeState {
        if self.ok { NodeState::Done } else { NodeState::Failed }
    }
}

/// `title` = primeira linha da tarefa, cortada em 80 caracteres.
pub fn title(task: &str) -> String {
    task.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(80).collect()
}

/// Quantas linhas do `git status` o resultado do lote mostra; o resto vira uma linha de contagem.
const MAX_LINHAS_GIT: usize = 200;

/// O Git do projeto no fim do lote: a saída do `git status --porcelain` (no modo com repositório), ou o modo sem Git.
pub enum GitLote {
    Status(String),
    NoRepo,
    NoGit,
    RepoAbove(String),
}

/// A saída de um lote terminado (`delegate.rs`, entregue pelo `mcp.rs`).
pub fn format_result(items: &[(String, Outcome)], git: &Result<GitLote, String>) -> String {
    let mut out = String::new();
    for (i, (title, outcome)) in items.iter().enumerate() {
        out += &format!("--- EXECUTOR {}/{} ---\n{title}\n{}\n", i + 1, items.len(), outcome.text.trim_end());
        out += &format!("executor_exit: {}{}\n", outcome.exit, if outcome.ok { "" } else { " (FALHOU)" });
    }
    // O que o Git diz que está alterado agora. Não é o diff do lote: o que já estava pendente
    // antes aparece junto. Sem Git, a seção diz só o motivo.
    const CABECALHO: &str = "git status (tudo o que está alterado agora, inclusive o que já estava pendente antes desta delegação):\n";
    out += "--- GIT ---\n";
    out += &match git {
        Err(why) => format!("{CABECALHO}(git status falhou: {why})\n"),
        Ok(GitLote::Status(status)) => format!("{CABECALHO}{}", lista(status)),
        Ok(GitLote::NoRepo) => "(sem Git: a pasta não é um repositório Git)\n".to_string(),
        Ok(GitLote::NoGit) => "(sem Git: o Git não foi encontrado neste computador)\n".to_string(),
        Ok(GitLote::RepoAbove(root)) => format!("(sem Git: a pasta está dentro do repositório {root}, que não é a raiz do projeto)\n"),
    };
    out += "--- FIM ---\n";
    out
}

/// As linhas do `git status` para o resultado: até `MAX_LINHAS_GIT`, depois a contagem do que ficou de fora.
fn lista(status: &str) -> String {
    if status.trim().is_empty() {
        return "(nada)\n".to_string();
    }
    let linhas: Vec<&str> = status.trim_end().lines().collect();
    let mut out: String = linhas.iter().take(MAX_LINHAS_GIT).map(|l| format!("{l}\n")).collect();
    if linhas.len() > MAX_LINHAS_GIT {
        out += &format!("(… e mais {} arquivos; rode git status para ver todos)\n", linhas.len() - MAX_LINHAS_GIT);
    }
    out
}

/// Como a tarefa terminou, se `payload` é o sinal de fim da rodada do executor: a última resposta dele.
/// Claude Code: o JSON do hook `Stop`. Codex: o JSON do `notify`, que (medido no 0.162) também
/// chega para a rodada interna que gera o título da conversa, cuja entrada é outra: só vale a
/// rodada cuja entrada começa pelo prompt que o app mandou.
///
/// O executor é de turno único: o fim da rodada o encerra, com o que ele deixou rodando. O `Stop` do Claude lista
/// isso em `background_tasks` e `session_crons` (documentado; a sessão estaria "pausada, esperando o trabalho em
/// segundo plano"), e então a tarefa volta como falha, com a lista, para o orquestrador decidir. O `notify` do Codex
/// não diz nada disso (`codex-rs/hooks/src/legacy_notify.rs`): ali vale só a regra do prompt do executor.
pub fn turn_end(payload: &str, prompt: &str) -> Option<Outcome> {
    let v: Value = serde_json::from_str(payload).ok()?;
    let text = |key: &str| v[key].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("(o executor terminou sem texto de resposta)").to_string();
    let done = |text: String| Outcome { text, exit: "0".into(), ok: true };
    if v["hook_event_name"] == "Stop" {
        let left = left_running(&v);
        if left.is_empty() {
            return Some(done(text("last_assistant_message")));
        }
        let text = format!(
            "{}\n\nO executor terminou a rodada com trabalho em segundo plano, encerrado junto com ele:\n{}",
            text("last_assistant_message"),
            left.join("\n")
        );
        return Some(Outcome { text, exit: "segundo plano".into(), ok: false });
    }
    if v["type"] == "agent-turn-complete" {
        let head = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect::<String>();
        let ours = head(prompt);
        let inputs = v["input-messages"].as_array()?;
        return inputs.iter().any(|m| head(m.as_str().unwrap_or("")) == ours).then(|| done(text("last-assistant-message")));
    }
    None
}

/// Uma linha por tarefa em segundo plano (`background_tasks`) e por agendamento (`session_crons`) do `Stop` do Claude.
fn left_running(stop: &Value) -> Vec<String> {
    let items = |key: &str| stop[key].as_array().cloned().unwrap_or_default();
    let field = |item: &Value, key: &str| item[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(200).collect::<String>());
    let tasks = items("background_tasks").into_iter().map(|t| {
        let what = field(&t, "command").or_else(|| field(&t, "description")).unwrap_or_else(|| "(sem descrição)".into());
        format!("- {}: {what}", field(&t, "type").unwrap_or_else(|| "tarefa".into()))
    });
    let crons = items("session_crons").into_iter().map(|c| {
        let when = field(&c, "schedule").unwrap_or_default();
        format!("- agendamento {when}: {}", field(&c, "prompt").unwrap_or_else(|| "(sem descrição)".into()))
    });
    tasks.chain(crons).collect()
}

struct Slot {
    buffer: Shared,
    term: Option<Term>,
    size: (u16, u16),
    gen: u64,
}

impl Slot {
    fn new(gen: u64) -> Slot {
        Slot { buffer: Shared::new(Mutex::new(Buffer::default())), term: None, size: EXECUTOR_SIZE, gen }
    }
}

struct Node {
    info: ExecutorNode,
    dir: PathBuf,
    /// Compartilhado: o laço da sessão o leva para fora do lock a cada volta sem copiar o texto.
    prompt: Arc<str>,
}

#[cfg(test)]
fn test_node(index: usize, state: NodeState) -> Node {
    Node {
        info: ExecutorNode {
            id: format!("exec-{index}"),
            batch: "test".into(),
            index,
            title: "test".into(),
            state,
            choice: None,
        },
        dir: PathBuf::new(),
        prompt: Arc::from(""),
    }
}

struct Batch {
    id: String,
    titles: Vec<String>,
    outcomes: Vec<Option<Outcome>>,
}

struct Inner {
    exes: Exes,
    places: Places,
    cfg_path: PathBuf,
    project: Option<String>,
    session: Option<Session>,
    choice: Option<Choice>,
    slots: HashMap<String, Slot>,
    nodes: Vec<Node>,
    batches: Vec<Batch>,
    seen: HashSet<String>,
    counter: u64,
    epoch: u64,
    /// Uma operação do Git (`git_idle`) roda sem o lock: enquanto esta marca estiver ligada, nenhum lote novo é aceito.
    git_exclusive: bool,
}

/// Desmarca `git_exclusive` ao sair de escopo. Vale também quando o comando do Git falha ou entra em pânico.
struct GitExclusive(Arc<Mutex<Inner>>);

impl Drop for GitExclusive {
    fn drop(&mut self) {
        // Um pânico em outra thread pode ter envenenado o lock, mas a marca tem que ser solta do mesmo jeito.
        self.0.lock().unwrap_or_else(|e| e.into_inner()).git_exclusive = false;
    }
}

/// O projeto aberto. `subfolder` vale quando a pasta escolhida é uma subpasta da raiz do repositório.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub project: String,
    pub subfolder: bool,
}

#[derive(Clone)]
pub struct Core {
    inner: Arc<Mutex<Inner>>,
    emit: Emit,
    term_out: TermOut,
    writers: Writers,
    capacity: Arc<Global>,
    config_lock: Arc<Mutex<()>>,
    owner: String,
}

impl Core {
    pub fn new(exes: Exes, places: Places, cfg_path: PathBuf, emit: Emit) -> Core {
        Self::with_capacity(
            exes, places, cfg_path, emit, Global::new(Resources::real()), "core".into(), Arc::new(Mutex::new(())),
        )
    }

    pub fn with_capacity(
        exes: Exes,
        places: Places,
        cfg_path: PathBuf,
        emit: Emit,
        capacity: Arc<Global>,
        owner: String,
        config_lock: Arc<Mutex<()>>,
    ) -> Core {
        let inner = Inner {
            exes,
            places,
            cfg_path,
            project: None,
            session: None,
            choice: None,
            slots: HashMap::new(),
            nodes: Vec::new(),
            batches: Vec::new(),
            seen: HashSet::new(),
            counter: 0,
            epoch: 0,
            git_exclusive: false,
        };
        let term_out: TermOut = Arc::new(|_, _, _| {});
        Core { inner: Arc::new(Mutex::new(inner)), emit, term_out, writers: Writers::default(), capacity, config_lock, owner }
    }

    /// Para onde vai a saída dos terminais; sem isto ela só fica no buffer (o retrato).
    pub fn with_term_out(mut self, term_out: TermOut) -> Core {
        self.term_out = term_out;
        self
    }

    /// Troca de onde vêm CPU e memória para o teto. O app usa `Resources::real()`, que `new` já põe; os testes
    /// põem recursos fixos, para o resultado não depender da máquina.
    pub fn with_resources(mut self, resources: Resources) -> Core {
        self.capacity = Global::new(resources);
        self
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>, String> {
        self.inner.lock().map_err(|_| INTERNAL_ERROR.into())
    }

    fn config_lock(&self) -> MutexGuard<'_, ()> {
        self.config_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn resolve_project(folder: &Path) -> Result<Opened, String> {
        if !folder.exists() {
            return Err(format!("A pasta {} não existe.", folder.display()));
        }
        if !folder.is_dir() {
            return Err(format!("{} não é uma pasta.", folder.display()));
        }
        let (project, subfolder) = match proc::git_root(folder) {
            Some(root) => {
                let subfolder = !proc::mesma_pasta(folder, Path::new(&root));
                (root, subfolder)
            }
            None => (folder.display().to_string(), false),
        };
        Ok(Opened { project, subfolder })
    }

    /// `folder` passa a ser o projeto. Dentro de um repositório, o projeto é a raiz dele; fora (ou se o Git não abre a
    /// pasta), é a própria pasta, no caminho em que veio. Erro se a pasta não existe ou não é pasta.
    pub fn set_project(&self, folder: &Path) -> Result<Opened, String> {
        let opened = Self::resolve_project(folder)?;
        let mut inner = self.lock()?;
        if inner.session.is_some() {
            return Err("Feche o orquestrador antes de trocar de projeto.".into());
        }
        inner.project = Some(opened.project.clone());
        Ok(opened)
    }

    /// Fecha a pasta aberta; shells seguem vivos no diretório em que foram iniciados.
    pub fn close_project(&self) -> Result<(), String> {
        let mut inner = self.lock()?;
        if inner.session.is_some() {
            return Err("Feche o orquestrador antes de trocar de projeto.".into());
        }
        inner.project = None;
        Ok(())
    }

    /// A pasta do projeto como caminho, para os comandos que a recebem.
    pub fn repo(&self) -> Result<PathBuf, String> {
        self.lock()?.project.clone().map(PathBuf::from).ok_or_else(|| SEM_PROJETO.into())
    }

    /// Roda `run` com a pasta do projeto, mas só se nenhum executor estiver pendente e nenhuma outra operação
    /// do Git estiver em curso. Vale para o pull, a troca e a criação de branch: puxar commits só sem executor
    /// pendente. Sob o lock, marca `git_exclusive` e solta o lock antes de rodar `run`: o comando pode demorar
    /// (rede, janela de credencial) sem travar o app, e nenhum executor começa até ele terminar. Enquanto a
    /// marca estiver ligada, `accept_batches` não aceita lote novo, então nenhum executor começa no meio do
    /// comando.
    pub fn git_idle<T>(&self, run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let project = {
            let mut inner = self.lock()?;
            // Recusa enquanto algum executor não terminou (esperando escolha, na fila, rodando ou esperando o
            // orquestrador): a branch não muda e os commits não entram no meio de um lote.
            if inner.nodes.iter().any(|n| !n.info.state.is_final()) {
                return Err("Há executores trabalhando. Espere o lote terminar.".into());
            }
            if inner.git_exclusive {
                return Err("Outra operação do Git está em andamento.".into());
            }
            let project = inner.project.clone().ok_or(SEM_PROJETO)?;
            inner.git_exclusive = true;
            project
        };
        let _exclusive = GitExclusive(self.inner.clone());
        run(Path::new(&project))
    }

    pub fn options(&self) -> Result<Options, String> {
        let (path, codex) = {
            let inner = self.lock()?;
            (inner.cfg_path.clone(), inner.exes.codex())
        };
        let cfg = {
            let _config = self.config_lock();
            config::read(&path)?
        };
        Ok(config::options(&cfg, &codex))
    }

    pub fn start_orchestrator(&self, choice: Choice, cols: u16, rows: u16) -> Result<(), String> {
        config::check_choice("orchestrator", &choice)?;
        // Sessões antigas de dono morto saem antes do lock: cada pasta pode esperar uns 2 s por arquivo preso, e o lock
        // parado seguraria os terminais deste projeto e o agendador da admissão, que é um só para todos os projetos.
        let places = self.lock()?.places.clone();
        session::recover_orphans(&places);
        let mut inner = self.lock()?;
        let project = inner.project.clone().ok_or(SEM_PROJETO)?;
        if inner.session.is_some() {
            return Err("Já há um orquestrador aberto.".into());
        }
        let _config = self.config_lock();
        let mut cfg = config::read(&inner.cfg_path)?;
        cfg.orchestrator = choice.clone();
        config::save(&inner.cfg_path, &cfg)?;
        drop(_config);

        let (session, created) = Session::create(&inner.places, &inner.exes.app, &project, &cfg);
        let started = created.and_then(|_| {
            let spawn = cli::orchestrator(&inner.exes, &choice, &project, &session);
            inner.slots.remove(ORCHESTRATOR);
            self.spawn(&mut inner, ORCHESTRATOR, &spawn, Some((cols, rows)), None)
        });
        if let Err(e) = started {
            drop(inner);
            session::remove_dir(&session.dir);
            return Err(e);
        }
        inner.session = Some(session);
        inner.epoch += 1;
        let (core, epoch) = (self.clone(), inner.epoch);
        std::thread::spawn(move || core.pump(epoch));
        Ok(())
    }

    /// Abre o PowerShell do usuário no slot `id`, na pasta `cwd` do projeto (relativa, com "/"; `Some("")` é a raiz;
    /// `None` é a raiz do projeto ou, sem projeto, a pasta pessoal), e devolve o programa que abriu. Recusado se esse id
    /// já tiver um vivo; outros shells não contam. Cada início tem buffer novo. Pasta que sai do projeto, não existe ou é
    /// `.git` é recusada antes de o shell abrir.
    pub fn start_shell_in(&self, id: &str, cols: u16, rows: u16, cwd: Option<&str>) -> Result<String, String> {
        if !is_shell(id) {
            return Err("Id de shell inválido.".into());
        }
        let mut inner = self.lock()?;
        if inner.slots.get(id).is_some_and(|s| s.term.is_some()) {
            return Err("Já há um shell aberto com este id.".into());
        }
        let dir = match (inner.project.as_deref(), cwd) {
            (Some(project), Some(rel)) => files::plain(Path::new(project), rel, true)?.to_string_lossy().into_owned(),
            (Some(project), None) => project.to_string(),
            (None, None) => {
                let home = crate::platform::pasta_pessoal();
                let home = if home.as_os_str().is_empty() { std::env::current_dir().map_err(|e| e.to_string())? } else { home };
                home.to_string_lossy().into_owned()
            }
            (None, Some(_)) => return Err(SEM_PROJETO.into()),
        };
        inner.slots.remove(id);
        let mut started = Err("Ainda não suportado neste sistema.".to_string());
        for program in crate::platform::SHELLS {
            started = self.spawn(&mut inner, id, &cli::shell(program, &dir), Some((cols, rows)), None).map(|_| program);
            if started.is_ok() {
                break;
            }
        }
        if started.is_err() {
            inner.slots.remove(id);
        }
        started.map(str::to_string)
    }

    /// Fecha o shell `id`: tira o slot, e o processo morre com ele. Não emite evento. Id que não é de shell ou
    /// que não existe não faz nada.
    pub fn close_shell(&self, id: &str) -> Result<(), String> {
        let mut inner = self.lock()?;
        if is_shell(id) {
            inner.slots.remove(id);
        }
        Ok(())
    }

    pub fn apply_executor_choice(&self, choice: Choice) -> Result<(), String> {
        let mut inner = self.lock()?;
        inner.choice = Some(choice);
        self.schedule(&mut inner);
        Ok(())
    }

    /// Só o orquestrador e os shells recebem teclado; os executores são somente leitura e qualquer outro id é ignorado.
    pub fn term_write(&self, id: &str, data: &str) -> Result<(), String> {
        if !is_interactive(id) {
            return Ok(());
        }
        // O lock dos escritores é curto e só dele: o do `Core` pode estar com o laço da sessão (que lê o disco). A escrita
        // em si segue o lock de cada terminal, então as teclas de um terminal saem na ordem em que chegam.
        let writer = self.writers.lock().map_err(|_| INTERNAL_ERROR.to_string())?.get(id).and_then(WeakWriter::upgrade);
        if let Some(writer) = writer {
            write_to(&writer, data.as_bytes());
        }
        Ok(())
    }

    /// O CLI (`claude` ou `codex`) que roda agora no terminal `id`, pelo processo, não pelo que foi digitado: num shell, ele
    /// muda quando o CLI abre e quando sai. Só o orquestrador e os shells, que recebem teclado; `None` para o resto.
    pub fn term_cli(&self, id: &str) -> Result<Option<&'static str>, String> {
        let inner = self.lock()?;
        if !is_interactive(id) {
            return Ok(None);
        }
        Ok(inner.slots.get(id).and_then(|s| s.term.as_ref()).and_then(Term::cli))
    }

    /// Vale também para um nó ainda sem PTY: o tamanho fica guardado para quando ele abrir.
    pub fn term_resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        if let Some(slot) = self.lock()?.slots.get_mut(id) {
            slot.size = (cols, rows);
            if let Some(term) = &slot.term {
                term.resize(cols, rows);
            }
        }
        Ok(())
    }

    pub fn term_snapshot(&self, id: &str) -> Result<Snapshot, String> {
        let buffer = self.lock()?.slots.get(id).map(|s| s.buffer.clone());
        match buffer {
            Some(buffer) => {
                let buf = buffer.lock().map_err(|_| INTERNAL_ERROR.to_string())?;
                Ok(Snapshot { seq: buf.seq, data: buf.data.clone() })
            }
            None => Ok(Snapshot { seq: 0, data: Vec::new() }),
        }
    }

    pub fn stop_executor(&self, id: &str) -> Result<(), String> {
        let mut inner = self.lock()?;
        if let Some(i) = inner.nodes.iter().position(|n| n.info.id == id && !n.info.state.is_final()) {
            let outcome = Outcome { text: "interrompido pelo usuário".into(), exit: "interrompido".into(), ok: false };
            self.finish(&mut inner, i, NodeState::Stopped, outcome);
        }
        Ok(())
    }

    pub fn has_running(&self) -> Result<bool, String> {
        let inner = self.lock()?;
        Ok(inner.session.is_some() || inner.nodes.iter().any(|n| !n.info.state.is_final()))
    }

    pub fn snapshot(&self) -> Result<CoreSnapshot, String> {
        let inner = self.lock()?;
        Ok(CoreSnapshot {
            orchestrator_open: inner.session.is_some(),
            executors_running: inner.nodes.iter().filter(|n| n.info.state == NodeState::Running).count(),
            executors_queued: inner.nodes.iter()
                .filter(|n| matches!(n.info.state, NodeState::AwaitingChoice | NodeState::Queued)).count(),
        })
    }

    /// Mata tudo, os shells inclusive, e limpa a sessão e a regra.
    pub fn shutdown(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let session = self.teardown(&mut inner);
        inner.slots.clear();
        drop(inner);
        remove_session(session);
    }

    /// A pasta da sessão viva, para os testes e para diagnóstico.
    pub fn session_dir(&self) -> Option<PathBuf> {
        self.lock().ok()?.session.as_ref().map(|s| s.dir.clone())
    }

    #[cfg(test)]
    pub(crate) fn test_set_state(&self, orchestrator: bool, running: usize, queued: usize) {
        let mut inner = self.inner.lock().unwrap();
        inner.session = orchestrator.then(|| Session { dir: std::env::temp_dir().join("orq-test-session") });
        inner.nodes.clear();
        for n in 0..running {
            inner.nodes.push(test_node(n, NodeState::Running));
        }
        for n in running..running + queued {
            inner.nodes.push(test_node(n, NodeState::Queued));
        }
    }

    #[cfg(test)]
    pub(crate) fn test_choice(&self) -> Option<Choice> {
        self.inner.lock().unwrap().choice.clone()
    }

    #[cfg(test)]
    pub(crate) fn test_emit(&self) {
        (self.emit)("test-event", json!({}));
    }

    #[cfg(test)]
    pub(crate) fn test_poison_lock(&self) {
        let inner = self.inner.clone();
        let _ = std::thread::spawn(move || {
            let _guard = inner.lock().unwrap();
            panic!("envenena só o Core deste projeto");
        })
        .join();
    }

    /// Encerra a sessão e devolve a pasta dela, que quem chamou apaga com `remove_session` depois de soltar o lock:
    /// a remoção pode esperar uns 2 s por arquivo preso de executor recém-morto, e o lock parado nesse tempo seguraria
    /// os terminais deste projeto e o agendador da admissão, que é um só para todos os projetos.
    fn teardown(&self, inner: &mut Inner) -> Option<Session> {
        inner.epoch += 1;
        // Os shells não pertencem à sessão: saem daqui e só `shutdown` os mata.
        inner.slots.retain(|id, _| is_shell(id));
        self.capacity.cancel_owner(&self.owner);
        inner.nodes.clear();
        inner.batches.clear();
        inner.seen.clear();
        inner.choice = None;
        inner.session.take()
    }

    fn spawn(
        &self, inner: &mut Inner, id: &str, spawn: &cli::Spawn, size: Option<(u16, u16)>, grant: Option<Grant>,
    ) -> Result<(), String> {
        inner.counter += 1;
        let gen = inner.counter;
        let slot = inner.slots.entry(id.to_string()).or_insert_with(|| Slot::new(gen));
        slot.gen = gen;
        if let Some(size) = size {
            slot.size = size;
        }
        let (out, data_id) = (self.term_out.clone(), id.to_string());
        let (core, exit_id) = (self.clone(), id.to_string());
        let gap = if is_interactive(id) { pty::INTERACTIVE_GAP } else { pty::READ_ONLY_GAP };
        let term = Term::spawn(
            spawn,
            slot.size,
            gap,
            slot.buffer.clone(),
            move |seq, bytes| out(&data_id, seq, bytes),
            move |code| {
                core.on_exit(&exit_id, gen, code);
                drop(grant);
            },
        )?;
        {
            // Quem saiu já não tem `Weak` vivo: sai da tabela aqui, no próximo início.
            let mut writers = self.writers.lock().unwrap_or_else(|e| e.into_inner());
            writers.retain(|_, w| w.strong_count() > 0);
            writers.insert(id.to_string(), term.writer());
        }
        slot.term = Some(term);
        Ok(())
    }

    fn on_exit(&self, id: &str, gen: u64, code: Option<u32>) {
        let Ok(mut inner) = self.lock() else { return };
        // Um processo de uma sessão anterior terminando agora não mexe na atual.
        match inner.slots.get_mut(id) {
            Some(slot) if slot.gen == gen => slot.term = None,
            _ => return,
        }
        if id == ORCHESTRATOR {
            let session = self.teardown(&mut inner);
            drop(inner);
            // A pasta some antes do aviso: quem recebe `orchestrator-exit` já não a encontra.
            remove_session(session);
            (self.emit)("orchestrator-exit", json!({ "code": code }));
        } else if is_shell(id) {
            inner.slots.remove(id);
            (self.emit)("shell-exit", json!({ "id": id, "code": code }));
        } else if let Some(i) = inner.nodes.iter().position(|n| n.info.id == id && n.info.state == NodeState::Running) {
            // O sinal de fim pode ter chegado junto com a saída do processo.
            match signal(&inner.nodes[i].dir, &inner.nodes[i].prompt) {
                Some(outcome) => self.finish(&mut inner, i, outcome.state(), outcome),
                None => {
                    let code = code.map_or("desconhecido".to_string(), |c| c.to_string());
                    let text = format!("O executor terminou sem sinal de fim de rodada (código de saída {code}).");
                    self.finish(&mut inner, i, NodeState::Failed, Outcome { text, exit: code, ok: false });
                }
            }
        }
    }

    /// Laço da sessão: recebe os lotes pedidos pelo comando de delegação e os sinais de fim de rodada dos executores.
    fn pump(&self, epoch: u64) {
        // A fila não é reavaliada aqui: o agendador da admissão (`capacity.rs`) relê a memória a cada volta dele.
        loop {
            std::thread::sleep(Duration::from_millis(200));
            // O sinal de fim de cada executor é lido no disco sem o lock do `Core`: com muitos executores, os comandos dos terminais
            // (tamanho, retrato, escrita) não esperam essa leitura.
            let running: Vec<(String, PathBuf, Arc<str>)> = {
                let Ok(inner) = self.lock() else { return };
                if inner.epoch != epoch {
                    return;
                }
                inner.nodes.iter()
                    .filter(|n| n.info.state == NodeState::Running)
                    .map(|n| (n.info.id.clone(), n.dir.clone(), n.prompt.clone()))
                    .collect()
            };
            let ended: Vec<(String, Outcome)> = running.into_iter()
                .filter_map(|(id, dir, prompt)| Some((id, signal(&dir, &prompt)?)))
                .collect();
            let Ok(mut inner) = self.lock() else { return };
            if inner.epoch != epoch {
                return;
            }
            self.accept_batches(&mut inner);
            for (id, outcome) in ended {
                // Entre as duas voltas do lock o executor pode ter sido parado: só termina quem ainda roda.
                if let Some(i) = inner.nodes.iter().position(|n| n.info.id == id && n.info.state == NodeState::Running) {
                    self.finish(&mut inner, i, outcome.state(), outcome);
                }
            }
            // Só aqui, fora do laço por índice: o resultado do nó final já está no lote, então ele pode sair da lista.
            inner.nodes.retain(|n| !n.info.state.is_final());
        }
    }

    fn accept_batches(&self, inner: &mut Inner) {
        // Com uma operação do Git em curso, o pedido fica na pasta `requests`: `seen` marca o que já foi decidido,
        // então a volta seguinte do laço o lê, sem perder nem repetir o lote.
        if inner.git_exclusive {
            return;
        }
        let Some(session) = &inner.session else { return };
        let (requests, exec) = (session.dir.join("requests"), session.dir.join("exec"));
        let mut ids: Vec<String> = std::fs::read_dir(&requests)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| !name.ends_with(".tmp") && !inner.seen.contains(name))
            .collect();
        ids.sort();
        for id in ids {
            // Marcado antes de ler: um lote que não abre fica decidido (nada roda, a falha é entregue), não é um
            // lote para tentar de novo a cada volta do laço.
            inner.seen.insert(id.clone());
            let tasks = match delegate::read_manifest(&requests.join(&id)) {
                Ok(tasks) => tasks,
                Err(why) => {
                    fail_batch(inner.session.as_ref(), &id, &why);
                    continue;
                }
            };
            let titles: Vec<String> = tasks.iter().map(|t| title(t)).collect();
            inner.batches.push(Batch { id: id.clone(), titles: titles.clone(), outcomes: vec![None; tasks.len()] });
            for (index, task) in tasks.iter().enumerate() {
                inner.counter += 1;
                let node_id = format!("exec-{}", inner.counter);
                let info = ExecutorNode { id: node_id.clone(), batch: id.clone(), index, title: titles[index].clone(), state: NodeState::AwaitingChoice, choice: None };
                inner.slots.insert(node_id.clone(), Slot::new(0));
                inner.nodes.push(Node { info, dir: exec.join(&node_id), prompt: cli::executor_prompt(task).into() });
            }
            // Cada nó entra na sessão já no estado em que vai ficar: rodando, na fila ou esperando a escolha.
            let first = inner.nodes.len() - tasks.len();
            self.schedule_from(inner, first, true);
        }
    }

    fn schedule(&self, inner: &mut Inner) {
        self.schedule_from(inner, 0, false);
    }

    /// Registra os executores na fila compartilhada; a admissão e a ordem são globais entre projetos.
    /// Sem escolha de executor ninguém abre. Os nós a partir de `new_from` são novos (quando
    /// `announce`): saem como `node-added` em vez de `node-state`.
    fn schedule_from(&self, inner: &mut Inner, new_from: usize, announce: bool) {
        for i in 0..inner.nodes.len() {
            let is_new = announce && i >= new_from;
            let before = inner.nodes[i].info.state;
            if matches!(before, NodeState::AwaitingChoice | NodeState::Queued)
                && inner.choice.is_some() {
                    inner.nodes[i].info.state = NodeState::Queued;
                    let id = inner.nodes[i].info.id.clone();
                    if is_new || before != NodeState::Queued {
                        self.announce(&inner.nodes[i].info, is_new);
                    }
                    self.request_start(&id, &inner.nodes[i].info.batch);
                    continue;
                }
            if is_new || inner.nodes[i].info.state != before {
                self.announce(&inner.nodes[i].info, is_new);
            }
        }
    }

    fn request_start(&self, id: &str, batch: &str) {
        let inner = Arc::downgrade(&self.inner);
        let (emit, term_out, writers) = (self.emit.clone(), self.term_out.clone(), self.writers.clone());
        let owner = self.owner.clone();
        let capacity = Arc::downgrade(&self.capacity);
        let config_lock = self.config_lock.clone();
        let job = id.to_string();
        self.capacity.request(&self.owner, batch, id, move |grant| {
            let (Some(inner), Some(capacity)) = (inner.upgrade(), capacity.upgrade()) else { return };
            let core = Core { inner, emit, term_out, writers, capacity, config_lock, owner };
            core.start_granted(&job, grant);
        });
    }

    fn start_granted(&self, id: &str, grant: Grant) {
        let Ok(mut inner) = self.lock() else { return };
        let Some(i) = inner.nodes.iter()
            .position(|n| n.info.id == id && n.info.state == NodeState::Queued) else { return };
        let Some(choice) = inner.choice.clone() else { return };
        inner.nodes[i].info.state = NodeState::Running;
        inner.nodes[i].info.choice = Some(choice.clone());
        self.announce(&inner.nodes[i].info, false);
        if let Err(why) = self.start(&mut inner, i, &choice, grant) {
            self.finish(&mut inner, i, NodeState::Failed, Outcome { text: why, exit: "não iniciou".into(), ok: false });
        }
    }

    fn announce(&self, node: &ExecutorNode, is_new: bool) {
        if is_new {
            (self.emit)("node-added", json!(node));
        } else {
            (self.emit)("node-state", json!({ "id": node.id, "state": node.state, "choice": node.choice }));
        }
    }

    fn start(&self, inner: &mut Inner, i: usize, choice: &Choice, grant: Grant) -> Result<(), String> {
        let (id, dir, mut prompt) = (inner.nodes[i].info.id.clone(), inner.nodes[i].dir.clone(), inner.nodes[i].prompt.clone());
        let project = inner.project.clone().unwrap_or_default();
        let io = |e: std::io::Error| format!("Não foi possível preparar o executor em {}: {e}", dir.display());
        std::fs::create_dir_all(dir.join("hook")).map_err(io)?;
        if prompt.len() > PROMPT_ARG_MAX {
            let file = dir.join("tarefa.md");
            std::fs::write(&file, prompt.as_bytes()).map_err(io)?;
            prompt = format!("Leia o arquivo {} por inteiro e siga as instruções dele.", file.display()).into();
            inner.nodes[i].prompt = prompt.clone();
        }
        let (spawn, settings) = cli::executor(&inner.exes, choice, &project, &dir, &prompt);
        if let Some(settings) = settings {
            std::fs::write(dir.join("settings.json"), settings).map_err(io)?;
        }
        self.spawn(inner, &id, &spawn, None, Some(grant))
    }

    /// Estado final de um nó: avisa o frontend, tira o slot (o processo morre com ele e a tela some), guarda
    /// o resultado no lote e, se era o último, entrega o lote. Cancela a solicitação de vaga pendente.
    /// O laço do `pump` remove o nó de `inner.nodes` depois. Não reagenda a fila: todo nó `Queued` já tem o pedido
    /// dele na admissão (feito ao entrar na fila), e a vaga que este nó solta é vista pelo agendador da admissão.
    fn finish(&self, inner: &mut Inner, i: usize, state: NodeState, outcome: Outcome) {
        let node = &mut inner.nodes[i].info;
        node.state = state;
        let (id, batch, index) = (node.id.clone(), node.batch.clone(), node.index);
        self.announce(&inner.nodes[i].info, false);
        inner.slots.remove(&id);
        self.capacity.cancel(&self.owner, &id);
        if let Some(b) = inner.batches.iter_mut().find(|b| b.id == batch) {
            b.outcomes[index] = Some(outcome);
        }
        self.deliver(inner, &batch);
    }

    /// Com todas as tarefas do lote em estado final, escreve o resultado que o comando de delegação
    /// espera. Publicado por renomeação.
    fn deliver(&self, inner: &mut Inner, batch: &str) {
        let Some(pos) = inner.batches.iter().position(|b| b.id == batch && b.outcomes.iter().all(Option::is_some)) else { return };
        let done = inner.batches.remove(pos);
        let items: Vec<(String, Outcome)> = done.titles.into_iter().zip(done.outcomes.into_iter().flatten()).collect();
        let Some(results) = inner.session.as_ref().map(|s| s.dir.join("results")) else { return };
        let project = inner.project.clone().unwrap_or_default();
        let batch = batch.to_string();
        // O `git status` leva segundos num repositório grande: roda fora do lock do Core, que segura teclado e terminais.
        std::thread::spawn(move || {
            let dir = Path::new(&project);
            let git = match git::modo(dir) {
                Ok(git::Modo::Repo) => proc::git_saida(dir, &["status", "--porcelain", "--untracked-files=all"]).map(GitLote::Status),
                Ok(git::Modo::NoRepo) => Ok(GitLote::NoRepo),
                Ok(git::Modo::NoGit) => Ok(GitLote::NoGit),
                Ok(git::Modo::RepoAbove(root)) => Ok(GitLote::RepoAbove(root)),
                Err(why) => Err(why),
            };
            write_result(&results, &batch, &format_result(&items, &git));
        });
    }
}

/// Apaga a pasta de uma sessão encerrada por `teardown`; chamada sem o lock do `Core`.
fn remove_session(ended: Option<Session>) {
    if let Some(warning) = ended.and_then(|s| session::remove_dir(&s.dir)) {
        eprintln!("{warning}");
    }
}

/// O fim de turno do executor na pasta `hook` (`dir` é a pasta dele), conferido contra o `prompt`. O que não é o fim
/// (a rodada de título do Codex, ou um formato que o app não reconhece) vira `.ignorado`: sai da leitura, mas fica
/// como prova de por que o executor não terminou.
fn signal(dir: &Path, prompt: &str) -> Option<Outcome> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("hook")).ok()?.flatten().map(|e| e.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "json"));
    files.sort();
    files.iter().find_map(|file| {
        let Ok(bytes) = std::fs::read(file) else { return None };
        let found = turn_end(&String::from_utf8_lossy(&bytes), prompt);
        if found.is_none() {
            let _ = std::fs::rename(file, file.with_extension("ignorado"));
        }
        found
    })
}

/// Um lote que não pôde ser lido não roda nada: a falha vai no lugar do resultado, para o `delegar` que espera não
/// ficar pendurado. Sem a seção de Git: nada foi executado e nenhum executor chegou a abrir.
fn fail_batch(session: Option<&Session>, batch: &str, why: &str) {
    let Some(results) = session.map(|s| s.dir.join("results")) else { return };
    let text = format!("O lote não pôde ser lido e nada foi executado: {why}\nDelegue as tarefas de novo.\n--- FIM ---\n");
    write_result(&results, batch, &text);
}

/// Publica um resultado de lote em `results\<lote>.txt`, por renomeação: quem espera nunca lê o arquivo pela metade.
fn write_result(results: &Path, batch: &str, text: &str) {
    let tmp = results.join(format!("{batch}.tmp"));
    if let Err(e) = std::fs::write(&tmp, text).and_then(|_| hook::rename_retrying(&tmp, &results.join(format!("{batch}.txt")))) {
        eprintln!("Aviso: o resultado do lote {batch} não pôde ser gravado: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ide::git;
    use crate::testutil::{commit_all, git, identity, write, Tmp};

    fn ok(text: &str) -> Outcome {
        Outcome { text: text.into(), exit: "0".into(), ok: true }
    }

    #[test]
    fn titulo_e_a_primeira_linha_cortada_em_80() {
        assert_eq!(title("\n  Remova X.\nEscopo: Y."), "Remova X.");
        assert_eq!(title(&"ã".repeat(200)).chars().count(), 80);
        assert_eq!(title(""), "");
    }

    #[test]
    fn resultado_de_um_lote_concluido() {
        let items = [("Tarefa A".to_string(), ok("Fiz A.\ncódigo 0\n")), ("Tarefa B".to_string(), ok("Fiz B."))];
        let text = format_result(&items, &Ok(GitLote::Status(" M a.txt\n?? b.txt\n".into())));
        assert_eq!(
            text,
            "--- EXECUTOR 1/2 ---\nTarefa A\nFiz A.\ncódigo 0\nexecutor_exit: 0\n\
             --- EXECUTOR 2/2 ---\nTarefa B\nFiz B.\nexecutor_exit: 0\n\
             --- GIT ---\ngit status (tudo o que está alterado agora, inclusive o que já estava pendente antes desta delegação):\n M a.txt\n?? b.txt\n\
             --- FIM ---\n"
        );
    }

    #[test]
    fn resultado_com_interrompido_falha_e_git_vazio_ou_quebrado() {
        let items = [
            ("A".to_string(), ok("ok")),
            ("B".to_string(), Outcome { text: "interrompido pelo usuário".into(), exit: "interrompido".into(), ok: false }),
            ("C".to_string(), Outcome { text: "O executor terminou sem sinal de fim de rodada (código de saída 3).".into(), exit: "3".into(), ok: false }),
        ];
        let text = format_result(&items, &Ok(GitLote::Status("\n".into())));
        assert!(text.contains("--- EXECUTOR 2/3 ---\nB\ninterrompido pelo usuário\nexecutor_exit: interrompido (FALHOU)\n"));
        assert!(text.contains("--- EXECUTOR 3/3 ---\nC\nO executor terminou sem sinal de fim de rodada (código de saída 3).\nexecutor_exit: 3 (FALHOU)\n"));
        assert!(text.ends_with("delegação):\n(nada)\n--- FIM ---\n"));
        let text = format_result(&items[..1], &Err("código 128".into()));
        assert!(text.ends_with("(git status falhou: código 128)\n--- FIM ---\n"));
    }

    #[test]
    fn resultado_sem_git_diz_so_o_motivo_em_uma_linha() {
        let items = [("A".to_string(), ok("feito"))];
        let casos = [
            (GitLote::NoRepo, "--- GIT ---\n(sem Git: a pasta não é um repositório Git)\n--- FIM ---\n"),
            (GitLote::NoGit, "--- GIT ---\n(sem Git: o Git não foi encontrado neste computador)\n--- FIM ---\n"),
            (
                GitLote::RepoAbove("D:\\raiz".into()),
                "--- GIT ---\n(sem Git: a pasta está dentro do repositório D:\\raiz, que não é a raiz do projeto)\n--- FIM ---\n",
            ),
        ];
        for (git, secao) in casos {
            let text = format_result(&items, &Ok(git));
            assert!(text.ends_with(secao), "{text}");
            assert!(!text.contains("git status"), "sem Git não há a linha do git status: {text}");
        }
    }

    #[test]
    fn resultado_corta_o_git_status_em_200_linhas_e_conta_o_resto() {
        let items = [("A".to_string(), ok("feito"))];
        let status: String = (1..=203).map(|n| format!(" M arq{n}.txt\n")).collect();
        let text = format_result(&items, &Ok(GitLote::Status(status)));
        assert!(text.contains(" M arq200.txt\n(… e mais 3 arquivos; rode git status para ver todos)\n--- FIM ---\n"), "{text}");
        assert!(!text.contains("arq201.txt"));
        let text = format_result(&items, &Ok(GitLote::Status((1..=200).map(|n| format!(" M a{n}\n")).collect())));
        assert!(!text.contains("e mais"), "exatamente 200 linhas não tem contagem: {text}");
    }

    // Os dois JSON abaixo são os que os CLIs reais entregaram na medição (encurtados).
    #[test]
    fn fim_de_rodada_do_claude() {
        let payload = r#"{"session_id":"db7a","permission_mode":"bypassPermissions","hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"OK","background_tasks":[]}"#;
        assert_eq!(turn_end(payload, "qualquer"), Some(ok("OK")));
        assert_eq!(turn_end(r#"{"hook_event_name":"PreToolUse"}"#, "x"), None);
        assert_eq!(turn_end("", "x"), None);
    }

    #[test]
    fn claude_com_trabalho_em_segundo_plano_volta_como_falha_com_a_lista() {
        // Campos como na documentação do `Stop`: tarefa com `command` (shell), só com `description` (subagente), e
        // um agendamento da sessão.
        let payload = r#"{"hook_event_name":"Stop","last_assistant_message":"Rodando os testes.",
            "background_tasks":[{"id":"t1","type":"shell","status":"running","description":"testes","command":"npm test"},
                                {"id":"t2","type":"subagent","status":"running","description":"revisar o diff"}],
            "session_crons":[{"id":"c1","schedule":"*/5 * * * *","recurring":true,"prompt":"ver o CI"}]}"#;
        let got = turn_end(payload, "x").unwrap();
        assert!(!got.ok && got.exit == "segundo plano" && got.state() == NodeState::Failed, "{got:?}");
        assert_eq!(
            got.text,
            "Rodando os testes.\n\nO executor terminou a rodada com trabalho em segundo plano, encerrado junto com ele:\n\
             - shell: npm test\n- subagent: revisar o diff\n- agendamento */5 * * * *: ver o CI"
        );
        // Listas vazias (o payload medido) ou ausentes: fim normal.
        let vazio = r#"{"hook_event_name":"Stop","last_assistant_message":"OK","background_tasks":[],"session_crons":[]}"#;
        assert_eq!(turn_end(vazio, "x"), Some(ok("OK")));
        assert_eq!(turn_end(r#"{"hook_event_name":"Stop","last_assistant_message":"OK"}"#, "x"), Some(ok("OK")));
    }

    #[test]
    fn fim_de_rodada_do_codex_ignora_a_rodada_do_titulo() {
        let prompt = "Execute só a tarefa abaixo.\n\nTAREFA:\nresponda apenas OK";
        let real = json!({ "type": "agent-turn-complete", "client": "codex-tui", "input-messages": [prompt.replace('\n', "\r\n")], "last-assistant-message": "OK" });
        let title = json!({ "type": "agent-turn-complete", "client": "codex-tui",
            "input-messages": [format!("Generate a concise, single-line task title of at most 36 characters.\n\nUser prompt:\n{prompt}")],
            "last-assistant-message": "{\"title\":\"Responda OK\"}" });
        assert_eq!(turn_end(&real.to_string(), prompt), Some(ok("OK")));
        assert_eq!(turn_end(&title.to_string(), prompt), None);
    }

    /// Um Core com um repositório de teste (branch `main` e `outra`), sem CLI real nem configuração.
    fn git_core(tag: &str) -> (Core, Tmp) {
        git_core_with(tag, Arc::new(|_: &str, _: Value| {}))
    }

    fn git_core_with(tag: &str, emit: Emit) -> (Core, Tmp) {
        let root = Tmp::new("orq-core", tag);
        let repo = root.0.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        identity(&repo);
        write(&repo, "a.txt", "a");
        commit_all(&repo, "a");
        git(&repo, &["branch", "outra"]);
        let core = core_vazio(&root.0, emit);
        core.set_project(&repo).unwrap();
        (core, root)
    }

    /// A limpeza das sessões órfãs, que pode esperar segundos por arquivo preso, roda sem o lock do projeto: os
    /// terminais e o agendador da admissão não esperam por ela.
    #[cfg(windows)]
    #[test]
    fn orfa_presa_nao_segura_o_lock_ao_abrir_o_orquestrador() {
        use std::os::windows::fs::OpenOptionsExt;
        let (core, root) = git_core("orfa-presa");
        // Sessão de um dono comprovadamente morto (este processo, com outra hora de início), com um arquivo aberto sem
        // compartilhar exclusão: `remove_dir` tenta por uns 2 s e desiste.
        let name = format!("strategist-{:032x}", 7);
        let orphan = root.0.join("temp").join(&name);
        std::fs::create_dir_all(&orphan).unwrap();
        let me = std::process::id();
        std::fs::write(orphan.join("owner"), format!("{me} {} {name}", crate::platform::start_time(me).unwrap() + 1)).unwrap();
        std::fs::write(orphan.join("preso"), "x").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(orphan.join("preso")).unwrap();

        let opener = {
            let core = core.clone();
            std::thread::spawn(move || core.start_orchestrator(Choice::new("claude", "", ""), 80, 24))
        };
        std::thread::sleep(Duration::from_millis(300));
        let asked = std::time::Instant::now();
        core.has_running().unwrap();
        let waited = asked.elapsed();
        let _ = opener.join().unwrap();
        drop(held);
        assert!(waited < Duration::from_millis(500), "o lock ficou preso {waited:?} durante a limpeza");
    }

    /// Parado na fila depois que a admissão já concedeu a vaga, mas antes de a concessão pegar o lock: a concessão
    /// chega, não abre nada e devolve a vaga.
    #[test]
    fn parar_na_fila_com_a_vaga_ja_concedida_nao_abre_e_devolve_a_vaga() {
        use crate::core::capacity::Memory;
        use std::sync::mpsc;
        const GIB: u64 = 1 << 30;
        // 2,5 GiB livres e 2 de reserva: uma vaga só, para a devolução aparecer na próxima concessão.
        let memory = Memory { total: 64 * GIB, available: GIB * 5 / 2, commit: 64 * GIB };
        let global = Global::new(Resources { cpus: Some(32), memory: Arc::new(move || Some(memory)) });
        let root = Tmp::new("orq-core", "parar-concedido");
        let fake = String::from("fake");
        let places = session::Places { temp: root.0.join("temp"), codex_rules: root.0.join("rules") };
        let core = Core::with_capacity(
            Exes::new(fake.clone(), fake.clone(), fake), places, root.0.join("config.json"), Arc::new(|_: &str, _: Value| {}),
            global.clone(), "projeto".into(), Arc::new(Mutex::new(())),
        );

        let mut inner = core.inner.lock().unwrap();
        inner.choice = Some(Choice::new("claude", "", ""));
        // A pasta do executor fica no temporário: se a concessão atrasada abrisse algo, nada iria para o repositório.
        inner.nodes.push(Node { dir: root.0.join("exec-1"), ..test_node(1, NodeState::Queued) });
        core.request_start("exec-1", "test");
        // A concessão sai e o `start_granted` fica esperando este lock.
        std::thread::sleep(Duration::from_millis(400));
        let outcome = Outcome { text: "interrompido pelo usuário".into(), exit: "interrompido".into(), ok: false };
        core.finish(&mut inner, 0, NodeState::Stopped, outcome);
        drop(inner);

        let (tx, rx) = mpsc::channel();
        global.request("outro", "lote", "x", move |grant| drop(tx.send(grant)));
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "a vaga voltou para a fila");
        let inner = core.inner.lock().unwrap();
        assert_eq!(inner.nodes[0].info.state, NodeState::Stopped, "a concessão atrasada não mexe no parado");
        assert!(!inner.slots.contains_key("exec-1"), "nada foi aberto");
    }

    /// Um Core sem projeto, com CLIs falsas e a configuração e as sessões na pasta `root`.
    fn core_vazio(root: &Path, emit: Emit) -> Core {
        let fake = String::from("fake");
        let exes = Exes::new(fake.clone(), fake.clone(), fake);
        let places = session::Places { temp: root.join("temp"), codex_rules: root.join("rules") };
        Core::new(exes, places, root.join("config.json"), emit)
    }

    /// Põe no Core uma sessão de teste com as pastas que a delegação usa, e devolve a pasta dela.
    fn sessao(core: &Core, root: &Path) -> PathBuf {
        let dir = root.join("sessao");
        for sub in ["requests", "results", "exec"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        core.inner.lock().unwrap().session = Some(Session { dir: dir.clone() });
        dir
    }

    #[test]
    fn signal_preserva_arquivo_ilegivel_e_guarda_conteudo_invalido_como_ignorado() {
        let root = Tmp::new("orq-core", "signal-leitura");
        let hook = root.0.join("hook");
        std::fs::create_dir_all(hook.join("x.json")).unwrap();
        write(&root.0, "hook/y.json", "inválido");
        std::fs::write(hook.join("z.json"), [0xff, 0xfe, 0x00]).unwrap();
        let mut node = test_node(0, NodeState::Running);
        node.dir = root.0.clone();

        assert_eq!(signal(&node.dir, &node.prompt), None);
        assert!(hook.join("x.json").is_dir());
        // O que não é fim de rodada sai da leitura, mas fica como prova: um formato novo do CLI que o app não
        // reconhece deixa o executor rodando, e o arquivo diz o porquê.
        assert!(!hook.join("y.json").exists() && !hook.join("z.json").exists());
        assert_eq!(std::fs::read_to_string(hook.join("y.ignorado")).unwrap(), "inválido");
        assert_eq!(std::fs::read(hook.join("z.ignorado")).unwrap(), [0xff, 0xfe, 0x00]);
        assert_eq!(signal(&node.dir, &node.prompt), None, "o ignorado não é lido de novo");
        assert!(hook.join("y.ignorado").is_file());
    }

    #[test]
    fn pasta_fora_de_repositorio_abre_com_o_proprio_caminho() {
        let root = &Tmp::new("orq-core", "pasta-solta").0;
        let pasta = root.join("solta");
        std::fs::create_dir_all(&pasta).unwrap();
        let core = core_vazio(root, Arc::new(|_: &str, _: Value| {}));
        let opened = core.set_project(&pasta).unwrap();
        assert_eq!(opened, Opened { project: pasta.display().to_string(), subfolder: false });
        assert_eq!(core.repo().unwrap(), pasta);
    }

    #[test]
    fn pasta_inexistente_ou_que_nao_e_pasta_e_recusada() {
        let root = &Tmp::new("orq-core", "inexistente").0;
        let arquivo = root.join("arquivo.txt");
        std::fs::write(&arquivo, "x").unwrap();
        let core = core_vazio(root, Arc::new(|_: &str, _: Value| {}));
        let sumida = root.join("nao-existe");
        assert_eq!(core.set_project(&sumida).unwrap_err(), format!("A pasta {} não existe.", sumida.display()));
        assert!(core.set_project(&arquivo).unwrap_err().ends_with("não é uma pasta."));
        assert!(core.repo().is_err(), "nada foi aberto");
    }

    #[test]
    fn fechar_projeto_sem_sessao_volta_ao_modo_sem_projeto() {
        let (core, _root) = git_core("fechar-projeto");
        core.close_project().unwrap();
        assert_eq!(core.repo().unwrap_err(), SEM_PROJETO);
    }

    #[test]
    fn fechar_projeto_com_sessao_aberta_recusa() {
        let (core, root) = git_core("fechar-projeto-com-sessao");
        let project = core.repo().unwrap();
        core.inner.lock().unwrap().session = Some(session::Session { dir: root.0.join("sessao") });
        assert_eq!(core.close_project().unwrap_err(), "Feche o orquestrador antes de trocar de projeto.");
        assert_eq!(core.repo().unwrap(), project, "a recusa preserva a pasta atual");
    }

    #[test]
    fn subpasta_de_repositorio_abre_a_raiz_com_subfolder() {
        let (core, root) = git_core("subpasta");
        let repo = root.0.join("repo");
        let sub = repo.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let opened = core.set_project(&sub).unwrap();
        assert!(opened.subfolder);
        assert!(proc::mesma_pasta(Path::new(&opened.project), &repo), "raiz: {}", opened.project);
        let opened = core.set_project(&repo).unwrap();
        assert!(!opened.subfolder);
        assert!(proc::mesma_pasta(Path::new(&opened.project), &repo), "raiz: {}", opened.project);
    }

    #[test]
    fn shell_em_pasta_fora_do_projeto_e_recusado_antes_de_abrir() {
        let (core, _root) = git_core("shell-cwd");
        for rel in ["..", "a.txt", "nao-existe", ".git"] {
            assert!(core.start_shell_in("shell-1", 80, 24, Some(rel)).is_err(), "{rel} deveria ser recusado");
            assert!(!vivo(&core, "shell-1"), "{rel} não pode deixar shell aberto");
        }
    }

    fn set_executor_state(core: &Core, state: NodeState) {
        let mut inner = core.inner.lock().unwrap();
        inner.nodes.clear();
        let info = ExecutorNode { id: "exec-1".into(), batch: "lote".into(), index: 0, title: "t".into(), state, choice: None };
        inner.nodes.push(Node { info, dir: PathBuf::new(), prompt: Arc::from("") });
    }

    #[test]
    fn git_que_muda_o_repositorio_espera_os_executores_e_o_resto_nao() {
        const TRAVA: &str = "Há executores trabalhando. Espere o lote terminar.";
        let (core, _root) = git_core("trava");
        for state in [NodeState::AwaitingChoice, NodeState::Queued, NodeState::Running] {
            set_executor_state(&core, state);
            assert_eq!(core.git_idle(git::pull).unwrap_err(), TRAVA, "{state:?}");
            assert_eq!(core.git_idle(|dir| git::switch(dir, "outra")).unwrap_err(), TRAVA, "{state:?}");
            assert_eq!(core.git_idle(|dir| git::create_branch(dir, "nova")).unwrap_err(), TRAVA, "{state:?}");
            assert!(git::status(&core.repo().unwrap()).is_ok(), "o status nunca é travado ({state:?})");
            assert!(git::branches(&core.repo().unwrap()).is_ok(), "a lista de branches nunca é travada ({state:?})");
        }
        // Recusados não mudaram nada: continua em `main`, sem a branch nova.
        let b = git::branches(&core.repo().unwrap()).unwrap();
        assert_eq!((b.current.as_str(), b.local), ("main", vec!["main".to_string(), "outra".to_string()]));

        for state in [NodeState::Done, NodeState::Stopped, NodeState::Failed] {
            set_executor_state(&core, state);
            assert_eq!(core.git_idle(|dir| git::switch(dir, "outra")), Ok(()), "{state:?} já terminou");
            assert_eq!(core.git_idle(|dir| git::switch(dir, "main")), Ok(()));
            // Sem remoto o pull falha pelo remoto, não pela trava.
            assert_ne!(core.git_idle(git::pull).unwrap_err(), TRAVA, "{state:?}");
        }
        assert_eq!(core.git_idle(|dir| git::create_branch(dir, "nova")), Ok(()));
        assert_eq!(git::branches(&core.repo().unwrap()).unwrap().current, "nova");
    }

    fn git_exclusivo(core: &Core) -> bool {
        core.inner.lock().unwrap().git_exclusive
    }

    #[test]
    fn com_operacao_do_git_em_curso_outra_recusa_e_a_leitura_responde() {
        const EM_CURSO: &str = "Outra operação do Git está em andamento.";
        let (core, _root) = git_core("em-curso");
        core.inner.lock().unwrap().git_exclusive = true;
        assert_eq!(core.git_idle(|dir| git::switch(dir, "outra")).unwrap_err(), EM_CURSO);
        assert_eq!(core.git_idle(|dir| git::create_branch(dir, "nova")).unwrap_err(), EM_CURSO);
        assert_eq!(core.git_idle(git::pull).unwrap_err(), EM_CURSO);
        assert!(git::status(&core.repo().unwrap()).is_ok());
        assert!(git::branches(&core.repo().unwrap()).is_ok());
        // A recusa não solta a marca de quem está rodando.
        assert!(git_exclusivo(&core));
        core.inner.lock().unwrap().git_exclusive = false;
    }

    #[test]
    fn a_marca_some_depois_de_sucesso_e_de_falha() {
        let (core, _root) = git_core("marca");
        assert_eq!(core.git_idle(|dir| git::switch(dir, "outra")), Ok(()));
        assert!(!git_exclusivo(&core), "depois de sucesso");
        assert!(core.git_idle(|dir| git::switch(dir, "inexistente")).is_err());
        assert!(!git_exclusivo(&core), "depois de falha");
        assert_eq!(core.git_idle(|dir| git::switch(dir, "main")), Ok(()), "a operação seguinte passa");
    }

    /// Espera `ok` ficar verdadeiro, até 15 segundos.
    fn espera(mut ok: impl FnMut() -> bool) -> bool {
        let fim = std::time::Instant::now() + Duration::from_secs(15);
        while !ok() {
            if std::time::Instant::now() > fim {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }

    type Eventos = Arc<Mutex<Vec<(String, Value)>>>;

    /// Um emissor que guarda os eventos, e o acesso a eles.
    fn gravador() -> (Emit, Eventos) {
        let eventos = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let sink = eventos.clone();
        let emit: Emit = Arc::new(move |ev: &str, p: Value| sink.lock().unwrap().push((ev.to_string(), p)));
        (emit, eventos)
    }

    fn vivo(core: &Core, id: &str) -> bool {
        core.inner.lock().unwrap().slots.get(id).is_some_and(|s| s.term.is_some())
    }

    #[cfg(windows)]
    #[test]
    fn shell_abre_recusa_o_mesmo_id_sai_com_exit_e_volta_a_abrir() {
        let (emit, eventos) = gravador();
        let (core, _root) = git_core_with("shell", emit);
        let programa = core.start_shell_in("shell-1", 80, 24, None).unwrap();
        assert!(crate::platform::SHELLS.contains(&programa.as_str()), "{programa} não está em platform::SHELLS");
        assert_eq!(core.start_shell_in("shell-1", 80, 24, None).unwrap_err(), "Já há um shell aberto com este id.");
        assert!(!core.has_running().unwrap(), "o shell vivo não faz o app pedir confirmação");
        core.term_write("shell-1", "exit\r").unwrap();
        assert!(espera(|| eventos.lock().unwrap().iter().any(|(ev, _)| ev == "shell-exit")), "shell-exit não chegou");
        let saida = eventos.lock().unwrap().iter().find(|(ev, _)| ev == "shell-exit").unwrap().1.clone();
        assert_eq!(saida["id"], "shell-1", "o payload traz o id do shell: {saida}");
        assert!(saida.get("code").is_some(), "o payload traz o código: {saida}");
        assert_eq!(core.term_snapshot("shell-1").unwrap().seq, 0, "o slot saiu com o processo");
        assert!(core.start_shell_in("shell-1", 80, 24, None).is_ok(), "depois da saída, o mesmo id volta a abrir");
        core.shutdown();
    }

    /// Com o lock do `Core` preso (o laço da sessão lendo o disco), a tecla chega ao shell do mesmo jeito.
    #[cfg(windows)]
    #[test]
    fn term_write_nao_espera_o_lock_do_core() {
        let (core, _root) = git_core("write-sem-lock");
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        let preso = core.inner.lock().unwrap();
        let (c, (tx, rx)) = (core.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || tx.send(c.term_write("shell-1", "echo oi
")).unwrap());
        let feito = rx.recv_timeout(Duration::from_secs(5));
        drop(preso);
        assert!(matches!(feito, Ok(Ok(()))), "term_write ficou esperando o lock do Core: {feito:?}");
        assert!(espera(|| core.term_snapshot("shell-1").map(|s| s.data).is_ok_and(|d| !d.is_empty())), "o shell não respondeu");
        // Terminal que não existe, ou que não recebe teclado: sem erro, como antes.
        core.term_write("shell-9", "x").unwrap();
        core.term_write("exec-1", "x").unwrap();
        core.shutdown();
    }

    /// A saída agrupada continua inteira e em ordem: um `seq` por entrega, sem buraco, e os bytes entregues são os do buffer.
    #[cfg(windows)]
    #[test]
    fn saida_agrupada_chega_inteira_e_em_ordem() {
        let (mut core, root) = git_core("saida-agrupada");
        type Entregas = Arc<Mutex<Vec<(u64, Vec<u8>)>>>;
        let entregas: Entregas = Arc::default();
        let guarda = entregas.clone();
        core.term_out = Arc::new(move |id, seq, bytes| {
            assert_eq!(id, "shell-1");
            guarda.lock().unwrap().push((seq, bytes.to_vec()));
        });
        let linhas: String = (1..=4000).map(|n| format!("linha-{n} çãõ\n")).collect();
        write(&root.0.join("repo"), "grande.txt", &linhas);
        core.start_shell_in("shell-1", 120, 30, None).unwrap();
        core.term_write("shell-1", "Get-Content -Encoding utf8 grande.txt\r").unwrap();
        let pronto = |d: &[u8]| String::from_utf8_lossy(d).contains("linha-4000");
        assert!(espera(|| pronto(&entregas.lock().unwrap().iter().flat_map(|(_, b)| b.clone()).collect::<Vec<u8>>())), "a saída não terminou");
        std::thread::sleep(Duration::from_millis(800));
        let entregas = entregas.lock().unwrap().clone();
        assert!(entregas.iter().enumerate().all(|(i, (seq, _))| *seq == i as u64 + 1), "seq com buraco ou fora de ordem");
        let juntos: Vec<u8> = entregas.iter().flat_map(|(_, b)| b.clone()).collect();
        let snap = core.term_snapshot("shell-1").unwrap();
        assert_eq!(snap.data, juntos, "o buffer difere do que foi entregue");
        assert_eq!(snap.seq, entregas.len() as u64);
        core.shutdown();
    }

    #[cfg(windows)]
    #[test]
    fn dois_shells_abertos_ao_mesmo_tempo() {
        let (core, _root) = git_core("dois-shells");
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        core.start_shell_in("shell-2", 80, 24, None).unwrap();
        assert!(vivo(&core, "shell-1") && vivo(&core, "shell-2"), "cada id tem o seu processo");
        assert!(!core.has_running().unwrap(), "shells não fazem o app pedir confirmação");
        core.shutdown();
    }

    /// O CLI do shell vem do processo: um `codex.exe` (aqui uma cópia do ping, que sai sozinha) rodando nele conta enquanto
    /// vive; a linha digitada com o nome não conta, a outra aba não vê, e depois que ele sai a aba volta a ser shell comum.
    #[cfg(windows)]
    #[test]
    fn cli_do_shell_vem_do_processo_e_some_quando_ele_sai() {
        let (core, root) = git_core("shell-cli");
        let fake = root.0.join("codex.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &fake).unwrap();
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        core.start_shell_in("shell-2", 80, 24, None).unwrap();
        core.term_write("shell-1", "# codex\r").unwrap();
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(core.term_cli("shell-1").unwrap(), None, "o nome digitado não é o CLI rodando");
        core.term_write("shell-1", &format!("& '{}' -n 4 127.0.0.1\r", fake.display())).unwrap();
        assert!(espera(|| core.term_cli("shell-1").unwrap() == Some("codex")), "o codex.exe rodando no shell não foi visto");
        assert_eq!(core.term_cli("shell-2").unwrap(), None, "a outra aba não tem CLI");
        assert_eq!(core.term_cli("exec-1").unwrap(), None);
        assert!(espera(|| core.term_cli("shell-1").unwrap().is_none()), "o CLI saiu e o shell continuou como CLI");
        assert!(vivo(&core, "shell-1"), "o shell segue aberto depois do CLI");
        core.shutdown();
    }

    #[test]
    fn id_sem_prefixo_de_shell_e_recusado() {
        let (core, _root) = git_core("id-invalido");
        assert_eq!(core.start_shell_in("exec-1", 80, 24, None).unwrap_err(), "Id de shell inválido.");
        assert_eq!(core.start_shell_in(ORCHESTRATOR, 80, 24, None).unwrap_err(), "Id de shell inválido.");
        assert!(core.inner.lock().unwrap().slots.is_empty(), "a recusa não cria slot");
    }

    #[test]
    fn exit_de_um_shell_emite_o_id_dele_e_o_outro_segue_vivo() {
        let (emit, eventos) = gravador();
        let (core, _root) = git_core_with("shell-exit-um", emit);
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        core.start_shell_in("shell-2", 80, 24, None).unwrap();
        core.term_write("shell-1", "exit\r").unwrap();
        assert!(espera(|| eventos.lock().unwrap().iter().any(|(ev, _)| ev == "shell-exit")), "shell-exit não chegou");
        let saidas: Vec<Value> = eventos.lock().unwrap().iter().filter(|(ev, _)| ev == "shell-exit").map(|(_, p)| p.clone()).collect();
        assert_eq!(saidas.len(), 1, "um shell saiu, um evento: {saidas:?}");
        assert_eq!(saidas[0]["id"], "shell-1");
        assert!(!core.inner.lock().unwrap().slots.contains_key("shell-1"), "o slot do que saiu foi removido");
        assert!(vivo(&core, "shell-2"), "o outro shell segue vivo");
        core.shutdown();
    }

    #[test]
    fn close_shell_tira_so_aquele_shell_e_nao_emite_exit() {
        let (emit, eventos) = gravador();
        let (core, _root) = git_core_with("close-shell", emit);
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        core.start_shell_in("shell-2", 80, 24, None).unwrap();
        core.inner.lock().unwrap().slots.insert("exec-1".into(), Slot::new(0));
        // Id que não é de shell, e id que não existe: nada acontece.
        core.close_shell("exec-1").unwrap();
        core.close_shell("shell-9").unwrap();
        assert!(core.inner.lock().unwrap().slots.contains_key("exec-1"), "close_shell não mexe em executor");
        core.close_shell("shell-1").unwrap();
        assert!(!core.inner.lock().unwrap().slots.contains_key("shell-1"), "o slot saiu");
        assert!(vivo(&core, "shell-2"), "o outro shell segue vivo");
        // Dá tempo para uma saída tardia do processo fechado chegar, se fosse emitir.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!eventos.lock().unwrap().iter().any(|(ev, _)| ev == "shell-exit"), "close_shell não emite shell-exit");
        core.shutdown();
    }

    #[test]
    fn teardown_do_orquestrador_deixa_os_shells_e_o_shutdown_os_leva() {
        let (core, _root) = git_core("shell-teardown");
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        core.start_shell_in("shell-2", 80, 24, None).unwrap();
        {
            let mut inner = core.inner.lock().unwrap();
            inner.slots.insert(ORCHESTRATOR.into(), Slot::new(99));
            inner.slots.insert("exec-1".into(), Slot::new(0));
        }
        // A saída do orquestrador (gen 99) passa por `on_exit`, que chama o teardown da sessão.
        core.on_exit(ORCHESTRATOR, 99, Some(0));
        {
            let inner = core.inner.lock().unwrap();
            assert!(!inner.slots.contains_key(ORCHESTRATOR) && !inner.slots.contains_key("exec-1"));
        }
        assert!(vivo(&core, "shell-1") && vivo(&core, "shell-2"), "os shells sobrevivem à saída do orquestrador");
        core.shutdown();
        assert!(core.inner.lock().unwrap().slots.is_empty(), "o shutdown leva todos os shells");
    }

    #[test]
    fn a_marca_some_mesmo_com_panico_no_comando() {
        let (core, _root) = git_core("panico");
        let saiu = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.git_idle::<()>(|_| panic!("comando git travou"))));
        assert!(saiu.is_err());
        assert!(!git_exclusivo(&core));
        assert_eq!(core.git_idle(|dir| git::switch(dir, "outra")), Ok(()));
    }

    #[test]
    fn o_lock_do_core_fica_livre_enquanto_o_git_roda() {
        // Com o lock segurado durante o comando, `core.repo()` (que pega o lock) travaria este teste.
        let (core, _root) = git_core("livre");
        let branch = core.git_idle(|_| {
            assert!(git_exclusivo(&core), "marcado enquanto o comando roda");
            git::branches(&core.repo()?).map(|b| b.current)
        });
        assert_eq!(branch, Ok("main".to_string()));
        assert!(!git_exclusivo(&core));
    }

    #[test]
    fn lote_publicado_abre_um_executor_por_tarefa_do_manifesto() {
        let root = Tmp::new("orq-core", "lote-manifesto");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        let tasks = ["Tarefa A", "Tarefa B\nlinha 2", "Tarefa C"];
        let id = delegate::publish(&dir, &tasks.map(String::from)).unwrap();

        let mut inner = core.inner.lock().unwrap();
        core.accept_batches(&mut inner);
        assert_eq!(inner.nodes.len(), 3, "uma tarefa, um executor");
        let titles: Vec<&str> = inner.nodes.iter().map(|n| n.info.title.as_str()).collect();
        assert_eq!(titles, ["Tarefa A", "Tarefa B", "Tarefa C"], "o título é a primeira linha, na ordem do manifesto");
        assert!(inner.nodes[1].prompt.ends_with("Tarefa B\nlinha 2"), "a tarefa inteira vai ao executor");
        assert!(inner.nodes.iter().all(|n| n.info.batch == id));
        assert_eq!(inner.batches.len(), 1);
        assert_eq!(inner.batches[0].outcomes.len(), 3);
    }

    #[test]
    fn lote_com_manifesto_ilegivel_nao_roda_nada_e_entrega_a_falha() {
        let root = Tmp::new("orq-core", "lote-ilegivel");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        let id = "00000000000000000001-aaaaaaaa";
        // Um diretório no lugar do arquivo: `fs::read` falha como falharia com o arquivo travado, sem truque de ACL.
        std::fs::create_dir_all(dir.join("requests").join(id).join(delegate::MANIFEST)).unwrap();

        let mut inner = core.inner.lock().unwrap();
        core.accept_batches(&mut inner);
        assert!(inner.nodes.is_empty(), "nenhum executor abre");
        assert!(inner.batches.is_empty());
        assert!(inner.seen.contains(id), "o lote não é tentado de novo");
        let text = std::fs::read_to_string(dir.join("results").join(format!("{id}.txt"))).unwrap();
        assert!(text.contains("nada foi executado") && text.ends_with("--- FIM ---\n"), "{text}");
        assert!(!text.contains("--- GIT ---") && !text.contains("--- EXECUTOR"), "{text}");
        core.accept_batches(&mut inner);
        assert!(inner.nodes.is_empty(), "a volta seguinte não relê o lote");
    }

    #[test]
    fn manifesto_invalido_derruba_o_lote_inteiro() {
        let root = Tmp::new("orq-core", "lote-invalido");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        for (n, manifest) in ["{", "{}", "[]", "[1,2]", "[\"\",\"x\"]"].iter().enumerate() {
            let batch = dir.join("requests").join(format!("invalido-{n}"));
            std::fs::create_dir_all(&batch).unwrap();
            std::fs::write(batch.join(delegate::MANIFEST), manifest).unwrap();
        }

        let mut inner = core.inner.lock().unwrap();
        core.accept_batches(&mut inner);
        assert!(inner.nodes.is_empty() && inner.batches.is_empty(), "nenhuma tarefa de um lote inválido roda");
        for n in 0..5 {
            assert!(dir.join("results").join(format!("invalido-{n}.txt")).is_file(), "resultado do lote {n}");
        }
    }

    #[test]
    fn lote_pedido_durante_a_operacao_do_git_espera_e_entra_uma_vez() {
        let (core, root) = git_core("lote");
        let session = sessao(&core, &root.0);
        let id = delegate::publish(&session, &["Tarefa X\n".to_string()]).unwrap();
        let mut inner = core.inner.lock().unwrap();
        inner.git_exclusive = true;
        core.accept_batches(&mut inner);
        assert!(inner.nodes.is_empty(), "com o git em curso, o lote não é aceito");
        inner.git_exclusive = false;
        core.accept_batches(&mut inner);
        assert_eq!(inner.nodes.len(), 1);
        assert_eq!(inner.nodes[0].info.batch, id);
        core.accept_batches(&mut inner);
        assert_eq!(inner.nodes.len(), 1, "o lote não entra duas vezes");
        drop(inner);
    }
}
