//! O caminho de um lote: a cópia dele é preparada, os executores trabalham nela, o app traz o que mudou na pasta do projeto,
//! valida, corrige, entrega e revisa. Os lotes andam ao mesmo tempo; só a preparação e o trecho da validação à entrega são
//! um por vez. O que é lento (Git, cópia, validação) roda em threads, fora do lock do `Core`.
use super::esteira::{Guardado, Situacao};
use super::*;
use crate::core::copia::{self, Copia, Indice};
use crate::ide::git;
use std::thread::JoinHandle;

/// Quanto um lote espera a pasta do projeto quando outra operação do Git está em curso (um pull demora).
const ESPERA_DO_LOTE: Duration = Duration::from_secs(10 * 60);
/// Quantas vezes a validação recomeça porque a pasta do projeto mudou durante ela; depois disso, entra o que foi validado
/// junto com a mudança, e o resultado diz.
const VOLTAS: usize = 2;

/// Um lote na esteira, da chegada até o resultado sair.
pub(super) struct Batch {
    /// O id do pedido que o abriu, que dá nome ao resultado.
    pub id: String,
    /// Como o orquestrador e a tela o chamam: `L3`.
    pub nome: String,
    /// O assunto dele, para a tela: o que o orquestrador deu ou, sem isso, a primeira linha da primeira tarefa.
    pub titulo: String,
    /// Compartilhadas: as fases as levam para fora do lock sem copiar o texto.
    pub tasks: Arc<[String]>,
    pub outcomes: Vec<Option<Outcome>>,
    pub fase: Fase,
    /// O lote cuja cópia este continua, quando ele ainda está terminando.
    pub continua: Option<String>,
    /// A cópia em que ele trabalha; `None` antes dela e numa pasta sem Git, em que ele trabalha na própria pasta.
    pub copia: Option<Copia>,
    /// Onde os executores dele estão, para o prompt de cada um.
    pub pasta: roles::Pasta,
    /// A foto da cópia no começo.
    inicio: Option<Arc<Git>>,
    /// O trabalho já está na pasta do projeto.
    pub entregue: bool,
    /// Entrega sem validar.
    pub forcado: bool,
    /// O que o lote já tem enquanto um corretor ou o revisor trabalha.
    fechamento: Option<Fechamento>,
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
    /// Os executores das tarefas trabalham.
    Executores,
    /// Uma thread junta o que mudou na pasta, valida e entrega.
    Validando,
    /// O executor corretor conserta a validação que falhou.
    Corrigindo,
    /// O executor revisor trabalha.
    Revisando,
    /// Uma thread tira a última foto e publica.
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

/// O que o lote leva de uma fase para a seguinte depois dos executores.
struct Fechamento {
    nome: String,
    titulo: String,
    tasks: Arc<[String]>,
    items: Vec<(String, Outcome)>,
    copia: Option<Copia>,
    /// A seção GIT: só o que os executores alteraram.
    git: String,
    /// O corpo da seção CORREÇÃO: um bloco por tentativa.
    correcao: String,
    /// A seção VALIDAÇÃO da última rodada; vazia sem comandos.
    validacao: String,
    /// A seção ENTREGA; vazia até ela acontecer e numa pasta sem Git.
    entrega: String,
    /// A seção SAÚDE, medida na pasta do projeto depois da entrega; vazia sem cópia registrada (`saude.rs`).
    saude: String,
    /// Os comandos detectados no fim dos executores; valem para todas as rodadas do lote.
    comandos: Vec<String>,
    /// Quantos corretores o lote já teve.
    tentativas: usize,
    /// A foto mais recente, que diz o que o próximo corretor ou o revisor alterar.
    depois: Arc<Git>,
    logs: PathBuf,
}

impl Fechamento {
    /// As seções, na ordem do resultado; as que não aconteceram ficam de fora.
    fn secoes(&self) -> String {
        let correcao = if self.correcao.is_empty() { String::new() } else { format!("--- CORREÇÃO ---\n{}", self.correcao) };
        format!("{}{correcao}{}{}{}", self.git, self.validacao, self.entrega, self.saude)
    }

    /// Onde o lote trabalhou.
    fn dir(&self, projeto: &Path) -> PathBuf {
        self.copia.as_ref().map_or_else(|| projeto.to_path_buf(), |c| c.dir.clone())
    }

    /// Uma rodada da validação, com os logs em `logs\<rodada>`. A foto depois dela passa a ser a mais recente, e o que
    /// ela alterou é dito na seção. Devolve se algum comando falhou; sem comandos, nada roda.
    fn validar(&mut self, projeto: &Path, git_prazo: Duration) -> bool {
        if self.comandos.is_empty() {
            return false;
        }
        let dir = self.dir(projeto);
        let rodada = validacao::rodar(&dir, &self.comandos, &self.logs.join((self.tentativas + 1).to_string()), validacao::PRAZO);
        let depois = Arc::new(foto::fotografar(&dir, git_prazo));
        self.validacao = rodada.secao;
        if let Some(nomes) = foto::alterados_entre(&self.depois, &depois) {
            let _ = writeln!(self.validacao, "a validação alterou arquivos: {nomes}");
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

/// O assunto de um lote que veio sem ele.
pub(super) fn titulo_das_tarefas(tasks: &[String]) -> String {
    tasks.first().map(|t| title(t)).unwrap_or_default()
}

/// O fim de quem foi parado pelo orquestrador.
pub(super) fn interrompido() -> Outcome {
    Outcome { text: "interrompido pelo orquestrador".into(), exit: "interrompido".into(), ok: false }
}

impl Batch {
    pub(super) fn new(id: String, nome: String, tasks: Vec<String>) -> Batch {
        Batch {
            id, nome, titulo: titulo_das_tarefas(&tasks), outcomes: vec![None; tasks.len()], tasks: tasks.into(), fase: Fase::Esperando, continua: None, copia: None,
            pasta: roles::Pasta::default(), inicio: None, entregue: false, forcado: false, fechamento: None, vez: 0, desde: Instant::now(),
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

    fn ainda_e_meu(&self) -> bool {
        self.core.lock_na_epoca(self.epoch).is_some_and(|mut inner| self.lote(&mut inner).is_some())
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

    /// Faz a cópia do lote na posição `i` da fila, ou retoma a que ele já tem, e então abre os executores.
    pub(super) fn preparar(&self, inner: &mut Inner, i: usize) {
        if let Some(mut g) = inner.batches[i].continua.take().and_then(|nome| inner.esteira.retirar(&nome)) {
            // O que o outro lote não terminou foi decisão de quem o parou: este só parte do que ele concluiu.
            g.tasks = std::mem::take(&mut g.tasks).into_iter().zip(&g.outcomes).filter(|(_, o)| o.as_ref().is_some_and(|o| o.ok)).map(|(t, _)| t).collect();
            g.outcomes.retain(|o| o.as_ref().is_some_and(|o| o.ok));
            let b = &mut inner.batches[i];
            let (id, antes) = (b.id.clone(), b.tasks.len());
            b.continuar(g, Vec::new());
            // As tarefas do outro vêm na frente, e os executores já anunciados deste seguem as deles.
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

    /// Abre um executor para cada tarefa que ainda falta. Sem nenhuma, o lote vai direto para a validação.
    fn comecar(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter_mut().find(|b| b.id == id) else { return };
        (b.fase, b.desde) = (Fase::Executores, Instant::now());
        inner.esteira.mudou = true;
        self.abrir_executores(inner, id);
        self.deliver(inner, id, None);
    }

    /// Põe na sessão um executor para cada tarefa do lote `id` que ainda falta, já no estado em que vai ficar: rodando, na fila
    /// ou esperando a escolha. O lote que ainda espera também os mostra, na fila; a vaga eles só pedem com a cópia pronta
    /// (`schedule_from`), quando isto é chamado de novo e o prompt passa a dizer onde ela está.
    pub(super) fn abrir_executores(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter().find(|b| b.id == id) else { return };
        let titulo = |i: usize| if b.tasks.len() == 1 { b.titulo.clone() } else { title(&b.tasks[i]) };
        let faltam: Vec<_> = (0..b.tasks.len()).filter(|&i| b.outcomes[i].is_none()).map(|i| (i, titulo(i), roles::executor(&b.pasta, &b.tasks[i]))).collect();
        let primeiro = inner.nodes.len();
        for (index, titulo, prompt) in faltam {
            match inner.nodes.iter_mut().find(|n| n.info.batch == id && n.info.index == index && !n.info.state.is_final()) {
                Some(n) if n.info.state == NodeState::Running => {}
                Some(n) => n.prompt = prompt.into(),
                None => drop(Self::novo_no(inner, id, index, titulo, prompt)),
            }
        }
        self.schedule_from(inner, primeiro);
    }

    /// Leva o lote adiante quando a fase dele acabou: com todas as tarefas em estado final, valida e entrega; com o fim do
    /// corretor (`fim_do_app`), valida de novo; com o do revisor, fecha.
    pub(super) fn deliver(&self, inner: &mut Inner, id: &str, fim_do_app: Option<Outcome>) {
        let Some(b) = inner.batches.iter().find(|b| b.id == id) else { return };
        match (b.fase, fim_do_app) {
            (Fase::Executores, _) if b.outcomes.iter().all(Option::is_some) => {
                let falta = b.outcomes.iter().flatten().filter(|o| !o.ok).count();
                if falta == 0 || b.forcado {
                    self.concluir(inner, id);
                } else {
                    let motivo = if b.tasks.len() == 1 { "a tarefa não terminou".into() } else { format!("{falta} de {} tarefas não terminaram", b.tasks.len()) };
                    self.interromper(inner, id, motivo, false);
                }
            }
            (Fase::Corrigindo, Some(fim)) => self.revalidar(inner, id, fim),
            (Fase::Revisando, Some(fim)) => self.fechar(inner, id, fim),
            _ => {}
        }
    }

    fn fechamento(inner: &Inner, b: &Batch) -> Fechamento {
        Fechamento {
            nome: b.nome.clone(), titulo: b.titulo.clone(), tasks: b.tasks.clone(), items: b.items(), copia: b.copia.clone(), git: String::new(), correcao: String::new(),
            validacao: String::new(), entrega: String::new(), saude: String::new(), comandos: Vec::new(), tentativas: 0, depois: sem_foto(),
            logs: inner.session.as_ref().map(|s| s.dir.join("validacao").join(&b.id)).unwrap_or_default(),
        }
    }

    /// Os executores terminaram: a foto do fim (a seção GIT) e, se o lote alterou alguma coisa, a validação com os comandos
    /// que o manifesto sugere agora e a entrega. A foto sai antes de juntar o que mudou na pasta: ela só tem o que é do lote.
    fn concluir(&self, inner: &mut Inner, id: &str) {
        let Some(b) = inner.batches.iter().find(|b| b.id == id) else { return };
        let (inicio, forcado) = (b.inicio.clone().unwrap_or_else(sem_foto), b.forcado);
        let (mut f, detectar) = (Self::fechamento(inner, b), inner.detectar);
        self.em_thread(inner, id, Fase::Validando, move |core, guarda| {
            let dir = f.dir(&guarda.projeto);
            if let Some(Err(e)) = f.copia.as_ref().map(Copia::assentar) {
                return core.nao_entregue(guarda, f, format!("o Git da cópia falhou: {e}"));
            }
            let fim = foto::fotografar(&dir, core.git_prazo);
            f.git = foto::secao(&inicio, &fim);
            // Na cópia o que conta é a diferença para a base, que inclui o que um lote retomado já trazia.
            let mudou = match (&f.copia, &fim) {
                (Some(_), Git::Repo(fim)) => !fim.sujos.is_empty(),
                _ => foto::lote_alterou(&inicio, &fim),
            };
            f.depois = Arc::new(fim);
            if !mudou {
                f.saude = core.secao_saude();
                let text = format_result(&f.items, &(f.secoes() + "--- REVISÃO ---\n(sem revisão: o lote não alterou arquivos)\n"));
                if let Some(mut inner) = core.lock_na_epoca(guarda.epoch) {
                    if guarda.lote(&mut inner).is_some() {
                        core.encerrar(&mut inner, &guarda.id, Fim::SemMudancas, text);
                    }
                }
                return;
            }
            f.comandos = if forcado { Vec::new() } else { detectar(&dir) };
            core.validar_e_entregar(guarda, f);
        });
    }

    /// Traz para a cópia o que mudou na pasta do projeto, valida o conjunto e o leva para lá. É um lote por vez: cada um valida
    /// em cima do que o anterior entregou. A pasta que muda durante a validação (edição à mão, um commit) a faz recomeçar.
    fn validar_e_entregar(&self, guarda: Guarda, mut f: Fechamento) {
        let vez = self.entrega.lock().unwrap_or_else(|e| e.into_inner());
        let mut voltas = 0;
        let falha = loop {
            if !guarda.ainda_e_meu() {
                return;
            }
            if let Err(motivo) = self.trazer(&guarda, &mut f) {
                break Some(motivo);
            }
            if f.validar(&guarda.projeto, self.git_prazo) {
                drop(vez);
                return self.corrigir_ou_revisar(guarda, f, true);
            }
            if f.copia.is_none() {
                break None;
            }
            match self.passar(&guarda, &mut f, voltas == VOLTAS) {
                Ok(true) => break None,
                Err(motivo) if voltas == VOLTAS => break Some(motivo),
                _ => voltas += 1,
            }
        };
        drop(vez);
        if let Some(motivo) = falha {
            return self.nao_entregue(guarda, f, motivo);
        }
        if f.copia.is_some() {
            f.entrega = format!("--- ENTREGA ---\nLote {} entregue: o trabalho dele já está na pasta do projeto.\n", f.nome);
        }
        // Depois da entrega: a medida é da pasta do projeto.
        f.saude = self.secao_saude();
        self.corrigir_ou_revisar(guarda, f, false);
    }

    /// Junta à cópia o que mudou na pasta do projeto desde a base dela.
    fn trazer(&self, guarda: &Guarda, f: &mut Fechamento) -> Result<(), String> {
        let Some(c) = &mut f.copia else { return Ok(()) };
        let cofre = c.dir.parent().unwrap_or(&c.dir).to_path_buf();
        let pasta = {
            let _pasta = self.travar_pasta(ESPERA_DO_LOTE)?;
            copia::fotografar(&guarda.projeto, &Indice::novo(&cofre), true)?
        };
        let feito = c.atualizar(&pasta, &Indice::novo(&cofre));
        self.registrar_copia(guarda, c);
        feito?;
        f.depois = Arc::new(foto::fotografar(&c.dir, self.git_prazo));
        sem_conflito(c)
    }

    /// Passa o trabalho da cópia para a pasta do projeto. `Ok(false)` quando a pasta mudou desde que a cópia foi validada;
    /// com `mesmo_assim`, a mudança entra na cópia e o conjunto passa sem outra validação.
    fn passar(&self, guarda: &Guarda, f: &mut Fechamento, mesmo_assim: bool) -> Result<bool, String> {
        let Some(c) = &mut f.copia else { return Ok(true) };
        let cofre = c.dir.parent().unwrap_or(&c.dir).to_path_buf();
        let (da_pasta, da_copia) = (Indice::novo(&cofre), Indice::novo(&cofre));
        let _pasta = self.travar_pasta(ESPERA_DO_LOTE)?;
        let pasta = copia::fotografar(&guarda.projeto, &da_pasta, true)?;
        if !copia::iguais(&c.dir, &pasta, &c.base)? {
            if !mesmo_assim {
                return Ok(false);
            }
            let feito = c.atualizar(&pasta, &da_copia);
            self.registrar_copia(guarda, c);
            feito?;
            sem_conflito(c)?;
            f.validacao += "a pasta do projeto seguiu mudando durante a validação; o conjunto final entrou sem outra rodada\n";
        }
        let lote = copia::fotografar(&c.dir, &da_copia, false)?;
        // Marcado antes: daqui em diante quem para o lote já o encontra entregue.
        let marcar = |entregue: bool| {
            let Some(mut inner) = self.lock_na_epoca(guarda.epoch) else { return false };
            inner.esteira.mudou = true;
            guarda.lote(&mut inner).map(|b| b.entregue = entregue).is_some()
        };
        if !marcar(true) {
            return Ok(false);
        }
        copia::aplicar(&guarda.projeto, &da_pasta, &pasta, &lote).inspect_err(|_| {
            marcar(false);
        })?;
        Ok(true)
    }

    /// Guarda no lote a base nova da cópia: é ela que a retomada usa.
    fn registrar_copia(&self, guarda: &Guarda, copia: &Copia) {
        if let Some(mut inner) = self.lock_na_epoca(guarda.epoch) {
            if let Some(b) = guarda.lote(&mut inner) {
                b.copia = Some(copia.clone());
                inner.esteira.mudou = true;
            }
        }
    }

    /// O corretor terminou: a tentativa dele na seção CORREÇÃO e, se ele alterou alguma coisa (ou sem as fotos para saber), a
    /// validação e a entrega de novo.
    fn revalidar(&self, inner: &mut Inner, id: &str, fim: Outcome) {
        let Some(mut f) = inner.batches.iter_mut().find(|b| b.id == id).and_then(|b| b.fechamento.take()) else { return };
        self.em_thread(inner, id, Fase::Validando, move |core, guarda| {
            let _ = f.copia.as_ref().map(Copia::assentar);
            let depois = Arc::new(foto::fotografar(&f.dir(&guarda.projeto), core.git_prazo));
            let alterou = foto::alterados_entre(&f.depois, &depois);
            // Sem as fotos não dá para saber o que o corretor fez: conta como alterado, mas não ganha outra tentativa.
            let sem_fotos = matches!((&*f.depois, &*depois), (Git::Sem(_), _) | (_, Git::Sem(_)));
            let mudou = match &alterou {
                Some(m) => format!("o corretor alterou: {m}"),
                None if sem_fotos => "(sem as fotos do Git, não se sabe o que o corretor alterou)".into(),
                None => "o corretor não alterou arquivos".into(),
            };
            let _ = writeln!(f.correcao, "tentativa {}/{TENTATIVAS}:\n{}\n{mudou}", f.tentativas, relato("corretor", &fim));
            f.depois = depois;
            if alterou.is_none() {
                f.tentativas = TENTATIVAS;
            }
            if alterou.is_some() || sem_fotos {
                core.validar_e_entregar(guarda, f);
            } else {
                // Um corretor que não mexeu em nada deixa a validação como estava.
                core.corrigir_ou_revisar(guarda, f, true);
            }
        });
    }

    /// Abre um corretor quando a validação falhou e ainda cabe tentativa; sem ela, o lote não entra. Com ela boa, o revisor.
    fn corrigir_ou_revisar(&self, guarda: Guarda, mut f: Fechamento, falhou: bool) {
        let resultado = corpo_do_resultado(&f.items, &f.secoes());
        let (titulo, prompt, fase) = if falhou && f.tentativas < TENTATIVAS {
            f.tentativas += 1;
            (format!("Correção: {}", f.titulo), roles::corretor(&f.tasks, &resultado), Fase::Corrigindo)
        } else if falhou && f.copia.is_some() {
            return self.nao_entregue(guarda, f, "a validação falhou".into());
        } else {
            (format!("Revisão: {}", f.titulo), roles::revisor(&f.tasks, &resultado), Fase::Revisando)
        };
        let Some(mut inner) = self.lock_na_epoca(guarda.epoch) else { return };
        let Some(b) = guarda.lote(&mut inner) else { return };
        let index = f.tasks.len();
        (b.fase, b.vez, b.desde, b.fechamento) = (fase, 0, Instant::now(), Some(f));
        inner.esteira.mudou = true;
        // O índice depois do das tarefas é o que diz ao `finish` que este nó é do app.
        Self::novo_no(&mut inner, &guarda.id, index, titulo, prompt);
        let primeiro = inner.nodes.len() - 1;
        self.schedule_from(&mut inner, primeiro);
    }

    /// O lote não entrou na pasta do projeto: a cópia fica guardada, e o resultado diz por quê.
    fn nao_entregue(&self, guarda: Guarda, mut f: Fechamento, motivo: String) {
        f.entrega = secao_nao_entregue(&f.nome, &motivo);
        let text = format_result(&f.items, &(f.secoes() + "--- REVISÃO ---\n(sem revisão: o lote não entrou na pasta do projeto)\n"));
        let Some(mut inner) = self.lock_na_epoca(guarda.epoch) else { return };
        if guarda.lote(&mut inner).is_some() {
            self.encerrar(&mut inner, &guarda.id, Fim::Guardado(motivo), text);
        }
    }

    /// O revisor terminou: a foto depois dele diz se ele alterou alguma coisa, e o resultado sai.
    fn fechar(&self, inner: &mut Inner, id: &str, fim: Outcome) {
        let Some(f) = inner.batches.iter_mut().find(|b| b.id == id).and_then(|b| b.fechamento.take()) else { return };
        self.em_thread(inner, id, Fase::Fechando, move |core, guarda| {
            let depois = foto::fotografar(&f.dir(&guarda.projeto), core.git_prazo);
            let mut secao = format!("--- REVISÃO ---\n{}\n", relato("revisor", &fim));
            if !fim.text.contains(VEREDITO) {
                secao += "REVISÃO INCOMPLETA: o revisor não deu veredito\n";
            }
            if let Some(mudou) = foto::alterados_entre(&f.depois, &depois) {
                let _ = writeln!(secao, "REVISÃO INVÁLIDA: o revisor alterou {mudou}");
            }
            let text = format_result(&f.items, &(f.secoes() + &secao));
            let Some(mut inner) = core.lock_na_epoca(guarda.epoch) else { return };
            if guarda.lote(&mut inner).is_some() {
                core.encerrar(&mut inner, &guarda.id, Fim::Entregue, text);
            }
        });
    }

    /// Encerra na hora, sem validar nem entregar, um lote que já começou: quem ainda roda morre, e a cópia fica guardada com o
    /// `motivo` (ou é apagada, com `descartar`). Quem quiser esperar o resultado sair usa a thread devolvida.
    pub(super) fn interromper(&self, inner: &mut Inner, id: &str, motivo: String, descartar: bool) -> Option<JoinHandle<()>> {
        for i in 0..inner.nodes.len() {
            if inner.nodes[i].info.batch == id && !inner.nodes[i].info.state.is_final() {
                self.encerrar_no(inner, i, NodeState::Stopped);
            }
        }
        let b = inner.batches.iter().find(|b| b.id == id)?;
        let (mut f, inicio) = (Self::fechamento(inner, b), b.inicio.clone().unwrap_or_else(sem_foto));
        self.em_thread(inner, id, Fase::Fechando, move |core, guarda| {
            let _ = f.copia.as_ref().map(Copia::assentar);
            f.git = foto::secao(&inicio, &foto::fotografar(&f.dir(&guarda.projeto), core.git_prazo));
            f.entrega = match &f.copia {
                None => format!("--- ENTREGA ---\nLote {} parado: {motivo}. Sem Git não há cópia: o que ele fez está na pasta do projeto.\n", f.nome),
                Some(_) if descartar => format!("--- ENTREGA ---\nLote {} parado: {motivo}. A cópia com o trabalho dele foi apagada.\n", f.nome),
                Some(_) => secao_nao_entregue(&f.nome, &motivo),
            };
            let text = format_result(&f.items, &f.secoes());
            let fim = if descartar { Fim::Descartado } else { Fim::Guardado(motivo) };
            let Some(mut inner) = core.lock_na_epoca(guarda.epoch) else { return };
            if guarda.lote(&mut inner).is_some() {
                core.encerrar(&mut inner, &guarda.id, fim, text);
            }
        })
    }

    /// Fim do lote `id`: ele sai da esteira, a cópia é guardada ou apagada e o resultado `text` é publicado.
    pub(super) fn encerrar(&self, inner: &mut Inner, id: &str, fim: Fim, text: String) {
        let Some(i) = inner.batches.iter().position(|b| b.id == id) else { return };
        let b = inner.batches.remove(i);
        // Os de um lote que nem chegou a começar ainda estão na fila.
        for i in 0..inner.nodes.len() {
            if inner.nodes[i].info.batch == id && !inner.nodes[i].info.state.is_final() {
                self.encerrar_no(inner, i, NodeState::Stopped);
            }
        }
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
        inner.esteira.terminou(&b.nome, b.titulo.clone(), b.tasks.len(), situacao);
        self.apagar_copia(inner, b.copia);
        self.publish(inner, b.id, text);
    }
}

fn secao_nao_entregue(nome: &str, motivo: &str) -> String {
    format!("--- ENTREGA ---\nLote {nome} NÃO entregue: {motivo}. A pasta do projeto não mudou, e o trabalho ficou guardado na cópia dele: `delegar` com `lote` \"{nome}\" continua dali.\n")
}

/// Recusa a entrega enquanto um arquivo da cópia tiver as marcas de conflito.
fn sem_conflito(c: &Copia) -> Result<(), String> {
    let presos = c.sem_resolver();
    if presos.is_empty() {
        return Ok(());
    }
    Err(format!(
        "ele conflita com o que mudou na pasta do projeto em {}. Esses arquivos estão na cópia com as marcas do Git: acima de `=======`, o que está na pasta; abaixo, o deste lote",
        foto::resumo(presos.iter())
    ))
}
