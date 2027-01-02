//! A esteira de um projeto: os lotes em andamento, os que esperam, os guardados (que não entraram na pasta do projeto, com a
//! cópia deles) e os últimos que terminaram. Os guardados e os terminados ficam num arquivo ao lado das cópias e sobrevivem ao
//! app: o que estava rodando quando ele fechou volta como guardado, e o Coordenador continua dali.
//!
//! O que o Coordenador e a tela mostram sai daqui (`Core::esteira`), sem passar por CLI nenhum.
use super::lote::{interrompido, titulo_das_tarefas, Batch, Fase};
use super::*;
use crate::agents::delegate::Manifesto;
use crate::core::copia::{self, Copia};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

/// Quantos lotes terminados a esteira lembra.
const TERMINADOS: usize = 50;
/// Quantos deles o Coordenador recebe em `esteira`: a lista inteira só gastaria o contexto dele.
const TERMINADOS_NO_TEXTO: usize = 10;

/// Como terminou um lote que não ficou guardado.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Situacao {
    Entregue,
    SemMudancas,
    /// Parado numa pasta sem Git: não há cópia, o que ele fez está na pasta.
    Parado,
    Descartado,
}

/// Um lote que não entrou na pasta do projeto e pode continuar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Guardado {
    pub nome: String,
    /// Vazio no que a versão 0.8.0 gravou.
    #[serde(default)]
    titulo: String,
    #[serde(default)]
    pub tipo: Tipo,
    pub tasks: Vec<String>,
    pub outcomes: Vec<Option<Outcome>>,
    /// `None` quando ele não chegou a começar.
    pub copia: Option<Copia>,
    pub motivo: String,
    /// Em segundos Unix.
    quando: u64,
}

impl Guardado {
    fn de(b: &Batch, motivo: String) -> Guardado {
        Guardado { nome: b.nome.clone(), titulo: b.titulo.clone(), tipo: b.tipo, tasks: b.tasks.to_vec(), outcomes: b.outcomes.clone(), copia: b.copia.clone(), motivo, quando: agora() }
    }

    fn titulo(&self) -> String {
        if self.titulo.is_empty() { titulo_das_tarefas(&self.tasks) } else { self.titulo.clone() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Terminado {
    nome: String,
    titulo: String,
    tarefas: usize,
    situacao: Situacao,
    quando: u64,
}

/// O arquivo da esteira.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Arquivo {
    /// O número do próximo lote: um nome não se repete no projeto.
    proximo: u64,
    guardados: Vec<Guardado>,
    terminados: Vec<Terminado>,
}

#[derive(Default)]
pub(super) struct Esteira {
    /// Onde ficam o arquivo e as cópias deste projeto.
    pub pasta: PathBuf,
    arquivo: Arquivo,
    /// Algo mudou desde a última gravação.
    pub mudou: bool,
    versao: u64,
    /// A versão que está no disco. O lock ordena as gravações, que são feitas fora do lock do `Core`.
    gravada: Arc<Mutex<u64>>,
}

/// O conteúdo da esteira a gravar, já fora do lock do `Core`.
pub(super) struct Retrato {
    pasta: PathBuf,
    bytes: Vec<u8>,
    versao: u64,
    gravada: Arc<Mutex<u64>>,
}

impl Retrato {
    pub(super) fn gravar(self) -> Result<(), String> {
        let mut gravada = self.gravada.lock().unwrap_or_else(|e| e.into_inner());
        // Sem projeto não há onde gravar.
        if self.versao <= *gravada || self.pasta.as_os_str().is_empty() {
            return Ok(());
        }
        let file = self.pasta.join("esteira.json");
        std::fs::create_dir_all(&self.pasta).and_then(|()| publicar(&file, &self.bytes)).map_err(|e| format!("a esteira não pôde ser gravada em {}: {e}", file.display()))?;
        *gravada = self.versao;
        Ok(())
    }
}

fn agora() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn desde(quando: u64) -> Duration {
    Duration::from_secs(agora().saturating_sub(quando))
}

impl Esteira {
    /// A esteira do `projeto`, com o que ficou no disco. As cópias que nenhum lote guardado usa são apagadas numa thread: são
    /// restos de um app que caiu.
    pub(super) fn abrir(copias: &Path, projeto: &str) -> Esteira {
        let resumo = Sha256::digest(projeto.to_lowercase().as_bytes());
        let nome: String = resumo.iter().take(4).map(|b| format!("{b:02x}")).collect();
        let pasta = copias.join(nome);
        let nova = |arquivo| Esteira { pasta: pasta.clone(), arquivo, ..Esteira::default() };
        let lido = match std::fs::read(pasta.join("esteira.json")) {
            Ok(bytes) => serde_json::from_slice::<Arquivo>(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return nova(Arquivo::default()),
            Err(e) => Err(e.to_string()),
        };
        match lido {
            Ok(arquivo) => {
                let usadas: HashSet<PathBuf> = arquivo.guardados.iter().filter_map(|g| g.copia.as_ref()).map(|c| c.dir.clone()).collect();
                let (pasta, projeto) = (pasta.clone(), PathBuf::from(projeto));
                let sobras: Vec<PathBuf> = std::fs::read_dir(&pasta).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && !usadas.contains(p)).collect();
                if !sobras.is_empty() {
                    std::thread::spawn(move || sobras.iter().for_each(|dir| copia::apagar(&projeto, dir)));
                }
                // As guardadas pela 0.8 ou por um app que caiu ainda trazem a compilação.
                std::thread::spawn(move || usadas.iter().for_each(|dir| copia::largar_cache(dir)));
                nova(arquivo)
            }
            // Sem saber o que as cópias são, nada é apagado: a pasta inteira sai do caminho e fica para quem quiser olhar.
            Err(e) => {
                let longe = pasta.with_extension(format!("ilegivel-{}", agora()));
                eprintln!("Aviso: a esteira em {} está ilegível ({e}); ela e as cópias foram para {}", pasta.display(), longe.display());
                let _ = std::fs::rename(&pasta, longe);
                nova(Arquivo::default())
            }
        }
    }

    pub(super) fn novo_nome(&mut self) -> String {
        self.arquivo.proximo += 1;
        self.mudou = true;
        format!("L{}", self.arquivo.proximo)
    }

    /// Guarda o lote `b`. A cópia dele fica com o código e perde a compilação, que são gigabytes.
    pub(super) fn guardar(&mut self, b: &Batch, motivo: String) {
        if let Some(dir) = b.copia.as_ref().map(|c| c.dir.clone()) {
            std::thread::spawn(move || copia::largar_cache(&dir));
        }
        self.arquivo.guardados.push(Guardado::de(b, motivo));
        self.mudou = true;
    }

    pub(super) fn guardado(&self, nome: &str) -> Option<&Guardado> {
        self.arquivo.guardados.iter().find(|g| g.nome.eq_ignore_ascii_case(nome))
    }

    /// Tira o lote `nome` dos guardados.
    pub(super) fn retirar(&mut self, nome: &str) -> Option<Guardado> {
        let i = self.arquivo.guardados.iter().position(|g| g.nome.eq_ignore_ascii_case(nome))?;
        self.mudou = true;
        Some(self.arquivo.guardados.remove(i))
    }

    pub(super) fn terminou(&mut self, nome: &str, titulo: String, tarefas: usize, situacao: Situacao) {
        self.arquivo.terminados.push(Terminado { nome: nome.into(), titulo, tarefas, situacao, quando: agora() });
        let sobra = self.arquivo.terminados.len().saturating_sub(TERMINADOS);
        self.arquivo.terminados.drain(..sobra);
        self.mudou = true;
    }

    pub(super) fn terminado(&self, nome: &str) -> bool {
        self.arquivo.terminados.iter().any(|t| t.nome.eq_ignore_ascii_case(nome))
    }

    /// O que gravar agora. Os lotes `abertos` vão como guardados: é o que eles serão se o app cair.
    pub(super) fn retrato(&mut self, abertos: &[Batch]) -> Retrato {
        let mut guardados = self.arquivo.guardados.clone();
        guardados.extend(abertos.iter().filter(|b| !b.entregue).map(|b| Guardado::de(b, fechou(b))));
        let arquivo = Arquivo { proximo: self.arquivo.proximo, guardados, terminados: self.arquivo.terminados.clone() };
        self.mudou = false;
        self.versao += 1;
        Retrato { pasta: self.pasta.clone(), bytes: serde_json::to_vec(&arquivo).unwrap_or_default(), versao: self.versao, gravada: self.gravada.clone() }
    }

    /// Fim da sessão: os lotes `abertos` ficam guardados, e o que já tinha entrado na pasta conta como entregue.
    pub(super) fn recolher(&mut self, abertos: Vec<Batch>) {
        for b in &abertos {
            if b.entregue {
                self.terminou(&b.nome, b.titulo.clone(), b.tasks.len(), Situacao::Entregue);
            } else {
                self.guardar(b, fechou(b));
            }
        }
    }
}

/// Por que um lote aberto está guardado depois que a sessão acaba.
fn fechou(b: &Batch) -> String {
    let motivo = if b.fase == Fase::Esperando { "a sessão fechou antes de ele começar" } else { "a sessão fechou com ele em andamento" };
    motivo.into()
}

/// Um agente na esteira.
#[derive(Clone, Debug, PartialEq)]
pub struct AgenteDaEsteira {
    pub id: String,
    pub titulo: String,
    pub estado: NodeState,
    /// Há quanto tempo ele não escreve nada na tela; só de quem está trabalhando.
    pub silencio: Option<Duration>,
    /// Quieto há tempo demais para quem trabalha.
    pub travado: bool,
    /// Terminou a rodada e segue aberto, para o caso de o app ainda precisar dele.
    pub parado: bool,
}

/// Em que ponto um lote está.
#[derive(Clone, Debug, PartialEq)]
pub enum Etapa {
    /// O que ele faz agora, em palavras.
    Andando(&'static str),
    NaFila,
    /// Não entrou na pasta do projeto, por este motivo.
    Guardado(String),
    Terminado(Situacao),
}

/// Um lote como a tela e o Coordenador o veem.
#[derive(Clone, Debug, PartialEq)]
pub struct LoteDaEsteira {
    pub nome: String,
    /// O assunto dele.
    pub titulo: String,
    pub tarefas: usize,
    /// Quantas delas já concluíram.
    pub feitas: usize,
    pub etapa: Etapa,
    /// Há quanto tempo ele está nesse ponto.
    pub ha: Duration,
    pub agentes: Vec<AgenteDaEsteira>,
}

/// "5 s", "12 min", "3 h 05 min", "2 d".
pub fn duracao(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s @ 60..3_600 => format!("{} min", s / 60),
        s @ 3_600..86_400 => format!("{} h {:02} min", s / 3_600, s / 60 % 60),
        s => format!("{} d", s / 86_400),
    }
}

impl Fase {
    fn em_palavras(self) -> &'static str {
        match self {
            Fase::Esperando => "na fila",
            Fase::Preparando => "preparando a cópia",
            Fase::Agentes => "trabalhando",
            Fase::Entregando => "entrando na pasta",
            Fase::Conflito => "resolvendo um conflito",
            Fase::Fechando => "fechando",
        }
    }
}

impl Situacao {
    pub fn em_palavras(self) -> &'static str {
        match self {
            Situacao::Entregue => "entregue",
            Situacao::SemMudancas => "concluído, sem alterar arquivos",
            Situacao::Parado => "parado",
            Situacao::Descartado => "descartado",
        }
    }
}

fn feitas(outcomes: &[Option<Outcome>]) -> usize {
    outcomes.iter().flatten().filter(|o| o.ok).count()
}

fn lotes(inner: &Inner) -> Vec<LoteDaEsteira> {
    let agentes = |id: &str| {
        let dele = inner.nodes.iter().filter(|n| n.info.batch == id && !n.info.state.is_final());
        dele.map(|n| {
            let silencio = (n.info.state == NodeState::Running && !n.parado).then(|| inner.slots.get(&n.info.id).and_then(Slot::ultima)).flatten().map(|u| u.elapsed());
            // Quem espera uma tarefa em segundo plano está quieto de propósito.
            let travado = n.espera.is_none() && silencio.is_some_and(|s| s >= inner.prazos.silencio);
            AgenteDaEsteira { id: n.info.id.clone(), titulo: n.info.title.clone(), estado: n.info.state, silencio, travado, parado: n.parado }
        }).collect::<Vec<_>>()
    };
    let aberto = |b: &Batch| {
        // Os de um lote sem a cópia pronta só têm aba: não esperam memória nem escolha, e o Coordenador trata do lote inteiro.
        let agentes = if matches!(b.fase, Fase::Esperando | Fase::Preparando) { Vec::new() } else { agentes(&b.id) };
        let algum = |estado| agentes.iter().any(|e| e.estado == estado);
        let etapa = match b.fase {
            Fase::Esperando => Etapa::NaFila,
            _ if algum(NodeState::AwaitingChoice) => Etapa::Andando("esperando a escolha dos agentes"),
            _ if algum(NodeState::Queued) && !algum(NodeState::Running) => Etapa::Andando("esperando memória livre"),
            fase => Etapa::Andando(fase.em_palavras()),
        };
        LoteDaEsteira {
            nome: b.nome.clone(), titulo: b.titulo.clone(), tarefas: b.tasks.len(), feitas: feitas(&b.outcomes), etapa, ha: b.desde.elapsed(), agentes,
        }
    };
    let (fila, andando): (Vec<_>, Vec<_>) = inner.batches.iter().map(aberto).partition(|l| l.etapa == Etapa::NaFila);
    let guardados = inner.esteira.arquivo.guardados.iter().map(|g| LoteDaEsteira {
        nome: g.nome.clone(), titulo: g.titulo(), tarefas: g.tasks.len(), feitas: feitas(&g.outcomes),
        etapa: Etapa::Guardado(g.motivo.clone()), ha: desde(g.quando), agentes: Vec::new(),
    });
    let terminados = inner.esteira.arquivo.terminados.iter().rev().map(|t| LoteDaEsteira {
        nome: t.nome.clone(), titulo: t.titulo.clone(), tarefas: t.tarefas, feitas: t.tarefas, etapa: Etapa::Terminado(t.situacao),
        ha: desde(t.quando), agentes: Vec::new(),
    });
    let commit = inner.commit.as_ref().map(|c| LoteDaEsteira {
        nome: revisao::ALVO.into(), titulo: c.titulo.clone(), tarefas: 1, feitas: 0, etapa: Etapa::Andando("em revisão"), ha: c.desde.elapsed(), agentes: agentes(&c.id),
    });
    commit.into_iter().chain(andando).chain(fila).chain(guardados).chain(terminados).collect()
}

/// A esteira em texto, para o Coordenador.
fn texto(lotes: &[LoteDaEsteira]) -> String {
    let mut out = String::new();
    let mut secao = |titulo: &str, quais: Vec<&LoteDaEsteira>| {
        if quais.is_empty() {
            return;
        }
        let _ = writeln!(out, "{titulo}");
        for l in quais {
            let tarefas = if l.tarefas == 1 { String::new() } else { format!(" ({} de {} tarefas concluídas)", l.feitas, l.tarefas) };
            let estado = match &l.etapa {
                Etapa::Andando(fase) => format!("{fase} há {}", duracao(l.ha)),
                Etapa::NaFila => format!("espera há {}", duracao(l.ha)),
                Etapa::Guardado(motivo) => format!("{motivo}, há {}", duracao(l.ha)),
                Etapa::Terminado(s) => format!("{} há {}", s.em_palavras(), duracao(l.ha)),
            };
            let _ = writeln!(out, "- {}: {}{tarefas}: {estado}", l.nome, l.titulo);
            for e in &l.agentes {
                let estado = match (e.estado, e.silencio) {
                    _ if e.parado => "terminou, à espera do fim".into(),
                    (NodeState::Running, Some(s)) if e.travado => format!("PARECE TRAVADO, sem escrever nada há {}", duracao(s)),
                    (NodeState::Running, Some(s)) => format!("rodando, última saída há {}", duracao(s)),
                    (NodeState::Running, None) => "rodando".into(),
                    (NodeState::AwaitingChoice, _) => "espera o usuário escolher o modelo dos agentes no app".into(),
                    _ => "espera memória livre".into(),
                };
                let _ = writeln!(out, "  - {}: {}: {estado}", e.id, e.titulo);
            }
        }
    };
    let quais = |f: fn(&Etapa) -> bool| lotes.iter().filter(|l| f(&l.etapa)).collect::<Vec<_>>();
    secao("EM ANDAMENTO", quais(|e| matches!(e, Etapa::Andando(_))));
    secao("NA FILA", quais(|e| *e == Etapa::NaFila));
    secao("GUARDADOS (fora da pasta do projeto; `delegar` com `lote` continua, `parar` com `descartar` apaga)", quais(|e| matches!(e, Etapa::Guardado(_))));
    secao("ÚLTIMOS TERMINADOS", quais(|e| matches!(e, Etapa::Terminado(_))).into_iter().take(TERMINADOS_NO_TEXTO).collect());
    if out.is_empty() { "A esteira está vazia.\n".into() } else { out }
}

impl Core {
    /// A esteira agora: os lotes em andamento, os da fila, os guardados e os terminados, do mais novo para o mais velho.
    pub fn esteira(&self) -> Result<Vec<LoteDaEsteira>, String> {
        Ok(lotes(&*self.lock()?))
    }

    pub(super) fn texto_da_esteira(&self, inner: &Inner) -> String {
        texto(&lotes(inner))
    }

    /// Um lote lido de `requests` entra na esteira. O que não pode entrar não roda nada, e o motivo vai no lugar do resultado,
    /// para o `delegar` que espera não ficar pendurado.
    pub(super) fn accept(&self, inner: &mut Inner, id: String, lido: Result<Manifesto, String>) {
        let feito = match lido {
            Ok(m) => self.entrar(inner, &id, m),
            Err(why) => Err(format!("O lote não pôde ser lido e nada foi executado: {why}\nDelegue as tarefas de novo.")),
        };
        match feito {
            Ok(None) => {}
            Ok(Some(texto)) | Err(texto) => self.publish(inner, id, format!("{texto}\n{FIM}")),
        }
    }

    /// Põe o lote na esteira: um novo, tarefas a mais num que ainda trabalha ou a continuação de um guardado. O texto, quando
    /// vem, é a resposta inteira deste pedido.
    fn entrar(&self, inner: &mut Inner, id: &str, m: Manifesto) -> Result<Option<String>, String> {
        inner.esteira.mudou = true;
        let recusa = |motivo: String| Err(format!("Nada foi executado: {motivo}"));
        if let Some(c) = m.commit {
            return self.abrir_commit(inner, id.into(), c).map(|()| None);
        }
        let novo = |nome, tarefas, titulo| Batch::new(id.into(), nome, m.tipo.unwrap_or_default(), tarefas).com_titulo(titulo);
        let Some(alvo) = m.lote.as_deref().map(str::trim).filter(|l| !l.is_empty()) else {
            let nome = inner.esteira.novo_nome();
            inner.batches.push(novo(nome, m.tarefas, m.titulo));
            self.abrir_agentes(inner, id);
            return Ok(None);
        };
        if let Some(b) = inner.batches.iter_mut().find(|b| b.nome.eq_ignore_ascii_case(alvo)) {
            let nome = b.nome.clone();
            if m.tarefas.is_empty() {
                return recusa(format!("o lote {nome} ainda está na esteira ({}); o resultado dele chega sozinho.", b.fase.em_palavras()));
            }
            if !matches!(b.fase, Fase::Esperando | Fase::Preparando | Fase::Agentes) {
                // Os agentes dele já terminaram: as tarefas viram outro lote, que parte de onde este acabar.
                let mut lote = novo(inner.esteira.novo_nome(), m.tarefas, m.titulo);
                lote.continua = Some(nome);
                inner.batches.push(lote);
                self.abrir_agentes(inner, id);
                return Ok(None);
            }
            let (lote, quantas) = (b.id.clone(), m.tarefas.len());
            b.acrescentar(m.tarefas);
            self.abrir_agentes(inner, &lote);
            return Ok(Some(format!("{quantas} tarefa(s) entraram no lote {nome}, que já estava na esteira. O resultado delas vem no dele.")));
        }
        match inner.esteira.guardado(alvo) {
            Some(g) if m.entregar && g.copia.is_none() => return recusa(format!("o lote {} não chegou a começar: não há o que entregar.", g.nome)),
            Some(_) => {}
            None if !inner.esteira.terminado(alvo) => return recusa(format!("não há lote {alvo}. Veja `esteira`.")),
            None if m.tarefas.is_empty() => return recusa(format!("o lote {alvo} já terminou.")),
            None => {}
        }
        let Some(g) = inner.esteira.retirar(alvo) else {
            // Já entrou na pasta do projeto: as tarefas partem dela.
            let nome = inner.esteira.novo_nome();
            inner.batches.push(novo(nome, m.tarefas, m.titulo));
            self.abrir_agentes(inner, id);
            return Ok(None);
        };
        let mut lote = Batch::new(id.into(), g.nome.clone(), m.tipo.unwrap_or(g.tipo), Vec::new()).com_titulo(Some(g.titulo()));
        lote.forcado = m.entregar;
        lote.continuar(g, m.tarefas);
        inner.batches.push(lote);
        self.abrir_agentes(inner, id);
        Ok(None)
    }

    /// Para o `alvo`, um agente ou um lote, a pedido do Coordenador. Com `descartar`, apaga também a cópia do lote.
    pub(super) fn parar(&self, inner: &mut Inner, alvo: &str, descartar: bool) -> Result<String, String> {
        inner.esteira.mudou = true;
        if let Some(i) = inner.nodes.iter().position(|n| n.info.id.eq_ignore_ascii_case(alvo) && !n.info.state.is_final()) {
            let info = inner.nodes[i].info.clone();
            if inner.nodes[i].parado {
                return Err(format!("{} já terminou e só espera o fim do que o abriu. Para parar tudo, use o nome do lote ou `{}`.", info.id, revisao::ALVO));
            }
            let do_commit = inner.commit.as_ref().is_some_and(|c| c.id == info.batch);
            self.finish(inner, i, NodeState::Stopped, interrompido());
            if do_commit {
                return Ok(format!("{} ({}) parado. Sem ele o commit não sai, e o resultado chega em seguida.", info.id, info.title));
            }
            let lote = inner.batches.iter().find(|b| b.id == info.batch);
            let nome = lote.map(|b| b.nome.clone()).unwrap_or_default();
            if lote.is_some_and(|b| matches!(b.fase, Fase::Esperando | Fase::Preparando) && b.outcomes.iter().all(Option::is_some)) {
                // Era o último que faltava num lote que nem começou: não há por que ele começar.
                return self.parar(inner, &nome, descartar);
            }
            return Ok(format!("{} ({}) parado. O lote {nome} segue com os outros agentes, se houver, e o resultado dele chega em seguida.", info.id, info.title));
        }
        if alvo.eq_ignore_ascii_case(revisao::ALVO) {
            return self.parar_commit(inner);
        }
        if let Some(b) = inner.batches.iter().find(|b| b.nome.eq_ignore_ascii_case(alvo)) {
            let (id, nome, fase) = (b.id.clone(), b.nome.clone(), b.fase);
            return match fase {
                Fase::Esperando | Fase::Preparando => {
                    let fim = if descartar { lote::Fim::Descartado } else { lote::Fim::Guardado("parado pelo Coordenador antes de começar".into()) };
                    self.encerrar(inner, &id, fim, format!("O lote {nome} saiu da fila antes de começar.\n{FIM}"));
                    Ok(format!("O lote {nome} saiu da fila.{}", if descartar { "" } else { " As tarefas dele ficaram guardadas." }))
                }
                Fase::Fechando => Err(format!("O lote {nome} já está fechando; o resultado sai em instantes.")),
                _ if b.entregue => Err(format!("O trabalho do lote {nome} já está entrando na pasta do projeto; o resultado sai em instantes.")),
                _ => {
                    self.interromper(inner, &id, "parado pelo Coordenador".into(), descartar);
                    Ok(format!("Lote {nome} parado. {}", if descartar { "A cópia com o trabalho dele será apagada." } else { "O trabalho dele fica guardado na cópia." }))
                }
            };
        }
        match inner.esteira.guardado(alvo).map(|g| g.nome.clone()) {
            Some(nome) if descartar => {
                if let Some(g) = inner.esteira.retirar(&nome) {
                    inner.esteira.terminou(&nome, g.titulo(), g.tasks.len(), Situacao::Descartado);
                    self.apagar_copia(inner, g.copia);
                }
                Ok(format!("O lote {nome} e a cópia dele foram descartados."))
            }
            Some(nome) => Err(format!("O lote {nome} já está parado e guardado. Com `descartar`, a cópia dele é apagada.")),
            None => Err(format!("Não há lote nem agente {alvo} em andamento. Veja `esteira`.")),
        }
    }

    /// Apaga a cópia numa thread: ela pode ter dezenas de milhares de arquivos.
    pub(super) fn apagar_copia(&self, inner: &Inner, copia: Option<Copia>) {
        if let Some(c) = copia {
            let projeto = PathBuf::from(inner.project.clone().unwrap_or_default());
            std::thread::spawn(move || c.apagar(&projeto));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O que a 0.8.0 guardou não tem título: a esteira continua legível, e o assunto é a primeira linha da tarefa.
    #[test]
    fn lote_guardado_pela_0_8_0_continua_legivel() {
        let antigo = r#"{"proximo":1,"guardados":[{"nome":"L1","tasks":["Um\ndetalhe"],"outcomes":[null],"copia":null,"motivo":"x","quando":1}],"terminados":[]}"#;
        let lido: Arquivo = serde_json::from_str(antigo).unwrap();
        assert_eq!(lido.guardados[0].titulo(), "Um");
    }
}
