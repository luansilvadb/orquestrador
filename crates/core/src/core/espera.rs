//! A espera de um executor Claude que terminou a rodada com tarefa em segundo plano. Medido no Claude Code 2.1.358: parado, ele
//! não escreve nada na tela e gasta uns 0,02 núcleo com os processos dele; acordado, escreve milhares de bytes por segundo.
use super::*;

/// Os prazos do laço da sessão; os testes encurtam.
#[derive(Clone, Copy)]
pub(super) struct Prazos {
    /// Sem escrever nada na tela por este tempo, o executor que roda parece travado: os dois CLIs animam a tela enquanto
    /// trabalham.
    pub silencio: Duration,
    /// Quanto uma tarefa em segundo plano pode ficar parada: um servidor esquecido não segura o lote para sempre.
    pub fundo: Duration,
    /// Quanto o executor tem para escrever o relato final que o app pede depois disso.
    pub relato: Duration,
    /// De quanto em quanto tempo o orquestrador é avisado de uma tarefa que segue trabalhando.
    pub longa: Duration,
    /// O tamanho de cada medida da tela e da CPU.
    pub janela: Duration,
}

impl Prazos {
    pub const REAIS: Prazos = Prazos {
        silencio: Duration::from_secs(5 * 60),
        fundo: Duration::from_secs(20 * 60),
        relato: Duration::from_secs(5 * 60),
        longa: Duration::from_secs(60 * 60),
        janela: Duration::from_secs(60),
    };
}

/// A partir de quantos bytes na tela, numa janela, o próprio executor voltou a trabalhar; menos que isso é um retoque.
const TELA_VIVA: usize = 1_000;
/// A partir de quantos núcleos, em média numa janela, a tarefa em segundo plano está trabalhando.
const CPU_VIVA: f64 = 0.1;

/// O `Stop` com tarefa em segundo plano, como foi lido do disco.
pub(super) struct Fundo {
    pub id: String,
    pub dir: PathBuf,
    pub sinal: PathBuf,
    pub relato: String,
    pub tarefas: Vec<String>,
}

pub(super) struct Espera {
    /// O arquivo do `Stop` que a abriu.
    sinal: PathBuf,
    /// Desde quando o próprio executor só espera.
    desde: Instant,
    /// Desde quando a tarefa também está parada.
    parada: Instant,
    /// A última medida: quando, o que a tela já escreveu e a CPU que os processos já gastaram.
    medida: (Instant, usize, Duration),
    /// Quando o app pediu o relato final.
    pedido: Option<Instant>,
    /// Quantos avisos o orquestrador já recebeu dela.
    avisos: u32,
}

#[derive(Debug, PartialEq)]
enum Passo {
    Nada,
    Pedir,
    Avisar,
    Encerrar,
}

impl Espera {
    fn nova(sinal: PathBuf, tela: usize, cpu: Duration, agora: Instant) -> Espera {
        Espera { sinal, desde: agora, parada: agora, medida: (agora, tela, cpu), pedido: None, avisos: 0 }
    }

    fn passo(&mut self, tela: usize, cpu: Duration, agora: Instant, prazos: &Prazos) -> Passo {
        let (quando, tela_antes, cpu_antes) = self.medida;
        let janela = agora.duration_since(quando);
        if tela.saturating_sub(tela_antes) >= TELA_VIVA {
            // Sem esperar a janela: quem acorda no fim do prazo não pode receber o pedido.
            (self.medida, self.desde, self.parada, self.avisos) = ((agora, tela, cpu), agora, agora, 0);
        } else if janela >= prazos.janela {
            if cpu.saturating_sub(cpu_antes) >= janela.mul_f64(CPU_VIVA) {
                self.parada = agora;
            }
            self.medida = (agora, tela, cpu);
        }
        if let Some(pedido) = self.pedido {
            return if agora.duration_since(pedido) >= prazos.relato { Passo::Encerrar } else { Passo::Nada };
        }
        if agora.duration_since(self.parada) >= prazos.fundo {
            self.pedido = Some(agora);
            return Passo::Pedir;
        }
        if agora.duration_since(self.desde) >= prazos.longa * (self.avisos + 1) {
            self.avisos += 1;
            return Passo::Avisar;
        }
        Passo::Nada
    }
}

impl Core {
    /// Uma volta da espera do executor de `f`. O prazo só corre com a tarefa parada; vencido, o app pede o relato final uma vez,
    /// e devolve o fim do executor quando o relato chega ou não vem. A tarefa que segue trabalhando não tem prazo: quem decide
    /// é o orquestrador, avisado de tempos em tempos.
    pub(super) fn esperar_fundo(&self, inner: &mut Inner, f: Fundo) -> Option<(String, NodeState, Outcome)> {
        let (agora, prazos) = (Instant::now(), inner.prazos);
        let slot = inner.slots.get(&f.id)?;
        let (buffer, size) = (slot.buffer.clone(), slot.size);
        let tela = buffer.lock().unwrap_or_else(|e| e.into_inner()).data.len();
        let cpu = slot.term.as_ref().and_then(Term::cpu).unwrap_or_default();
        let n = inner.nodes.iter_mut().find(|n| n.info.id == f.id && n.info.state == NodeState::Running)?;
        let (lote, indice) = (n.info.batch.clone(), n.info.index);
        // Outra rodada que termina ainda com a tarefa abre outra espera; depois do pedido, ela é o relato.
        let outra = n.espera.as_ref().is_none_or(|e| e.sinal != f.sinal);
        let respondeu = outra && n.espera.as_ref().is_some_and(|e| e.pedido.is_some());
        if outra && !respondeu {
            n.espera = Some(Espera::nova(f.sinal, tela, cpu, agora));
        }
        let espera = n.espera.as_mut()?;
        let passo = if respondeu { Passo::Encerrar } else { espera.passo(tela, cpu, agora, &prazos) };
        let ha = esteira::duracao(agora.duration_since(espera.desde));
        match passo {
            Passo::Nada => {}
            Passo::Pedir => {
                let revisor = inner.batches.iter().any(|b| b.id == lote && b.fase == lote::Fase::Revisando && b.tasks.len() == indice);
                let core = self.clone();
                std::thread::spawn(move || core.tela_do_executor(&f.id, &[crate::agents::roles::pedido_do_relato(revisor), "enter".into()]).map(drop));
            }
            Passo::Avisar => {
                let (core, epoch) = (self.clone(), inner.epoch);
                std::thread::spawn(move || {
                    let tela = texto_da_tela(&buffer, size);
                    let motivo = format!("espera há {ha} uma tarefa em segundo plano que segue trabalhando; veja se ela devia demorar tanto:\n{}\n", f.tarefas.join("\n"));
                    if let Some(mut inner) = core.lock_na_epoca(epoch) {
                        core.avisar(&mut inner, &f.id, &motivo, &tela);
                    }
                });
            }
            Passo::Encerrar => {
                let minutos = prazos.fundo.as_secs() / 60;
                let texto = format!("{}\n\nTarefas em segundo plano encerradas pelo app após {minutos} min paradas:\n{}", f.relato, f.tarefas.join("\n"));
                return Some((f.id, NodeState::Done, Outcome { text: limitar_relato(&f.dir, texto), exit: "0".into(), ok: true }));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O prazo só corre com tudo parado. A compilação que gasta CPU e a rodada nova, que mexe na tela, o recomeçam; a tarefa que
    /// só trabalha vira um aviso por hora, e a parada, um pedido só e o fim.
    #[test]
    fn o_prazo_so_corre_com_a_tarefa_parada() {
        const MIN: u64 = 60;
        let inicio = Instant::now();
        // Um passo por minuto até `ate`, com a CPU e a tela que cada minuto gasta; devolve o que aconteceu e em que minuto.
        let rodar = |e: &mut Espera, de: u64, ate: u64, cpu_por_min: f64, tela_por_min: usize| {
            let (_, tela, cpu) = e.medida;
            (de + 1..=ate)
                .map(|m| (m, e.passo(tela + tela_por_min * (m - de) as usize, cpu + Duration::from_secs_f64(cpu_por_min * (m - de) as f64), inicio + Duration::from_secs(m * MIN), &Prazos::REAIS)))
                .filter(|(_, p)| *p != Passo::Nada)
                .collect::<Vec<_>>()
        };
        let nova = || Espera::nova(PathBuf::new(), 0, Duration::ZERO, inicio);

        let mut servidor = nova();
        assert_eq!(rodar(&mut servidor, 0, 40, 1.2, 31), [(20, Passo::Pedir), (25, Passo::Encerrar)].into_iter().chain((26..=40).map(|m| (m, Passo::Encerrar))).collect::<Vec<_>>());

        let mut compilando = nova();
        assert_eq!(rodar(&mut compilando, 0, 130, 60., 0), [(60, Passo::Avisar), (120, Passo::Avisar)]);
        assert_eq!(rodar(&mut compilando, 130, 151, 0., 0), [(150, Passo::Pedir)], "parada, o prazo conta dali");

        let mut no_fim = nova();
        assert!(rodar(&mut no_fim, 0, 18, 0., 0).is_empty());
        for (segundo, tela) in [(19 * MIN + 10, 0), (20 * MIN, 5_000)] {
            assert_eq!(no_fim.passo(tela, Duration::ZERO, inicio + Duration::from_secs(segundo), &Prazos::REAIS), Passo::Nada, "acordou no fim do prazo");
        }

        let mut acordado = nova();
        assert!(rodar(&mut acordado, 0, 15, 0., 0).is_empty());
        assert!(rodar(&mut acordado, 15, 100, 0., 50_000).is_empty(), "a rodada nova não cai pela idade do `Stop` antigo");
        assert_eq!(rodar(&mut acordado, 100, 121, 0., 0), [(120, Passo::Pedir)]);
    }
}
