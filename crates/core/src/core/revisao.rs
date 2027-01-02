//! O `commitar` do Coordenador: a suíte do projeto roda uma vez, um revisor lê tudo o que vai entrar, um agente conserta o que os
//! dois apontarem e o revisor relê só o que mudou. O commit só sai com o veredito bom. É uma revisão por commit, e não por lote, e
//! quem a cobra é a ferramenta.
//!
//! Tudo acontece na própria pasta do projeto, onde a compilação já está feita. Enquanto isso os lotes seguem trabalhando nas cópias
//! deles, mas nenhum entrega (`lote.rs`): o que o revisor leu é o que entra.
use super::*;
use crate::agents::delegate::Commit;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver};

/// Quantas vezes o revisor relê o que mudou depois do que ele já tinha lido.
const RELEITURAS: usize = 3;
/// Até quantos caracteres das tarefas entregues vão ao revisor; das que passam disso vai só o título.
const PEDIDO_MAX: usize = 24_000;
/// Como o Coordenador o chama em `parar`, e como ele aparece em `esteira`.
pub(super) const ALVO: &str = "commit";
const SEM_COMMIT: &str = "O commit NÃO foi feito";

/// O commit em revisão.
pub(super) struct EmCommit {
    pub id: String,
    pub titulo: String,
    pub desde: Instant,
    /// Ligado quando o Coordenador o para e quando ele sai da sessão, que também pode estar fechando: a suíte para junto.
    parar: Arc<AtomicBool>,
    /// O `git commit` já está rodando: não dá mais para parar.
    gravando: bool,
}

impl Drop for EmCommit {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::Relaxed);
    }
}

/// A vez do commit `id`. Ao sair de escopo, inclusive num pânico, ela solta os lotes que esperam, fecha os agentes da revisão e
/// publica o `texto`.
struct Vez {
    core: Core,
    epoch: u64,
    id: String,
    texto: String,
}

impl Drop for Vez {
    fn drop(&mut self) {
        let mut inner = self.core.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.epoch != self.epoch {
            return;
        }
        inner.commit = None;
        self.core.encerrar_nos(&mut inner, &self.id, NodeState::Done);
        self.core.publish(&inner, self.id.clone(), format!("{}\n{FIM}", self.texto.trim_end()));
    }
}

/// Um agente aberto para a revisão, e por onde chega o fim da rodada dele.
struct Aberto {
    id: String,
    fim: Receiver<Outcome>,
}

/// Documentação: não há o que quebrar, e um revisor só gastaria tempo e token.
fn so_texto(caminho: &str) -> bool {
    let nome = caminho.rsplit('/').next().unwrap_or(caminho).to_lowercase();
    let licenca = nome.starts_with("license") && (!nome.contains('.') || nome.ends_with(".txt"));
    licenca || [".md", ".markdown", ".rst", ".adoc"].iter().any(|fim| nome.ends_with(fim))
}

/// Se o revisor aprovou. `Err` quando ele não chegou a dizer.
fn aprovou(fim: &Outcome) -> Result<bool, String> {
    let veredito = fim.text.lines().rfind(|l| l.contains(VEREDITO)).filter(|_| fim.ok);
    veredito.map(|l| !l.contains("PROBLEMA")).ok_or_else(|| format!("{SEM_COMMIT}: o revisor terminou sem veredito ({}).\n{}", fim.exit, fim.text))
}

/// As tarefas que originaram o commit, as mais novas inteiras.
fn pedido(tarefas: &[String]) -> Vec<String> {
    let mut resta = PEDIDO_MAX;
    let mut out: Vec<String> = tarefas.iter().rev().map(|t| {
        let n = t.chars().count();
        if n > resta { title(t) } else { resta -= n; t.trim().to_string() }
    }).collect();
    out.reverse();
    out
}

impl Core {
    pub(super) fn commit_em_curso(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).commit.is_some()
    }

    /// Começa o commit `id` numa thread; o resultado sai como o de um lote.
    pub(super) fn abrir_commit(&self, inner: &mut Inner, id: String, c: Commit) -> Result<(), String> {
        if inner.commit.is_some() {
            return Err("Nada foi feito: já há um commit em revisão, e o resultado dele chega sozinho.".into());
        }
        let parar = Arc::new(AtomicBool::new(false));
        inner.commit = Some(EmCommit { id: id.clone(), titulo: title(&c.mensagem), desde: Instant::now(), parar: parar.clone(), gravando: false });
        let (epoch, sessao, tarefas) = (inner.epoch, inner.foto_sessao.clone(), pedido(&inner.sem_commit));
        let mut vez = Vez { core: self.clone(), epoch, id, texto: format!("{SEM_COMMIT}: um erro interno do app o parou.") };
        std::thread::spawn(move || {
            let feito = vez.core.commit_revisado(epoch, &vez.id, &c, &sessao, &tarefas, &parar);
            if let (Ok(_), Some(mut inner)) = (&feito, vez.core.lock_na_epoca(epoch)) {
                inner.sem_commit.clear();
            }
            // Parado, o erro que a thread viu é só consequência disso.
            let parado = parar.load(Ordering::Relaxed);
            vez.texto.clone_from(&feito.unwrap_or_else(|e| if parado { format!("{SEM_COMMIT}: parado pelo Coordenador.") } else { e }));
        });
        Ok(())
    }

    /// Para o commit em revisão, a pedido do Coordenador.
    pub(super) fn parar_commit(&self, inner: &mut Inner) -> Result<String, String> {
        let c = inner.commit.as_ref().ok_or("Não há commit em revisão.")?;
        if c.gravando {
            return Err("A revisão acabou e o commit já está sendo gravado: não dá mais para parar. O resultado chega em seguida.".into());
        }
        c.parar.store(true, Ordering::Relaxed);
        let id = c.id.clone();
        self.encerrar_nos(inner, &id, NodeState::Stopped);
        Ok("Commit parado: ele não vai sair, e o resultado chega em seguida.".into())
    }

    fn commit_revisado(&self, epoch: u64, id: &str, c: &Commit, sessao: &Git, tarefas: &[String], parar: &Arc<AtomicBool>) -> Result<String, String> {
        let (dir, sessao_dir, detectar) = {
            let inner = self.lock_na_epoca(epoch).ok_or("A sessão terminou.")?;
            (PathBuf::from(inner.project.clone().ok_or(SEM_PROJETO)?), inner.session.as_ref().map(|s| s.dir.clone()).unwrap_or_default(), inner.detectar)
        };
        let fotografar = || self.na_pasta(ESPERA_DO_COMMIT, |dir| Ok(foto::fotografar(dir, self.git_prazo)));
        let segue = || if parar.load(Ordering::Relaxed) { Err(format!("{SEM_COMMIT}: parado.")) } else { Ok(()) };
        let commitar = || {
            self.na_pasta(ESPERA_DO_COMMIT, |dir| {
                {
                    // No mesmo lock de `parar_commit`: ou ele chega antes, ou já encontra o commit sendo gravado.
                    let mut inner = self.lock_na_epoca(epoch).ok_or("A sessão terminou.")?;
                    segue()?;
                    inner.commit.as_mut().ok_or("A sessão terminou.")?.gravando = true;
                }
                commit::commitar(dir, sessao, &c.mensagem, &sessao_dir.join(format!("{id}.msg")))
            })
        };
        let mut visto = fotografar()?;
        let mut arquivos = commit::o_que_entra(sessao, &visto)?.incluir;
        if c.sem_revisao || arquivos.iter().all(|a| so_texto(a)) {
            return commitar();
        }

        let (comandos, logs) = (detectar(&dir), sessao_dir.join("validacao").join(id));
        let suite = {
            let (dir, comandos, logs, parar) = (dir.clone(), comandos.clone(), logs.join("1"), parar.clone());
            std::thread::spawn(move || validacao::rodar(&dir, &comandos, &logs, validacao::PRAZO, &parar))
        };
        let assunto = title(&c.mensagem);
        let prompt = roles::revisao(&c.mensagem, &arquivos, tarefas, !comandos.is_empty());
        let revisor = self.abrir_agente(epoch, id, Tipo::Revisor, format!("Revisão: {assunto}"), prompt);
        let fim = revisor.as_ref().map_err(Clone::clone).and_then(|r| r.esperar());
        let suite = suite.join().map_err(|_| format!("{SEM_COMMIT}: a suíte do projeto não pôde ser rodada."))?;
        segue()?;
        let (revisor, mut fim) = (revisor?, fim?);

        let suite_dela = if comandos.is_empty() { "" } else { suite.secao.as_str() };
        // O que foi apontado e consertado, e o que mudou sem ninguém ter sido chamado a consertar.
        let (mut nota, mut no_meio) = (String::new(), String::new());
        for _ in 0..=RELEITURAS {
            let bom = aprovou(&fim)?;
            let falhou = nota.is_empty() && !suite.falharam.is_empty();
            if !bom || falhou {
                let revisao = if bom { String::new() } else { format!("--- REVISÃO ---\n{}\n", fim.text.trim_end()) };
                let apontou = revisao + if falhou { suite_dela } else { "" };
                if !nota.is_empty() {
                    return Err(format!("{SEM_COMMIT}: o problema continua depois do conserto.\n{apontou}{nota}"));
                }
                let agente = self.abrir_agente(epoch, id, Tipo::Implementador, format!("Correção: {assunto}"), roles::conserto(&apontou))?;
                let feito = agente.esperar()?;
                self.fechar_agente(epoch, &agente.id);
                nota = format!("{apontou}--- CONSERTO ---\n{}\n", feito.text.trim_end());
                if !feito.ok {
                    return Err(format!("{SEM_COMMIT}: o conserto não terminou.\n{nota}"));
                }
                // Só o que tinha falhado: o resto já passou, e quem conserta roda os testes do que mexeu.
                let outra = validacao::rodar(&dir, &suite.falharam, &logs.join("2"), validacao::PRAZO, parar);
                if !outra.falharam.is_empty() {
                    return Err(format!("{SEM_COMMIT}: a suíte continua falhando depois do conserto.\n{nota}{}", outra.secao));
                }
            }
            segue()?;
            // Só conta o que vai no commit: o resto da pasta o usuário pode estar mexendo.
            let agora = fotografar()?;
            arquivos.extend(commit::o_que_entra(sessao, &agora)?.incluir);
            let mudou = foto::alterados_entre(&visto, &agora, &arquivos);
            visto = agora;
            match mudou {
                None if !bom => return Err(format!("{SEM_COMMIT}: o agente não alterou nada.\n{nota}")),
                None => {
                    let revisao = if nota.is_empty() { format!("Revisado: nenhum problema.\n{no_meio}{suite_dela}") } else { format!("Revisado. O que foi consertado antes de entrar:\n{nota}{no_meio}") };
                    return commitar().map(|texto| texto + &revisao);
                }
                Some(mudou) => {
                    if bom && !falhou {
                        no_meio += &format!("Mudou durante a revisão, e o revisor releu: {mudou}\n");
                    }
                    fim = self.outra_rodada(epoch, &revisor.id, roles::releitura(&mudou)).ok_or_else(|| format!("{SEM_COMMIT}: a revisão foi interrompida."))?;
                }
            }
        }
        Err(format!("{SEM_COMMIT}: os arquivos não pararam de mudar durante a revisão. Chame `commitar` de novo.\n{nota}"))
    }

    /// Abre um agente na pasta do projeto, para o commit `id`. Ele segue aberto depois da rodada, até alguém o fechar.
    fn abrir_agente(&self, epoch: u64, id: &str, tipo: Tipo, titulo: String, prompt: String) -> Result<Aberto, String> {
        let (tx, fim) = channel();
        let mut inner = self.lock_na_epoca(epoch).ok_or("A sessão terminou.")?;
        // Depois de um `parar`, ninguém mais encerraria este.
        if inner.commit.as_ref().is_none_or(|c| c.parar.load(Ordering::Relaxed)) {
            return Err(format!("{SEM_COMMIT}: parado."));
        }
        let agente = Self::novo_no(&mut inner, id, 0, tipo, titulo, prompt);
        let ultimo = inner.nodes.len() - 1;
        inner.nodes[ultimo].rodada = Some(tx);
        self.schedule_from(&mut inner, ultimo);
        Ok(Aberto { id: agente, fim })
    }

    fn fechar_agente(&self, epoch: u64, id: &str) {
        let Some(mut inner) = self.lock_na_epoca(epoch) else { return };
        if let Some(i) = inner.nodes.iter().position(|n| n.info.id == id && !n.info.state.is_final()) {
            self.encerrar_no(&mut inner, i, NodeState::Done);
        }
    }
}

impl Aberto {
    fn esperar(&self) -> Result<Outcome, String> {
        self.fim.recv().map_err(|_| format!("{SEM_COMMIT}: o agente foi encerrado."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_veredito_e_a_ultima_linha_que_o_diz() {
        let fim = |text: &str, ok| Outcome { text: text.into(), exit: "0".into(), ok };
        assert_eq!(aprovou(&fim("a.rs:3 quebra\nVEREDITO: PROBLEMAS", true)), Ok(false));
        assert_eq!(aprovou(&fim("antes era VEREDITO: PROBLEMAS\n**VEREDITO: OK**\n", true)), Ok(true));
        assert!(aprovou(&fim("olhei tudo", true)).unwrap_err().contains("sem veredito"));
        assert!(aprovou(&fim("VEREDITO: OK", false)).is_err(), "quem foi parado não aprova");
    }

    #[test]
    fn so_documentacao_passa_sem_revisor() {
        assert!(["README.md", "docs/a.rst", "LICENSE", "LICENSE-MIT", "license.txt"].iter().all(|a| so_texto(a)));
        assert!(!["src/a.rs", "requirements.txt", "CMakeLists.txt", "a.md.py", "src/license.rs", "license_key.py"].iter().any(|a| so_texto(a)));
    }

    #[test]
    fn as_tarefas_mais_novas_vao_inteiras() {
        let longa = format!("Velha\n{}", "x".repeat(PEDIDO_MAX));
        assert_eq!(pedido(&[longa, "Nova\ndetalhe".into()]), ["Velha", "Nova\ndetalhe"]);
    }
}
