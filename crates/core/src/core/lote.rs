//! O caminho de um lote: a cópia dele é preparada, os agentes trabalham nela e o app leva o que mudou para a pasta do projeto. Os
//! lotes andam ao mesmo tempo. O que é lento (Git, cópia) roda em threads, fora do lock do `Core`.
use super::esteira::{Guardado, Situacao};
use super::*;
use crate::core::copia::{self, Copia, Indice};
use crate::ide::git;
use std::thread::JoinHandle;

/// Quanto um lote espera a pasta do projeto quando outra operação do Git está em curso (um pull demora).
const ESPERA_DO_LOTE: Duration = Duration::from_secs(10 * 60);
/// Quantas vezes a entrega recomeça porque um arquivo foi salvo no meio dela.
const VOLTAS: usize = 3;
/// Quantas vezes o agente é chamado a resolver um conflito da mesma entrega.
const CONFLITOS: usize = 3;

/// Um lote na esteira, da chegada até o resultado sair.
pub(super) struct Batch {
    /// O id do pedido que o abriu, que dá nome ao resultado.
    pub id: String,
    /// Como o Coordenador e a tela o chamam: `L3`.
    pub nome: String,
    /// O assunto dele, para a tela: o que o Coordenador deu ou, sem isso, a primeira linha da primeira tarefa.
    pub titulo: String,
    /// O tipo dos agentes dele.
    pub tipo: Tipo,
    /// Compartilhadas: as fases as levam para fora do lock sem copiar o texto.
    pub tasks: Arc<[String]>,
    pub outcomes: Vec<Option<Outcome>>,
    pub fase: Fase,
    /// O lote cuja cópia este continua, quando ele ainda está terminando.
    pub continua: Option<String>,
    /// A cópia em que ele trabalha; `None` antes dela e numa pasta sem Git, em que ele trabalha na própria pasta.
    pub copia: Option<Copia>,
    /// Onde os agentes dele estão, para o prompt de cada um.
    pub pasta: roles::Pasta,
    /// A foto da cópia no começo.
    inicio: Option<Arc<Git>>,
    /// O trabalho já está na pasta do projeto.
    pub entregue: bool,
    /// Entra mesmo com tarefa que não terminou.
    pub forcado: bool,
    /// A thread que cuida dele agora; outro número (ou o lote fora da lista) diz à thread antiga que ele não é mais dela.
    vez: u64,
    /// Quando ele entrou na fase em que está.
    pub desde: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fase {
    /// Na fila.
    Esperando,
    /// Uma thread faz a cópia do projeto.
    Preparando,
    /// Os agentes das tarefas trabalham.
    Agentes,
    /// Uma thread leva o que mudou para a pasta do projeto.
    Entregando,
    /// O agente que terminou por último resolve o conflito com o que mudou na pasta.
    Conflito,
    /// Uma thread tira a última foto de um lote parado e publica.
    Fechando,
}

/// Como um lote saiu da esteira.
pub(super) enum Fim {
    Entregue,
    SemMudancas,
    /// Não entrou, por este motivo: a cópia fica, e ele pode continuar.
    Guardado(String),
    Descartado,
}

/// Por que o trabalho de um lote não entrou na pasta.
enum Recusa {
    /// Estes arquivos da cópia têm marcas de conflito, e estes conflitaram sem elas (`Copia::sem_marcas`).
    Conflito(String, String),
    Motivo(String),
}

impl From<String> for Recusa {
    fn from(motivo: String) -> Recusa {
        Recusa::Motivo(motivo)
    }
}

/// O que o lote leva para o resultado depois dos agentes.
struct Fechamento {
    nome: String,
    items: Vec<(String, Outcome)>,
    copia: Option<Copia>,
    /// A seção GIT: só o que os agentes alteraram.
    git: String,
    /// A seção ENTREGA; vazia até ela acontecer e numa pasta sem Git.
    entrega: String,
    /// A seção SAÚDE, medida na pasta do projeto depois da entrega; vazia sem cópia registrada (`saude.rs`).
    saude: String,
}

impl Fechamento {
    /// Onde o lote trabalhou.
    fn dir(&self, projeto: &Path) -> PathBuf {
        self.copia.as_ref().map_or_else(|| projeto.to_path_buf(), |c| c.dir.clone())
    }

    fn resultado(&self) -> String {
        format_result(&self.items, &format!("{}{}{}", self.git, self.entrega, self.saude))
    }
}

/// O assunto de um lote que veio sem ele.
pub(super) fn titulo_das_tarefas(tasks: &[String]) -> String {
    tasks.first().map(|t| title(t)).unwrap_or_default()
}

/// O fim de quem foi parado pelo Coordenador.
pub(super) fn interrompido() -> Outcome {
    Outcome { text: "interrompido pelo Coordenador".into(), exit: "interrompido".into(), ok: false }
}

impl Batch {
    pub(super) fn new(id: String, nome: String, tipo: Tipo, tasks: Vec<String>) -> Batch {
        Batch {
            id, nome, titulo: titulo_das_tarefas(&tasks), tipo, outcomes: vec![None; tasks.len()], tasks: tasks.into(), fase: Fase::Esperando, continua: None,
            copia: None, pasta: roles::Pasta::default(), inicio: None, entregue: false, forcado: false, vez: 0, desde: Instant::now(),
        }
    }

    /// Com o assunto `titulo`; em branco, fica o que ele já tem.
    pub(super) fn com_titulo(mut self, titulo: Option<String>) -> Batch {
        if let Some(t) = titulo.map(|t| title(&t)).filter(|t| !t.is_empty()) {
            self.titulo = t;
        }
        self
    }

    pub(super) fn acrescentar(&mut self, tarefas: Vec<String>) {
        self.outcomes.resize(self.tasks.len() + tarefas.len(), None);
        self.tasks = self.tasks.iter().cloned().chain(tarefas).collect();
    }

    /// Parte da cópia do lote guardado `g`. Com tarefas `novas`, o que ele concluiu fica e o que não terminou dá lugar a elas; sem
    /// elas, o que não terminou é refeito. Uma entrega forçada não refaz nada.
    pub(super) fn continuar(&mut self, g: Guardado, novas: Vec<String>) {
        self.copia = g.copia;
        let de_antes = g.tasks.into_iter().zip(g.outcomes.into_iter().chain(std::iter::repeat(None)));
        let (mut tasks, mut outcomes) = (Vec::new(), Vec::new());
        for (tarefa, fim) in de_antes {
            let ok = fim.as_ref().is_some_and(|o| o.ok);
            if ok || novas.is_empty() {
                tasks.push(tarefa);
                outcomes.push(if self.forcado { Some(fim.unwrap_or_else(interrompido)) } else { fim.filter(|_| ok) });
            }
        }
        // As deste lote, que o abriram, vêm depois.
        tasks.extend(self.tasks.iter().cloned());
        outcomes.append(&mut self.outcomes);
        (self.tasks, self.outcomes) = (tasks.into(), outcomes);
        self.acrescentar(novas);
    }

    /// Trabalha na própria pasta do projeto, que não tem Git: nenhum outro roda junto.
    pub(super) fn na_pasta(&self) -> bool {
        self.copia.is_none() && !matches!(self.fase, Fase::Esperando | Fase::Preparando)
    }

    fn items(&self) -> Vec<(String, Outcome)> {
        self.tasks.iter().map(|t| title(t)).zip(self.outcomes.iter().map(|o| o.clone().unwrap_or_else(interrompido))).collect()
    }

    /// Se a tarefa `index` é a última que falta, e o que as outras fizeram vai entrar na pasta.
    pub(super) fn e_a_ultima(&self, index: usize) -> bool {
        let pronta = |o: &Option<Outcome>| o.as_ref().is_some_and(|o| o.ok || self.forcado);
        self.fase == Fase::Agentes && self.copia.is_some() && self.outcomes.iter().enumerate().all(|(i, o)| i == index || pronta(o))
    }
}

/// A posse de um lote por uma thread. Se ela cair (pânico) sem passar o lote adiante, ele é guardado com o motivo, em vez de
/// ficar parado na esteira para sempre.
pub(super) struct Guarda {
    core: Core,
    epoch: u64,
    id: String,
    vez: u64,
    projeto: PathBuf,
}

impl Guarda {
    /// O lote, se ainda é desta thread.
    fn lote<'a>(&self, inner: &'a mut Inner) -> Option<&'a mut Batch> {
        inner.batches.iter_mut().find(|b| b.id == self.id && b.vez == self.vez)
    }

    /// Altera o lote, se ainda é desta thread; devolve se era.
    fn mudar(&self, f: impl FnOnce(&mut Batch)) -> bool {
        let Some(mut inner) = self.core.lock_na_epoca(self.epoch) else { return false };
        inner.esteira.mudou = true;
        self.lote(&mut inner).map(f).is_some()
    }

    fn fase(&self, fase: Fase) -> bool {
        self.mudar(|b| (b.fase, b.desde) = (fase, Instant::now()))
    }

    fn ainda_e_meu(&self) -> bool {
        self.core.lock_na_epoca(self.epoch).is_some_and(|mut inner| self.lote(&mut inner).is_some())
    }

    /// Encerra o lote, se ainda é desta thread.
    fn encerrar(&self, fim: Fim, texto: String) {
        let Some(mut inner) = self.core.lock_na_epoca(self.epoch) else { return };
        if self.lote(&mut inner).is_some() {
            self.core.encerrar(&mut inner, &self.id, fim, texto);
        }
    }
}

impl Drop for Guarda {
    fn drop(&mut self) {
        let mut inner = self.core.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.epoch != self.epoch || self.lote(&mut inner).is_none() {
            return;
        }
        let motivo = "um erro interno do app parou o lote";
        self.core.encerrar(&mut inner, &self.id, Fim::Guardado(motivo.into()), format!("Lote parado: {motivo}. O trabalho dele ficou guardado; veja `esteira`.\n{FIM}"));
    }
}

impl Core {
    /// O próximo lote da fila que pode começar. Um lote já aberto sem ninguém rodando nele está esperando vaga ou a cópia, e
    /// abrir outro só gastaria disco; e o que trabalha na própria pasta, sem Git, não divide a vez.
    pub(super) fn proximo_lote(&self, inner: &Inner) -> Option<usize> {
        let sem_vaga = |b: &Batch| {
            let mut vivos = inner.nodes.iter().filter(|n| n.info.batch == b.id && !n.info.state.is_final()).peekable();
            vivos.peek().is_some() && vivos.all(|n| n.info.state != NodeState::Running)
        };
        let segura = |b: &Batch| b.fase == Fase::Preparando || b.na_pasta() || sem_vaga(b);
        if inner.batches.iter().any(|b| b.fase != Fase::Esperando && segura(b)) {
            return None;
        }
        let terminando = |nome: &String| inner.batches.iter().any(|b| b.nome == *nome);
        inner.batches.iter().position(|b| b.fase == Fase::Esperando && !b.continua.as_ref().is_some_and(terminando))
    }

    /// Entrega o lote `id` a uma thread, na `fase` dada, com a guarda dela.
    fn em_thread(&self, inner: &mut Inner, id: &str, fase: Fase, f: impl FnOnce(&Core, Guarda) + Send + 'static) -> Option<JoinHandle<()>> {
        inner.counter += 1;
        let (vez, epoch) = (inner.counter, inner.epoch);
        let projeto = inner.project.clone().unwrap_or_default().into();
        let b = inner.batches.iter_mut().find(|b| b.id == id)?;
        (b.fase, b.vez, b.desde) = (fase, vez, Instant::now());
        inner.esteira.mudou = true;
        let guarda = Guarda { core: self.clone(), epoch, id: id.to_string(), vez, projeto };
        let core = self.clone();
        Some(std::thread::spawn(move || f(&core, guarda)))
    }

    /// Faz a cópia do lote na posição `i` da fila, ou retoma a que ele já tem, e então abre os agentes.
    pub(super) fn preparar(&self, inner: &mut Inner, i: usize) {
        if let Some(mut g) = inner.batches[i].continua.take().and_then(|nome| inner.esteira.retirar(&nome)) {
            // O que o outro lote não terminou foi decisão de quem o parou: este só parte do que ele concluiu.
            g.tasks = std::mem::take(&mut g.tasks).into_iter().zip(&g.outcomes).filter(|(_, o)| o.as_ref().is_some_and(|o| o.ok)).map(|(t, _)| t).collect();
            g.outcomes.retain(|o| o.as_ref().is_some_and(|o| o.ok));
            let b = &mut inner.batches[i];
            let (id, antes) = (b.id.clone(), b.tasks.len());
            b.continuar(g, Vec::new());
            // As tarefas do outro vêm na frente, e os agentes já anunciados deste seguem as deles.
            let mais = b.tasks.len() - antes;
            inner.nodes.iter_mut().filter(|n| n.info.batch == id).for_each(|n| n.info.index += mais);
        }
        let b = &inner.batches[i];
        let (id, nome, copia) = (b.id.clone(), b.nome.clone(), b.copia.clone());
        let pasta = inner.esteira.pasta.clone();
        self.em_thread(inner, &id, Fase::Preparando, move |core, guarda| {
            let projeto = &guarda.projeto;
            let tinha = copia.is_some();
            let retomada = copia.filter(|c| c.dir.join(".git").exists());
            let nova = retomada.is_none();
            let feito = match retomada {
                Some(c) => c.assentar().map(|()| Some((c, Vec::new()))),
                None => core.nova_copia(projeto, &pasta, &nome),
            };
            let copia = feito.as_ref().ok().and_then(|f| f.as_ref()).map(|(c, _)| c.clone());
            let inicio = Arc::new(foto::fotografar(copia.as_ref().map_or(projeto, |c| &c.dir), core.git_prazo));
            // Parado durante a preparação: a cópia nova não tem trabalho nenhum.
            let desfazer = || if let Some(c) = copia.as_ref().filter(|_| nova) { c.apagar(projeto) };
            let Some(mut inner) = core.lock_na_epoca(guarda.epoch) else { return desfazer() };
            let Some(b) = guarda.lote(&mut inner) else {
                drop(inner);
                return desfazer();
            };
            let (copia, faltou) = match feito {
                Ok(Some((copia, faltou))) => (Some(copia), faltou),
                Ok(None) => (None, Vec::new()),
                Err(why) => {
                    let text = format!("O lote {nome} não começou e nada foi executado: {why}\nEle ficou guardado: `delegar` com `lote` \"{nome}\" tenta de novo.\n{FIM}");
                    core.encerrar(&mut inner, &guarda.id, Fim::Guardado(why), text);
                    return;
                }
            };
            if nova && tinha {
                // Sem a cópia de antes, o que já estava feito nela também precisa ser refeito.
                b.outcomes.fill(None);
                b.forcado = false;
            }
            let origem = if copia.is_some() { projeto.to_string_lossy().into_owned() } else { String::new() };
            b.pasta = roles::Pasta { projeto: origem, faltou, retomada: !nova };
            (b.copia, b.inicio, b.vez) = (copia, Some(inicio), 0);
            core.comecar(&mut inner, &guarda.id);
        });
    }

    /// A cópia nova do projeto para o lote `nome`, e o que não veio para ela. `None` numa pasta sem Git.
    fn nova_copia(&self, projeto: &Path, pasta: &Path, nome: &str) -> Result<Option<(Copia, Vec<String>)>, String> {
        if projeto.as_os_str().is_empty() || git::modo(projeto)? != git::Modo::Repo {
            return Ok(None);
        }
        std::fs::create_dir_all(pasta).map_err(|e| format!("a pasta das cópias não pôde ser criada em {}: {e}", pasta.display()))?;
        let base = {
            let _pasta = self.travar_pasta(ESPERA_DO_LOTE)?;
            copia::fotografar(projeto, &Indice::novo(pasta), true)?
        };
        // Um resto de outra cópia que ainda não pôde ser apagada fica onde está.
        let dir = (0..).map(|n| if n == 0 { pasta.join(nome) } else { pasta.join(format!("{nome}-{n}")) }).find(|d| !d.exists()).unwrap_or_default();
        copia::criar(projeto, &dir, base).map(Some).map_err(|e| {
            copia::apagar(projeto, &dir);
            format!("a cópia do projeto não pôde ser criada: {e}")
        })
    }

    /// Abre um agente para cada tarefa que ainda falta. Sem nenhuma, o lote vai direto para a entrega.
    fn comecar(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter_mut().find(|b| b.id == id) else { return };
        (b.fase, b.desde) = (Fase::Agentes, Instant::now());
        inner.esteira.mudou = true;
        self.abrir_agentes(inner, id);
        self.deliver(inner, id);
    }

    /// Põe na sessão um agente para cada tarefa do lote `id` que ainda falta, já no estado em que vai ficar: rodando, na fila
    /// ou esperando a escolha. O lote que ainda espera também os mostra, na fila; a vaga eles só pedem com a cópia pronta
    /// (`schedule_from`), quando isto é chamado de novo e o prompt passa a dizer onde ela está.
    pub(super) fn abrir_agentes(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter().find(|b| b.id == id) else { return };
        let (tipo, titulo) = (b.tipo, |i: usize| if b.tasks.len() == 1 { b.titulo.clone() } else { title(&b.tasks[i]) });
        let faltam: Vec<_> = (0..b.tasks.len()).filter(|&i| b.outcomes[i].is_none()).map(|i| (i, titulo(i), roles::tarefa(&b.pasta, &b.tasks[i]))).collect();
        let primeiro = inner.nodes.len();
        for (index, titulo, prompt) in faltam {
            match inner.nodes.iter_mut().find(|n| n.info.batch == id && n.info.index == index && !n.info.state.is_final()) {
                Some(n) if n.info.state == NodeState::Running => {}
                Some(n) => n.prompt = prompt.into(),
                None => drop(Self::novo_no(inner, id, index, tipo, titulo, prompt)),
            }
        }
        self.schedule_from(inner, primeiro);
    }

    /// Com todas as tarefas em estado final, leva o trabalho do lote para a pasta, ou o guarda se alguma não terminou.
    pub(super) fn deliver(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter().find(|b| b.id == id) else { return };
        if b.fase != Fase::Agentes || !b.outcomes.iter().all(Option::is_some) {
            return;
        }
        let falta = b.outcomes.iter().flatten().filter(|o| !o.ok).count();
        if falta == 0 || b.forcado {
            self.concluir(inner, id);
        } else {
            let motivo = if b.tasks.len() == 1 { "a tarefa não terminou".into() } else { format!("{falta} de {} tarefas não terminaram", b.tasks.len()) };
            self.interromper(inner, id, motivo, false);
        }
    }

    fn fechamento(b: &Batch) -> Fechamento {
        Fechamento { nome: b.nome.clone(), items: b.items(), copia: b.copia.clone(), git: String::new(), entrega: String::new(), saude: String::new() }
    }

    /// Os agentes terminaram: a foto do fim (a seção GIT) e, se o lote alterou alguma coisa, a entrega. A foto sai antes de juntar
    /// o que mudou na pasta: ela só tem o que é do lote. O último agente segue aberto até o trabalho entrar, porque é ele quem
    /// resolve um conflito, já sabendo o que fez.
    fn concluir(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter().find(|b| b.id == id) else { return };
        let (inicio, mut f) = (b.inicio.clone().unwrap_or_else(sem_foto), Self::fechamento(b));
        let agente = inner.nodes.iter().find(|n| n.info.batch == id && n.parado).map(|n| n.info.id.clone());
        self.em_thread(inner, id, Fase::Entregando, move |core, guarda| {
            if let Some(Err(e)) = f.copia.as_ref().map(Copia::assentar) {
                return guarda.nao_entregue(f, format!("o Git da cópia falhou: {e}"));
            }
            let fim = foto::fotografar(&f.dir(&guarda.projeto), core.git_prazo);
            f.git = foto::secao(&inicio, &fim);
            // Na cópia o que conta é a diferença para a base, que inclui o que um lote retomado já trazia.
            let mudou = match (&f.copia, &fim) {
                (Some(_), Git::Repo(fim)) => !fim.sujos.is_empty(),
                _ => foto::lote_alterou(&inicio, &fim),
            };
            if !mudou {
                f.saude = core.secao_saude();
                return guarda.encerrar(Fim::SemMudancas, f.resultado());
            }
            let mut pedidos = 0;
            loop {
                match core.levar(&guarda, &mut f) {
                    Ok(true) => break,
                    // Parado no meio: quem o parou cuida dele.
                    Ok(false) => return,
                    Err(Recusa::Motivo(motivo)) => return guarda.nao_entregue(f, motivo),
                    Err(Recusa::Conflito(marcados, sem_marcas)) => {
                        let agente = agente.as_ref().filter(|_| pedidos < CONFLITOS && guarda.fase(Fase::Conflito));
                        let resolvido = agente.and_then(|a| core.outra_rodada(guarda.epoch, a, roles::conflito(&marcados, &sem_marcas))).is_some_and(|o| o.ok);
                        // Quem decide já sabe deles: daqui em diante vale o que estiver na cópia.
                        if let Some(c) = &mut f.copia {
                            c.sem_marcas.clear();
                            guarda.mudar(|b| b.copia = Some(c.clone()));
                        }
                        if !resolvido || !guarda.fase(Fase::Entregando) {
                            return guarda.nao_entregue(f, conflita(&marcados, &sem_marcas));
                        }
                        pedidos += 1;
                        let _ = f.copia.as_ref().map(Copia::assentar);
                    }
                }
            }
            if f.copia.is_some() {
                let conflito = if pedidos > 0 { " Ele conflitava com o que mudou na pasta, e o próprio agente resolveu." } else { "" };
                f.entrega = format!("--- ENTREGA ---\nLote {} entregue: o trabalho dele já está na pasta do projeto.{conflito}\n", f.nome);
            }
            // Depois da entrega: a medida é da pasta do projeto.
            f.saude = core.secao_saude();
            guarda.encerrar(Fim::Entregue, f.resultado());
        });
    }

    /// Junta à cópia o que mudou na pasta do projeto desde a base dela e passa o conjunto para lá. Um lote por vez, e nenhum
    /// enquanto um commit está em revisão: o que o revisor leu é o que entra no commit. `Ok(false)` quando o lote foi parado.
    fn levar(&self, guarda: &Guarda, f: &mut Fechamento) -> Result<bool, Recusa> {
        let Some(c) = &mut f.copia else { return Ok(true) };
        let cofre = c.dir.parent().unwrap_or(&c.dir).to_path_buf();
        let mut falha = String::new();
        for _ in 0..VOLTAS {
            let _pasta = loop {
                let pasta = self.travar_pasta(ESPERA_DO_LOTE)?;
                // A sessão que fechou com o lote à espera já o guardou: a cópia não é mais desta thread.
                if !guarda.ainda_e_meu() {
                    return Ok(false);
                }
                if !self.commit_em_curso() {
                    break pasta;
                }
                drop(pasta);
                std::thread::sleep(Duration::from_millis(200));
            };
            let (da_pasta, da_copia) = (Indice::novo(&cofre), Indice::novo(&cofre));
            let pasta = copia::fotografar(&guarda.projeto, &da_pasta, true)?;
            let feito = c.atualizar(&pasta, &da_copia);
            // É a base nova da cópia que a retomada usa.
            guarda.mudar(|b| b.copia = Some(c.clone()));
            feito?;
            let presos = c.sem_resolver();
            if !presos.is_empty() || !c.sem_marcas.is_empty() {
                return Err(Recusa::Conflito(foto::resumo(presos.iter()), foto::resumo(c.sem_marcas.iter())));
            }
            let lote = copia::fotografar(&c.dir, &da_copia, false)?;
            // Marcado antes: daqui em diante quem para o lote já o encontra entregue.
            if !guarda.mudar(|b| b.entregue = true) {
                return Ok(false);
            }
            match copia::aplicar(&guarda.projeto, &da_pasta, &pasta, &lote) {
                Ok(()) => return Ok(true),
                Err(e) => falha = e,
            }
            guarda.mudar(|b| b.entregue = false);
        }
        Err(Recusa::Motivo(falha))
    }

    /// Manda `texto` ao agente `id`, que terminou a rodada e segue aberto, e espera o fim da próxima. `None` quando ele ou a
    /// sessão já não existe.
    pub(super) fn outra_rodada(&self, epoch: u64, id: &str, texto: String) -> Option<Outcome> {
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = self.lock_na_epoca(epoch)?.nodes.iter().find(|n| n.info.id == id)?.dir.clone();
        let visto = delegate::ids_json(&cli::hook_dir(&dir)).pop();
        {
            let mut inner = self.lock_na_epoca(epoch)?;
            let n = inner.nodes.iter_mut().find(|n| n.info.id == id && n.parado)?;
            (n.prompt, n.visto, n.parado, n.rodada) = (texto.as_str().into(), visto, false, Some(tx));
            (n.espera, n.avisado) = (None, None);
            // O silêncio de quem esperava não é o de quem trabalha.
            if let Some(slot) = inner.slots.get(id) {
                slot.buffer.lock().unwrap_or_else(|e| e.into_inner()).ultima = Some(Instant::now());
            }
        }
        self.tela_do_agente(id, &[texto, "enter".into()]).ok()?;
        rx.recv().ok()
    }

    /// Encerra na hora, sem entregar, um lote que já começou: quem ainda roda morre, e a cópia fica guardada com o `motivo` (ou é
    /// apagada, com `descartar`). Quem quiser esperar o resultado sair usa a thread devolvida.
    pub(super) fn interromper(&self, inner: &mut Inner, id: &str, motivo: String, descartar: bool) -> Option<JoinHandle<()>> {
        self.encerrar_nos(inner, id, NodeState::Stopped);
        let b = inner.batches.iter().find(|b| b.id == id)?;
        let (mut f, inicio) = (Self::fechamento(b), b.inicio.clone().unwrap_or_else(sem_foto));
        self.em_thread(inner, id, Fase::Fechando, move |core, guarda| {
            let _ = f.copia.as_ref().map(Copia::assentar);
            f.git = foto::secao(&inicio, &foto::fotografar(&f.dir(&guarda.projeto), core.git_prazo));
            f.entrega = match &f.copia {
                None => format!("--- ENTREGA ---\nLote {} parado: {motivo}. Sem Git não há cópia: o que ele fez está na pasta do projeto.\n", f.nome),
                Some(_) if descartar => format!("--- ENTREGA ---\nLote {} parado: {motivo}. A cópia com o trabalho dele foi apagada.\n", f.nome),
                Some(_) => secao_nao_entregue(&f.nome, &motivo),
            };
            guarda.encerrar(if descartar { Fim::Descartado } else { Fim::Guardado(motivo) }, f.resultado());
        })
    }

    /// Encerra os agentes de `batch` que ainda estão abertos.
    pub(super) fn encerrar_nos(&self, inner: &mut Inner, batch: &str, state: NodeState) {
        for i in 0..inner.nodes.len() {
            if inner.nodes[i].info.batch == batch && !inner.nodes[i].info.state.is_final() {
                self.encerrar_no(inner, i, state);
            }
        }
    }

    /// Fim do lote `id`: ele sai da esteira, a cópia é guardada ou apagada e o resultado `text` é publicado.
    pub(super) fn encerrar(&self, inner: &mut Inner, id: &str, fim: Fim, text: String) {
        let Some(i) = inner.batches.iter().position(|b| b.id == id) else { return };
        let b = inner.batches.remove(i);
        // O último agente, que esperava a entrega, e os de um lote que nem chegou a começar.
        let entrou = matches!(fim, Fim::Entregue | Fim::SemMudancas);
        self.encerrar_nos(inner, id, if entrou { NodeState::Done } else { NodeState::Stopped });
        let situacao = match fim {
            Fim::Guardado(motivo) if !b.entregue && !b.na_pasta() => {
                inner.esteira.guardar(&b, motivo);
                return self.publish(inner, b.id, text);
            }
            Fim::Guardado(_) if !b.entregue => Situacao::Parado,
            Fim::Entregue | Fim::Guardado(_) => Situacao::Entregue,
            Fim::SemMudancas => Situacao::SemMudancas,
            Fim::Descartado => Situacao::Descartado,
        };
        if situacao == Situacao::Entregue {
            inner.sem_commit.extend(b.tasks.iter().cloned());
        }
        inner.esteira.terminou(&b.nome, b.titulo.clone(), b.tasks.len(), situacao);
        self.apagar_copia(inner, b.copia);
        self.publish(inner, b.id, text);
    }
}

impl Guarda {
    /// O lote não entrou na pasta do projeto: a cópia fica guardada, e o resultado diz por quê.
    fn nao_entregue(&self, mut f: Fechamento, motivo: String) {
        f.entrega = secao_nao_entregue(&f.nome, &motivo);
        self.encerrar(Fim::Guardado(motivo), f.resultado());
    }
}

fn secao_nao_entregue(nome: &str, motivo: &str) -> String {
    format!("--- ENTREGA ---\nLote {nome} NÃO entregue: {motivo}. A pasta do projeto não mudou, e o trabalho ficou guardado na cópia dele: `delegar` com `lote` \"{nome}\" continua dali.\n")
}

fn conflita(marcados: &str, sem_marcas: &str) -> String {
    let mut out = String::from("ele conflita com o que mudou na pasta do projeto");
    if !marcados.is_empty() {
        out += &format!(" em {marcados}. Esses arquivos estão na cópia com as marcas do Git: acima de `=======`, o que está na pasta; abaixo, o deste lote");
    }
    if !sem_marcas.is_empty() {
        out += &format!(". Sem marcas, por serem binários ou por um dos lados os ter apagado: {sem_marcas}. `git show` com esse nome mostra o deste lote, e a próxima entrega leva o que estiver na cópia");
    }
    out
}
