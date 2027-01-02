//! O estado do app: o Coordenador, os lotes delegados, a fila e os agentes. Não conhece a
//! interface: os eventos saem por `Emit`, que os testes trocam por um canal.
pub mod capacity;
pub mod commit;
pub mod copia;
mod espera;
pub mod esteira;
pub mod foto;
mod lote;
pub mod maquina;
pub mod projects;
pub mod pty;
mod revisao;
mod saude;
mod tela;
pub mod validacao;

use crate::agents::cli::{self, Exes};
use crate::agents::roles::{self, Tipo};
use crate::agents::delegate::{self, Manifesto};
use crate::agents::pedido::{self, Pedido};
use crate::agents::session::{self, Places, Session};
use crate::config::{self, Choice, Config};
use crate::core::capacity::{Global, Grant, Resources};
use crate::core::esteira::Esteira;
use crate::core::foto::Git;
use crate::core::pty::{write_to, Buffer, Shared, Term, WeakWriter};
use crate::ide::files;
use crate::ide::saude::Acompanhamento;
use crate::proc;
use crate::publicar::publicar;
use espera::{Espera, Fundo, Prazos};
use lote::Batch;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;
/// Saída dos terminais, fora do `Emit` (que é JSON): `(id, seq, bytes)`, na ordem de cada terminal.
pub type TermOut = Arc<dyn Fn(&str, u64, &[u8]) + Send + Sync>;
/// Entrada dos terminais por id, fora do lock do `Core`: escrever uma tecla não espera o laço da sessão.
type Writers = Arc<Mutex<HashMap<String, WeakWriter>>>;

pub const COORDENADOR: &str = "coordenador";
/// Os ids de shell são `shell-<n>`, gerados pelo frontend. Não colidem com `agente-<n>` nem com `coordenador`.
pub const SHELL_PREFIX: &str = "shell-";
const AGENTE_SIZE: (u16, u16) = (110, 30);
const SEM_PROJETO: &str = "Escolha a pasta do projeto primeiro.";
pub const INTERNAL_ERROR: &str = "Este projeto parou com um erro interno. Feche a aba e abra de novo.";
/// Acima disto o prompt não vai na linha de comando (o limite do Windows é 32767 caracteres).
const PROMPT_ARG_MAX: usize = 20_000;
/// Quanto o `pump` espera o sinal de fim depois que o processo do agente sai: o hook do Codex dispara sem esperar,
/// e o sinal completo pode chegar um instante depois da saída.
const EXIT_GRACE: Duration = Duration::from_secs(1);
/// A espera até a nova tentativa de publicar um resultado que falhou: dobra a cada falha, até `RETRY_MAX`.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// Quanto cada foto do Git (`foto.rs`) espera o Git num `Core` novo.
const GIT_PRAZO: Duration = Duration::from_secs(60);
/// Até quantos caracteres o relato de um agente vai inteiro no resultado; acima disso, vai o começo e o caminho do
/// relato completo.
pub(crate) const RELATO_MAX: usize = 3_000;
/// Como começa a linha final do revisor (`roles::REVISOR`); sem ela, a revisão não terminou.
const VEREDITO: &str = "VEREDITO:";
/// Quanto uma operação do Git pedida na tela espera a pasta do projeto, que um lote segura enquanto a fotografa ou entrega.
const ESPERA_DA_TELA: Duration = Duration::from_secs(10);
/// O mesmo para o commit do Coordenador, que não tem ninguém olhando.
const ESPERA_DO_COMMIT: Duration = Duration::from_secs(60);
/// Quanto um resultado fica pronto sem ninguém o buscar até o app avisar no terminal do Coordenador.
const AVISAR_APOS: Duration = Duration::from_secs(20);
/// O começo da linha que o app digita no terminal do Coordenador.
const AVISO: &str = "[aviso do app]";
/// Quanto a tela de um CLI leva para mudar depois de uma tecla.
const ECO: Duration = Duration::from_millis(1500);
/// O mais que se espera um CLI mostrar o texto digitado nele, com a máquina ocupada.
const ECO_LENTO: Duration = Duration::from_secs(10);
/// A última linha de todo resultado de lote.
const FIM: &str = "--- FIM ---\n";

/// Se `id` é de um shell do usuário.
pub fn is_shell(id: &str) -> bool {
    id.starts_with(SHELL_PREFIX)
}

/// Se `id` é de um terminal com teclado (o Coordenador ou um shell): saída com agrupamento curto e envio urgente.
pub fn is_interactive(id: &str) -> bool {
    id == COORDENADOR || is_shell(id)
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
pub struct NoDoAgente {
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
    pub coordenador_aberto: bool,
    pub agentes_rodando: usize,
    pub agentes_na_fila: usize,
}

/// Como uma tarefa terminou, do jeito que volta ao Coordenador.
#[derive(Clone, Debug, Serialize, Deserialize)]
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

/// A saída de um lote terminado (`delegate.rs`, entregue pelo `mcp.rs`): o relato de cada agente e as `secoes` que o
/// app montou (GIT, ENTREGA e SAÚDE).
pub fn format_result(items: &[(String, Outcome)], secoes: &str) -> String {
    let mut out = String::new();
    for (i, (title, outcome)) in items.iter().enumerate() {
        let _ = writeln!(out, "--- AGENTE {}/{} ---\n{title}\n{}", i + 1, items.len(), outcome.text.trim_end());
        let _ = writeln!(out, "agente_exit: {}{}", outcome.exit, if outcome.ok { "" } else { " (FALHOU)" });
    }
    out + secoes + FIM
}

/// O campo `key` de `item`, aparado e cortado em 200 caracteres; `None` sem texto.
fn campo(item: &Value, key: &str) -> Option<String> {
    item[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.chars().take(200).collect())
}

/// O texto da resposta do agente em `v[key]`, ou o aviso de que ele terminou sem nenhum.
fn resposta(v: &Value, key: &str) -> String {
    v[key].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("(o agente terminou sem texto de resposta)").to_string()
}

/// A última resposta do agente, se `payload` é o sinal de fim da rodada dele.
/// Claude Code: o JSON do hook `Stop`. Codex: o JSON do `notify`, que (medido no 0.162) também
/// chega para a rodada interna que gera o título da conversa, cuja entrada é outra: só vale a
/// rodada cuja entrada começa pelo prompt que o app mandou.
///
/// O `Stop` do Claude com `background_tasks` não vazio não é o fim: medido no Claude Code 2.1.336 interativo,
/// montado como o agente, quando a tarefa em segundo plano termina o Claude abre sozinho outra rodada, e o `Stop`
/// dela vem com a lista vazia. Só com `session_crons` é o fim: o agendamento pode ser recorrente e nunca deixar a
/// lista vazia, então a rodada termina e o relato diz o que ficou agendado (e morre junto com o agente). O `notify`
/// do Codex não traz nada disso (`codex-rs/hooks/src/legacy_notify.rs`): ali vale a regra do prompt do agente.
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
            "{}\n\nO agente terminou a rodada com agendamento da sessão, encerrado junto com ele:\n{}",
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
        Slot { buffer: Shared::new(Mutex::new(Buffer::default())), term: None, size: AGENTE_SIZE, gen }
    }

    /// Quando o terminal escreveu pela última vez.
    fn ultima(&self) -> Option<Instant> {
        self.buffer.lock().unwrap_or_else(|e| e.into_inner()).ultima
    }
}

struct Node {
    info: NoDoAgente,
    tipo: Tipo,
    dir: PathBuf,
    /// Compartilhado: o laço da sessão o leva para fora do lock a cada volta sem copiar o texto.
    prompt: Arc<str>,
    /// O processo do agente saiu, com este código, neste instante. Só `on_exit` grava; quem decide o fim é o `pump`.
    exited: Option<(Option<u32>, Instant)>,
    /// A última saída dele quando o Coordenador foi avisado de que ele parece travado; outra saída permite outro aviso.
    avisado: Option<Instant>,
    /// Ele terminou a rodada com tarefa em segundo plano, e o app espera a próxima.
    espera: Option<Espera>,
    /// Terminou a rodada e segue aberto: o último de um lote, até o trabalho entrar na pasta, e os de um commit.
    parado: bool,
    /// O último sinal do hook que já foi lido: a rodada seguinte só conta os de depois.
    visto: Option<String>,
    /// Quem espera o fim desta rodada, em vez do lote (`Core::outra_rodada` e `revisao.rs`).
    rodada: Option<std::sync::mpsc::Sender<Outcome>>,
}

impl Node {
    fn novo(info: NoDoAgente, tipo: Tipo, dir: PathBuf, prompt: &str) -> Node {
        Node { info, tipo, dir, prompt: prompt.into(), exited: None, avisado: None, espera: None, parado: false, visto: None, rodada: None }
    }
}

#[cfg(test)]
fn test_node(index: usize, state: NodeState) -> Node {
    let info = NoDoAgente { id: format!("agente-{index}"), batch: "test".into(), index, title: "test".into(), state, choice: None };
    Node::novo(info, Tipo::default(), PathBuf::new(), "")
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
    /// O commit do Coordenador em revisão, um por vez.
    commit: Option<revisao::EmCommit>,
    /// As tarefas que já entraram na pasta e ainda não foram num commit: o que o revisor dele confere.
    sem_commit: Vec<String>,
    /// Os lotes que não estão rodando, e onde eles ficam. É do projeto: atravessa as sessões do Coordenador.
    esteira: Esteira,
    /// Compartilhado: o laço da sessão o leva para fora do lock a cada volta sem copiar os ids.
    seen: Arc<HashSet<String>>,
    /// Os pedidos do Coordenador (`agents/pedido.rs`) já tratados nesta sessão.
    pedidos_vistos: HashSet<String>,
    /// Os resultados esquecidos que o app já avisou no terminal do Coordenador.
    lembrados: HashSet<String>,
    counter: u64,
    epoch: u64,
    /// Alguém usa a pasta do projeto pelo Git, sem o lock: uma operação da tela ou um lote que a fotografa ou entrega nela.
    git_exclusive: bool,
    /// A foto da abertura da sessão, que separa o trabalho anterior a ela.
    foto_sessao: Arc<Git>,
    /// O que se copiou da rota Saúde neste projeto (`saude.rs`). Atravessa as sessões do Coordenador e some com o
    /// projeto. Locks próprios: medir lê o disco e não pode segurar o do `Core`.
    saude: Option<Arc<Acompanhamento>>,
    /// Os comandos de validação de um projeto; os testes trocam.
    detectar: fn(&Path) -> Vec<String>,
    prazos: Prazos,
}

impl Inner {
    /// Há um lote que já começou e ainda não saiu da esteira.
    fn lote_em_curso(&self) -> bool {
        self.batches.iter().any(|b| b.fase != lote::Fase::Esperando)
    }

    /// Recusa a troca de projeto com o Coordenador aberto.
    fn sem_coordenador(&self) -> Result<(), String> {
        if self.session.is_some() {
            return Err("Feche o Coordenador antes de trocar de projeto.".into());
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
    /// O usuário tem texto digitado e não enviado no terminal do Coordenador: o app não digita ali.
    rascunho: Arc<AtomicBool>,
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
    rascunho: Arc<AtomicBool>,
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
            rascunho: self.rascunho.clone(),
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
            commit: None,
            sem_commit: Vec::new(),
            esteira: Esteira::default(),
            seen: Arc::default(),
            pedidos_vistos: HashSet::new(),
            lembrados: HashSet::new(),
            counter: 0,
            epoch: 0,
            git_exclusive: false,
            foto_sessao: sem_foto(),
            saude: None,
            detectar: validacao::detectar,
            prazos: Prazos::REAIS,
        };
        let term_out: TermOut = Arc::new(|_, _, _| {});
        let writers = Writers::default();
        Core {
            inner: Arc::new(Mutex::new(inner)), emit, term_out, writers, capacity, config_lock, owner: owner.into(), git_prazo: GIT_PRAZO,
            rascunho: Arc::default(),
        }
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
            rascunho: self.rascunho.clone(),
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
        let copias = {
            let inner = self.lock()?;
            inner.sem_coordenador()?;
            (inner.project.as_ref() != Some(&opened.project)).then(|| inner.places.copias.clone())
        };
        // Lida do disco fora do lock.
        let esteira = copias.map(|copias| Esteira::abrir(&copias, &opened.project));
        let mut inner = self.lock()?;
        inner.sem_coordenador()?;
        if let Some(esteira) = esteira {
            inner.saude = None;
            inner.esteira = esteira;
        }
        inner.project = Some(opened.project.clone());
        Ok(())
    }

    /// Fecha a pasta aberta; shells seguem vivos no diretório em que foram iniciados.
    pub fn close_project(&self) -> Result<(), String> {
        let mut inner = self.lock()?;
        inner.sem_coordenador()?;
        inner.project = None;
        inner.saude = None;
        inner.esteira = Esteira::default();
        Ok(())
    }

    /// A pasta do projeto como caminho, para os comandos que a recebem.
    pub fn repo(&self) -> Result<PathBuf, String> {
        self.lock()?.project.clone().map(PathBuf::from).ok_or_else(|| SEM_PROJETO.into())
    }

    /// Roda `run` com a pasta do projeto, mas só se nenhum agente estiver pendente e nenhuma outra operação
    /// do Git estiver em curso. Vale para o pull, a troca e a criação de branch, que trocam a base em que os lotes
    /// trabalham. Sob o lock, marca `git_exclusive` e solta o lock antes de rodar `run`: o comando pode demorar
    /// (rede, janela de credencial) sem travar o app, e o lote que chegar espera a pasta até ele terminar.
    pub fn git_idle<T>(&self, run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let project = {
            let mut inner = self.lock()?;
            // Recusa enquanto algum agente não terminou (esperando escolha, na fila, rodando ou esperando o
            // Coordenador): a branch não muda e os commits não entram no meio de um lote.
            if inner.nodes.iter().any(|n| !n.info.state.is_final()) || inner.lote_em_curso() {
                return Err("Há agentes trabalhando. Espere o lote terminar.".into());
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

    /// Roda `run` com a pasta do projeto, com lotes rodando ou não: vale para o que mexe nos arquivos e no índice sem trocar a
    /// branch (preparar, descartar, resolver conflito, commit). O lote trabalha na cópia dele, e a entrega e esta operação
    /// esperam uma pela outra. Só um lote sem cópia, numa pasta sem Git, a impede.
    pub fn git_pasta<T>(&self, run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        self.na_pasta(ESPERA_DA_TELA, run)
    }

    fn na_pasta<T>(&self, prazo: Duration, run: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let project = {
            let inner = self.lock()?;
            if inner.batches.iter().any(Batch::na_pasta) {
                return Err("Há agentes trabalhando. Espere o lote terminar.".into());
            }
            inner.project.clone().ok_or(SEM_PROJETO)?
        };
        let _pasta = self.travar_pasta(prazo)?;
        run(Path::new(&project))
    }

    /// Espera por até `prazo` a vez de usar a pasta do projeto pelo Git, e a segura até a guarda sair de escopo.
    fn travar_pasta(&self, prazo: Duration) -> Result<GitExclusive, String> {
        let limite = Instant::now() + prazo;
        loop {
            {
                let mut inner = self.lock()?;
                if !inner.git_exclusive {
                    inner.git_exclusive = true;
                    return Ok(GitExclusive(self.inner.clone()));
                }
            }
            if Instant::now() >= limite {
                return Err("Outra operação do Git está em andamento.".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn abrir_coordenador(&self, choice: Choice, cols: u16, rows: u16) -> Result<(), String> {
        config::check_choice("coordenador", &choice)?;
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
            return Err("Já há um Coordenador aberto.".into());
        }
        let cfg = update_config(&self.config_lock, &inner.cfg_path, |cfg| cfg.coordenador = choice.clone())?;

        let (session, created) = Session::create(&inner.places, &inner.exes.app, &project, &cfg);
        let started = created.and_then(|_| {
            let spawn = cli::coordenador(&inner.exes, &choice, &project, &session);
            inner.slots.remove(COORDENADOR);
            self.spawn(&mut inner, COORDENADOR, &spawn, Some((cols, rows)), None)
        });
        if let Err(e) = started {
            drop(inner);
            session::remove_dir(&session.dir);
            return Err(e);
        }
        inner.session = Some(session);
        inner.foto_sessao = foto;
        inner.epoch += 1;
        self.rascunho.store(false, Ordering::Relaxed);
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

    pub fn escolher_agentes(&self, choice: Choice) -> Result<(), String> {
        let mut inner = self.lock()?;
        inner.choice = Some(choice);
        // Nenhum nó é novo aqui.
        let new_from = inner.nodes.len();
        self.schedule_from(&mut inner, new_from);
        Ok(())
    }

    /// Só o Coordenador e os shells recebem teclado; os agentes são somente leitura e qualquer outro id é ignorado.
    pub fn term_write(&self, id: &str, data: &str) -> Result<(), String> {
        if !is_interactive(id) {
            return Ok(());
        }
        if id == COORDENADOR {
            if let Some(rascunho) = deixa_rascunho(data) {
                self.rascunho.store(rascunho, Ordering::Relaxed);
            }
        }
        self.digitar(id, data).map(drop)
    }

    /// Escreve `data` no terminal `id`, qualquer que seja, e diz se ele existe.
    fn digitar(&self, id: &str, data: &str) -> Result<bool, String> {
        // O lock dos escritores é curto e só dele: o do `Core` pode estar com o laço da sessão (que lê o disco). A escrita
        // em si segue o lock de cada terminal, então as teclas de um terminal saem na ordem em que chegam.
        let writer = self.writers.lock().map_err(|_| INTERNAL_ERROR.to_string())?.get(id).and_then(WeakWriter::upgrade);
        if let Some(writer) = &writer {
            write_to(writer, data.as_bytes());
        }
        Ok(writer.is_some())
    }

    /// O CLI (`claude` ou `codex`) que roda agora no terminal `id`, pelo processo, não pelo que foi digitado: num shell, ele
    /// muda quando o CLI abre e quando sai. Só o Coordenador e os shells, que recebem teclado; `None` para o resto.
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

    pub fn has_running(&self) -> Result<bool, String> {
        let inner = self.lock()?;
        Ok(inner.session.is_some() || inner.nodes.iter().any(|n| !n.info.state.is_final()))
    }

    pub fn snapshot(&self) -> Result<CoreSnapshot, String> {
        let inner = self.lock()?;
        Ok(CoreSnapshot {
            coordenador_aberto: inner.session.is_some(),
            agentes_rodando: inner.nodes.iter().filter(|n| n.info.state == NodeState::Running).count(),
            agentes_na_fila: inner.nodes.iter()
                .filter(|n| matches!(n.info.state, NodeState::AwaitingChoice | NodeState::Queued)).count(),
        })
    }

    /// Mata tudo, os shells inclusive, e limpa a sessão e a regra.
    pub fn shutdown(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let fim = self.teardown(&mut inner);
        inner.slots.clear();
        inner.saude = None;
        drop(inner);
        fim.concluir();
    }

    /// A pasta da sessão viva, para os testes e para diagnóstico.
    pub fn session_dir(&self) -> Option<PathBuf> {
        self.lock().ok()?.session.as_ref().map(|s| s.dir.clone())
    }

    #[cfg(test)]
    pub(crate) fn test_set_state(&self, coordenador: bool, running: usize, queued: usize) {
        let mut inner = self.inner.lock().unwrap();
        inner.session = coordenador.then(|| Session { dir: std::env::temp_dir().join("orq-test-session") });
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

    /// Encerra a sessão e devolve o que falta fazer no disco, que quem chamou faz com `concluir` depois de soltar o lock:
    /// a remoção pode esperar uns 2 s por arquivo preso de agente recém-morto, e o lock parado nesse tempo seguraria
    /// os terminais deste projeto e o agendador da admissão, que é um só para todos os projetos.
    fn teardown(&self, inner: &mut Inner) -> FimDaSessao {
        inner.epoch += 1;
        // Os shells não pertencem à sessão: saem daqui e só `shutdown` os mata.
        inner.slots.retain(|id, _| is_shell(id));
        self.capacity.cancel_owner(&self.owner);
        inner.nodes.clear();
        inner.commit = None;
        inner.sem_commit.clear();
        let abertos = std::mem::take(&mut inner.batches);
        inner.esteira.recolher(abertos);
        inner.seen = Arc::default();
        inner.pedidos_vistos.clear();
        inner.lembrados.clear();
        inner.choice = None;
        inner.foto_sessao = sem_foto();
        let esteira = inner.esteira.mudou.then(|| inner.esteira.retrato(&[]));
        FimDaSessao { session: inner.session.take(), esteira }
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
        slot.buffer.lock().unwrap_or_else(|e| e.into_inner()).ultima = Some(Instant::now());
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
        if id == COORDENADOR {
            let fim = self.teardown(&mut inner);
            drop(inner);
            // A pasta some antes do aviso: quem recebe `coordenador-exit` já não a encontra.
            fim.concluir();
            (self.emit)("coordenador-exit", json!({ "code": code }));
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

    /// Laço da sessão: aceita os lotes pedidos e decide o fim dos agentes. A fila não é reavaliada aqui: o agendador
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

    /// Uma volta do laço. A E/S de disco (os lotes novos, os pedidos e os sinais de fim) roda sem o lock, para os terminais não
    /// a esperarem; com ele, só as transições. Devolve se a sessão segue.
    fn step(&self, epoch: u64) -> bool {
        let (seen, running, dir_sessao) = {
            let Ok(inner) = self.lock() else { return false };
            let Some(session) = inner.session.as_ref().filter(|_| inner.epoch == epoch) else { return false };
            let now = Instant::now();
            // A saída conta só passada a tolerância, vista antes da leitura do sinal: sem sinal agora, ele não vem mais.
            let running: Vec<_> = inner.nodes.iter()
                .filter(|n| n.info.state == NodeState::Running && !n.parado)
                .map(|n| {
                    let exited = n.exited.filter(|(_, at)| now.duration_since(*at) >= EXIT_GRACE).map(|(code, _)| code);
                    let mudo = inner.slots.get(&n.info.id).and_then(|s| Some((s.ultima()?, s.buffer.clone(), s.size)))
                        .filter(|(u, ..)| now.duration_since(*u) >= inner.prazos.silencio && n.avisado != Some(*u));
                    (n.info.id.clone(), n.dir.clone(), (n.prompt.clone(), n.visto.clone()), exited, mudo)
                })
                .collect();
            (inner.seen.clone(), running, session.dir.clone())
        };
        let pedidos = pedido::pedidos(&dir_sessao);
        let batches: Vec<_> = delegate::requests(&dir_sessao).into_iter()
            .filter(|id| !seen.contains(id))
            .map(|id| (id.clone(), delegate::read_manifest(&delegate::request_file(&dir_sessao, &id))))
            .collect();
        let (mut ended, mut mudos, mut esperas) = (Vec::new(), Vec::new(), Vec::new());
        for (id, dir, (prompt, visto), exited, mudo) in running {
            let sinais = ler_sinais(&dir, &prompt, visto.as_deref());
            if let Some((state, outcome)) = decide(&dir, sinais.as_ref(), exited) {
                ended.push((id, state, outcome));
            } else if let Some(Lido::Fundo(sinal, relato, tarefas)) = sinais {
                esperas.push(Fundo { id, dir, sinal, relato, tarefas });
            } else if let Some((ultima, buffer, size)) = mudo {
                mudos.push((id, ultima, texto_da_tela(&buffer, size)));
            }
        }
        let esquecidos = delegate::esquecidos(&dir_sessao, AVISAR_APOS);
        let Some(mut inner) = self.lock_na_epoca(epoch) else { return false };
        ended.extend(esperas.into_iter().filter_map(|f| self.esperar_fundo(&mut inner, f)));
        self.apply(&mut inner, batches, ended);
        for (id, ultima, tela) in mudos {
            self.avisar_mudo(&mut inner, &id, ultima, &tela);
        }
        for id in pedidos {
            if inner.pedidos_vistos.insert(id.clone()) {
                self.tratar_pedido(&inner, dir_sessao.clone(), id);
            }
        }
        self.lembrar(&mut inner, esquecidos);
        let retrato = inner.esteira.mudou.then(|| {
            let inner = &mut *inner;
            inner.esteira.retrato(&inner.batches)
        });
        drop(inner);
        if let Some(retrato) = retrato {
            (self.emit)("esteira", json!({}));
            if let Err(e) = retrato.gravar() {
                // Fica para a próxima mudança: o disco preso não segura os lotes.
                eprintln!("Aviso: {e}");
            }
        }
        true
    }

    /// Avisa o Coordenador de que o agente `id` não escreve nada desde `ultima`, com o que a `tela` dele mostra.
    fn avisar_mudo(&self, inner: &mut Inner, id: &str, ultima: Instant, tela: &str) {
        let Some(n) = inner.nodes.iter_mut().find(|n| n.info.id == id && n.info.state == NodeState::Running) else { return };
        n.avisado = Some(ultima);
        let motivo = format!("não escreve nada na tela há {} e pode estar travado. ", esteira::duracao(ultima.elapsed()));
        self.avisar(inner, id, &motivo, tela);
    }

    /// Avisa o Coordenador do que acontece com o agente `id`, que segue rodando: o `motivo` e o que a `tela` dele mostra.
    fn avisar(&self, inner: &mut Inner, id: &str, motivo: &str, tela: &str) {
        let Some(n) = inner.nodes.iter().find(|n| n.info.id == id && n.info.state == NodeState::Running) else { return };
        let (titulo, batch) = (n.info.title.clone(), n.info.batch.clone());
        let de_quem = inner.batches.iter().find(|b| b.id == batch).map_or_else(|| "O commit".into(), |b| format!("O lote {}", b.nome));
        inner.counter += 1;
        let aviso = delegate::aviso(&batch, inner.counter);
        self.publish(inner, aviso, format!(
            "{de_quem} segue em andamento, mas o agente {id} ({titulo}) {motivo}A tela dele:\n\n{tela}\n\nCom `agente` você aperta uma tecla ou escreve para ele; com `parar`, encerra. Depois chame `aguardar`, para receber o resultado.\n{FIM}"
        ));
    }

    /// Digita no terminal do Coordenador que há resultado esperando, para o CLI que não o recebeu sozinho. Só quando o usuário
    /// não tem nada escrito ali, e o Enter só vai se o texto apareceu: um menu aberto não é respondido por engano.
    fn lembrar(&self, inner: &mut Inner, esquecidos: Vec<String>) {
        if self.rascunho.load(Ordering::Relaxed) || esquecidos.iter().all(|id| inner.lembrados.contains(id)) {
            return;
        }
        let Some((buffer, size)) = inner.slots.get(COORDENADOR).map(|s| (s.buffer.clone(), s.size)) else { return };
        inner.lembrados.extend(esquecidos.iter().cloned());
        let (core, epoch) = (self.clone(), inner.epoch);
        std::thread::spawn(move || {
            let aviso = format!("{AVISO} Há resultado pronto na esteira: chame aguardar.");
            let apareceu = na_tela_depois(&buffer, size, &aviso, ECO_LENTO, || drop(core.digitar(COORDENADOR, &aviso)));
            std::thread::sleep(ECO / 4);
            if apareceu && !core.rascunho.load(Ordering::Relaxed) {
                let _ = core.digitar(COORDENADOR, "\r");
            } else {
                // Fica para depois: daqui a um tempo, a volta do laço tenta de novo.
                std::thread::sleep(AVISAR_APOS);
                if let Some(mut inner) = core.lock_na_epoca(epoch) {
                    inner.lembrados.retain(|id| !esquecidos.contains(id));
                }
            }
        });
    }

    /// Atende um pedido do Coordenador (`agents/pedido.rs`), numa thread. A resposta é o único arquivo que ela grava; o
    /// pedido nunca é apagado.
    fn tratar_pedido(&self, inner: &Inner, sessao: PathBuf, id: String) {
        let (core, epoch) = (self.clone(), inner.epoch);
        std::thread::spawn(move || {
            let lido = std::fs::read(pedido::pedido_file(&sessao, &id))
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<Pedido>(&b).map_err(|e| e.to_string()))
                .map_err(|e| format!("O pedido não pôde ser lido: {e}"));
            let inner = || core.lock_na_epoca(epoch).ok_or("A sessão terminou.".to_string());
            let feito = lido.and_then(|p| match p {
                Pedido::Esteira => inner().map(|inner| core.texto_da_esteira(&inner)),
                Pedido::Parar { alvo, descartar } => core.parar(&mut *inner()?, &alvo, descartar),
                Pedido::Agente { id, teclas } => core.tela_do_agente(&id, &teclas),
            });
            let resposta = match feito {
                Ok(texto) => pedido::Resposta { ok: true, texto },
                Err(texto) => pedido::Resposta { ok: false, texto },
            };
            let file = pedido::resposta_file(&sessao, &id);
            if let Err(e) = publicar(&file, &serde_json::to_vec(&resposta).unwrap_or_default()) {
                eprintln!("Aviso: a resposta ao Coordenador não pôde ser gravada em {}: {e}", file.display());
            }
        });
    }

    /// Digita as `teclas` no agente `id` e devolve a tela dele.
    fn tela_do_agente(&self, id: &str, teclas: &[String]) -> Result<String, String> {
        let (buffer, size) = {
            let inner = self.lock()?;
            let no = inner.nodes.iter().find(|n| n.info.id == id && n.info.state == NodeState::Running);
            // Acordado agora, ele mexeria no que o app está levando para a pasta.
            if !teclas.is_empty() && no.is_some_and(|n| n.parado) {
                return Err(format!("O agente {id} já terminou e só espera o fim do que o abriu: nada foi digitado. Para mudar algo, delegue outra tarefa."));
            }
            inner.slots.get(id).filter(|_| no.is_some()).map(|s| (s.buffer.clone(), s.size)).ok_or_else(|| format!("O agente {id} não está rodando. Veja `esteira`."))?
        };
        for (i, item) in teclas.iter().enumerate() {
            let texto = tecla(item);
            // Junto do texto, o Enter seria lido como parte de uma colagem.
            if texto == item && teclas.get(i + 1).is_some_and(|t| tecla(t) == "\r") {
                na_tela_depois(&buffer, size, texto, ECO_LENTO, || drop(self.digitar(id, texto)));
            } else {
                self.digitar(id, texto)?;
            }
            std::thread::sleep(ECO / 4);
        }
        if !teclas.is_empty() {
            std::thread::sleep(ECO);
        }
        let texto = texto_da_tela(&buffer, size);
        Ok(if texto.is_empty() { "(a tela está vazia)".into() } else { texto })
    }

    /// A volta do `pump` com o lock: aceita os lotes lidos, termina os agentes com o estado final já decidido e começa o
    /// próximo lote, se cabe. Não toca o disco.
    fn apply(
        &self,
        inner: &mut Inner,
        batches: Vec<(String, Result<Manifesto, String>)>,
        ended: Vec<(String, NodeState, Outcome)>,
    ) {
        for (id, lido) in batches {
            // Marcado aqui: um lote que não abre fica decidido (nada roda, a falha é entregue).
            if Arc::make_mut(&mut inner.seen).insert(id.clone()) {
                self.accept(inner, id, lido);
            }
        }
        for (id, state, outcome) in ended {
            // Entre as duas voltas do lock o agente pode ter sido parado: só termina quem ainda roda.
            if let Some(i) = inner.nodes.iter().position(|n| n.info.id == id && n.info.state == NodeState::Running) {
                self.finish(inner, i, state, outcome);
            }
        }
        // O resultado do nó final já está no lote, então ele pode sair da lista.
        inner.nodes.retain(|n| !n.info.state.is_final());
        if let Some(i) = self.proximo_lote(inner) {
            self.preparar(inner, i);
        }
    }

    /// Põe na sessão um agente novo do lote ou do commit `batch`, sem vaga pedida e esperando a escolha, e devolve o id dele.
    fn novo_no(inner: &mut Inner, batch: &str, index: usize, tipo: Tipo, title: String, prompt: String) -> String {
        let exec = inner.session.as_ref().map(Session::exec).unwrap_or_default();
        inner.counter += 1;
        let id = format!("agente-{}", inner.counter);
        let info = NoDoAgente { id: id.clone(), batch: batch.into(), index, title, state: NodeState::AwaitingChoice, choice: None };
        inner.slots.insert(id.clone(), Slot::new(0));
        inner.nodes.push(Node::novo(info, tipo, exec.join(&id), &prompt));
        id
    }

    /// Registra os agentes na fila compartilhada; a admissão e a ordem são globais entre projetos. Os de um lote sem a cópia
    /// pronta aparecem na fila, mas ainda não pedem vaga.
    /// Sem escolha de agente ninguém abre. Os nós a partir de `new_from` são novos: saem como `node-added` em vez de
    /// `node-state`.
    fn schedule_from(&self, inner: &mut Inner, new_from: usize) {
        let sem_copia: HashSet<String> = inner.batches.iter().filter(|b| matches!(b.fase, lote::Fase::Esperando | lote::Fase::Preparando)).map(|b| b.id.clone()).collect();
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
            if queue && !sem_copia.contains(&info.batch) {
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
        inner.esteira.mudou = true;
        self.announce(&inner.nodes[i].info, false);
        if let Err(why) = self.start(&mut inner, i, &choice, grant) {
            self.finish(&mut inner, i, NodeState::Failed, Outcome { text: why, exit: "não iniciou".into(), ok: false });
        }
    }

    fn announce(&self, node: &NoDoAgente, is_new: bool) {
        if is_new {
            (self.emit)("node-added", json!(node));
        } else {
            (self.emit)("node-state", json!({ "id": node.id, "state": node.state, "choice": node.choice }));
        }
    }

    fn start(&self, inner: &mut Inner, i: usize, choice: &Choice, grant: Grant) -> Result<(), String> {
        let (id, dir, mut prompt) = (inner.nodes[i].info.id.clone(), inner.nodes[i].dir.clone(), inner.nodes[i].prompt.clone());
        // A cópia do lote ou, sem Git, a pasta do projeto.
        let copia = inner.batches.iter().find(|b| b.id == inner.nodes[i].info.batch).and_then(|b| b.copia.as_ref());
        let project = copia.map(|c| c.dir.to_string_lossy().into_owned()).or_else(|| inner.project.clone()).unwrap_or_default();
        let io = |e: std::io::Error| format!("Não foi possível preparar o agente em {}: {e}", dir.display());
        std::fs::create_dir_all(cli::hook_dir(&dir)).map_err(io)?;
        if prompt.len() > PROMPT_ARG_MAX {
            let file = dir.join("tarefa.md");
            std::fs::write(&file, prompt.as_bytes()).map_err(io)?;
            prompt = format!("Leia o arquivo {} por inteiro e siga as instruções dele.", file.display()).into();
            inner.nodes[i].prompt = prompt.clone();
        }
        let (spawn, arquivos) = cli::agente(&inner.exes, choice, &project, &dir, inner.nodes[i].tipo, &prompt);
        for (arquivo, conteudo) in arquivos {
            std::fs::write(arquivo, conteudo).map_err(io)?;
        }
        self.spawn(inner, &id, &spawn, None, Some(grant))
    }

    /// Estado final de um nó: avisa o frontend, tira o slot (o processo morre com ele e a tela some) e cancela a solicitação
    /// de vaga pendente. O laço do `pump` remove o nó de `inner.nodes` depois. Não reagenda a fila: todo nó `Queued` já tem o
    /// pedido dele na admissão (feito ao entrar na fila), e a vaga que este nó solta é vista pelo agendador da admissão.
    fn encerrar_no(&self, inner: &mut Inner, i: usize, state: NodeState) {
        let node = &mut inner.nodes[i].info;
        node.state = state;
        let id = node.id.clone();
        self.announce(&inner.nodes[i].info, false);
        inner.slots.remove(&id);
        self.capacity.cancel(&self.owner, &id);
        inner.esteira.mudou = true;
    }

    /// O fim da rodada do nó `i`. Quem foi aberto ou chamado de novo por alguém que espera o `outcome` o entrega a ele; o de um
    /// lote o guarda no lote, que então anda se era o último dele. Os que ainda podem ser precisos seguem abertos, sem ocupar vaga.
    fn finish(&self, inner: &mut Inner, i: usize, state: NodeState, outcome: Outcome) {
        let n = &mut inner.nodes[i];
        let (id, batch, index, quem_espera) = (n.info.id.clone(), n.info.batch.clone(), n.info.index, n.rodada.take());
        // Com uma tarefa em segundo plano esquecida ele acordaria sozinho.
        let sossegado = state == NodeState::Done && !n.espera.as_ref().is_some_and(Espera::desistiu);
        let segue = quem_espera.is_some() && state == NodeState::Done || sossegado && inner.batches.iter().any(|b| b.id == batch && b.e_a_ultima(index));
        if segue {
            inner.nodes[i].parado = true;
            inner.esteira.mudou = true;
            self.capacity.soltar(&self.owner, &id);
        } else {
            self.encerrar_no(inner, i, state);
        }
        if let Some(quem_espera) = quem_espera {
            let _ = quem_espera.send(outcome);
            return;
        }
        if let Some(fim) = inner.batches.iter_mut().find(|b| b.id == batch).and_then(|b| b.outcomes.get_mut(index)) {
            *fim = Some(outcome);
        }
        self.deliver(inner, &batch);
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

/// O texto na tela do terminal de saída `buffer`. A saída é copiada: interpretá-la não segura quem escreve nela.
fn texto_da_tela(buffer: &Shared, size: (u16, u16)) -> String {
    let saida = buffer.lock().unwrap_or_else(|e| e.into_inner()).data.clone();
    tela::texto(&saida, size)
}

/// Faz `digitar` e espera até `prazo` o fim do `texto` aparecer na tela mais uma vez; diz se apareceu. A tela quebra as linhas onde
/// quer, então os espaços não contam.
fn na_tela_depois(buffer: &Shared, size: (u16, u16), texto: &str, prazo: Duration, digitar: impl FnOnce()) -> bool {
    let junto = |s: &str| s.split_whitespace().collect::<String>();
    let inteiro = junto(texto);
    let fim = inteiro.char_indices().rev().nth(23).map_or(inteiro.as_str(), |(i, _)| &inteiro[i..]);
    let quantos = || junto(&texto_da_tela(buffer, size)).matches(fim).count();
    let (antes, inicio) = (quantos(), Instant::now());
    digitar();
    loop {
        if quantos() > antes {
            return true;
        }
        if inicio.elapsed() >= prazo {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// O que falta fazer no disco depois de um `teardown`.
struct FimDaSessao {
    session: Option<Session>,
    esteira: Option<esteira::Retrato>,
}

impl FimDaSessao {
    /// Grava a esteira e apaga a pasta da sessão. Chamada sem o lock do `Core`.
    fn concluir(self) {
        if let Some(Err(e)) = self.esteira.map(esteira::Retrato::gravar) {
            eprintln!("Aviso: {e}");
        }
        if let Some(warning) = self.session.and_then(|s| session::remove_dir(&s.dir)) {
            eprintln!("{warning}");
        }
    }
}

/// Se o que se digitou no Coordenador deixa texto por enviar ali; `None` quando não muda nada (setas, mouse, foco).
fn deixa_rascunho(data: &str) -> Option<bool> {
    match data {
        // Enter, Ctrl+C e Ctrl+U.
        _ if data.ends_with(['\r', '\x03', '\x15']) => Some(false),
        // A colagem é uma sequência de controle, mas traz texto.
        _ if data.starts_with('\x1b') && !data.starts_with("\x1b[200~") => None,
        "" | "\x7f" | "\x08" => None,
        _ => Some(true),
    }
}

/// O que cada tecla de `agente` manda ao terminal; o que não é nome de tecla vai como texto.
fn tecla(item: &str) -> &str {
    match item.trim().to_lowercase().as_str() {
        "enter" => "\r",
        "esc" => "\x1b",
        "tab" => "\t",
        "espaco" | "espaço" => " ",
        "cima" => "\x1b[A",
        "baixo" => "\x1b[B",
        "direita" => "\x1b[C",
        "esquerda" => "\x1b[D",
        "ctrl+c" => "\x03",
        _ => item,
    }
}

/// O que os sinais no disco dizem: o fim da rodada, com o relato, ou o último `Stop` com trabalho em segundo plano, com o arquivo
/// dele, que espera a rodada seguinte (`esperar_fundo`).
enum Lido {
    Fim(String),
    Fundo(PathBuf, String, Vec<String>),
}

/// Os sinais do agente de pasta `dir` depois do `visto`, conferidos contra o `prompt` da rodada. Relê todos os `*.json` a cada
/// volta, sem mover nada: o hook é o único escritor deles. O que não é o fim (a rodada de título do Codex, o `Stop` do Claude com
/// trabalho em segundo plano, um JSON pela metade ou um formato que o app não reconhece) fica como prova de por que o agente não
/// terminou.
fn ler_sinais(dir: &Path, prompt: &str, visto: Option<&str>) -> Option<Lido> {
    let pasta = cli::hook_dir(dir);
    // O primeiro fim vale; sem ele, o último `Stop` com trabalho em segundo plano.
    let mut fundo = None;
    for id in delegate::ids_json(&pasta).into_iter().filter(|id| visto.is_none_or(|visto| id.as_str() > visto)) {
        let file = pasta.join(format!("{id}.json"));
        // O que não é JSON não é fim nem trabalho em segundo plano.
        let Some(v) = std::fs::read(&file).ok().and_then(|b| serde_json::from_str::<Value>(&String::from_utf8_lossy(&b)).ok()) else {
            continue;
        };
        match classificar(&v, prompt) {
            Some(Sinal::Fim(text)) => return Some(Lido::Fim(text)),
            Some(Sinal::Fundo(text, tarefas)) => fundo = Some(Lido::Fundo(file, text, tarefas)),
            None => {}
        }
    }
    fundo
}

/// O relato até `RELATO_MAX` caracteres; acima disso, o começo, o caminho de `relato.md`, na pasta do agente, com ele
/// inteiro, e o veredito, que o revisor dá no fim: um lote de muitos agentes não enche o contexto do Coordenador.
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
    // Sempre, mesmo com outro no começo: vale a última linha que o diz, e o começo pode só citar o formato.
    let veredito = text.lines().rfind(|l| l.contains(VEREDITO)).map(|l| format!("\n{l}")).unwrap_or_default();
    format!("{inicio}\n(… relato cortado em {RELATO_MAX} caracteres; {onde}){veredito}")
}

/// O estado final do agente de pasta `dir`: com o sinal de fim entre os `sinais`, concluído; sem ele, mas com o processo saído
/// (`exited`, já passada a tolerância), falho com o código de saída. `None` enquanto ele segue rodando.
fn decide(dir: &Path, sinais: Option<&Lido>, exited: Option<Option<u32>>) -> Option<(NodeState, Outcome)> {
    if let Some(Lido::Fim(text)) = sinais {
        return Some((NodeState::Done, Outcome { text: limitar_relato(dir, text.clone()), exit: "0".into(), ok: true }));
    }
    let code = proc::codigo_ou_desconhecido(exited?);
    let text = format!("O agente terminou sem sinal de fim de rodada (código de saída {code}).");
    Some((NodeState::Failed, Outcome { text, exit: code, ok: false }))
}

#[cfg(test)]
mod tests {
    use super::lote::Fase;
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
        let text = format_result(&items, "--- GIT ---\nHEAD: inalterado\n");
        assert_eq!(
            text,
            "--- AGENTE 1/2 ---\nTarefa A\nFiz A.\ncódigo 0\nagente_exit: 0\n\
             --- AGENTE 2/2 ---\nTarefa B\nFiz B.\nagente_exit: 0\n\
             --- GIT ---\nHEAD: inalterado\n\
             --- FIM ---\n"
        );
    }

    #[test]
    fn resultado_com_interrompido_e_falha() {
        let items = [
            ("A".to_string(), ok("ok")),
            ("B".to_string(), lote::interrompido()),
            ("C".to_string(), Outcome { text: "O agente terminou sem sinal de fim de rodada (código de saída 3).".into(), exit: "3".into(), ok: false }),
        ];
        let text = format_result(&items, "--- GIT ---\n(sem Git: a pasta não é um repositório Git)\n");
        assert!(text.contains("--- AGENTE 2/3 ---\nB\ninterrompido pelo Coordenador\nagente_exit: interrompido (FALHOU)\n"));
        assert!(text.contains("--- AGENTE 3/3 ---\nC\nO agente terminou sem sinal de fim de rodada (código de saída 3).\nagente_exit: 3 (FALHOU)\n"));
        assert!(text.ends_with("agente_exit: 3 (FALHOU)\n--- GIT ---\n(sem Git: a pasta não é um repositório Git)\n--- FIM ---\n"));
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
        // Os dois `Stop` medidos (Claude Code 2.1.336, interativo, montado como o agente): o primeiro com o `sleep`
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
    /// vazia, e o agente ficaria rodando para sempre. O relato diz o que ficou agendado.
    #[test]
    fn stop_so_com_agendamento_termina_a_rodada_e_o_relato_menciona_o_agendamento() {
        let agendado = r#"{"hook_event_name":"Stop","last_assistant_message":"OK","background_tasks":[],
            "session_crons":[{"id":"c1","schedule":"*/5 * * * *","recurring":true,"prompt":"ver o CI"}]}"#;
        assert_eq!(
            turn_end(agendado, "x").as_deref(),
            Some("OK\n\nO agente terminou a rodada com agendamento da sessão, encerrado junto com ele:\n- agendamento */5 * * * *: ver o CI")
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
    fn orfa_presa_nao_segura_o_lock_ao_abrir_o_coordenador() {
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
            std::thread::spawn(move || core.abrir_coordenador(Choice::new("claude", "", ""), 80, 24))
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
        let places = session::Places { temp: root.0.join("temp"), codex_rules: root.0.join("rules"), copias: root.0.join("copias") };
        let core = Core::with_capacity(
            Exes::new(fake.clone(), fake.clone(), fake), places, root.0.join("config.json"), Arc::new(|_: &str, _: Value| {}),
            global.clone(), "projeto".into(), Arc::new(Mutex::new(())),
        );

        let mut inner = core.inner.lock().unwrap();
        inner.choice = Some(Choice::new("claude", "", ""));
        // A pasta do agente fica no temporário: se a concessão atrasada abrisse algo, nada iria para o repositório.
        inner.nodes.push(Node { dir: root.0.join("agente-1"), ..test_node(1, NodeState::Queued) });
        core.request_start("agente-1", "test");
        // A concessão sai e o `start_granted` fica esperando este lock.
        std::thread::sleep(Duration::from_millis(400));
        let outcome = lote::interrompido();
        core.finish(&mut inner, 0, NodeState::Stopped, outcome);
        drop(inner);

        let (tx, rx) = mpsc::channel();
        global.request("outro", "lote", "x", move |grant| drop(tx.send(grant)));
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "a vaga voltou para a fila");
        let inner = core.inner.lock().unwrap();
        assert_eq!(inner.nodes[0].info.state, NodeState::Stopped, "a concessão atrasada não mexe no parado");
        assert!(!inner.slots.contains_key("agente-1"), "nada foi aberto");
    }

    /// Um Core sem projeto, com CLIs falsas e a configuração e as sessões na pasta `root`.
    fn core_vazio(root: &Path, emit: Emit) -> Core {
        let fake = String::from("fake");
        let exes = Exes::new(fake.clone(), fake.clone(), fake);
        let places = session::Places { temp: root.join("temp"), codex_rules: root.join("rules"), copias: root.join("copias") };
        Core::new(exes, places, root.join("config.json"), emit)
    }

    /// Põe no Core uma sessão de teste com as pastas que a delegação usa, e devolve a pasta dela.
    fn sessao(core: &Core, root: &Path) -> PathBuf {
        let dir = root.join("sessao");
        for sub in ["requests", "results", "exec", "pedidos"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        core.inner.lock().unwrap().session = Some(Session { dir: dir.clone() });
        dir
    }

    /// O fim da rodada que os sinais da pasta `dir` dizem.
    fn signal(dir: &Path, prompt: &str) -> Option<String> {
        match ler_sinais(dir, prompt, None)? {
            Lido::Fim(text) => Some(text),
            Lido::Fundo(..) => None,
        }
    }

    /// O agente Claude que deixou tarefa em segundo plano segue rodando: o primeiro `Stop` fica no disco e não é o
    /// fim, e o da rodada que o Claude abre sozinho depois é.
    #[test]
    fn signal_espera_o_stop_sem_trabalho_em_segundo_plano() {
        let root = Tmp::new("orq-core", "signal-segundo-plano");
        let primeiro = r#"{"hook_event_name":"Stop","last_assistant_message":"INICIADO","background_tasks":[{"id":"b1","type":"shell","status":"running","command":"sleep 25"}],"session_crons":[]}"#;
        write(&root.0, "hook/1.json", primeiro);
        assert_eq!(signal(&root.0, "x"), None, "com o sleep rodando, o agente continua");
        assert_eq!(signal(&root.0, "x"), None, "relido, continua não sendo o fim");
        write(&root.0, "hook/2.json", r#"{"hook_event_name":"Stop","last_assistant_message":"TERMINOU","background_tasks":[],"session_crons":[]}"#);
        assert_eq!(signal(&root.0, "x").as_deref(), Some("TERMINOU"));
        assert_eq!(std::fs::read_to_string(root.0.join("hook/1.json")).unwrap(), primeiro, "quem lê não move nem apaga");
    }

    /// O que não é o fim (ilegível, inválido, JSON pela metade) continua no disco, byte a byte, depois de várias leituras:
    /// é a prova de por que o agente não terminou. O JSON gravado pela metade vira o fim quando o hook o completa.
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
            assert_eq!(signal(&root.0, "x"), None);
        }
        assert!(hook.join("x.json").is_dir());
        assert_eq!(std::fs::read(hook.join("y.json")).unwrap(), "inválido".as_bytes());
        assert_eq!(std::fs::read(hook.join("z.json")).unwrap(), [0xff, 0xfe, 0x00]);
        assert_eq!(names(&hook), ["w.json", "x.json", "y.json", "z.json"], "nada renomeado nem apagado");
        std::fs::write(hook.join("w.json"), fim).unwrap();
        assert_eq!(signal(&root.0, "x").as_deref(), Some("PRONTO"));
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
        let revisao = limitar_relato(&root.0, longo + "\nVEREDITO: PROBLEMAS\n");
        assert!(revisao.ends_with("relato.md)\nVEREDITO: PROBLEMAS"), "o veredito do fim não se perde no corte: {revisao}");
        let citado = format!("O formato é `VEREDITO: OK`.\n{}\nVEREDITO: PROBLEMAS", "a".repeat(RELATO_MAX));
        assert!(limitar_relato(&root.0, citado).ends_with("\nVEREDITO: PROBLEMAS"), "vale o do fim, mesmo com outro citado no começo");
    }

    /// A tarefa em segundo plano parada além do prazo rende um pedido só, digitado no terminal do agente, e o que ele escreve
    /// em seguida é o relato, mesmo com ela ainda aberta. Sem resposta, vale o que ele já tinha dito. Os dois dizem o que o app
    /// encerrou.
    #[test]
    fn segundo_plano_alem_do_prazo_termina_e_diz_o_que_foi_encerrado() {
        struct Papel(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Papel {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        const ENCERRADAS: &str = "\n\nTarefas em segundo plano encerradas pelo app após 0 min paradas:\n- npm run dev\n- vigiar testes\n- (sem descrição)\n";
        let (core, root) = git_core("segundo-plano");
        let session = sessao(&core, &root.0);
        let relato_em = |prazo: Duration| core.inner.lock().unwrap().prazos = Prazos { fundo: Duration::ZERO, relato: prazo, ..Prazos::REAIS };
        // O agente termina a rodada `n` com `fala` e as tarefas ainda abertas.
        let parar_a_rodada = |dir: &Path, n: u32, fala: &str| {
            let tarefas = json!([{ "id": "b1", "command": "npm run dev" }, { "id": "b2", "description": "vigiar testes" }, { "id": "b3" }]);
            write(dir, &format!("hook/{n}.json"), json!({ "hook_event_name": "Stop", "last_assistant_message": fala, "background_tasks": tarefas }).to_string());
        };
        // Espera o pedido chegar inteiro ao terminal do agente `id` e devolve tudo o que foi digitado nele.
        let pedido = |id: &str| {
            let papel = Arc::new(Mutex::new(Vec::new()));
            let caneta: pty::Writer = Arc::new(Mutex::new(Box::new(Papel(papel.clone()))));
            core.writers.lock().unwrap().insert(id.into(), Arc::downgrade(&caneta));
            let texto = || String::from_utf8(papel.lock().unwrap().clone()).unwrap();
            assert!(espera(|| { volta(&core); texto().ends_with('\r') }), "{}", texto());
            for _ in 0..3 {
                volta(&core);
            }
            texto()
        };

        relato_em(Duration::from_secs(3600));
        let a = publicar_lote(&session, &["Suba o servidor"]);
        write(&trabalhando(&core, &a), "x.txt", "x");
        let (id, dir, _) = no_aberto(&core, "Suba").unwrap();
        parar_a_rodada(&dir, 1, "Espero o servidor.");
        let digitado = pedido(&id);
        assert!(digitado.matches("[aviso do app]").count() == 1 && !digitado.contains("VEREDITO"), "{digitado}");
        assert!(no_aberto(&core, "Suba").is_some(), "o app espera o relato");
        parar_a_rodada(&dir, 2, "Subi.");
        let resultado = |lote: &str| {
            let result = delegate::result_file(&session, lote);
            assert!(espera(|| { volta(&core); result.is_file() }), "o lote anda");
            std::fs::read_to_string(result).unwrap()
        };
        let texto = resultado(&a);
        assert!(texto.contains(&format!("Suba o servidor\nSubi.{ENCERRADAS}agente_exit: 0\n")), "{texto}");

        relato_em(Duration::ZERO);
        let b = publicar_lote(&session, &["Compile"]);
        trabalhando(&core, &b);
        let (_, dir, _) = no_aberto(&core, "Compile").unwrap();
        parar_a_rodada(&dir, 1, "Compilando.");
        let texto = resultado(&b);
        assert!(texto.contains(&format!("Compile\nCompilando.{ENCERRADAS}agente_exit: 0\n")), "sem resposta, vale o que ele disse: {texto}");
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
        assert_eq!(core.close_project().unwrap_err(), "Feche o Coordenador antes de trocar de projeto.");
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

    fn set_agente_state(core: &Core, state: NodeState) {
        let mut inner = core.inner.lock().unwrap();
        inner.nodes.clear();
        let info = NoDoAgente { id: "agente-1".into(), batch: "lote".into(), index: 0, title: "t".into(), state, choice: None };
        inner.nodes.push(Node::novo(info, Tipo::default(), PathBuf::new(), ""));
    }

    #[test]
    fn git_que_muda_o_repositorio_espera_os_agentes_e_o_resto_nao() {
        const TRAVA: &str = "Há agentes trabalhando. Espere o lote terminar.";
        let (core, _root) = git_core("trava");
        for state in [NodeState::AwaitingChoice, NodeState::Queued, NodeState::Running] {
            set_agente_state(&core, state);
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
            set_agente_state(&core, state);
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
        core.term_write("agente-1", "x").unwrap();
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
        assert_eq!(core.term_cli("agente-1").unwrap(), None);
        assert!(espera(|| core.term_cli("shell-1").unwrap().is_none()), "o CLI saiu e o shell continuou como CLI");
        assert!(vivo(&core, "shell-1"), "o shell segue aberto depois do CLI");
        core.shutdown();
    }

    #[test]
    fn id_sem_prefixo_de_shell_e_recusado() {
        let (core, _root) = git_core("id-invalido");
        assert_eq!(core.start_shell_in("agente-1", 80, 24, None).unwrap_err(), "Id de shell inválido.");
        assert_eq!(core.start_shell_in(COORDENADOR, 80, 24, None).unwrap_err(), "Id de shell inválido.");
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
        core.inner.lock().unwrap().slots.insert("agente-1".into(), Slot::new(0));
        // Id que não é de shell, e id que não existe: nada acontece.
        core.close_shell("agente-1").unwrap();
        core.close_shell("shell-9").unwrap();
        assert!(core.inner.lock().unwrap().slots.contains_key("agente-1"), "close_shell não mexe em agente");
        core.close_shell("shell-1").unwrap();
        assert!(!core.inner.lock().unwrap().slots.contains_key("shell-1"), "o slot saiu");
        assert!(vivo(&core, "shell-2"), "o outro shell segue vivo");
        // Dá tempo para uma saída tardia do processo fechado chegar, se fosse emitir.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!eventos.lock().unwrap().iter().any(|(ev, _)| ev == "shell-exit"), "close_shell não emite shell-exit");
        core.shutdown();
    }

    #[test]
    fn teardown_do_coordenador_deixa_os_shells_e_o_shutdown_os_leva() {
        let (core, _root) = git_core("shell-teardown");
        core.start_shell_in("shell-1", 80, 24, None).unwrap();
        core.start_shell_in("shell-2", 80, 24, None).unwrap();
        {
            let mut inner = core.inner.lock().unwrap();
            inner.slots.insert(COORDENADOR.into(), Slot::new(99));
            inner.slots.insert("agente-1".into(), Slot::new(0));
        }
        // A saída do Coordenador (gen 99) passa por `on_exit`, que chama o teardown da sessão.
        core.on_exit(COORDENADOR, 99, Some(0));
        {
            let inner = core.inner.lock().unwrap();
            assert!(!inner.slots.contains_key(COORDENADOR) && !inner.slots.contains_key("agente-1"));
        }
        assert!(vivo(&core, "shell-1") && vivo(&core, "shell-2"), "os shells sobrevivem à saída do Coordenador");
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

    /// Publica um lote novo com estas tarefas.
    fn publicar_lote(session: &Path, tarefas: &[&str]) -> String {
        delegate::publish(session, &Manifesto::novo(&tarefas.iter().map(|t| t.to_string()).collect::<Vec<_>>())).unwrap()
    }

    /// Publica mais `tarefas` para o lote `nome`.
    fn publicar_em(session: &Path, nome: &str, tarefas: &[&str]) -> String {
        let tarefas = tarefas.iter().map(|t| t.to_string()).collect();
        delegate::publish(session, &Manifesto { tarefas, lote: Some(nome.into()), ..Manifesto::default() }).unwrap()
    }

    /// Gira o laço da sessão até os agentes do lote `id` abrirem, já rodando, e devolve a pasta em que ele trabalha.
    fn trabalhando(core: &Core, id: &str) -> PathBuf {
        let mut pasta = None;
        assert!(
            espera(|| {
                volta(core);
                let mut inner = core.inner.lock().unwrap();
                let projeto = PathBuf::from(inner.project.clone().unwrap_or_default());
                pasta = inner.batches.iter().find(|b| b.id == id && b.fase == Fase::Agentes).map(|b| b.copia.as_ref().map_or(projeto, |c| c.dir.clone()));
                if pasta.is_some() {
                    inner.nodes.iter_mut().filter(|n| n.info.batch == id).for_each(|n| n.info.state = NodeState::Running);
                }
                pasta.is_some()
            }),
            "o lote {id} abre"
        );
        pasta.unwrap()
    }

    #[test]
    fn lote_publicado_abre_um_agente_por_tarefa_do_manifesto() {
        let root = Tmp::new("orq-core", "lote-manifesto");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let dir = sessao(&core, &root.0);
        let id = publicar_lote(&dir, &["Tarefa A", "Tarefa B\nlinha 2", "Tarefa C"]);
        trabalhando(&core, &id);
        let inner = core.inner.lock().unwrap();
        let titles: Vec<&str> = inner.nodes.iter().map(|n| n.info.title.as_str()).collect();
        assert_eq!(titles, ["Tarefa A", "Tarefa B", "Tarefa C"], "o título é a primeira linha, na ordem do manifesto");
        assert!(inner.nodes[1].prompt.ends_with("Tarefa B\nlinha 2"), "a tarefa inteira vai ao agente");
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
            assert!(inner.nodes.is_empty(), "nenhum agente abre");
            assert!(inner.batches.is_empty(), "o lote já sai com a falha");
            assert!(inner.seen.contains(id), "o lote não é tentado de novo");
        }
        let result = delegate::result_file(&dir, id);
        assert!(espera(|| result.is_file()), "a falha é publicada");
        let text = std::fs::read_to_string(&result).unwrap();
        assert!(text.contains("nada foi executado") && text.ends_with("--- FIM ---\n"), "{text}");
        assert!(!text.contains("--- GIT ---") && !text.contains("--- AGENTE"), "{text}");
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
    fn lote_pedido_durante_a_operacao_do_git_espera_a_pasta_e_entra_uma_vez() {
        let (core, root) = git_core("lote");
        let session = sessao(&core, &root.0);
        let id = publicar_lote(&session, &["Tarefa X\n"]);
        core.inner.lock().unwrap().git_exclusive = true;
        volta(&core);
        std::thread::sleep(Duration::from_millis(500));
        volta(&core);
        {
            let inner = core.inner.lock().unwrap();
            assert!(inner.batches[0].copia.is_none() && !inner.esteira.pasta.join("L1").exists(), "com o git em curso, a pasta não é copiada");
            assert!(inner.nodes.iter().all(|n| n.info.state != NodeState::Running), "sem a cópia, ninguém trabalha");
        }
        assert_eq!(core.esteira().unwrap()[0].etapa, esteira::Etapa::Andando("preparando a cópia"));
        core.inner.lock().unwrap().git_exclusive = false;
        trabalhando(&core, &id);
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().nodes.len(), 1, "o lote não entra duas vezes");
    }

    /// O hook do CLI diz que o nó `n` terminou a rodada com `fala`.
    fn falar(n: &mut Node, fala: &str) {
        n.info.state = NodeState::Running;
        let proximo = n.visto.as_ref().map_or(1, |v| v.parse::<u32>().unwrap() + 1);
        write(&n.dir, &format!("hook/{proximo}.json"), json!({ "hook_event_name": "Stop", "last_assistant_message": fala }).to_string());
    }

    /// Conclui todos os agentes do lote `id` até o resultado sair e o lote deixar a esteira; devolve o resultado.
    fn fechar_lote(core: &Core, session: &Path, id: &str) -> String {
        let result = delegate::result_file(session, id);
        assert!(
            espera(|| {
                core.inner.lock().unwrap().nodes.iter_mut().filter(|n| n.info.batch == id && !n.info.state.is_final() && !n.parado).for_each(|n| falar(n, "feito"));
                volta(core);
                result.is_file() && core.inner.lock().unwrap().batches.iter().all(|b| b.id != id)
            }),
            "o lote {id} entrega"
        );
        std::fs::read_to_string(result).unwrap()
    }

    /// Dois lotes rodam ao mesmo tempo, cada um na cópia dele, que já traz o que ainda não tem commit. Os dois mexem no mesmo
    /// arquivo e os dois entram na pasta do projeto; cada resultado diz só o que é daquele lote, e as cópias somem.
    #[test]
    fn lotes_rodam_ao_mesmo_tempo_e_os_dois_entram_na_pasta() {
        let (core, root) = git_core("paralelo");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        write(&repo, "a.txt", "1\n2\n3\n4\n5\n");
        let a = publicar_lote(&session, &["Tarefa A"]);
        let na_copia = trabalhando(&core, &a);
        let b = publicar_lote(&session, &["Tarefa B", "Tarefa C"]);
        let copia_b = trabalhando(&core, &b);
        assert!(na_copia != copia_b && na_copia != repo);
        assert_eq!(std::fs::read_to_string(copia_b.join("a.txt")).unwrap(), "1\n2\n3\n4\n5\n", "a cópia traz o que não tem commit");
        assert!(core.git_idle(|_| Ok(())).is_err(), "com lotes rodando, trocar de branch espera");
        assert_eq!(core.git_pasta(|dir| git::stage(dir, &["a.txt".into()])), Ok(()), "mexer na pasta não espera");

        write(&na_copia, "a.txt", "A\n2\n3\n4\n5\n");
        write(&copia_b, "a.txt", "1\n2\n3\n4\nB\n");
        write(&copia_b, "b.txt", "do lote B");
        let texto_b = fechar_lote(&core, &session, &b);
        assert!(texto_b.contains("--- GIT ---\nalterados por este lote:\n M a.txt\n?? b.txt\n--- ENTREGA ---\nLote L2 entregue"), "{texto_b}");
        let texto_a = fechar_lote(&core, &session, &a);
        assert!(texto_a.contains("alterados por este lote:\n M a.txt\n--- ENTREGA ---\nLote L1 entregue"), "{texto_a}");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "A\n2\n3\n4\nB\n");
        assert_eq!(std::fs::read_to_string(repo.join("b.txt")).unwrap(), "do lote B");
        assert_eq!(git(&repo, &["log", "--format=%s"]).lines().count(), 1, "o app não faz commit sozinho");
        assert!(espera(|| !na_copia.exists() && !copia_b.exists()), "as cópias somem depois da entrega");
        assert!(core.git_idle(|_| Ok(())).is_ok());
    }

    /// Sem Git não há cópia: os lotes rodam um de cada vez, na própria pasta.
    #[test]
    fn sem_git_os_lotes_rodam_um_de_cada_vez_na_pasta() {
        let root = Tmp::new("orq-core", "sem-git");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        let pasta = root.0.join("solta");
        std::fs::create_dir_all(&pasta).unwrap();
        core.set_project(&pasta).unwrap();
        let session = sessao(&core, &root.0);
        let a = publicar_lote(&session, &["A"]);
        let b = publicar_lote(&session, &["B"]);
        assert_eq!(trabalhando(&core, &a), pasta);
        std::thread::sleep(Duration::from_millis(300));
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().batches.iter().find(|x| x.id == b).unwrap().fase, Fase::Esperando, "B espera");
        assert_eq!(core.git_pasta(|_| Ok(())).unwrap_err(), "Há agentes trabalhando. Espere o lote terminar.");
        let texto = fechar_lote(&core, &session, &a);
        assert!(!texto.contains("--- ENTREGA ---"), "{texto}");
        assert_eq!(trabalhando(&core, &b), pasta);
    }

    /// Gira o laço até `quem` (o começo do título) estar aberto e, com `parado`, à espera; devolve o id, a pasta e o prompt dele.
    fn ate_abrir(core: &Core, quem: &str, parado: bool) -> (String, PathBuf, Arc<str>) {
        let achado = || core.inner.lock().unwrap().nodes.iter().any(|n| n.info.title.starts_with(quem) && !n.info.state.is_final() && n.parado == parado);
        assert!(espera(|| { volta(core); achado() }), "{quem} (parado: {parado})");
        no_aberto(core, quem).unwrap()
    }

    /// Na mesma linha da pasta é conflito: o próprio agente, ainda aberto, recebe o pedido, resolve na cópia, e o lote entra. Nada
    /// chega à pasta antes disso, e a aba só fecha depois.
    #[test]
    fn conflito_e_resolvido_pelo_agente_que_fez_o_trabalho() {
        let (emit, eventos) = gravador();
        let (core, root) = git_core_with("conflito", emit);
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let a = publicar_lote(&session, &["Mude o a.txt"]);
        let copia = trabalhando(&core, &a);
        write(&copia, "a.txt", "do lote\n");
        write(&copia, "novo.txt", "do lote\n");
        write(&repo, "a.txt", "do usuário\n");
        let (id, ..) = no_aberto(&core, "Mude").unwrap();
        concluir(&core, "Mude", "mudei");
        assert!(espera(|| { volta(&core); core.inner.lock().unwrap().batches[0].fase == Fase::Conflito }));
        let (mesmo, _, pedido) = ate_abrir(&core, "Mude", false);
        assert_eq!(mesmo, id, "é o mesmo agente");
        assert!(pedido.contains("marcas de conflito do Git em: a.txt"), "{pedido}");
        let marcado = std::fs::read_to_string(copia.join("a.txt")).unwrap();
        assert!(marcado.contains("do usuário\n=======\ndo lote\n"), "{marcado}");
        assert!(!repo.join("novo.txt").exists() && !delegate::result_file(&session, &a).exists(), "nada do lote entra pela metade");

        write(&copia, "a.txt", "do usuário e do lote\n");
        let texto = fechar_lote(&core, &session, &a);
        assert!(texto.contains("Mude o a.txt\nmudei\n") && texto.contains("Lote L1 entregue") && texto.contains("o próprio agente resolveu"), "{texto}");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "do usuário e do lote\n");
        assert!(repo.join("novo.txt").exists());
        assert_eq!(eventos.lock().unwrap().iter().filter(|(nome, _)| nome == "node-added").count(), 1, "nenhum agente novo");
        assert!(no_aberto(&core, "Mude").is_none(), "a aba fecha com a entrega");
    }

    /// O conflito que o agente não resolve guarda o lote, com a pasta como estava; outra tarefa na mesma cópia o resolve.
    #[test]
    fn conflito_sem_solucao_guarda_o_lote() {
        let (core, root) = git_core("conflito-guarda");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let a = publicar_lote(&session, &["Mude o a.txt"]);
        let copia = trabalhando(&core, &a);
        write(&copia, "a.txt", "do lote\n");
        write(&repo, "a.txt", "do usuário\n");
        let texto = fechar_lote(&core, &session, &a);
        assert!(texto.contains("Lote L1 NÃO entregue: ele conflita com o que mudou na pasta do projeto em a.txt."), "{texto}");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "do usuário\n");

        let b = publicar_em(&session, "l1", &["Resolva"]);
        assert_eq!(trabalhando(&core, &b), copia, "continua na mesma cópia");
        assert_eq!(core.inner.lock().unwrap().nodes.iter().filter(|n| !n.info.state.is_final()).count(), 1, "a tarefa concluída não roda de novo");
        write(&copia, "a.txt", "os dois\n");
        let texto = fechar_lote(&core, &session, &b);
        assert!(texto.contains("Lote L1 entregue") && texto.contains("--- AGENTE 2/2 ---\nResolva\n"), "{texto}");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "os dois\n");
    }

    /// As tarefas para um lote que ainda trabalha entram nele; para um que já está fechando, viram outro lote.
    #[test]
    fn tarefas_entram_no_lote_que_trabalha_ou_abrem_outro_depois_dele() {
        let (core, root) = git_core("encaixe");
        let session = sessao(&core, &root.0);
        let a = publicar_lote(&session, &["A"]);
        let copia = trabalhando(&core, &a);
        let mais = publicar_em(&session, "L1", &["A2"]);
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().nodes.len(), 2, "a tarefa entrou no lote que trabalha");
        assert!(espera(|| delegate::result_file(&session, &mais).is_file()), "quem encaixou já recebe a resposta");
        let texto = std::fs::read_to_string(delegate::result_file(&session, &mais)).unwrap();
        assert!(texto.starts_with("1 tarefa(s) entraram no lote L1"), "{texto}");

        write(&copia, "x.txt", "x");
        concluir(&core, "A", "fiz A");
        // Com a pasta ocupada, a entrega espera.
        core.inner.lock().unwrap().git_exclusive = true;
        concluir(&core, "A2", "fiz A2");
        let depois = publicar_em(&session, "L1", &["B"]);
        volta(&core);
        assert_eq!(core.inner.lock().unwrap().batches.len(), 2, "outro lote, que espera o primeiro acabar");
        core.inner.lock().unwrap().git_exclusive = false;
        let texto = fechar_lote(&core, &session, &a);
        assert!(texto.contains("--- AGENTE 2/2 ---\nA2\nfiz A2\n"), "{texto}");
        let nova = trabalhando(&core, &depois);
        assert!(nova.join("x.txt").exists(), "ele parte do que o primeiro entregou");
        for (alvo, tarefas, motivo) in [("L9", &["x"][..], "não há lote L9"), ("L1", &[], "o lote L1 já terminou"), ("L2", &[], "ainda está na esteira")] {
            let id = publicar_em(&session, alvo, tarefas);
            volta(&core);
            assert!(espera(|| delegate::result_file(&session, &id).is_file()));
            let texto = std::fs::read_to_string(delegate::result_file(&session, &id)).unwrap();
            assert!(texto.starts_with("Nada foi executado: ") && texto.contains(motivo), "{texto}");
        }
    }

    fn parar(core: &Core, alvo: &str, descartar: bool) -> Result<String, String> {
        core.parar(&mut core.inner.lock().unwrap(), alvo, descartar)
    }

    /// Parar encerra o lote na hora, sem entregar, e guarda o trabalho na cópia; `delegar` com ele refaz só o que
    /// faltou, e descartar apaga a cópia.
    #[test]
    fn parar_encerra_o_lote_na_hora_e_guarda_o_trabalho() {
        let (core, root) = git_core("parar");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let a = publicar_lote(&session, &["Um", "Dois"]);
        let copia = trabalhando(&core, &a);
        write(&copia, "x.txt", "de Um");
        concluir(&core, "Um", "fiz Um");
        assert!(parar(&core, "l1", false).unwrap().starts_with("Lote L1 parado."));
        let result = delegate::result_file(&session, &a);
        assert!(espera(|| result.is_file()));
        let texto = std::fs::read_to_string(&result).unwrap();
        assert!(texto.contains("Dois\ninterrompido pelo Coordenador\nagente_exit: interrompido (FALHOU)\n"), "{texto}");
        assert!(texto.contains("Lote L1 NÃO entregue: parado pelo Coordenador."), "{texto}");
        assert!(!repo.join("x.txt").exists() && copia.join("x.txt").exists());

        let b = publicar_em(&session, "L1", &[]);
        assert_eq!(trabalhando(&core, &b), copia);
        {
            let inner = core.inner.lock().unwrap();
            assert_eq!(inner.nodes.iter().map(|n| n.info.title.as_str()).collect::<Vec<_>>(), ["Dois"], "só a que faltou roda");
            assert!(inner.nodes[0].prompt.contains("Outro agente já trabalhou nesta cópia"));
        }
        // Um agente parado sozinho: o lote acaba sem entrar.
        let exec = core.inner.lock().unwrap().nodes[0].info.id.clone();
        assert!(parar(&core, &exec, false).unwrap().contains("parado. O lote L1 segue"));
        let result = delegate::result_file(&session, &b);
        assert!(espera(|| result.is_file()));
        assert!(std::fs::read_to_string(&result).unwrap().contains("NÃO entregue: 1 de 2 tarefas não terminaram."));

        assert!(parar(&core, "L1", false).unwrap_err().contains("já está parado e guardado"));
        parar(&core, "L1", true).unwrap();
        assert!(espera(|| !copia.exists()), "descartar apaga a cópia");
        assert!(parar(&core, "L1", false).unwrap_err().contains("Não há lote nem agente L1"));
    }

    /// `entregar` leva para a pasta o que há na cópia de um lote que não terminou.
    #[test]
    fn entregar_leva_o_lote_guardado_como_esta() {
        let (core, root) = git_core("entregar");
        let session = sessao(&core, &root.0);
        let a = publicar_lote(&session, &["A"]);
        write(&trabalhando(&core, &a), "x.txt", "x");
        parar(&core, "L1", false).unwrap();
        assert!(espera(|| delegate::result_file(&session, &a).is_file()));
        let b = delegate::publish(&session, &Manifesto { lote: Some("L1".into()), entregar: true, ..Manifesto::default() }).unwrap();
        let texto = fechar_lote(&core, &session, &b);
        assert!(texto.contains("Lote L1 entregue") && texto.contains("interrompido pelo Coordenador"), "{texto}");
        assert!(core.repo().unwrap().join("x.txt").exists());
    }

    /// A sessão que fecha com lotes na esteira os guarda, e outro app que abre o mesmo projeto continua de onde pararam.
    #[test]
    fn a_esteira_sobrevive_ao_app_e_continua_de_onde_parou() {
        let (core, root) = git_core("sobrevive");
        let session = sessao(&core, &root.0);
        let a = delegate::publish(&session, &Manifesto { titulo: Some("Cadastro".into()), ..Manifesto::novo(&["Um".into(), "Dois".into()]) }).unwrap();
        let copia = trabalhando(&core, &a);
        write(&copia, "x.txt", "de Um");
        concluir(&core, "Um", "fiz Um");
        core.shutdown();
        let repo = PathBuf::from(core.inner.lock().unwrap().project.clone().unwrap());
        // Um resto de cópia que lote nenhum usa sai na abertura.
        let sobra = copia.with_file_name("L9");
        std::fs::create_dir_all(&sobra).unwrap();

        let outro = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        outro.set_project(&repo).unwrap();
        let lote = outro.esteira().unwrap().remove(0);
        assert_eq!((lote.nome.as_str(), lote.titulo.as_str(), lote.tarefas, lote.feitas), ("L1", "Cadastro", 2, 1));
        assert_eq!(lote.etapa, esteira::Etapa::Guardado("a sessão fechou com ele em andamento".into()));
        assert!(espera(|| !sobra.exists()) && copia.exists());

        std::fs::remove_dir_all(&session).ok();
        let session = sessao(&outro, &root.0);
        let b = publicar_em(&session, "L1", &[]);
        assert_eq!(trabalhando(&outro, &b), copia);
        let texto = fechar_lote(&outro, &session, &b);
        assert!(texto.contains("Um\nfiz Um\n") && texto.contains("Lote L1 entregue"), "{texto}");
        assert!(repo.join("x.txt").exists());
        let c = publicar_lote(&session, &["C"]);
        trabalhando(&outro, &c);
        let nomes: Vec<_> = outro.esteira().unwrap().into_iter().map(|l| (l.nome, l.titulo)).collect();
        // O nome não se repete, e o título segue com o lote até o fim; sem ele, vale a primeira linha da tarefa.
        assert_eq!(nomes, [("L2".to_string(), "C".to_string()), ("L1".into(), "Cadastro".into())]);
    }

    /// O lote que espera a vez já mostra os agentes dele na fila, com o assunto, sem pedir vaga; parado antes de começar, eles
    /// saem.
    #[test]
    fn lote_que_espera_mostra_os_agentes_na_fila() {
        let (core, root) = git_core("na-fila");
        let session = sessao(&core, &root.0);
        let lote = |titulo: &str, tarefas: &[&str]| {
            let tarefas: Vec<String> = tarefas.iter().map(|t| t.to_string()).collect();
            delegate::publish(&session, &Manifesto { titulo: Some(titulo.into()), ..Manifesto::novo(&tarefas) }).unwrap()
        };
        let a = lote("Botas", &["Projeto X. Arrume as botas"]);
        trabalhando(&core, &a);
        // Sem ninguém rodando no primeiro, o segundo espera; com duas tarefas, cada agente tem o nome da dele.
        core.inner.lock().unwrap().nodes[0].info.state = NodeState::Queued;
        let b = lote("Runas", &["Um", "Dois"]);
        volta(&core);
        let nos = || core.inner.lock().unwrap().nodes.iter().filter(|n| !n.info.state.is_final()).map(|n| n.info.title.clone()).collect::<Vec<_>>();
        assert_eq!(nos(), ["Botas", "Um", "Dois"]);
        assert!(core.inner.lock().unwrap().batches.iter().any(|l| l.id == b && l.fase == Fase::Esperando));
        let l2 = core.esteira().unwrap().into_iter().find(|l| l.nome == "L2").unwrap();
        assert!(l2.etapa == esteira::Etapa::NaFila && l2.agentes.is_empty(), "para o Coordenador, o que espera é o lote: {l2:?}");
        parar(&core, "L2", false).unwrap();
        assert_eq!(nos().len(), 1, "os do lote parado saem da fila");
    }

    /// O agente que passa do prazo sem escrever nada na tela vira um aviso, com a tela dele, uma vez só; o lote segue.
    #[test]
    fn agente_mudo_vira_um_aviso_com_a_tela_dele() {
        let (core, root) = git_core("mudo");
        let session = sessao(&core, &root.0);
        let a = publicar_lote(&session, &["Tarefa"]);
        trabalhando(&core, &a);
        {
            let mut inner = core.inner.lock().unwrap();
            inner.prazos.silencio = Duration::from_millis(100);
            let id = inner.nodes[0].info.id.clone();
            let mut buffer = inner.slots[&id].buffer.lock().unwrap();
            (buffer.data, buffer.ultima) = (b"Continuar? [Enter]".to_vec(), Some(Instant::now()));
        }
        std::thread::sleep(Duration::from_millis(200));
        let avisos = || names(&session.join("results")).into_iter().filter(|n| n.contains(".aviso") && n.ends_with(".txt")).collect::<Vec<_>>();
        assert!(espera(|| { volta(&core); !avisos().is_empty() }));
        volta(&core);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(avisos().len(), 1);
        let texto = std::fs::read_to_string(session.join("results").join(&avisos()[0])).unwrap();
        assert!(texto.starts_with("O lote L1 segue em andamento, mas o agente agente-") && texto.contains("\n\nContinuar? [Enter]\n\n"), "{texto}");
        let inner = core.inner.lock().unwrap();
        let esteira = core.texto_da_esteira(&inner);
        assert!(esteira.starts_with("EM ANDAMENTO\n- L1: Tarefa: trabalhando há ") && esteira.contains("PARECE TRAVADO"), "{esteira}");
    }

    #[test]
    fn o_app_so_digita_no_coordenador_sem_rascunho() {
        for (data, esperado) in [
            ("o", Some(true)), ("oi, tudo bem", Some(true)), ("\x1b[200~colado\x1b[201~", Some(true)), ("\r", Some(false)), ("sim\r", Some(false)),
            ("\x03", Some(false)), ("\x1b[A", None), ("\x1b[<0;10;5M", None), ("\x1b[I", None), ("\x7f", None),
        ] {
            assert_eq!(deixa_rascunho(data), esperado, "{data:?}");
        }
        assert_eq!(["enter", "Esc", "cima", "Enter o texto"].map(tecla), ["\r", "\x1b", "\x1b[A", "Enter o texto"]);
    }

    /// Com a máquina ocupada o CLI demora a mostrar o que se digitou, e o Enter que chega antes vira parte do texto: o Codex de
    /// verdade ficou com o pedido na caixa, sem enviar. O mesmo texto já na tela, de uma vez anterior, não conta.
    #[test]
    fn o_enter_espera_o_texto_aparecer() {
        let buffer = pty::Shared::default();
        let mostrar = |b: &pty::Shared, texto: &str| b.lock().unwrap().data.extend_from_slice(texto.as_bytes());
        let pedido = "Resolva cada uma e não faça commit.";
        mostrar(&buffer, "> Resolva cada uma e não\r\n  faça commit.\r\n");
        let (b, inicio) = (buffer.clone(), Instant::now());
        let apareceu = na_tela_depois(&buffer, (30, 24), pedido, Duration::from_secs(10), || {
            std::thread::spawn(move || {
                mostrar(&b, "> Resolva cada uma");
                std::thread::sleep(ECO);
                mostrar(&b, " e não\r\n  faça commit.");
            });
        });
        assert!(apareceu && inicio.elapsed() >= ECO, "{:?}", inicio.elapsed());
        assert!(!na_tela_depois(&buffer, (30, 24), pedido, Duration::from_millis(300), || ()), "sem aparecer, desiste no prazo");
    }

    /// O nó ainda aberto cujo título começa por `titulo`: o id, a pasta e o prompt.
    fn no_aberto(core: &Core, titulo: &str) -> Option<(String, PathBuf, Arc<str>)> {
        let inner = core.inner.lock().unwrap();
        inner.nodes.iter().find(|n| n.info.title.starts_with(titulo) && !n.info.state.is_final()).map(|n| (n.info.id.clone(), n.dir.clone(), n.prompt.clone()))
    }

    /// O nó aberto de título `titulo` termina a rodada com `mensagem`, como o hook do CLI diria.
    fn concluir(core: &Core, titulo: &str, mensagem: &str) {
        let (id, ..) = ate_abrir(core, titulo, false);
        falar(core.inner.lock().unwrap().nodes.iter_mut().find(|n| n.info.id == id).unwrap(), mensagem);
        volta(core);
    }

    /// A lista do projeto como a tela Saúde a mostraria, e a cópia dos itens com estes nomes.
    fn copiar_da_saude(core: &Core, nomes: &[&str]) {
        use crate::ide::saude::{Analisador, Partida};
        let r = Analisador::novo(core.repo().unwrap()).analisar(|_, _| {}).unwrap();
        let copiados: Vec<_> = r.itens.iter().filter(|i| nomes.contains(&i.nome.as_str())).cloned().collect();
        assert_eq!(copiados.len(), nomes.len(), "{:?}", r.itens);
        core.registrar_saude(Partida { copiados, todos: r.itens, verificadas: Vec::new(), decisoes: r.decisoes }).unwrap();
    }

    /// Com algo copiado da lista, o resultado do lote diz o que saiu dela; sem cópia, ou com o projeto fechado, não há seção.
    #[test]
    fn lote_diz_o_que_saiu_da_lista_da_saude() {
        let (core, root) = git_core("saude");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let densa = |nome: &str| format!("func {nome}(x int) int {{\n{}\treturn x\n}}\n", "\tif x > 1 {\n\t\tx--\n\t}\n".repeat(20));
        let repetida = "func Soma(a, b, c, d int) int {\n\treturn a + b + c + d + 1 + 2 + 3\n}\n";
        write(&repo, "app/a.go", format!("package app\n{}{repetida}", densa("Densa")));
        write(&repo, "x/x.go", format!("package x\n{repetida}"));
        commit_all(&repo, "go");

        let a = publicar_lote(&session, &["Sem registro"]);
        write(&trabalhando(&core, &a), "a.txt", "do agente");
        let texto = fechar_lote(&core, &session, &a);
        assert!(!texto.contains("SAÚDE"), "{texto}");

        copiar_da_saude(&core, &["Densa", "Soma"]);
        assert_eq!(core.secao_saude(), "--- SAÚDE ---\nResolvidos: 0 de 2\nAinda na lista:\n  JUNTAR       Soma ×2 · app/a.go:65, x/x.go:2\n  \
            SIMPLIFICAR  Densa · app/a.go:2 · complexidade 21, meta abaixo de 15\nDecisões do projeto: 20 → 20\n");

        let b = publicar_lote(&session, &["Mexa"]);
        let copia = trabalhando(&core, &b);
        // A cópia sai, a densa fica e nasce outra.
        write(&copia, "x/x.go", "package x\n");
        write(&copia, "nova/n.go", format!("package nova\n{}", densa("Nova").replace("x--", "x++")));
        let secao = "--- SAÚDE ---\nResolvidos: 1 de 2\nAinda na lista:\n  SIMPLIFICAR  Densa · app/a.go:2 · complexidade 21, meta abaixo de 15\n\
            Apareceram desde a cópia:\n  SIMPLIFICAR  Nova · nova/n.go:2 · complexidade 21, meta abaixo de 15\nDecisões do projeto: 20 → 40\n";
        let texto = fechar_lote(&core, &session, &b);
        assert!(texto.ends_with(&format!("{secao}--- FIM ---\n")), "{texto}");

        // O registro é do projeto: atravessa a sessão do Coordenador e some quando ele fecha.
        core.inner.lock().unwrap().session = None;
        assert!(core.secao_saude().starts_with("--- SAÚDE ---\n"));
        core.close_project().unwrap();
        core.set_project(&repo).unwrap();
        assert_eq!(core.secao_saude(), "");
    }

    /// Uma sessão num repositório em que o `a.txt` já estava alterado antes dela, com estes comandos de suíte.
    fn para_commit(tag: &str, suite: fn(&Path) -> Vec<String>) -> (Core, Tmp, PathBuf, PathBuf) {
        let (core, root) = git_core(tag);
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        write(&repo, "a.txt", "pendente antes da sessão");
        let foto = Arc::new(foto::fotografar(&repo, core.git_prazo));
        let mut inner = core.inner.lock().unwrap();
        (inner.foto_sessao, inner.detectar) = (foto, suite);
        drop(inner);
        (core, root, session, repo)
    }

    fn pedir_commit(session: &Path, mensagem: &str, sem_revisao: bool) -> String {
        let commit = Some(delegate::Commit { mensagem: mensagem.into(), sem_revisao });
        delegate::publish(session, &Manifesto { commit, ..Manifesto::default() }).unwrap()
    }

    /// Gira o laço até sair o resultado do commit `id`.
    fn resultado_do_commit(core: &Core, session: &Path, id: &str) -> String {
        let result = delegate::result_file(session, id);
        assert!(espera(|| { volta(core); result.is_file() }), "o commit {id} responde");
        std::fs::read_to_string(result).unwrap()
    }

    fn ultimo_commit(repo: &Path) -> String {
        git(repo, &["log", "-1", "--format=%s"]).trim().to_string()
    }

    /// O commit abre um revisor só, com tudo o que vai entrar e as tarefas que o originaram, e leva só o que é desta sessão. O lote
    /// que termina no meio da revisão espera por ela para entrar na pasta, e a vaga de quem espera é do revisor.
    #[test]
    fn commit_tem_um_revisor_para_tudo_e_os_lotes_esperam_por_ele() {
        let (core, _root, session, repo) = para_commit("commit", |_| vec!["echo ok".into()]);
        for (tarefa, arquivo) in [("Crie o um.txt\ncom detalhes", "um.txt"), ("Crie o dois.txt", "dois.txt")] {
            let lote = publicar_lote(&session, &[tarefa]);
            write(&trabalhando(&core, &lote), arquivo, "x");
            fechar_lote(&core, &session, &lote);
        }
        let longo = publicar_lote(&session, &["Longo"]);
        write(&trabalhando(&core, &longo), "longo.txt", "x");

        let id = pedir_commit(&session, "Adiciona os dois", false);
        let (_, _, prompt) = ate_abrir(&core, "Revisão: Adiciona os dois", false);
        assert!(prompt.contains("\ndois.txt\num.txt\n") && !prompt.contains("a.txt"), "{prompt}");
        assert!(prompt.contains("Crie o um.txt\ncom detalhes\n---\nCrie o dois.txt") && prompt.contains("O app roda a suíte"), "{prompt}");
        assert!(core.texto_da_esteira(&core.inner.lock().unwrap()).starts_with("EM ANDAMENTO\n- commit: Adiciona os dois: em revisão há "));

        concluir(&core, "Longo", "feito");
        std::thread::sleep(Duration::from_millis(500));
        assert!(!repo.join("longo.txt").exists(), "o que o revisor lê não muda debaixo dele");
        concluir(&core, "Revisão: ", "Li tudo.\nVEREDITO: OK");
        let texto = resultado_do_commit(&core, &session, &id);
        assert!(texto.starts_with("Commit ") && texto.contains("com 2 arquivo(s):\n?? dois.txt\n?? um.txt\n"), "{texto}");
        assert!(texto.contains("Revisado: nenhum problema.\n--- VALIDAÇÃO ---\nok echo ok (") && texto.ends_with("--- FIM ---\n"), "{texto}");
        assert_eq!(ultimo_commit(&repo), "Adiciona os dois");
        assert!(fechar_lote(&core, &session, &longo).contains("Lote L3 entregue"));
        assert_eq!(git(&repo, &["status", "--porcelain"]), " M a.txt\n?? longo.txt\n", "o pendente de antes fica");
        assert!(core.inner.lock().unwrap().nodes.iter().all(|n| n.info.state.is_final()), "ninguém fica aberto");
    }

    /// O que o revisor aponta e a suíte que falha vão juntos para um agente, a suíte que falhou roda de novo e o mesmo revisor relê
    /// só o que mudou. Aprovado, o commit sai com o que foi consertado dito.
    #[test]
    fn commit_com_problema_e_consertado_e_relido() {
        let (core, _root, session, repo) = para_commit("conserto", |_| vec!["echo ok".into(), "type ok.txt".into()]);
        write(&repo, "novo.txt", "errado");
        let id = pedir_commit(&session, "Novo", false);
        concluir(&core, "Revisão: ", "novo.txt:1 está errado\nVEREDITO: PROBLEMAS");
        let (revisor, ..) = no_aberto(&core, "Revisão: ").unwrap();
        let (_, _, prompt) = ate_abrir(&core, "Correção: Novo", false);
        assert!(prompt.contains("--- REVISÃO ---\nnovo.txt:1 está errado") && prompt.contains("FALHOU type ok.txt"), "{prompt}");
        write(&repo, "novo.txt", "certo");
        write(&repo, "ok.txt", "x");
        concluir(&core, "Correção: ", "Consertei os dois.");
        let (mesmo, _, pedido) = ate_abrir(&core, "Revisão: ", false);
        assert!(mesmo == revisor && pedido.contains("Desde a sua revisão mudou: novo.txt, ok.txt."), "{pedido}");
        assert!(no_aberto(&core, "Correção: ").is_none(), "quem consertou já fechou");
        concluir(&core, "Revisão: ", "VEREDITO: OK");
        let texto = resultado_do_commit(&core, &session, &id);
        assert!(texto.contains("com 2 arquivo(s)") && texto.contains("consertado antes de entrar") && texto.contains("Consertei os dois."), "{texto}");
        assert_eq!(git(&repo, &["show", "HEAD:novo.txt"]), "certo");
    }

    /// Se continua errado, se o conserto não mexe em nada ou se a suíte segue falhando, o commit não sai e o resultado diz por quê.
    #[test]
    fn commit_que_continua_errado_nao_sai() {
        let (core, _root, session, repo) = para_commit("sem-conserto", |_| Vec::new());
        write(&repo, "novo.txt", "1");
        let recusado = |id: &str, motivo: &str| {
            let texto = resultado_do_commit(&core, &session, id);
            assert!(texto.starts_with(&format!("O commit NÃO foi feito: {motivo}")), "{texto}");
            assert_eq!(ultimo_commit(&repo), "a");
        };
        let id = pedir_commit(&session, "Novo", false);
        concluir(&core, "Revisão: ", "VEREDITO: PROBLEMAS");
        ate_abrir(&core, "Correção: ", false);
        write(&repo, "novo.txt", "2");
        concluir(&core, "Correção: ", "tentei");
        concluir(&core, "Revisão: ", "ainda quebra\nVEREDITO: PROBLEMAS");
        recusado(&id, "o problema continua depois do conserto.\n--- REVISÃO ---\nainda quebra");

        let id = pedir_commit(&session, "Novo", false);
        concluir(&core, "Revisão: ", "VEREDITO: PROBLEMAS");
        concluir(&core, "Correção: ", "PREEXISTENTE: já era assim");
        recusado(&id, "o agente não alterou nada.\n");

        core.inner.lock().unwrap().detectar = |_| vec!["exit 1".into()];
        let id = pedir_commit(&session, "Novo", false);
        concluir(&core, "Revisão: ", "VEREDITO: OK");
        concluir(&core, "Correção: ", "TESTE DESATUALIZADO: x");
        recusado(&id, "a suíte continua falhando depois do conserto.\n");

        core.inner.lock().unwrap().detectar = |_| Vec::new();
        let id = pedir_commit(&session, "Novo", false);
        ate_abrir(&core, "Revisão: ", false);
        let outro = pedir_commit(&session, "Outro", false);
        assert!(resultado_do_commit(&core, &session, &outro).contains("já há um commit em revisão"));
        assert!(parar(&core, "commit", false).is_ok());
        recusado(&id, "parado pelo Coordenador.");
        assert!(parar(&core, "commit", false).unwrap_err().contains("Não há commit"));
    }

    /// Parar o commit mata a suíte que roda junto, também durante o conserto, e o resultado diz quem parou. Quem só espera o fim do
    /// commit não aceita teclas: acordado, ele mexeria no que o app está levando.
    #[test]
    fn parar_o_commit_para_a_suite_junto() {
        let (core, _root, session, repo) = para_commit("parar-suite", |_| vec!["ping -n 60 127.0.0.1".into()]);
        write(&repo, "novo.txt", "1");
        let parado = |id: &str| {
            let inicio = Instant::now();
            parar(&core, "commit", false).unwrap();
            let texto = resultado_do_commit(&core, &session, id);
            assert!(texto.starts_with("O commit NÃO foi feito: parado pelo Coordenador."), "{texto}");
            assert!(inicio.elapsed() < Duration::from_secs(15), "{:?}", inicio.elapsed());
        };
        let id = pedir_commit(&session, "Novo", false);
        concluir(&core, "Revisão: ", "VEREDITO: OK");
        let (revisor, ..) = ate_abrir(&core, "Revisão: ", true);
        assert!(core.tela_do_agente(&revisor, &["mais uma coisa".into(), "enter".into()]).unwrap_err().contains("nada foi digitado"));
        parado(&id);

        core.inner.lock().unwrap().detectar = |_| Vec::new();
        let id = pedir_commit(&session, "Novo", false);
        concluir(&core, "Revisão: ", "VEREDITO: PROBLEMAS");
        ate_abrir(&core, "Correção: ", false);
        parado(&id);
        assert_eq!(ultimo_commit(&repo), "a");
    }

    /// O que muda na pasta enquanto o revisor lê, sem ninguém ter sido chamado a consertar, é relido e dito no resultado.
    #[test]
    fn mudanca_durante_a_revisao_e_relida_e_dita() {
        let (core, _root, session, repo) = para_commit("no-meio", |_| Vec::new());
        write(&repo, "novo.txt", "1");
        let id = pedir_commit(&session, "Novo", false);
        ate_abrir(&core, "Revisão: ", false);
        write(&repo, "novo.txt", "2");
        concluir(&core, "Revisão: ", "VEREDITO: OK");
        ate_abrir(&core, "Revisão: ", false);
        concluir(&core, "Revisão: ", "VEREDITO: OK");
        let texto = resultado_do_commit(&core, &session, &id);
        assert!(texto.contains("Revisado: nenhum problema.\nMudou durante a revisão, e o revisor releu: novo.txt\n"), "{texto}");
    }

    /// O arquivo que o lote apagou e a pasta mudou não tem marcas: o agente é avisado uma vez, e vale o que ele deixar na cópia.
    #[test]
    fn conflito_sem_marcas_tambem_vai_ao_agente() {
        let (core, root) = git_core("conflito-sem-marcas");
        let session = sessao(&core, &root.0);
        let repo = core.repo().unwrap();
        let a = publicar_lote(&session, &["Apague o a.txt"]);
        let copia = trabalhando(&core, &a);
        std::fs::remove_file(copia.join("a.txt")).unwrap();
        write(&repo, "a.txt", "do usuário\n");
        concluir(&core, "Apague", "apaguei");
        let (_, _, pedido) = ate_abrir(&core, "Apague", false);
        assert!(pedido.contains("Sem marcas") && pedido.contains(":a.txt."), "{pedido}");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "do usuário\n");
        std::fs::remove_file(copia.join("a.txt")).unwrap();
        let texto = fechar_lote(&core, &session, &a);
        assert!(texto.contains("Lote L1 entregue") && !repo.join("a.txt").exists(), "{texto}");
    }

    /// Documentação e o "sem revisão" do usuário saem direto, sem abrir agente nenhum.
    #[test]
    fn commit_so_de_texto_ou_sem_revisao_sai_direto() {
        let (core, _root, session, repo) = para_commit("direto", |_| panic!("não roda a suíte"));
        write(&repo, "LEIA.md", "x");
        let texto = resultado_do_commit(&core, &session, &pedir_commit(&session, "Documenta", false));
        assert!(texto.starts_with("Commit ") && texto.contains("?? LEIA.md"), "{texto}");
        write(&repo, "b.rs", "x");
        let texto = resultado_do_commit(&core, &session, &pedir_commit(&session, "Direto", true));
        assert!(texto.starts_with("Commit ") && ultimo_commit(&repo) == "Direto", "{texto}");
        let texto = resultado_do_commit(&core, &session, &pedir_commit(&session, "De novo", false));
        assert!(texto.starts_with("Nada desta sessão para commitar."), "{texto}");
        assert!(core.inner.lock().unwrap().nodes.is_empty());
    }

    /// Um agente rodando no lote `test` (dois no lote, para o lote não fechar), com a pasta em `dir` e o slot da
    /// geração 5.
    fn rodando(core: &Core, dir: &Path) {
        let mut inner = core.inner.lock().unwrap();
        inner.nodes.push(Node { dir: dir.to_path_buf(), ..test_node(1, NodeState::Running) });
        inner.slots.insert("agente-1".into(), Slot::new(5));
        let mut batch = Batch::new("test".into(), "L1".into(), Tipo::default(), vec!["a".into(), "b".into()]);
        batch.fase = Fase::Agentes;
        inner.batches.push(batch);
    }

    fn estado(core: &Core) -> (NodeState, Option<Outcome>) {
        let inner = core.inner.lock().unwrap();
        let state = inner.nodes.first().map_or(NodeState::Done, |n| n.info.state);
        (state, inner.batches[0].outcomes[1].clone())
    }

    /// Põe a saída do processo do agente `agente-1` há mais de `EXIT_GRACE`, como se o tempo tivesse passado.
    fn saiu_ha_tempo(core: &Core) {
        let mut inner = core.inner.lock().unwrap();
        let exited = inner.nodes[0].exited.as_mut().expect("o processo saiu");
        exited.1 = Instant::now().checked_sub(EXIT_GRACE).expect("relógio com mais de 1 s");
    }

    /// A saída do processo só é registrada; o `pump` decide: sem sinal, dentro da tolerância o agente segue
    /// rodando, e passada ela falha com o código.
    #[test]
    fn saida_sem_sinal_falha_na_volta_do_pump() {
        let root = Tmp::new("orq-core", "saida-sem-sinal");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        sessao(&core, &root.0);
        rodando(&core, &root.0.join("agente-1"));
        core.on_exit("agente-1", 5, Some(3));
        assert_eq!(estado(&core).0, NodeState::Running, "on_exit não decide o fim");
        volta(&core);
        assert!(matches!(estado(&core), (NodeState::Running, None)), "dentro da tolerância, o sinal ainda pode chegar");
        saiu_ha_tempo(&core);
        volta(&core);
        let outcome = estado(&core).1.expect("o resultado está no lote");
        assert_eq!((outcome.exit.as_str(), outcome.ok), ("3", false));
        assert_eq!(outcome.text, "O agente terminou sem sinal de fim de rodada (código de saída 3).");
        assert!(core.inner.lock().unwrap().nodes.is_empty(), "o nó final sai da lista");
    }

    /// O sinal de fim que chegou junto com a saída do processo vale: o agente terminou.
    #[test]
    fn saida_com_sinal_conclui_na_volta_do_pump() {
        let root = Tmp::new("orq-core", "saida-com-sinal");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        sessao(&core, &root.0);
        let dir = root.0.join("agente-1");
        rodando(&core, &dir);
        write(&dir, "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"FEITO"}"#);
        core.on_exit("agente-1", 5, Some(0));
        volta(&core);
        let outcome = estado(&core).1.expect("o resultado está no lote");
        assert_eq!((outcome.text.as_str(), outcome.ok), ("FEITO", true));
    }

    /// O hook do Codex dispara sem esperar: o sinal completo que chega logo depois da saída do processo, dentro da
    /// tolerância, conclui o agente.
    #[test]
    fn sinal_que_chega_logo_depois_da_saida_conclui() {
        let root = Tmp::new("orq-core", "sinal-depois");
        let core = core_vazio(&root.0, Arc::new(|_: &str, _: Value| {}));
        sessao(&core, &root.0);
        let dir = root.0.join("agente-1");
        rodando(&core, &dir);
        core.on_exit("agente-1", 5, Some(0));
        volta(&core);
        assert!(matches!(estado(&core), (NodeState::Running, None)), "sem sinal ainda, o agente segue rodando");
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

    /// Um lote `id` de uma tarefa, com o agente `agente-<n>` rodando nela na pasta `dir`.
    fn lote_rodando(core: &Core, id: &str, n: usize, dir: PathBuf) {
        let mut inner = core.inner.lock().unwrap();
        let mut batch = Batch::new(id.into(), "L1".into(), Tipo::default(), vec!["t".into()]);
        batch.fase = Fase::Agentes;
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
        lote_rodando(&core, "A", 1, root.0.join("agente-1"));
        write(&root.0.join("agente-1"), "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"A"}"#);
        let started = Instant::now();
        volta(&core);
        volta(&core);
        assert!(started.elapsed() < Duration::from_secs(1), "a volta esperou o Git: {:?}", started.elapsed());
        let asked = Instant::now();
        core.has_running().unwrap();
        assert!(asked.elapsed() < Duration::from_millis(200), "o lock ficou preso no Git");
        {
            let inner = core.inner.lock().unwrap();
            assert!(inner.nodes.is_empty(), "o agente de A concluiu");
            assert!(inner.batches.iter().any(|b| b.id == "A" && b.fase == Fase::Entregando), "A espera o Git");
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
        lote_rodando(&core, "A", 1, root.0.join("agente-1"));
        write(&root.0.join("agente-1"), "hook/1.json", r#"{"hook_event_name":"Stop","last_assistant_message":"A"}"#);
        let started = Instant::now();
        volta(&core);
        let text = fechar_lote(&core, &session, "A");
        assert!(started.elapsed() >= prazo, "saiu em {:?}", started.elapsed());
        std::fs::write(&gate, "").unwrap();
        assert!(text.contains("agente_exit: 0\n--- GIT ---\n(o Git não respondeu a tempo)\n"), "{text}");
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
