//! O estado do app: o orquestrador, os lotes delegados, a fila e os executores. Não conhece a
//! interface: os eventos saem por `Emit`, que os testes trocam por um canal.
pub mod capacity;
pub mod commit;
pub mod foto;
pub mod maquina;
pub mod projects;
pub mod pty;
mod saude;
pub mod validacao;

pub use saude::PartidaPendente;

use crate::agents::cli::{self, Exes};
use crate::agents::roles;
use crate::agents::commit as pedido_commit;
use crate::agents::delegate;
use crate::agents::session::{self, Places, Session};
use crate::config::{self, Choice, Config};
use crate::core::capacity::{Global, Grant, Resources};
use crate::core::foto::Git;
use crate::core::pty::{write_to, Buffer, Shared, Term, WeakWriter};
use crate::ide::files;
use crate::ide::saude::Acompanhamento;
use crate::proc;
use crate::publicar::publicar;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
/// Quanto o `pump` espera o sinal de fim depois que o processo do executor sai: o hook do Codex dispara sem esperar,
/// e o sinal completo pode chegar um instante depois da saída.
const EXIT_GRACE: Duration = Duration::from_secs(1);
/// A espera até a nova tentativa de publicar um resultado que falhou: dobra a cada falha, até `RETRY_MAX`.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// Quanto cada foto do Git (`foto.rs`) espera o Git num `Core` novo.
const GIT_PRAZO: Duration = Duration::from_secs(60);
/// Até quantos caracteres o relato de um executor vai inteiro no resultado; acima disso, vai o começo e o caminho do
/// relato completo.
pub(crate) const RELATO_MAX: usize = 3_000;
/// Quanto o app espera o fim de um executor Claude que terminou a rodada com tarefa em segundo plano (`signal`).
const PRAZO_FUNDO: Duration = Duration::from_secs(20 * 60);
/// Quantos corretores um lote ganha, no máximo, para consertar a validação que falhou.
pub(crate) const TENTATIVAS: usize = 2;
/// A última linha de todo resultado de lote.
const FIM: &str = "--- FIM ---\n";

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreSnapshot {
    pub orchestrator_open: bool,
    pub executors_running: usize,
    pub executors_queued: usize,
}

/// Como uma tarefa terminou, do jeito que volta ao orquestrador.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub text: String,
    pub exit: String,
    pub ok: bool,
}

/// Lê a configuração sob o lock dela, que é um só para todos os projetos, e devolve o lock ainda preso.
fn ler_config<'a>(lock: &'a Mutex<()>, path: &Path) -> Result<(MutexGuard<'a, ()>, Config), String> {
    let guarda = lock.lock().unwrap_or_else(|e| e.into_inner());
    Ok((guarda, config::read(path)?))
}

/// Lê, altera e grava a configuração sob o lock dela; devolve a gravada.
fn update_config(lock: &Mutex<()>, path: &Path, change: impl FnOnce(&mut Config)) -> Result<Config, String> {
    let (_config, mut cfg) = ler_config(lock, path)?;
    change(&mut cfg);
    config::save(path, &cfg)?;
    Ok(cfg)
}

/// `title` = primeira linha da tarefa, cortada em 80 caracteres.
pub fn title(task: &str) -> String {
    task.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(80).collect()
}

/// A saída de um lote terminado (`delegate.rs`, entregue pelo `mcp.rs`): o relato de cada executor e as `secoes` que o
/// app montou (GIT, CORREÇÃO, VALIDAÇÃO, SAÚDE e REVISÃO).
pub fn format_result(items: &[(String, Outcome)], secoes: &str) -> String {
    corpo_do_resultado(items, secoes) + FIM
}

/// O resultado de um lote sem a linha `FIM`: o que vai no prompt do corretor e do revisor.
fn corpo_do_resultado(items: &[(String, Outcome)], secoes: &str) -> String {
    let mut out = String::new();
    for (i, (title, outcome)) in items.iter().enumerate() {
        out += &format!("--- EXECUTOR {}/{} ---\n{title}\n{}\n", i + 1, items.len(), outcome.text.trim_end());
        out += &format!("executor_exit: {}{}\n", outcome.exit, if outcome.ok { "" } else { " (FALHOU)" });
    }
    out += secoes;
    out
}

/// O campo `key` de `item`, aparado e cortado em 200 caracteres; `None` sem texto.
fn campo(item: &Value, key: &str) -> Option<String> {
    item[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(200).collect())
}

/// O texto da resposta do executor em `v[key]`, ou o aviso de que ele terminou sem nenhum.
fn resposta(v: &Value, key: &str) -> String {
    v[key].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("(o executor terminou sem texto de resposta)").to_string()
}

/// A última resposta do executor, se `payload` é o sinal de fim da rodada dele.
/// Claude Code: o JSON do hook `Stop`. Codex: o JSON do `notify`, que (medido no 0.162) também
/// chega para a rodada interna que gera o título da conversa, cuja entrada é outra: só vale a
/// rodada cuja entrada começa pelo prompt que o app mandou.
///
/// O `Stop` do Claude com `background_tasks` não vazio não é o fim: medido no Claude Code 2.1.336 interativo,
/// montado como o executor, quando a tarefa em segundo plano termina o Claude abre sozinho outra rodada, e o `Stop`
/// dela vem com a lista vazia. Só com `session_crons` é o fim: o agendamento pode ser recorrente e nunca deixar a
/// lista vazia, então a rodada termina e o relato diz o que ficou agendado (e morre junto com o executor). O `notify`
/// do Codex não traz nada disso (`codex-rs/hooks/src/legacy_notify.rs`): ali vale a regra do prompt do executor.
pub fn turn_end(payload: &str, prompt: &str) -> Option<String> {
    fim_de_turno(&serde_json::from_str(payload).ok()?, prompt)
}

/// O que um sinal do hook diz: o fim da rodada, com o relato, ou o `Stop` do Claude que terminou a rodada com tarefa em
/// segundo plano, com o relato e uma linha por tarefa.
enum Sinal {
    Fim(String),
    Fundo(String, Vec<String>),
}

/// O `turn_end` do sinal já interpretado.
fn fim_de_turno(v: &Value, prompt: &str) -> Option<String> {
    match classificar(v, prompt)? {
        Sinal::Fim(text) => Some(text),
        Sinal::Fundo(..) => None,
    }
}

/// O começo de `s` para comparar com o prompt: as palavras separadas por um espaço, até 200 caracteres. Para de ler ao
/// chegar a eles, sem copiar o texto inteiro.
fn cabeca(s: &str) -> String {
    s.split_whitespace().flat_map(|w| [" ", w]).skip(1).flat_map(str::chars).take(200).collect()
}

/// O que o sinal `v` diz (ver `turn_end`); `None` quando ele não é o fim nem trabalho em segundo plano.
fn classificar(v: &Value, prompt: &str) -> Option<Sinal> {
    if v["hook_event_name"] == "Stop" {
        let list = |key: &str| v[key].as_array().map_or(&[][..], Vec::as_slice);
        let tarefas = list("background_tasks");
        if !tarefas.is_empty() {
            // Uma linha por tarefa, com o comando ou, sem ele, a descrição.
            let linhas = tarefas.iter().map(|t| format!("- {}", campo(t, "command").or_else(|| campo(t, "description")).unwrap_or_else(|| "(sem descrição)".into()))).collect();
            return Some(Sinal::Fundo(resposta(v, "last_assistant_message"), linhas));
        }
        let crons = list("session_crons");
        if crons.is_empty() {
            return Some(Sinal::Fim(resposta(v, "last_assistant_message")));
        }
        let lines: Vec<String> = crons.iter().map(|c| {
            let when = campo(c, "schedule").unwrap_or_default();
            format!("- agendamento {when}: {}", campo(c, "prompt").unwrap_or_else(|| "(sem descrição)".into()))
        }).collect();
        return Some(Sinal::Fim(format!(
            "{}\n\nO executor terminou a rodada com agendamento da sessão, encerrado junto com ele:\n{}",
            resposta(v, "last_assistant_message"),
            lines.join("\n")
        )));
    }
    if v["type"] == "agent-turn-complete" {
        let ours = cabeca(prompt);
        let inputs = v["input-messages"].as_array()?;
        return inputs.iter().any(|m| cabeca(m.as_str().unwrap_or("")) == ours).then(|| Sinal::Fim(resposta(v, "last-assistant-message")));
    }
    None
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
    /// O processo do executor saiu, com este código, neste instante. Só `on_exit` grava; quem decide o fim é o `pump`.
    exited: Option<(Option<u32>, Instant)>,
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
        exited: None,
    }
}

/// Um lote aceito, até o resultado sair. Os lotes rodam um de cada vez, na ordem em que chegaram: as fotos do Git
/// (`foto.rs`) só dizem o que um lote mudou se nenhum outro escreve na pasta junto. Só o lote da vez tem `inicio`; os
/// outros esperam com as tarefas guardadas. O lote da vez só sai da lista quando o resultado é publicado, e até lá o
/// seguinte espera.
struct Batch {
    id: String,
    /// Compartilhadas: as fases as levam para fora do lock sem copiar o texto.
    tasks: Arc<[String]>,
    outcomes: Vec<Option<Outcome>>,
    /// A foto do começo e o que mudou fora de lote antes dele; `None` enquanto o lote espera a vez.
    inicio: Option<(Arc<Git>, Option<String>)>,
    fase: Fase,
    /// Se o usuário interrompeu alguém do lote, que então não ganha outro corretor.
    interrompido: bool,
    /// O que o lote já tem enquanto um corretor ou o revisor trabalha.
    fechamento: Option<Fechamento>,
}

/// Por onde o lote da vez anda depois que começa.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fase {
    /// Os executores das tarefas trabalham.
    Executores,
    /// Uma thread tira a foto do fim e roda a validação, ou, depois de um corretor, a foto dele e a validação de novo.
    Validando,
    /// O executor corretor conserta a validação que falhou.
    Corrigindo,
    /// O executor revisor trabalha.
    Revisando,
    /// Uma thread tira a foto depois do revisor e publica.
    Fechando,
}

/// O que o lote leva de uma fase para a seguinte depois dos executores: os relatos, as seções já montadas e a foto mais
/// recente, que diz o que o próximo corretor ou o revisor alterar.
struct Fechamento {
    items: Vec<(String, Outcome)>,
    /// A seção GIT: só o que os executores alteraram.
    git: String,
    /// O corpo da seção CORREÇÃO: um bloco por tentativa.
    correcao: String,
    /// A seção VALIDAÇÃO da última rodada; vazia sem comandos.
    validacao: String,
    /// A seção SAÚDE, medida depois da validação; vazia sem pasta registrada (`saude.rs`).
    saude: String,
    /// Os comandos detectados no fim dos executores; valem para todas as rodadas do lote.
    comandos: Vec<String>,
    /// Quantos corretores o lote já teve.
    tentativas: usize,
    depois: Arc<Git>,
}

impl Fechamento {
    /// As seções GIT, CORREÇÃO (quando houve), VALIDAÇÃO (quando há comandos) e SAÚDE (com pasta registrada), nessa
    /// ordem.
    fn secoes(&self) -> String {
        let correcao = if self.correcao.is_empty() { String::new() } else { format!("--- CORREÇÃO ---\n{}", self.correcao) };
        format!("{}{correcao}{}{}", self.git, self.validacao, self.saude)
    }

    /// Uma rodada da validação, com os logs em `logs\<rodada>`. A foto depois dela passa a ser a mais recente, e o que
    /// ela alterou é dito na seção. Devolve se algum comando falhou; sem comandos, nada roda.
    fn validar(&mut self, dir: &Path, logs: &Path, git_prazo: Duration) -> bool {
        if self.comandos.is_empty() {
            return false;
        }
        let rodada = validacao::rodar(dir, &self.comandos, &logs.join((self.tentativas + 1).to_string()), validacao::PRAZO);
        let depois = Arc::new(foto::fotografar(dir, git_prazo));
        self.validacao = rodada.secao;
        if let Some(nomes) = foto::alterados_entre(&self.depois, &depois) {
            self.validacao += &format!("a validação alterou arquivos: {nomes}\n");
        }
        self.depois = depois;
        rodada.falhou
    }
}

/// O relato do executor que o app abriu (`quem`: o corretor ou o revisor); o que não concluiu diz como terminou.
fn relato(quem: &str, o: &Outcome) -> String {
    let texto = o.text.trim_end();
    if o.ok {
        texto.to_string()
    } else {
        format!("(o {quem} não concluiu, executor_exit: {}) {texto}", o.exit)
    }
}

impl Batch {
    fn new(id: String, tasks: Vec<String>) -> Batch {
        let outcomes = vec![None; tasks.len()];
        Batch { id, tasks: tasks.into(), outcomes, inicio: None, fase: Fase::Executores, interrompido: false, fechamento: None }
    }
}

/// Guarda da thread de uma fase do lote: se ela entrar em pânico com o lote ainda nessa fase, o lote sai da lista e a
/// fila anda, em vez de parar para sempre. No caminho normal a thread já mudou a fase, e a guarda não faz nada.
struct Guarda {
    inner: std::sync::Weak<Mutex<Inner>>,
    epoch: u64,
    id: String,
    fase: Fase,
}

impl Drop for Guarda {
    fn drop(&mut self) {
        let Some(inner) = self.inner.upgrade() else { return };
        let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.epoch == self.epoch {
            inner.batches.retain(|b| !(b.id == self.id && b.fase == self.fase));
        }
    }
}

/// A foto de quem ainda não fotografou nada.
fn sem_foto() -> Arc<Git> {
    Arc::new(Git::Sem("(sem foto)".into()))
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
    /// Compartilhado: o laço da sessão o leva para fora do lock a cada volta sem copiar os ids.
    seen: Arc<HashSet<String>>,
    /// Os pedidos de commit (`agents/commit.rs`) já tratados nesta sessão.
    commits_vistos: HashSet<String>,
    counter: u64,
    epoch: u64,
    /// Uma operação do Git (`git_idle`) roda sem o lock: enquanto esta marca estiver ligada, nenhum lote novo é aceito.
    git_exclusive: bool,
    /// A foto da abertura da sessão, que separa o trabalho anterior a ela.
    foto_sessao: Arc<Git>,
    /// A foto do fim do último lote (ou a da sessão): a base do que mudou fora de lote.
    ultima_foto: Arc<Git>,
    /// O que a rota Saúde mandou ao chat neste projeto (`saude.rs`). Atravessa as sessões do orquestrador e some com o
    /// projeto. Locks próprios: medir lê o disco e não pode segurar o do `Core`.
    saude: Option<Arc<Acompanhamento>>,
    /// Os comandos de validação de um projeto; os testes trocam.
    detectar: fn(&Path) -> Vec<String>,
}

impl Inner {
    /// Há um lote que já começou e ainda não saiu da fila.
    fn lote_em_curso(&self) -> bool {
        self.batches.iter().any(|b| b.inicio.is_some())
    }

    /// Nenhum lote roda nem fecha, e nenhuma operação do Git está em curso: o próximo lote pode começar.
    fn livre(&self) -> bool {
        !self.git_exclusive && !self.lote_em_curso()
    }

    /// Recusa a troca de projeto com o orquestrador aberto.
    fn sem_orquestrador(&self) -> Result<(), String> {
        if self.session.is_some() {
            return Err("Feche o orquestrador antes de trocar de projeto.".into());
        }
        Ok(())
    }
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
#[derive(Clone, Debug, PartialEq)]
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
    /// Compartilhado: cada clone do `Core` (um por tecla, pelo `shell_core`) não copia o texto.
    owner: Arc<str>,
    /// O prazo de cada foto do Git deste Core.
    git_prazo: Duration,
}

/// Um `Core` que não mantém vivos o estado nem a fila da admissão, para o que fica guardado por muito tempo: à espera
/// de uma vaga, do fim de um processo ou da próxima volta do laço da sessão.
struct CoreFraco {
    inner: std::sync::Weak<Mutex<Inner>>,
    emit: Emit,
    term_out: TermOut,
    writers: Writers,
    capacity: std::sync::Weak<Global>,
    config_lock: Arc<Mutex<()>>,
    owner: Arc<str>,
    git_prazo: Duration,
}

impl CoreFraco {
    fn upgrade(&self) -> Option<Core> {
        Some(Core {
            inner: self.inner.upgrade()?,
            emit: self.emit.clone(),
            term_out: self.term_out.clone(),
            writers: self.writers.clone(),
            capacity: self.capacity.upgrade()?,
            config_lock: self.config_lock.clone(),
            owner: self.owner.clone(),
            git_prazo: self.git_prazo,
        })
    }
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
            seen: Arc::default(),
            commits_vistos: HashSet::new(),
            counter: 0,
            epoch: 0,
            git_exclusive: false,
            foto_sessao: sem_foto(),
            ultima_foto: sem_foto(),
            saude: None,
            detectar: validacao::detectar,
        };
        let term_out: TermOut = Arc::new(|_, _, _| {});
        let writers = Writers::default();
        Core { inner: Arc::new(Mutex::new(inner)), emit, term_out, writers, capacity, config_lock, owner: owner.into(), git_prazo: GIT_PRAZO }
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

    /// Encurta o prazo das fotos do Git, para o estouro dele caber num teste.
    #[cfg(test)]
    fn with_git_prazo(mut self, prazo: Duration) -> Core {
        self.git_prazo = prazo;
        self
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>, String> {
        self.inner.lock().map_err(|_| INTERNAL_ERROR.into())
    }

    fn downgrade(&self) -> CoreFraco {
        CoreFraco {
            inner: Arc::downgrade(&self.inner),
            emit: self.emit.clone(),
            term_out: self.term_out.clone(),
            writers: self.writers.clone(),
            capacity: Arc::downgrade(&self.capacity),
            config_lock: self.config_lock.clone(),
            owner: self.owner.clone(),
            git_prazo: self.git_prazo,
        }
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
        self.gravar_projeto(&opened)?;
        Ok(opened)
    }

    /// O `set_project` de uma pasta já resolvida por `resolve_project`.
    fn gravar_projeto(&self, opened: &Opened) -> Result<(), String> {
        let mut inner = self.lock()?;
        inner.sem_orquestrador()?;
        if inner.project.as_ref() != Some(&opened.project) {
            inner.saude = None;
        }
        inner.project = Some(opened.project.clone());
        Ok(())
    }

    /// Fecha a pasta aberta; shells seguem vivos no diretório em que foram iniciados.
    pub fn close_project(&self) -> Result<(), String> {
        let mut inner = self.lock()?;
        inner.sem_orquestrador()?;
        inner.project = None;
        inner.saude = None;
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
    /// marca estiver ligada, o `pump` não aceita lote novo, então nenhum executor começa no meio do
    /// comando.
    pub fn git_idle<T>(&self, run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let project = {
            let mut inner = self.lock()?;
            // Recusa enquanto algum executor não terminou (esperando escolha, na fila, rodando ou esperando o
            // orquestrador): a branch não muda e os commits não entram no meio de um lote.
            if inner.nodes.iter().any(|n| !n.info.state.is_final()) || inner.lote_em_curso() {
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

    pub fn start_orchestrator(&self, choice: Choice, cols: u16, rows: u16) -> Result<(), String> {
        config::check_choice("orchestrator", &choice)?;
        // Sessões antigas de dono morto saem antes do lock: cada pasta pode esperar uns 2 s por arquivo preso, e o lock
        // parado seguraria os terminais deste projeto e o agendador da admissão, que é um só para todos os projetos.
        let (places, project) = {
            let inner = self.lock()?;
            (inner.places.clone(), inner.project.clone().ok_or(SEM_PROJETO)?)
        };
        // A foto da sessão sai antes do lock, pela mesma razão: o Git pode demorar. Uma coisa não depende da outra,
        // então as duas rodam juntas.
        let foto = std::thread::scope(|s| {
            s.spawn(|| session::recover_orphans(&places));
            Arc::new(foto::fotografar(Path::new(&project), self.git_prazo))
        });
        let mut inner = self.lock()?;
        let project = inner.project.clone().ok_or(SEM_PROJETO)?;
        if inner.session.is_some() {
            return Err("Já há um orquestrador aberto.".into());
        }
        let cfg = update_config(&self.config_lock, &inner.cfg_path, |cfg| cfg.orchestrator = choice.clone())?;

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
        inner.foto_sessao = foto.clone();
        inner.ultima_foto = foto;
        inner.epoch += 1;
        let (core, epoch) = (self.downgrade(), inner.epoch);
        std::thread::spawn(move || Self::pump(core, epoch));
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
        // O primeiro PowerShell que iniciar vale; sem nenhum, fica o erro do último.
        let mut falha = String::new();
        for program in crate::platform::SHELLS {
            match self.spawn(&mut inner, id, &cli::shell(program, &dir), Some((cols, rows)), None) {
                Ok(()) => return Ok(program.to_string()),
                Err(e) => falha = e,
            }
        }
        inner.slots.remove(id);
        Err(falha)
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
        // Nenhum nó é novo aqui.
        let new_from = inner.nodes.len();
        self.schedule_from(&mut inner, new_from);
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
                .filter(|n| matches!(n.info.state, NodeState::AwaitingChoice | NodeState::Queued)).count()
                + inner.batches.iter().filter(|b| b.inicio.is_none()).map(|b| b.tasks.len()).sum::<usize>(),
        })
    }

    /// Mata tudo, os shells inclusive, e limpa a sessão e a regra.
    pub fn shutdown(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let session = self.teardown(&mut inner);
        inner.slots.clear();
        inner.saude = None;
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
        inner.seen = Arc::default();
        inner.commits_vistos.clear();
        inner.choice = None;
        inner.foto_sessao = sem_foto();
        inner.ultima_foto = sem_foto();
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
        // Fraco: a thread que espera o processo vive tanto quanto ele e não segura o estado do projeto.
        let (core, exit_id) = (self.downgrade(), id.to_string());
        let gap = if is_interactive(id) { pty::INTERACTIVE_GAP } else { pty::READ_ONLY_GAP };
        let term = Term::spawn(
            spawn,
            slot.size,
            gap,
            slot.buffer.clone(),
            move |seq, bytes| out(&data_id, seq, bytes),
            move |code| {
                if let Some(core) = core.upgrade() {
                    core.on_exit(&exit_id, gen, code);
                }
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
        if !inner.slots.get(id).is_some_and(|slot| slot.gen == gen) {
            return;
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
        } else if let Some(node) = inner.nodes.iter_mut().find(|n| n.info.id == id && n.info.state == NodeState::Running) {
            // Só registra: o `pump` decide o fim, num lugar só, lendo o sinal (que pode chegar junto com a saída ou
            // logo depois dela) fora do lock. O `Term` fica até o `finish` tirar o slot: largá-lo agora mataria o job e,
            // com ele, o hook do Codex que ainda vai gravar o sinal.
            node.exited = Some((code, Instant::now()));
        }
    }

    /// Laço da sessão: aceita os lotes pedidos e decide o fim dos executores. A fila não é reavaliada aqui: o agendador
    /// da admissão (`capacity.rs`) relê a memória a cada volta dele. Entre as voltas, não mantém o `Core` vivo.
    fn pump(core: CoreFraco, epoch: u64) {
        while core.upgrade().is_some_and(|core| core.step(epoch)) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// O lock, se a sessão ainda é a da época `epoch`: uma sessão antiga não mexe na atual.
    fn lock_na_epoca(&self, epoch: u64) -> Option<MutexGuard<'_, Inner>> {
        self.lock().ok().filter(|inner| inner.epoch == epoch)
    }

    /// Uma volta do laço. A E/S de disco e o Git (os lotes novos, os sinais de fim e a foto do começo do próximo lote)
    /// rodam sem o lock, para os terminais não os esperarem; com ele, só as transições. Devolve se a sessão segue.
    fn step(&self, epoch: u64) -> bool {
        let (requests, running, vez, dir_sessao) = {
            let Ok(inner) = self.lock() else { return false };
            let Some(session) = inner.session.as_ref().filter(|_| inner.epoch == epoch) else { return false };
            let now = Instant::now();
            // Com uma operação do Git em curso, nenhum lote novo é lido: ele fica em `requests` para a volta seguinte.
            let requests = (!inner.git_exclusive).then(|| inner.seen.clone());
            // A saída conta só passada a tolerância, vista antes da leitura do sinal: sem sinal agora, ele não vem mais.
            let running: Vec<_> = inner.nodes.iter()
                .filter(|n| n.info.state == NodeState::Running)
                .map(|n| {
                    let exited = n.exited.filter(|(_, at)| now.duration_since(*at) >= EXIT_GRACE).map(|(code, _)| code);
                    (n.info.id.clone(), n.dir.clone(), n.prompt.clone(), exited)
                })
                .collect();
            // A vez de um lote novo: nenhum rodando nem fechando, e nenhuma operação do Git em curso.
            let vez = inner.livre().then(|| {
                (inner.project.clone().unwrap_or_default(), inner.ultima_foto.clone(), inner.batches.first().map(|b| b.id.clone()))
            });
            (requests, running, vez, session.dir.clone())
        };
        let commits = pedido_commit::pedidos(&dir_sessao);
        let batches: Vec<_> = requests.map_or_else(Vec::new, |seen| {
            delegate::requests(&dir_sessao).into_iter()
                .filter(|id| !seen.contains(id))
                .map(|id| (id.clone(), delegate::read_manifest(&delegate::request_file(&dir_sessao, &id))))
                .collect()
        });
        let ended = running.into_iter()
            .filter_map(|(id, dir, prompt, exited)| decide(&dir, &prompt, exited).map(|(state, outcome)| (id, state, outcome)))
            .collect();
        // O lote da vez é o primeiro que espera ou, sem nenhum, o primeiro válido que acabou de chegar.
        let foto = vez.and_then(|(project, ultima, esperando)| {
            let id = esperando.or_else(|| batches.iter().find(|(_, tasks)| tasks.is_ok()).map(|(id, _)| id.clone()))?;
            let inicio = foto::fotografar(Path::new(&project), self.git_prazo);
            let fora = foto::fora_de_lote(&ultima, &inicio);
            Some((id, Arc::new(inicio), fora))
        });
        let Some(mut inner) = self.lock_na_epoca(epoch) else { return false };
        self.apply(&mut inner, batches, ended, foto);
        for id in commits {
            if inner.commits_vistos.insert(id.clone()) {
                self.tratar_commit(&inner, dir_sessao.clone(), id);
            }
        }
        true
    }

    /// Faz o commit pedido pelo `commitar`, numa thread: pelo `git_idle`, que recusa com lote em andamento e segura os
    /// lotes novos enquanto o Git roda. A resposta é o único arquivo que esta thread grava; o pedido nunca é apagado.
    fn tratar_commit(&self, inner: &Inner, sessao: PathBuf, id: String) {
        let (core, epoch, foto_sessao) = (self.clone(), inner.epoch, inner.foto_sessao.clone());
        std::thread::spawn(move || {
            let lido = std::fs::read(pedido_commit::pedido_file(&sessao, &id))
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<pedido_commit::Pedido>(&b).map_err(|e| e.to_string()))
                .map_err(|e| format!("O pedido de commit não pôde ser lido: {e}"));
            let msg = pedido_commit::msg_file(&sessao, &id);
            let feito = lido.and_then(|p| core.git_idle(|dir| commit::commitar(dir, &foto_sessao, &p.mensagem, &msg)));
            let resposta = match feito {
                Ok((texto, depois)) => {
                    // O que entrou no commit não pode voltar como fora de lote no lote seguinte.
                    if let Some(mut inner) = core.lock_na_epoca(epoch) {
                        inner.ultima_foto = Arc::new(depois);
                    }
                    pedido_commit::Resposta { ok: true, texto }
                }
                Err(texto) => pedido_commit::Resposta { ok: false, texto },
            };
            let file = pedido_commit::resposta_file(&sessao, &id);
            if let Err(e) = publicar(&file, &serde_json::to_vec(&resposta).unwrap_or_default()) {
                eprintln!("Aviso: a resposta do commit não pôde ser gravada em {}: {e}", file.display());
            }
        });
    }

    /// A volta do `pump` com o lock: aceita os lotes lidos, termina os executores com o estado final já decidido e
    /// começa o lote da vez com a foto tirada fora do lock. Não toca o disco.
    fn apply(
        &self,
        inner: &mut Inner,
        batches: Vec<(String, Result<Vec<String>, String>)>,
        ended: Vec<(String, NodeState, Outcome)>,
        foto: Option<(String, Arc<Git>, Option<String>)>,
    ) {
        // A operação do Git pode ter começado depois da leitura: o lote fica para a volta seguinte, sem `seen`.
        if !inner.git_exclusive {
            for (id, tasks) in batches {
                // Marcado aqui: um lote que não abre fica decidido (nada roda, a falha é entregue).
                if Arc::make_mut(&mut inner.seen).insert(id.clone()) {
                    self.accept(inner, id, tasks);
                }
            }
        }
        for (id, state, outcome) in ended {
            // Entre as duas voltas do lock o executor pode ter sido parado: só termina quem ainda roda.
            if let Some(i) = inner.nodes.iter().position(|n| n.info.id == id && n.info.state == NodeState::Running) {
                self.finish(inner, i, state, outcome);
            }
        }
        // O resultado do nó final já está no lote, então ele pode sair da lista.
        inner.nodes.retain(|n| !n.info.state.is_final());
        // A foto vale para o lote que era o primeiro da fila quando foi tirada, se a vez ainda é dele.
        if let Some((id, inicio, fora)) = foto {
            if inner.livre() && inner.batches.first().is_some_and(|b| b.id == id) {
                self.begin(inner, inicio, fora);
            }
        }
    }

    /// Um lote lido de `requests` entra na fila e espera a vez. O que não pôde ser lido não roda nada, e a falha vai no
    /// lugar do resultado, sem a seção de Git, para o `delegar` que espera não ficar pendurado.
    fn accept(&self, inner: &mut Inner, id: String, tasks: Result<Vec<String>, String>) {
        match tasks {
            Ok(tasks) => inner.batches.push(Batch::new(id, tasks)),
            Err(why) => {
                let text = format!("O lote não pôde ser lido e nada foi executado: {why}\nDelegue as tarefas de novo.\n{FIM}");
                self.publish(inner, id, text);
            }
        }
    }

    /// Põe na sessão um executor novo do lote `batch`, sem vaga pedida e esperando a escolha, e devolve o id dele.
    fn novo_no(inner: &mut Inner, batch: &str, index: usize, title: String, prompt: String) -> String {
        let exec = inner.session.as_ref().map(Session::exec).unwrap_or_default();
        inner.counter += 1;
        let id = format!("exec-{}", inner.counter);
        let info = ExecutorNode { id: id.clone(), batch: batch.into(), index, title, state: NodeState::AwaitingChoice, choice: None };
        inner.slots.insert(id.clone(), Slot::new(0));
        inner.nodes.push(Node { info, dir: exec.join(&id), prompt: prompt.into(), exited: None });
        id
    }

    /// Começa o primeiro lote da fila com a foto do começo: os executores dele entram na sessão.
    fn begin(&self, inner: &mut Inner, inicio: Arc<Git>, fora: Option<String>) {
        let batch = &mut inner.batches[0];
        batch.inicio = Some((inicio, fora));
        let (id, tasks) = (batch.id.clone(), batch.tasks.clone());
        for (index, task) in tasks.iter().enumerate() {
            Self::novo_no(inner, &id, index, title(task), cli::executor_prompt(task, tasks.len() - 1));
        }
        // Cada nó entra na sessão já no estado em que vai ficar: rodando, na fila ou esperando a escolha.
        let first = inner.nodes.len() - tasks.len();
        self.schedule_from(inner, first);
    }

    /// Registra os executores na fila compartilhada; a admissão e a ordem são globais entre projetos.
    /// Sem escolha de executor ninguém abre. Os nós a partir de `new_from` são novos: saem como `node-added` em vez de
    /// `node-state`.
    fn schedule_from(&self, inner: &mut Inner, new_from: usize) {
        for i in 0..inner.nodes.len() {
            let is_new = i >= new_from;
            let before = inner.nodes[i].info.state;
            let queue = matches!(before, NodeState::AwaitingChoice | NodeState::Queued) && inner.choice.is_some();
            if queue {
                inner.nodes[i].info.state = NodeState::Queued;
            }
            let info = &inner.nodes[i].info;
            if is_new || info.state != before {
                self.announce(info, is_new);
            }
            if queue {
                self.request_start(&info.id, &info.batch);
            }
        }
    }

    fn request_start(&self, id: &str, batch: &str) {
        let (core, job) = (self.downgrade(), id.to_string());
        self.capacity.request(&self.owner, batch, id, move |grant| {
            let Some(core) = core.upgrade() else { return };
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
        std::fs::create_dir_all(cli::hook_dir(&dir)).map_err(io)?;
        if prompt.len() > PROMPT_ARG_MAX {
            let file = dir.join("tarefa.md");
            std::fs::write(&file, prompt.as_bytes()).map_err(io)?;
            prompt = format!("Leia o arquivo {} por inteiro e siga as instruções dele.", file.display()).into();
            inner.nodes[i].prompt = prompt.clone();
        }
        let (spawn, settings) = cli::executor(&inner.exes, choice, &project, &dir, &prompt);
        if let Some(settings) = settings {
            std::fs::write(cli::settings_file(&dir), settings).map_err(io)?;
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
        // Como terminou o executor que o app abriu (o corretor ou o revisor): o único nó do lote com
        // `index == tasks.len()`.
        let mut fim_do_app = None;
        if let Some(b) = inner.batches.iter_mut().find(|b| b.id == batch) {
            b.interrompido |= state == NodeState::Stopped;
            // O índice de uma tarefa tem lugar em `outcomes`; o do corretor e o do revisor, não.
            match b.outcomes.get_mut(index) {
                Some(fim) => *fim = Some(outcome),
                None => fim_do_app = Some(outcome),
            }
        }
        self.deliver(inner, &batch, fim_do_app);
    }

    /// Leva o lote adiante quando a fase dele acabou: com todas as tarefas em estado final, valida; com o fim do corretor
    /// (`fim_do_app`), valida de novo; com o do revisor, fecha.
    fn deliver(&self, inner: &mut Inner, batch: &str, fim_do_app: Option<Outcome>) {
        let Some(b) = inner.batches.iter_mut().find(|b| b.id == batch) else { return };
        match (b.fase, fim_do_app) {
            (Fase::Executores, _) if b.outcomes.iter().all(Option::is_some) => {
                b.fase = Fase::Validando;
                self.validar(inner, batch);
            }
            (Fase::Corrigindo, Some(fim)) => {
                b.fase = Fase::Validando;
                self.revalidar(inner, batch, fim);
            }
            (Fase::Revisando, Some(fim)) => {
                b.fase = Fase::Fechando;
                self.fechar(inner, batch, fim);
            }
            _ => {}
        }
    }

    /// Leva o lote `batch` pela `fase` numa thread, fora do lock, com a guarda dela: `f` recebe o `Core`, a guarda e a
    /// pasta do projeto.
    fn em_thread(&self, inner: &Inner, batch: &str, fase: Fase, f: impl FnOnce(Core, Guarda, &Path) + Send + 'static) {
        let project = inner.project.clone().unwrap_or_default();
        let guarda = Guarda { inner: Arc::downgrade(&self.inner), epoch: inner.epoch, id: batch.to_string(), fase };
        let core = self.clone();
        std::thread::spawn(move || f(core, guarda, Path::new(&project)));
    }

    /// A pasta dos logs da validação do lote `batch`, na pasta da sessão.
    fn logs_da_validacao(inner: &Inner, batch: &str) -> PathBuf {
        inner.session.as_ref().map(|s| s.dir.join("validacao").join(batch)).unwrap_or_default()
    }

    /// Numa thread, fora do lock: a foto do fim (a seção GIT) e, se o lote alterou alguma coisa, a validação com os
    /// comandos que o manifesto sugere agora. Então corrige, revisa ou publica.
    fn validar(&self, inner: &Inner, batch: &str) {
        let Some(b) = inner.batches.iter().find(|b| b.id == batch) else { return };
        let items: Vec<(String, Outcome)> = b.tasks.iter().map(|t| title(t)).zip(b.outcomes.iter().flatten().cloned()).collect();
        let tasks = b.tasks.clone();
        // Quem o usuário interrompeu não é terminado por um corretor.
        let interrompido = b.interrompido;
        let (inicio, fora) = b.inicio.clone().unwrap_or_else(|| (Arc::new(Git::Sem("(o lote não teve foto do começo)".into())), None));
        let sessao = inner.foto_sessao.clone();
        let detectar = inner.detectar;
        let logs = Self::logs_da_validacao(inner, batch);
        self.em_thread(inner, batch, Fase::Validando, move |core, guarda, dir| {
            let fim = foto::fotografar(dir, core.git_prazo);
            let git = foto::secao(&sessao, &inicio, &fim, fora.as_deref());
            let revisar = foto::lote_alterou(&inicio, &fim);
            // Um lote que não alterou nada não quebrou nada: sem validação e sem comandos para ela.
            let comandos = if revisar { detectar(dir) } else { Vec::new() };
            let mut fechamento = Fechamento {
                items, git, correcao: String::new(), validacao: String::new(), saude: String::new(), comandos, tentativas: 0,
                depois: Arc::new(fim),
            };
            // A validação roda depois da foto do fim: o que ela gerar não conta como do lote, e o que alterar é dito.
            let falhou = fechamento.validar(dir, &logs, core.git_prazo);
            // Depois da validação: o que ela reescreve (um formatador) entra na medida.
            fechamento.saude = core.secao_saude();
            core.corrigir_revisar_ou_publicar(guarda, &tasks, fechamento, revisar, falhou && !interrompido);
        });
    }

    /// Numa thread, fora do lock: a foto depois do corretor, a tentativa dele na seção CORREÇÃO e, se ele alterou alguma
    /// coisa (ou sem as fotos para saber), a validação de novo. Então corrige outra vez ou revisa.
    fn revalidar(&self, inner: &mut Inner, batch: &str, fim: Outcome) {
        let logs = Self::logs_da_validacao(inner, batch);
        let Some(b) = inner.batches.iter_mut().find(|b| b.id == batch) else { return };
        let Some(mut fechamento) = b.fechamento.take() else { return };
        let tasks = b.tasks.clone();
        let interrompido = b.interrompido;
        self.em_thread(inner, batch, Fase::Validando, move |core, guarda, dir| {
            let depois = Arc::new(foto::fotografar(dir, core.git_prazo));
            let alterou = foto::alteracoes(&fechamento.depois, &depois);
            // Sem as fotos não dá para saber o que o corretor fez: conta como alterado.
            let sem_fotos = matches!((&*fechamento.depois, &*depois), (Git::Sem(_), _) | (_, Git::Sem(_)));
            let mexeu = alterou.is_some() || sem_fotos;
            let mudou = match &alterou {
                Some(m) => format!("o corretor alterou: {m}"),
                None if !mexeu => "o corretor não alterou arquivos".into(),
                None => "(sem as fotos do Git, não se sabe o que o corretor alterou)".into(),
            };
            let relato = relato("corretor", &fim);
            fechamento.correcao += &format!("tentativa {}/{TENTATIVAS}:\n{relato}\n{mudou}\n", fechamento.tentativas);
            fechamento.depois = depois;
            // Um corretor que não mexeu em nada deixa a validação como estava.
            let falhou = mexeu && fechamento.validar(dir, &logs, core.git_prazo);
            if mexeu {
                fechamento.saude = core.secao_saude();
            }
            // Outra tentativa só quando as fotos mostram que este alterou alguma coisa.
            let corrigir = alterou.is_some() && !interrompido && falhou;
            core.corrigir_revisar_ou_publicar(guarda, &tasks, fechamento, true, corrigir);
        });
    }

    /// Com o lock de volta: abre um corretor quando `corrigir` e ainda cabe tentativa, senão o revisor; o lote que não
    /// alterou arquivos (`revisar` falso) é publicado sem os dois.
    fn corrigir_revisar_ou_publicar(
        &self, guarda: Guarda, tasks: &[String], mut fechamento: Fechamento, revisar: bool, corrigir: bool,
    ) {
        let Some(mut inner) = self.lock_na_epoca(guarda.epoch) else { return };
        let Some(pos) = inner.batches.iter().position(|b| b.id == guarda.id && b.fase == Fase::Validando) else { return };
        if !revisar {
            let text = format_result(&fechamento.items, &(fechamento.secoes() + "--- REVISÃO ---\n(sem revisão: o lote não alterou arquivos)\n"));
            self.encerrar(&mut inner, guarda.id.clone(), fechamento.depois, text);
            return;
        }
        let resultado = corpo_do_resultado(&fechamento.items, &fechamento.secoes());
        let (titulo, prompt, fase) = if corrigir && fechamento.tentativas < TENTATIVAS {
            fechamento.tentativas += 1;
            ("Correção do lote", roles::corretor(tasks, &resultado), Fase::Corrigindo)
        } else {
            ("Revisão do lote", roles::revisor(tasks, &resultado), Fase::Revisando)
        };
        // O índice depois do das tarefas é o que diz ao `finish` que este nó é do app.
        Self::novo_no(&mut inner, &guarda.id, tasks.len(), titulo.into(), prompt);
        let b = &mut inner.batches[pos];
        b.fase = fase;
        b.fechamento = Some(fechamento);
        let first = inner.nodes.len() - 1;
        self.schedule_from(&mut inner, first);
    }

    /// Numa thread, fora do lock: a foto depois do revisor, que diz se ele alterou alguma coisa, e a publicação.
    fn fechar(&self, inner: &mut Inner, batch: &str, fim: Outcome) {
        let Some(b) = inner.batches.iter_mut().find(|b| b.id == batch) else { return };
        let Some(fechamento) = b.fechamento.take() else { return };
        self.em_thread(inner, batch, Fase::Fechando, move |core, guarda, dir| {
            let depois = Arc::new(foto::fotografar(dir, core.git_prazo));
            let mut secao = format!("--- REVISÃO ---\n{}\n", relato("revisor", &fim));
            if let Some(mudou) = foto::alteracoes(&fechamento.depois, &depois) {
                secao += &format!("REVISÃO INVÁLIDA: o revisor alterou {mudou}\n");
            }
            let text = format_result(&fechamento.items, &(fechamento.secoes() + &secao));
            let Some(mut inner) = core.lock_na_epoca(guarda.epoch) else { return };
            core.encerrar(&mut inner, guarda.id.clone(), depois, text);
            drop(inner);
            drop(guarda);
        });
    }

    /// Fim do lote `id`: ele sai da fila, `foto` passa a ser a base do que mudar fora de lote e o resultado `text` é
    /// publicado.
    fn encerrar(&self, inner: &mut Inner, id: String, foto: Arc<Git>, text: String) {
        inner.batches.retain(|b| b.id != id);
        inner.ultima_foto = foto;
        self.publish(inner, id, text);
    }

    /// Publica `text` como o resultado do lote `id` em `results\<lote>.txt`, numa thread que é o único escritor dele: um
    /// destino preso não segura o `pump` nem o lock. A falha é tentada de novo, com a espera dobrando de `RETRY_FIRST` a
    /// `RETRY_MAX`, até dar certo ou a sessão acabar.
    fn publish(&self, inner: &Inner, id: String, text: String) {
        let Some(session) = &inner.session else { return };
        let file = delegate::result_file(&session.dir, &id);
        let (core, epoch) = (Arc::downgrade(&self.inner), inner.epoch);
        // Uma sessão nova (outra época) não recebe o resultado da anterior. O lock é só para comparar.
        let current = move || core.upgrade().is_some_and(|inner| inner.lock().is_ok_and(|inner| inner.epoch == epoch));
        std::thread::spawn(move || {
            let mut wait = RETRY_FIRST;
            while current() {
                let Err(e) = publicar(&file, text.as_bytes()) else { return };
                eprintln!("Aviso: o resultado do lote {id} não pôde ser gravado em {} e será tentado de novo: {e}", file.display());
                std::thread::sleep(wait);
                wait = (wait * 2).min(RETRY_MAX);
            }
        });
    }
}

/// Apaga a pasta de uma sessão encerrada por `teardown`; chamada sem o lock do `Core`.
fn remove_session(ended: Option<Session>) {
    if let Some(warning) = ended.and_then(|s| session::remove_dir(&s.dir)) {
        eprintln!("{warning}");
    }
}

/// O fim de turno do executor na pasta `hook` (`dir` é a pasta dele), conferido contra o `prompt`. Relê todos os
/// `*.json` a cada volta, sem mover nada: o hook é o único escritor deles. O que não é o fim (a rodada de título do
/// Codex, o `Stop` do Claude com trabalho em segundo plano, um JSON pela metade ou um formato que o app não reconhece)
/// fica como prova de por que o executor não terminou.
///
/// O `Stop` do Claude com tarefa em segundo plano espera a rodada seguinte por até `prazo`, contado da gravação dele.
/// Passado o prazo sem outro fim, o último relato vale, e o texto diz quais tarefas o app encerrou: um servidor deixado
/// rodando não segura o executor, o lote e a fila para sempre.
fn signal(dir: &Path, prompt: &str, prazo: Duration) -> Option<String> {
    let pasta = cli::hook_dir(dir);
    // O primeiro fim vale; sem ele, o último `Stop` com trabalho em segundo plano.
    let mut fundo = None;
    for id in delegate::ids_json(&pasta) {
        let file = pasta.join(format!("{id}.json"));
        // O que não é JSON não é fim nem trabalho em segundo plano.
        let Some(v) = std::fs::read(&file).ok().and_then(|b| serde_json::from_str::<Value>(&String::from_utf8_lossy(&b)).ok()) else {
            continue;
        };
        match classificar(&v, prompt) {
            Some(Sinal::Fim(text)) => return Some(text),
            Some(Sinal::Fundo(text, tarefas)) => fundo = Some((file, text, tarefas)),
            None => {}
        }
    }
    let (file, text, tarefas) = fundo?;
    let idade = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?.elapsed().unwrap_or_default();
    (idade >= prazo).then(|| {
        let minutos = prazo.as_secs() / 60;
        format!("{text}\n\nTarefas em segundo plano encerradas pelo app após {minutos} min:\n{}", tarefas.join("\n"))
    })
}

/// O relato até `RELATO_MAX` caracteres; acima disso, o começo e o caminho de `relato.md`, na pasta do executor, com
/// ele inteiro: um lote de muitos executores não enche o contexto do orquestrador.
fn limitar_relato(dir: &Path, text: String) -> String {
    if text.chars().count() <= RELATO_MAX {
        return text;
    }
    let inicio: String = text.chars().take(RELATO_MAX).collect();
    let file = dir.join("relato.md");
    let onde = match std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, text.as_bytes())) {
        Ok(()) => format!("o completo está em {}", file.display()),
        Err(e) => format!("o completo não pôde ser gravado em {}: {e}", file.display()),
    };
    format!("{inicio}\n(… relato cortado em {RELATO_MAX} caracteres; {onde})")
}

/// O estado final do executor de pasta `dir`: com o sinal de fim, concluído; sem ele, mas com o processo saído
/// (`exited`, já passada a tolerância), falho com o código de saída. `None` enquanto ele segue rodando.
fn decide(dir: &Path, prompt: &str, exited: Option<Option<u32>>) -> Option<(NodeState, Outcome)> {
    if let Some(text) = signal(dir, prompt, PRAZO_FUNDO) {
        return Some((NodeState::Done, Outcome { text: limitar_relato(dir, text), exit: "0".into(), ok: true }));
    }
    let code = proc::codigo_ou_desconhecido(exited?);
    let text = format!("O executor terminou sem sinal de fim de rodada (código de saída {code}).");
    Some((NodeState::Failed, Outcome { text, exit: code, ok: false }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ide::git;
    use crate::testutil::{commit_all, git, identity, names, write, Tmp};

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
        let text = format_result(&items, "--- GIT ---\nHEAD: inalterado\n--- VALIDAÇÃO ---\nok cargo test (3 s)\n");
        assert_eq!(
            text,
            "--- EXECUTOR 1/2 ---\nTarefa A\nFiz A.\ncódigo 0\nexecutor_exit: 0\n\
             --- EXECUTOR 2/2 ---\nTarefa B\nFiz B.\nexecutor_exit: 0\n\
             --- GIT ---\nHEAD: inalterado\n\
             --- VALIDAÇÃO ---\nok cargo test (3 s)\n\
             --- FIM ---\n"
        );
    }

    #[test]
    fn resultado_com_interrompido_e_falha() {
        let items = [
            ("A".to_string(), ok("ok")),
            ("B".to_string(), Outcome { text: "interrompido pelo usuário".into(), exit: "interrompido".into(), ok: false }),
            ("C".to_string(), Outcome { text: "O executor terminou sem sinal de fim de rodada (código de saída 3).".into(), exit: "3".into(), ok: false }),
        ];
        let text = format_result(&items, "--- GIT ---\n(sem Git: a pasta não é um repositório Git)\n");
        assert!(text.contains("--- EXECUTOR 2/3 ---\nB\ninterrompido pelo usuário\nexecutor_exit: interrompido (FALHOU)\n"));
        assert!(text.contains("--- EXECUTOR 3/3 ---\nC\nO executor terminou sem sinal de fim de rodada (código de saída 3).\nexecutor_exit: 3 (FALHOU)\n"));
        assert!(text.ends_with("executor_exit: 3 (FALHOU)\n--- GIT ---\n(sem Git: a pasta não é um repositório Git)\n--- FIM ---\n"));
    }

    // Os dois JSON abaixo são os que os CLIs reais entregaram na medição (encurtados).
    #[test]
    fn fim_de_rodada_do_claude() {
        let payload = r#"{"session_id":"db7a","permission_mode":"bypassPermissions","hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"OK","background_tasks":[]}"#;
        assert_eq!(turn_end(payload, "qualquer").as_deref(), Some("OK"));
        assert_eq!(turn_end(r#"{"hook_event_name":"PreToolUse"}"#, "x"), None);
        assert_eq!(turn_end("", "x"), None);
    }

    #[test]
    fn claude_com_trabalho_em_segundo_plano_nao_terminou_a_rodada() {
        // Os dois `Stop` medidos (Claude Code 2.1.336, interativo, montado como o executor): o primeiro com o `sleep`
        // ainda rodando, e o da rodada que o Claude abriu sozinho quando ele acabou.
        let primeiro = r#"{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"INICIADO",
            "background_tasks":[{"id":"b1ym9ff7j","type":"shell","status":"running","description":"Aguardar 25 segundos e imprimir pronto","command":"sleep 25 && echo pronto"}],
            "session_crons":[]}"#;
        let segundo = r#"{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"TERMINOU","background_tasks":[],"session_crons":[]}"#;
        assert_eq!(turn_end(primeiro, "x"), None, "com tarefa rodando, a rodada continua");
        assert_eq!(turn_end(segundo, "x").as_deref(), Some("TERMINOU"));
        // Listas ausentes são fim normal.
        assert_eq!(turn_end(r#"{"hook_event_name":"Stop","last_assistant_message":"OK"}"#, "x").as_deref(), Some("OK"));
    }

    /// Só agendamento da sessão (sem tarefa em segundo plano) é o fim: um agendamento recorrente nunca deixaria a lista
    /// vazia, e o executor ficaria rodando para sempre. O relato diz o que ficou agendado.
    #[test]
    fn stop_so_com_agendamento_termina_a_rodada_e_o_relato_menciona_o_agendamento() {
        let agendado = r#"{"hook_event_name":"Stop","last_assistant_message":"OK","background_tasks":[],
            "session_crons":[{"id":"c1","schedule":"*/5 * * * *","recurring":true,"prompt":"ver o CI"}]}"#;
        assert_eq!(
            turn_end(agendado, "x").as_deref(),
            Some("OK\n\nO executor terminou a rodada com agendamento da sessão, encerrado junto com ele:\n- agendamento */5 * * * *: ver o CI")
        );
        let ambos = r#"{"hook_event_name":"Stop","last_assistant_message":"OK","background_tasks":[{"id":"b1"}],"session_crons":[{"id":"c1"}]}"#;
        assert_eq!(turn_end(ambos, "x"), None, "com tarefa em segundo plano, a rodada continua");
    }

    #[test]
    fn fim_de_rodada_do_codex_ignora_a_rodada_do_titulo() {
        let prompt = "Execute só a tarefa abaixo.\n\nTAREFA:\nresponda apenas OK";
        let real = json!({ "type": "agent-turn-complete", "client": "codex-tui", "input-messages": [prompt.replace('\n', "\r\n")], "last-assistant-message": "OK" });
        let title = json!({ "type": "agent-turn-complete", "client": "codex-tui",
            "input-messages": [format!("Generate a concise, single-line task title of at most 36 characters.\n\nUser prompt:\n{prompt}")],
            "last-assistant-message": "{\"title\":\"Responda OK\"}" });
        assert_eq!(turn_end(&real.to_string(), prompt).as_deref(), Some("OK"));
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
        for sub in ["requests", "results", "exec", "commits"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        core.inner.lock().unwrap().session = Some(Session { dir: dir.clone() });
        dir
    }

    /// O executor Claude que deixou tarefa em segundo plano segue rodando: o primeiro `Stop` fica no disco e não é o
    /// fim, e o da rodada que o Claude abre sozinho depois é.
    #[test]
    fn signal_espera_o_stop_sem_trabalho_em_segundo_plano() {
        let root = Tmp::new("orq-core", "signal-segundo-plano");
        let primeiro = r#"{"hook_event_name":"Stop","last_assistant_message":"INICIADO","background_tasks":[{"id":"b1","type":"shell","status":"running","command":"sleep 25"}],"session_crons":[]}"#;
        write(&root.0, "hook/1.json", primeiro);
        assert_eq!(signal(&root.0, "x", PRAZO_FUNDO), None, "com o sleep rodando, o executor continua");
        assert_eq!(signal(&root.0, "x", PRAZO_FUNDO), None, "relido, continua não sendo o fim");
        write(&root.0, "hook/2.json", r#"{"hook_event_name":"Stop","last_assistant_message":"TERMINOU","background_tasks":[],"session_crons":[]}"#);
        assert_eq!(signal(&root.0, "x", Duration::ZERO).as_deref(), Some("TERMINOU"), "o fim limpo vale sobre o prazo");
        assert_eq!(std::fs::read_to_string(root.0.join("hook/1.json")).unwrap(), primeiro, "quem lê não move nem apaga");
    }

    /// O que não é o fim (ilegível, inválido, JSON pela metade) continua no disco, byte a byte, depois de várias leituras:
    /// é a prova de por que o executor não terminou. O JSON gravado pela metade vira o fim quando o hook o completa.
    #[test]
    fn signal_deixa_o_que_nao_e_fim_intacto_e_rele_o_json_pela_metade() {
        let root = Tmp::new("orq-core", "signal-leitura");
        let hook = root.0.join("hook");
        std::fs::create_dir_all(hook.join("x.json")).unwrap();
        write(&root.0, "hook/y.json", "inválido");
        std::fs::write(hook.join("z.json"), [0xff, 0xfe, 0x00]).unwrap();
        let fim = r#"{"hook_event_name":"Stop","last_assistant_message":"PRONTO"}"#;
        std::fs::write(hook.join("w.json"), &fim[..20]).unwrap();
        for _ in 0..3 {
            assert_eq!(signal(&root.0, "x", Duration::ZERO), None);
        }
        assert!(hook.join("x.json").is_dir());
        assert_eq!(std::fs::read(hook.join("y.json")).unwrap(), "inválido".as_bytes());
        assert_eq!(std::fs::read(hook.join("z.json")).unwrap(), [0xff, 0xfe, 0x00]);
        assert_eq!(names(&hook), ["w.json", "x.json", "y.json", "z.json"], "nada renomeado nem apagado");
        std::fs::write(hook.join("w.json"), fim).unwrap();
        assert_eq!(signal(&root.0, "x", PRAZO_FUNDO).as_deref(), Some("PRONTO"));
    }

    #[test]
    fn relato_longo_vai_cortado_com_o_caminho_do_completo() {
        let root = Tmp::new("orq-core", "relato-longo");
        assert_eq!(limitar_relato(&root.0, "curto".into()), "curto");
        let exato = "é".repeat(RELATO_MAX);
        assert_eq!(limitar_relato(&root.0, exato.clone()), exato, "no limite vai inteiro");
        let longo = "ã".repeat(RELATO_MAX) + "FIM";
        let texto = limitar_relato(&root.0, longo.clone());
        let file = root.0.join("relato.md");
        assert_eq!(texto, format!("{}\n(… relato cortado em 3000 caracteres; o completo está em {})", "ã".repeat(RELATO_MAX), file.display()));
        assert_eq!(std::fs::read_to_string(file).unwrap(), longo);
    }

    /// Passado o prazo sem a rodada seguinte, o executor termina com o último relato e a lista do que o app encerrou.
    #[test]
    fn segundo_plano_alem_do_prazo_termina_e_diz_o_que_foi_encerrado() {
        let root = Tmp::new("orq-core", "signal-prazo");
        let servidor = r#"{"hook_event_name":"Stop","last_assistant_message":"Subi o servidor.","background_tasks":[
            {"id":"b1","type":"shell","status":"running","command":"npm run dev"},{"id":"b2","description":"vigiar testes"},{"id":"b3"}]}"#;
        write(&root.0, "hook/1.json", servidor);
        assert_eq!(signal(&root.0, "x", Duration::from_secs(3600)), None, "dentro do prazo, espera");
        assert_eq!(
            signal(&root.0, "x", Duration::from_secs(120)).map(|t| t.is_empty()),
            None,
            "o prazo conta da gravação do Stop"
        );
        assert_eq!(
            signal(&root.0, "x", Duration::ZERO).as_deref(),
            Some("Subi o servidor.\n\nTarefas em segundo plano encerradas pelo app após 0 min:\n- npm run dev\n- vigiar testes\n- (sem descrição)")
        );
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
        inner.nodes.push(Node { info, dir: PathBuf::new(), prompt: Arc::from(""), exited: None });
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

    /// Espera `ok` ficar verdadeiro, até 60 segundos. O prazo só corre inteiro quando algo quebrou (o que passa volta na
    /// hora), e é folgado porque, com a máquina carregada, os processos de um lote (Git e validação) passam de 15 segundos.
    fn espera(mut ok: impl FnMut() -> bool) -> bool {
        let fim = std::time::Instant::now() + Duration::from_secs(60);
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

    /// `start_shell_in` para os testes que digitam no shell: ele é o de verdade, e o PSReadLine guardaria cada linha no
    /// histórico do usuário. A primeira linha desliga a gravação, e o `# secret` faz o PSReadLine não guardar nem ela.
    fn shell_sem_historico(core: &Core, id: &str, cols: u16, rows: u16) -> String {
        let programa = core.start_shell_in(id, cols, rows, None).unwrap();
        core.term_write(id, "Set-PSReadLineOption -HistorySaveStyle SaveNothing # secret\r").unwrap();
        programa
    }

    fn vivo(core: &Core, id: &str) -> bool {
        core.inner.lock().unwrap().slots.get(id).is_some_and(|s| s.term.is_some())
    }

    #[test]
    fn shell_abre_recusa_o_mesmo_id_sai_com_exit_e_volta_a_abrir() {
        let (emit, eventos) = gravador();
        let (core, _root) = git_core_with("shell", emit);
        let programa = shell_sem_historico(&core, "shell-1", 80, 24);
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
    #[test]
    fn term_write_nao_espera_o_lock_do_core() {
        let (core, _root) = git_core("write-sem-lock");
        shell_sem_historico(&core, "shell-1", 80, 24);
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
        shell_sem_historico(&core, "shell-1", 120, 30);
        // `-Raw` escreve o arquivo de uma vez: linha a linha, são 4000 escritas no console, que sob carga passam do
        // prazo de `espera`.
        core.term_write("shell-1", "Get-Content -Raw -Encoding utf8 grande.txt\r").unwrap();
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
    #[test]
    fn cli_do_shell_vem_do_processo_e_some_quando_ele_sai() {
        let (core, root) = git_core("shell-cli");
        let fake = root.0.join("codex.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &fake).unwrap();
        shell_sem_historico(&core, "shell-1", 80, 24);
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
        shell_sem_historico(&core, "shell-1", 80, 24);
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

    /// Uma volta do laço da sessão, como o `pump` faz.
    fn volta(core: &Core) -> bool {
        let epoch = core.inner.lock().unwrap().epoch;
        core.step(epoch)
    }

    #[test]
    fn lote_publicado_abre_um_executor_por_tarefa_do_manifesto() {
        let root = Tmp::new("orq-core", "lote-manifesto");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        let tasks = ["Tarefa A", "Tarefa B\nlinha 2", "Tarefa C"];
        let id = delegate::publish(&dir, &tasks.map(String::from)).unwrap();

        assert!(volta(&core));
        let inner = core.inner.lock().unwrap();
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
        std::fs::create_dir_all(delegate::request_file(&dir, id)).unwrap();

        volta(&core);
        {
            let inner = core.inner.lock().unwrap();
            assert!(inner.nodes.is_empty(), "nenhum executor abre");
            assert!(inner.batches.is_empty(), "o lote já sai com a falha");
            assert!(inner.seen.contains(id), "o lote não é tentado de novo");
        }
        let result = delegate::result_file(&dir, id);
        assert!(espera(|| result.is_file()), "a falha é publicada");
        let text = std::fs::read_to_string(&result).unwrap();
        assert!(text.contains("nada foi executado") && text.ends_with("--- FIM ---\n"), "{text}");
        assert!(!text.contains("--- GIT ---") && !text.contains("--- EXECUTOR"), "{text}");
        volta(&core);
        let inner = core.inner.lock().unwrap();
        assert!(inner.nodes.is_empty() && inner.batches.is_empty(), "a volta seguinte não relê o lote");
    }

    #[test]
    fn manifesto_invalido_derruba_o_lote_inteiro() {
        let root = Tmp::new("orq-core", "lote-invalido");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        for (n, manifest) in ["{", "{}", "[]", "[1,2]", "[\"\",\"x\"]"].iter().enumerate() {
            std::fs::write(delegate::request_file(&dir, &format!("invalido-{n}")), manifest).unwrap();
        }

        volta(&core);
        assert!(core.inner.lock().unwrap().nodes.is_empty(), "nenhuma tarefa de um lote inválido roda");
        for n in 0..5 {
            assert!(espera(|| delegate::result_file(&dir, &format!("invalido-{n}")).is_file()), "resultado do lote {n}");
        }
    }

    #[test]
    fn lote_pedido_durante_a_operacao_do_git_espera_e_entra_uma_vez() {
        let (core, root) = git_core("lote");
        let session = sessao(&core, &root.0);
        let id = delegate::publish(&session, &["Tarefa X\n".to_string()]).unwrap();
        core.inner.lock().unwrap().git_exclusive = true;
        volta(&core);
        assert!(core.inner.lock().unwrap().nodes.is_empty(), "com o git em curso, o lote não é aceito");
        core.inner.lock().unwrap().git_exclusive = false;
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().nodes.len(), 1);
        assert_eq!(core.inner.lock().unwrap().nodes[0].info.batch, id);
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().nodes.len(), 1, "o lote não entra duas vezes");
    }

    /// Para todos os executores do lote `id`, o revisor inclusive, até o resultado sair e o lote deixar a vez; devolve o
    /// resultado.
    fn fechar_lote(core: &Core, session: &Path, id: &str) -> String {
        let result = delegate::result_file(session, id);
        assert!(
            espera(|| {
                let execs: Vec<String> = core.inner.lock().unwrap().nodes.iter().filter(|n| n.info.batch == id).map(|n| n.info.id.clone()).collect();
                for e in execs {
                    core.stop_executor(&e).unwrap();
                }
                result.is_file() && core.inner.lock().unwrap().batches.iter().all(|b| b.id != id)
            }),
            "o lote {id} entrega"
        );
        std::fs::read_to_string(result).unwrap()
    }

    /// O lote que chega com outro rodando espera a vez: só começa depois que o anterior entregou o resultado, com a foto
    /// do fim já tirada. A seção GIT de cada um diz o que ele mudou, e o que mudou entre os dois sai como fora de lote.
    #[test]
    fn lotes_rodam_um_de_cada_vez_e_cada_um_diz_o_que_mudou() {
        let (core, root) = git_core("serial");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let a = delegate::publish(&session, &["Tarefa A".to_string()]).unwrap();
        let b = delegate::publish(&session, &["Tarefa B".to_string(), "Tarefa C".to_string()]).unwrap();
        volta(&core);
        {
            let inner = core.inner.lock().unwrap();
            assert_eq!(inner.nodes.len(), 1, "só o lote A começa");
            assert_eq!(inner.nodes[0].info.batch, a);
            assert_eq!(inner.batches.len(), 2, "B espera na fila");
        }
        assert_eq!(core.snapshot().unwrap().executors_queued, 3, "as tarefas de B contam como na fila");
        assert!(core.git_idle(|_| Ok(())).is_err(), "com um lote rodando, o Git exclusivo espera");

        write(&repo, "novo.txt", "do executor A");
        let texto_a = fechar_lote(&core, &session, &a);
        assert!(texto_a.contains("--- GIT ---\nalterados por este lote:\n?? novo.txt\nHEAD: inalterado\n--- REVISÃO ---\n"), "{texto_a}");

        write(&repo, "a.txt", "do orquestrador");
        volta(&core);
        let nodes_b: Vec<String> = core.inner.lock().unwrap().nodes.iter().map(|n| n.info.id.clone()).collect();
        assert_eq!(nodes_b.len(), 2, "B começa depois de A");
        write(&repo, "b.txt", "do executor B");
        let texto_b = fechar_lote(&core, &session, &b);
        assert!(
            texto_b.contains(
                "alterados por este lote:\n?? b.txt\nalterados antes deste lote, nesta sessão, intocados: 2 arquivos\n\
                 alterados fora de lote, antes de este lote começar (pelo orquestrador ou por você):\n M a.txt\nHEAD: inalterado\n"
            ),
            "{texto_b}"
        );
    }

    /// A validação roda só no lote que alterou arquivos, com os comandos detectados no fim dele, depois da foto do fim: o
    /// que ela gera não conta como do lote, é dito na seção dela e não volta como fora de lote no lote seguinte. O lote
    /// que não alterou nada não tem seção VALIDAÇÃO.
    #[test]
    fn validacao_roda_so_no_lote_que_alterou_e_o_que_ela_gera_e_dito() {
        let (core, root) = git_core("validacao");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        core.inner.lock().unwrap().detectar = |_| vec!["echo gerado> gerado.txt".into()];

        let a = delegate::publish(&session, &["A".to_string()]).unwrap();
        volta(&core);
        let texto = fechar_lote(&core, &session, &a);
        assert!(texto.ends_with("HEAD: inalterado\n--- REVISÃO ---\n(sem revisão: o lote não alterou arquivos)\n--- FIM ---\n"), "{texto}");
        assert!(!repo.join("gerado.txt").exists(), "o lote que não alterou nada não valida");

        let b = delegate::publish(&session, &["B".to_string()]).unwrap();
        volta(&core);
        write(&repo, "b.txt", "do executor B");
        let texto = fechar_lote(&core, &session, &b);
        assert!(
            texto.contains("alterados por este lote:\n?? b.txt\nHEAD: inalterado\n--- VALIDAÇÃO ---\nok echo gerado> gerado.txt (")
                && texto.contains("a validação alterou arquivos: gerado.txt\n--- REVISÃO ---\n"),
            "{texto}"
        );

        let c = delegate::publish(&session, &["C".to_string()]).unwrap();
        volta(&core);
        let texto = fechar_lote(&core, &session, &c);
        assert!(!texto.contains("fora de lote"), "o que a validação gerou não volta como fora de lote: {texto}");
    }

    /// O nó ainda aberto de título `titulo`: o id, a pasta e o prompt.
    fn no_aberto(core: &Core, titulo: &str) -> Option<(String, PathBuf, Arc<str>)> {
        let inner = core.inner.lock().unwrap();
        inner.nodes.iter().find(|n| n.info.title == titulo && !n.info.state.is_final()).map(|n| (n.info.id.clone(), n.dir.clone(), n.prompt.clone()))
    }

    /// Quantos nós de título `titulo` a sessão já anunciou.
    fn abertos(eventos: &Eventos, titulo: &str) -> usize {
        eventos.lock().unwrap().iter().filter(|(nome, v)| nome == "node-added" && v["title"] == titulo).count()
    }

    /// O nó aberto de título `titulo` termina a rodada com `mensagem`, como o hook do CLI diria.
    fn concluir(core: &Core, titulo: &str, mensagem: &str) {
        assert!(espera(|| no_aberto(core, titulo).is_some()), "{titulo} abre");
        let (id, dir, _) = no_aberto(core, titulo).unwrap();
        core.inner.lock().unwrap().nodes.iter_mut().find(|n| n.info.id == id).unwrap().info.state = NodeState::Running;
        let hook = json!({ "hook_event_name": "Stop", "last_assistant_message": mensagem });
        write(&dir, "hook/1.json", hook.to_string());
        volta(core);
    }

    /// A validação que falha abre um corretor, com o prompt fixo e o resultado até ali; o que ele altera é dito na seção
    /// CORREÇÃO, a validação roda de novo e o revisor vê tudo. A seção GIT continua só com o que os executores fizeram.
    #[test]
    fn validacao_que_falha_ganha_corretor_e_o_revisor_ve_a_correcao() {
        let (core, root) = git_core("correcao");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        core.inner.lock().unwrap().detectar = |_| vec!["type ok.txt".into()];
        let a = delegate::publish(&session, &["Crie o x.txt".to_string()]).unwrap();
        volta(&core);
        write(&repo, "x.txt", "do executor");
        concluir(&core, "Crie o x.txt", "Criei x.txt");

        assert!(espera(|| no_aberto(&core, "Correção do lote").is_some()), "o corretor abre");
        let (_, _, prompt) = no_aberto(&core, "Correção do lote").unwrap();
        assert!(prompt.starts_with("A validação do projeto falhou depois de um lote"), "{prompt}");
        assert!(prompt.contains("--- TAREFA 1/1 ---\nCrie o x.txt\n"), "{prompt}");
        assert!(prompt.contains("alterados por este lote:\n?? x.txt\nHEAD: inalterado\n--- VALIDAÇÃO ---\nFALHOU type ok.txt (código "), "{prompt}");
        assert!(!delegate::result_file(&session, &a).exists(), "o resultado espera a correção");

        write(&repo, "ok.txt", "do corretor");
        concluir(&core, "Correção do lote", "Criei ok.txt");
        assert!(espera(|| no_aberto(&core, "Revisão do lote").is_some()), "a validação passa e o revisor abre");
        let (_, _, prompt) = no_aberto(&core, "Revisão do lote").unwrap();
        let correcao = "alterados por este lote:\n?? x.txt\nHEAD: inalterado\n\
            --- CORREÇÃO ---\ntentativa 1/2:\nCriei ok.txt\no corretor alterou: ok.txt\n--- VALIDAÇÃO ---\nok type ok.txt (";
        assert!(prompt.contains(correcao), "{prompt}");

        let texto = fechar_lote(&core, &session, &a);
        assert!(texto.contains(correcao) && !texto.contains("FALHOU"), "{texto}");
    }

    /// O corretor tenta no máximo `TENTATIVAS` vezes; o que não mexeu em nada não ganha outra tentativa; e o lote com
    /// executor interrompido pelo usuário não ganha corretor, mas a validação dele roda e diz o estado.
    #[test]
    fn correcao_tem_limite_e_nao_passa_por_cima_da_interrupcao() {
        let (emit, eventos) = gravador();
        let (core, root) = git_core_with("correcao-limite", emit);
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        core.inner.lock().unwrap().detectar = |_| vec!["type ok.txt".into()];

        // Os dois corretores mexem e a validação continua falhando: depois do segundo, o revisor.
        let a = delegate::publish(&session, &["Lote A".to_string()]).unwrap();
        volta(&core);
        write(&repo, "a1.txt", "do executor");
        concluir(&core, "Lote A", "feito");
        // O que o corretor grava só conta como dele com ele aberto: antes disso, a foto do fim ainda pode ser tirada.
        let corretor = || espera(|| no_aberto(&core, "Correção do lote").is_some());
        assert!(corretor(), "o primeiro corretor abre");
        write(&repo, "c1.txt", "do corretor 1");
        concluir(&core, "Correção do lote", "tentei 1");
        assert!(corretor(), "o segundo corretor abre");
        write(&repo, "c2.txt", "do corretor 2");
        concluir(&core, "Correção do lote", "tentei 2");
        assert!(espera(|| no_aberto(&core, "Revisão do lote").is_some()), "o revisor abre depois da segunda tentativa");
        assert_eq!(abertos(&eventos, "Correção do lote"), TENTATIVAS);
        let texto = fechar_lote(&core, &session, &a);
        assert!(
            texto.contains("--- CORREÇÃO ---\ntentativa 1/2:\ntentei 1\no corretor alterou: c1.txt\ntentativa 2/2:\ntentei 2\no corretor alterou: c2.txt\n--- VALIDAÇÃO ---\nFALHOU type ok.txt"),
            "{texto}"
        );

        // O corretor que não mexe em nada não ganha segunda tentativa.
        let b = delegate::publish(&session, &["Lote B".to_string()]).unwrap();
        volta(&core);
        write(&repo, "b1.txt", "do executor");
        concluir(&core, "Lote B", "feito");
        concluir(&core, "Correção do lote", "PREEXISTENTE: falta ok.txt");
        assert!(espera(|| no_aberto(&core, "Revisão do lote").is_some()), "o revisor abre depois da primeira tentativa");
        assert_eq!(abertos(&eventos, "Correção do lote"), TENTATIVAS + 1);
        let texto = fechar_lote(&core, &session, &b);
        assert!(texto.contains("tentativa 1/2:\nPREEXISTENTE: falta ok.txt\no corretor não alterou arquivos\n--- VALIDAÇÃO ---\nFALHOU"), "{texto}");
        assert!(!texto.contains("tentativa 2/2"), "{texto}");

        // Executor interrompido: valida, mas sem corretor.
        let c = delegate::publish(&session, &["Lote C".to_string()]).unwrap();
        volta(&core);
        write(&repo, "d1.txt", "do executor");
        let texto = fechar_lote(&core, &session, &c);
        assert_eq!(abertos(&eventos, "Correção do lote"), TENTATIVAS + 1, "nenhum corretor novo");
        assert!(texto.contains("--- VALIDAÇÃO ---\nFALHOU type ok.txt") && !texto.contains("--- CORREÇÃO ---"), "{texto}");
    }

    /// O lote que altera arquivos ganha um revisor: ele recebe as tarefas e o resultado, o veredito dele entra na seção
    /// REVISÃO, e o que ele alterar a torna inválida, sem que o app desfaça nada.
    #[test]
    fn lote_que_altera_arquivos_ganha_revisor_e_o_que_ele_altera_invalida_a_revisao() {
        let (core, root) = git_core("revisor");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let a = delegate::publish(&session, &["Crie o x.txt\ncom detalhes".to_string()]).unwrap();
        volta(&core);
        write(&repo, "x.txt", "do executor");
        let exec = core.inner.lock().unwrap().nodes[0].info.id.clone();
        core.stop_executor(&exec).unwrap();
        assert!(espera(|| no_aberto(&core, "Revisão do lote").is_some()), "o revisor abre");
        let (_, _, prompt) = no_aberto(&core, "Revisão do lote").unwrap();
        assert!(prompt.contains("--- TAREFA 1/1 ---\nCrie o x.txt\ncom detalhes\n"), "{prompt}");
        assert!(prompt.contains("RESULTADO DO LOTE:\n--- EXECUTOR 1/1 ---\nCrie o x.txt\ninterrompido pelo usuário\n"), "{prompt}");
        assert!(prompt.contains("alterados por este lote:\n?? x.txt\n") && !prompt.contains("--- FIM ---"), "{prompt}");
        assert!(!delegate::result_file(&session, &a).exists(), "o resultado espera o revisor");
        assert!(core.git_idle(|_| Ok(())).is_err(), "com o revisor rodando, o Git exclusivo espera");

        // O revisor conclui, mas mexeu num arquivo.
        write(&repo, "a.txt", "do revisor");
        concluir(&core, "Revisão do lote", "TAREFA 1: OK\nVEREDITO: OK");
        let texto = fechar_lote(&core, &session, &a);
        assert!(
            texto.ends_with("--- REVISÃO ---\nTAREFA 1: OK\nVEREDITO: OK\nREVISÃO INVÁLIDA: o revisor alterou a.txt\n--- FIM ---\n"),
            "{texto}"
        );
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "do revisor", "o app não desfaz o que o revisor fez");
    }

    /// A análise do projeto como a tela Saúde a faria, e o envio das pastas `enviadas` dela, ainda sem registrar.
    fn calcular_envio(core: &Core, enviadas: &[&str]) -> (String, PartidaPendente) {
        use crate::ide::saude::{Analisador, Config};
        let config = Config { limite: 1, ..Config::default() };
        let r = Analisador::novo(core.repo().unwrap()).analisar(&config, |_, _| {}).unwrap();
        core.preparar_saude(&config, r.violacoes.iter().filter(|m| enviadas.contains(&m.caminho.as_str()))).unwrap()
    }

    /// Um envio que chegou ao chat.
    fn enviar_ao_chat(core: &Core, enviadas: &[&str]) -> String {
        let (texto, partida) = calcular_envio(core, enviadas);
        partida.registrar();
        texto
    }

    #[test]
    fn a_saude_so_registra_o_que_chegou_ao_chat() {
        let (core, _root) = git_core("saude-pendente");
        let repo = core.repo().unwrap();
        write(&repo, "go.mod", "module ex.com/app\n");
        write(&repo, "app/a.go", "package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc F() { x.F(); y.F() }\n");
        write(&repo, "x/x.go", "package x\nfunc F() {}\n");
        write(&repo, "y/y.go", "package y\nfunc F() {}\n");

        // Calculado e largado sem colar: nada a acompanhar.
        drop(calcular_envio(&core, &["app"]));
        assert_eq!(core.secao_saude(), "");

        enviar_ao_chat(&core, &["app"]);
        let secao = core.secao_saude();
        assert!(secao.contains("app: pastas externas 2 → 2; nomes externos 2 → 2; imports curinga 0 → 0; arquivos 1 → 1\n"), "{secao}");
        // Um segundo envio que não chega ao chat deixa a partida do primeiro.
        write(&repo, "app/b.go", "package app\n");
        drop(calcular_envio(&core, &["app"]));
        let secao = core.secao_saude();
        assert!(secao.contains("arquivos 1 → 2\n"), "{secao}");

        // Projeto fechado entre o cálculo e a colagem: registrar já não alcança o projeto reaberto.
        let (_, partida) = calcular_envio(&core, &["app"]);
        core.close_project().unwrap();
        core.set_project(&repo).unwrap();
        partida.registrar();
        assert_eq!(core.secao_saude(), "");
    }

    /// Com pasta enviada ao chat, o resultado do lote compara a partida com o projeto de agora, e o revisor vê a mesma
    /// seção; sem registro, ou com o projeto fechado, não há seção.
    #[test]
    fn lote_compara_a_saude_das_pastas_enviadas_ao_chat() {
        let (core, root) = git_core("saude");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        core.inner.lock().unwrap().detectar = |_| Vec::new();
        write(&repo, "go.mod", "module ex.com/app\n");
        let usa_x_e_y = |pacote: &str| format!("package {pacote}\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc F() {{ x.F(); y.F() }}\n");
        write(&repo, "app/a.go", usa_x_e_y("app"));
        write(&repo, "velha/v.go", usa_x_e_y("velha"));
        write(&repo, "x/x.go", "package x\nfunc F() {}\n");
        write(&repo, "y/y.go", "package y\nfunc F() {}\n");
        commit_all(&repo, "go");

        let a = delegate::publish(&session, &["Sem registro".to_string()]).unwrap();
        volta(&core);
        write(&repo, "a.txt", "do executor");
        let texto = fechar_lote(&core, &session, &a);
        assert!(!texto.contains("SAÚDE"), "{texto}");

        let chat = enviar_ao_chat(&core, &["app", "velha"]);
        assert!(chat.contains("\napp\nPartida: pastas externas 2; nomes externos 2; imports curinga 0; arquivos 1\n"), "{chat}");

        let b = delegate::publish(&session, &["Mexa".to_string()]).unwrap();
        volta(&core);
        // `app` absorve o `y`, `velha` sai e `nova` nasce violando.
        write(&repo, "app/a.go", "package app\nimport \"ex.com/app/x\"\nfunc F() { x.F() }\n");
        write(&repo, "app/y.go", "package app\nfunc G() {}\n");
        std::fs::remove_dir_all(repo.join("velha")).unwrap();
        write(&repo, "nova/n.go", usa_x_e_y("nova"));
        concluir(&core, "Mexa", "feito");
        assert!(espera(|| no_aberto(&core, "Revisão do lote").is_some()), "o revisor abre");
        let secao = "--- SAÚDE ---\n\
            app: pastas externas 2 → 1; nomes externos 2 → 1; imports curinga 0 → 0; arquivos 1 → 2\n  \
            maior função 1 (F) → 1 (F); decisões da pasta 0 → 0; decisões do projeto 0 → 0; decisões em macros 0 → 0; \
            funções novas 1, chamadas uma vez só 0\n\
            velha: não existe mais\n\
            Pastas que passaram a aparecer: nova (acoplamento: pastas externas 0 → 2; nomes externos 0 → 2; imports curinga 0 → 0)\n";
        let (_, _, prompt) = no_aberto(&core, "Revisão do lote").unwrap();
        assert!(prompt.contains(secao.trim_end()), "{prompt}");
        let texto = fechar_lote(&core, &session, &b);
        assert!(texto.contains(&format!("{secao}--- REVISÃO ---\n")), "{texto}");

        // O registro é do projeto: atravessa a sessão do orquestrador e some quando ele fecha.
        core.inner.lock().unwrap().session = None;
        assert!(core.secao_saude().starts_with("--- SAÚDE ---\n"));
        core.close_project().unwrap();
        core.set_project(&repo).unwrap();
        assert_eq!(core.secao_saude(), "");
    }

    #[test]
    fn prompt_do_revisor_nao_troca_marcador_dentro_das_tarefas() {
        let p = roles::revisor(&["diga {{RESULTADO}}".into(), "B".into()], "RES {{TAREFAS}}");
        assert!(p.contains("--- TAREFA 1/2 ---\ndiga {{RESULTADO}}\n--- TAREFA 2/2 ---\nB\n\nRESULTADO DO LOTE:\nRES {{TAREFAS}}"), "{p}");
    }

    /// Roda `pedir` (que publica um pedido de commit e espera a resposta) numa thread, com o laço da sessão girando até
    /// ela acabar, e devolve o que ela devolveu.
    fn pedir_commit(core: &Core, session: &Path, mensagem: &str) -> Result<String, String> {
        let (s, m) = (session.to_path_buf(), mensagem.to_string());
        let pedido = std::thread::spawn(move || pedido_commit::commitar(&s, &m, Duration::from_secs(20), &|| false));
        while !pedido.is_finished() {
            volta(core);
            std::thread::sleep(Duration::from_millis(50));
        }
        pedido.join().unwrap()
    }

    /// O `commitar` leva só o que é desta sessão, recusa com lote em andamento e avança a base do fora de lote: o que foi
    /// commitado não volta como mudança fora de lote no lote seguinte.
    #[test]
    fn commitar_leva_o_que_e_da_sessao_e_recusa_com_lote_em_andamento() {
        let (core, root) = git_core("commitar");
        let session = sessao(&core, &root.0);
        // O lado do MCP só espera numa sessão com dono vivo.
        let me = std::process::id();
        std::fs::write(session.join("owner"), format!("{me} {} strategist-teste", crate::platform::start_time(me).unwrap())).unwrap();
        let repo = core.repo().unwrap();
        write(&repo, "a.txt", "pendente antes da sessão");
        let foto = Arc::new(foto::fotografar(&repo, core.git_prazo));
        {
            let mut inner = core.inner.lock().unwrap();
            inner.foto_sessao = foto.clone();
            inner.ultima_foto = foto;
        }
        write(&repo, "novo.txt", "do orquestrador");
        lote_rodando(&core, "L", 1, root.0.join("exec-1"));
        let recusa = pedir_commit(&core, &session, "Não deve sair").unwrap_err();
        assert_eq!(recusa, "Há executores trabalhando. Espere o lote terminar.");
        core.inner.lock().unwrap().nodes.clear();
        core.inner.lock().unwrap().batches.clear();

        let texto = pedir_commit(&core, &session, "Adiciona o novo").unwrap();
        assert!(texto.starts_with("Commit ") && texto.ends_with("com 1 arquivo(s):\n?? novo.txt\n"), "{texto}");
        assert_eq!(git(&repo, &["log", "-1", "--format=%s"]).trim(), "Adiciona o novo");
        assert_eq!(git(&repo, &["status", "--porcelain"]), " M a.txt\n", "o pendente de antes fica");
        let ultima = core.inner.lock().unwrap().ultima_foto.clone();
        assert!(matches!(&*ultima, Git::Repo(f) if !f.sujos.contains_key("novo.txt")), "a base do fora de lote avançou");
        assert!(pedir_commit(&core, &session, "De novo").unwrap_err().starts_with("Nada desta sessão para commitar."));
    }

    /// O lote só começa com o Git livre: com uma operação exclusiva em curso, nem a foto sai.
    #[test]
    fn lote_da_vez_espera_a_operacao_do_git_e_o_fechamento_do_anterior() {
        let (core, root) = git_core("vez");
        let session = sessao(&core, &root.0);
        delegate::publish(&session, &["Tarefa".to_string()]).unwrap();
        let mut anterior = Batch::new("anterior".into(), vec!["x".into()]);
        anterior.inicio = Some((sem_foto(), None));
        anterior.fase = Fase::Validando;
        core.inner.lock().unwrap().batches.push(anterior);
        volta(&core);
        assert!(core.inner.lock().unwrap().nodes.is_empty(), "o anterior ainda fecha");
        assert_eq!(core.inner.lock().unwrap().batches.len(), 2, "o lote já está na fila");
        core.inner.lock().unwrap().batches.remove(0);
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().nodes.len(), 1);
    }

    /// Um executor rodando no lote `test` (dois no lote, para o lote não fechar), com a pasta em `dir` e o slot da
    /// geração 5.
    fn rodando(core: &Core, dir: &Path) {
        let mut inner = core.inner.lock().unwrap();
        inner.nodes.push(Node { dir: dir.to_path_buf(), ..test_node(1, NodeState::Running) });
        inner.slots.insert("exec-1".into(), Slot::new(5));
        let mut batch = Batch::new("test".into(), vec!["a".into(), "b".into()]);
        batch.inicio = Some((sem_foto(), None));
        inner.batches.push(batch);
    }

    fn estado(core: &Core) -> (NodeState, Option<Outcome>) {
        let inner = core.inner.lock().unwrap();
        let state = inner.nodes.first().map_or(NodeState::Done, |n| n.info.state);
        (state, inner.batches[0].outcomes[1].clone())
    }

    /// Põe a saída do processo do executor `exec-1` há mais de `EXIT_GRACE`, como se o tempo tivesse passado.
    fn saiu_ha_tempo(core: &Core) {
        let mut inner = core.inner.lock().unwrap();
        let exited = inner.nodes[0].exited.as_mut().expect("o processo saiu");
        exited.1 = Instant::now().checked_sub(EXIT_GRACE).expect("relógio com mais de 1 s");
    }

    /// A saída do processo só é registrada; o `pump` decide: sem sinal, dentro da tolerância o executor segue
    /// rodando, e passada ela falha com o código.
    #[test]
    fn saida_sem_sinal_falha_na_volta_do_pump() {
        let root = Tmp::new("orq-core", "saida-sem-sinal");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        sessao(&core, &root.0);
        rodando(&core, &root.0.join("exec-1"));
        core.on_exit("exec-1", 5, Some(3));
        assert_eq!(estado(&core).0, NodeState::Running, "on_exit não decide o fim");
        volta(&core);
        assert!(matches!(estado(&core), (NodeState::Running, None)), "dentro da tolerância, o sinal ainda pode chegar");
        saiu_ha_tempo(&core);
        volta(&core);
        let outcome = estado(&core).1.expect("o resultado está no lote");
        assert_eq!((outcome.exit.as_str(), outcome.ok), ("3", false));
        assert_eq!(outcome.text, "O executor terminou sem sinal de fim de rodada (código de saída 3).");
        assert!(core.inner.lock().unwrap().nodes.is_empty(), "o nó final sai da lista");
    }

    /// O sinal de fim que chegou junto com a saída do processo vale: o executor terminou.
    #[test]
    fn saida_com_sinal_conclui_na_volta_do_pump() {
        let root = Tmp::new("orq-core", "saida-com-sinal");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        sessao(&core, &root.0);
        let dir = root.0.join("exec-1");
        rodando(&core, &dir);
        write(&dir, "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"FEITO"}"#);
        core.on_exit("exec-1", 5, Some(0));
        volta(&core);
        let outcome = estado(&core).1.expect("o resultado está no lote");
        assert_eq!((outcome.text.as_str(), outcome.ok), ("FEITO", true));
    }

    /// O hook do Codex dispara sem esperar: o sinal completo que chega logo depois da saída do processo, dentro da
    /// tolerância, conclui o executor.
    #[test]
    fn sinal_que_chega_logo_depois_da_saida_conclui() {
        let root = Tmp::new("orq-core", "sinal-depois");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        sessao(&core, &root.0);
        let dir = root.0.join("exec-1");
        rodando(&core, &dir);
        core.on_exit("exec-1", 5, Some(0));
        volta(&core);
        assert!(matches!(estado(&core), (NodeState::Running, None)), "sem sinal ainda, o executor segue rodando");
        write(&dir, "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"FEITO DEPOIS"}"#);
        volta(&core);
        let outcome = estado(&core).1.expect("o resultado está no lote");
        assert_eq!((outcome.text.as_str(), outcome.exit.as_str(), outcome.ok), ("FEITO DEPOIS", "0", true));
    }

    /// Se há o temporário de uma publicação de `file` (`<nome>.<pid>-<n>.tmp`): uma tentativa em curso.
    fn publicando(file: &Path) -> bool {
        let prefix = format!("{}.", file.file_name().unwrap().to_string_lossy());
        std::fs::read_dir(file.parent().unwrap()).unwrap().flatten().any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with(&prefix) && name.ends_with(".tmp")
        })
    }

    /// Espera uma tentativa de publicar `file` começar e falhar: depois dela, a thread espera antes da seguinte.
    fn tentativa_falhou(file: &Path) {
        assert!(espera(|| publicando(file)), "a tentativa começou");
        assert!(espera(|| !publicando(file)), "a tentativa terminou");
    }

    /// Um lote ilegível cujo resultado não pode ser publicado (uma pasta no lugar dele), já aceito pela volta.
    fn resultado_preso(tag: &str) -> (Core, Tmp, PathBuf) {
        let root = Tmp::new("orq-core", tag);
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        std::fs::create_dir_all(delegate::request_file(&dir, "L")).unwrap();
        let result = delegate::result_file(&dir, "L");
        std::fs::create_dir(&result).unwrap();
        let started = Instant::now();
        volta(&core);
        assert!(started.elapsed() < Duration::from_millis(500), "a volta não espera a publicação: {:?}", started.elapsed());
        (core, root, result)
    }

    /// O resultado que não pôde ser publicado é tentado de novo na thread dele, fora da volta do `pump`, até dar certo.
    #[test]
    fn resultado_que_falha_e_regravado_ate_dar_certo() {
        let (_core, _root, result) = resultado_preso("regrava");
        tentativa_falhou(&result);
        std::fs::remove_dir(&result).unwrap();
        assert!(espera(|| result.is_file()), "a tentativa seguinte publica");
        assert!(std::fs::read_to_string(&result).unwrap().contains("nada foi executado"));
    }

    /// Com a sessão encerrada (outra época), a thread desiste: o resultado não é publicado depois.
    #[test]
    fn resultado_preso_desiste_quando_a_sessao_acaba() {
        let (core, _root, result) = resultado_preso("desiste");
        tentativa_falhou(&result);
        core.inner.lock().unwrap().epoch += 1;
        std::fs::remove_dir(&result).unwrap();
        std::thread::sleep(2 * RETRY_FIRST);
        assert!(!result.exists() && !publicando(&result), "a sessão acabou: nada é publicado");
    }

    /// Um lote `id` de uma tarefa, com o executor `exec-<n>` rodando nela na pasta `dir`.
    fn lote_rodando(core: &Core, id: &str, n: usize, dir: PathBuf) {
        let mut inner = core.inner.lock().unwrap();
        let mut batch = Batch::new(id.into(), vec!["t".into()]);
        batch.inicio = Some((sem_foto(), None));
        inner.batches.push(batch);
        let mut node = Node { dir, ..test_node(n, NodeState::Running) };
        node.info.batch = id.into();
        node.info.index = 0;
        inner.nodes.push(node);
    }

    /// Um `core.fsmonitor` que só deixa o `git status` responder quando o arquivo `gate` existe (ou depois de 30 s).
    fn git_preso(core: &Core, gate: &Path) {
        let gate_sh = gate.display().to_string().replace('\\', "/");
        let hook = format!("n=0; while [ ! -f '{gate_sh}' ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done; false");
        git(&core.repo().unwrap(), &["config", "core.fsmonitor", &hook]);
    }

    /// Um Git lento não segura a volta do `pump` nem o lock: o lote que terminou espera a foto do fim numa thread, e o
    /// resultado sai quando o Git responde.
    #[test]
    fn git_status_lento_nao_segura_o_pump() {
        let (core, root) = git_core("git-lento");
        let session = sessao(&core, &root.0);
        let gate = root.0.join("solta");
        git_preso(&core, &gate);
        lote_rodando(&core, "A", 1, root.0.join("exec-1"));
        write(&root.0.join("exec-1"), "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"A"}"#);
        let started = Instant::now();
        volta(&core);
        volta(&core);
        assert!(started.elapsed() < Duration::from_secs(1), "a volta esperou o Git: {:?}", started.elapsed());
        let asked = Instant::now();
        core.has_running().unwrap();
        assert!(asked.elapsed() < Duration::from_millis(200), "o lock ficou preso no Git");
        {
            let inner = core.inner.lock().unwrap();
            assert!(inner.nodes.is_empty(), "o executor de A concluiu");
            assert!(inner.batches.iter().any(|b| b.id == "A" && b.fase == Fase::Validando), "A espera o Git");
        }
        assert!(!delegate::result_file(&session, "A").exists());
        std::fs::write(&gate, "").unwrap();
        let a = fechar_lote(&core, &session, "A");
        assert!(a.contains("--- GIT ---\ngit status agora (sem a foto do começo do lote: (sem foto)):\n") && a.ends_with("--- FIM ---\n"), "{a}");
    }

    /// Um Git que não responde estoura o prazo: ele é encerrado e o resultado sai sem a lista, com a linha que diz isso.
    #[test]
    fn git_status_travado_estoura_o_prazo_e_o_resultado_sai_sem_ele() {
        let (core, root) = git_core("git-travado");
        // Só este teste encurta o prazo: nos outros, uma máquina carregada não pode estourar a foto.
        let prazo = Duration::from_secs(5);
        let core = core.with_git_prazo(prazo);
        let session = sessao(&core, &root.0);
        let gate = root.0.join("solta");
        git_preso(&core, &gate);
        lote_rodando(&core, "A", 1, root.0.join("exec-1"));
        write(&root.0.join("exec-1"), "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"A"}"#);
        let started = Instant::now();
        volta(&core);
        // Sem a foto do fim não dá para saber se o lote alterou algo: o revisor abre, depois de ela estourar o prazo.
        let revisor = || core.inner.lock().unwrap().batches.iter().any(|b| b.fase == Fase::Revisando);
        assert!(espera(revisor), "o revisor abre depois do prazo do Git");
        assert!(started.elapsed() >= prazo, "saiu em {:?}", started.elapsed());
        std::fs::write(&gate, "").unwrap();
        let text = fechar_lote(&core, &session, "A");
        assert!(text.contains("executor_exit: 0\n--- GIT ---\n(o Git não respondeu a tempo)\n--- REVISÃO ---\n"), "{text}");
        assert!(text.contains("--- REVISÃO ---\n(o revisor não concluiu, executor_exit: interrompido) interrompido pelo usuário\n"), "{text}");
    }

    /// A publicação que espera o destino preso não segura o lock do projeto: os terminais e a admissão seguem.
    #[test]
    fn falha_do_lote_com_destino_preso_nao_segura_o_lock() {
        let (core, _root, result) = resultado_preso("falha-presa");
        assert!(espera(|| publicando(&result)), "a tentativa começou");
        let (mut pior, mut vezes) = (Duration::ZERO, 0);
        while publicando(&result) {
            let asked = Instant::now();
            core.has_running().unwrap();
            pior = pior.max(asked.elapsed());
            vezes += 1;
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(vezes >= 5, "a tentativa durou só {vezes} consultas");
        assert!(pior < Duration::from_millis(200), "o lock ficou preso {pior:?} durante a publicação");
    }
}
