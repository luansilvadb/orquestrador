//! Atualização periódica: uma rodada por vez, a cada `ms` com a janela em foco e a cada
//! 10 s sem foco. Ganhar foco adianta a rodada; perder estica a espera em curso. `cutucar` (evento de executor) pede uma
//! rodada imediata mesmo sem foco; rajadas viram no máximo uma rodada pendente.
use futures_lite::future;
use gpui_kit::{AsyncWindowContext, Context, Subscription, Task, WeakEntity, Window};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const RITMO: Duration = Duration::from_millis(1500);
pub const SEM_FOCO: Duration = Duration::from_millis(10_000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sinal {
    Foco,
    Desfoco,
    Cutucar,
    Ritmo,
}

/// Laço vivo enquanto este valor existir.
pub struct Sondagem {
    tx: async_channel::Sender<Sinal>,
    ritmo: Rc<Cell<Duration>>,
    _laco: Task<()>,
    _foco: Subscription,
}

impl Sondagem {
    /// `rodada` devolve a tarefa de uma consulta; a próxima só sai depois que ela termina.
    pub fn iniciar<T: 'static>(
        ms: Duration,
        rodada: impl Fn(&mut T, &mut Window, &mut Context<T>) -> Task<()> + 'static,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Sondagem {
        let (tx, rx) = async_channel::unbounded::<Sinal>();
        let tx_foco = tx.clone();
        let foco = cx.observe_window_activation(window, move |_, window, _| {
            let _ = tx_foco.try_send(if window.is_window_active() { Sinal::Foco } else { Sinal::Desfoco });
        });
        let ritmo = Rc::new(Cell::new(ms));
        let ms = ritmo.clone();
        let laco = cx.spawn_in(window, async move |this: WeakEntity<T>, cx: &mut AsyncWindowContext| loop {
            while rx.try_recv().is_ok() {}
            let Ok(tarefa) = this.update_in(cx, |this, window, cx| rodada(this, window, cx)) else { break };
            tarefa.await;
            // Cutucada durante a rodada: a próxima sai logo depois.
            let mut pendente = false;
            while let Ok(s) = rx.try_recv() {
                pendente |= s == Sinal::Cutucar;
            }
            if pendente {
                continue;
            }
            let mut ativa = cx.update(|window, _| window.is_window_active()).unwrap_or(true);
            let inicio = Instant::now();
            let mut espera = if ativa { ms.get() } else { SEM_FOCO };
            loop {
                let resto = espera.saturating_sub(inicio.elapsed());
                let timer = cx.background_executor().timer(resto);
                let sinal = future::or(async { timer.await; None }, async { rx.recv().await.ok() }).await;
                match sinal {
                    None => break,
                    Some(Sinal::Foco | Sinal::Cutucar) => break,
                    Some(Sinal::Desfoco) => {
                        ativa = false;
                        espera = SEM_FOCO;
                    }
                    Some(Sinal::Ritmo) => {
                        if ativa {
                            espera = ms.get();
                        }
                    }
                }
            }
        });
        Sondagem { tx, ritmo, _laco: laco, _foco: foco }
    }

    /// Rodada imediata (evento de executor), mesmo sem foco.
    pub fn cutucar(&self) {
        let _ = self.tx.try_send(Sinal::Cutucar);
    }

    /// Troca o intervalo com a janela em foco; vale já para a espera em curso, sem largar a rodada que roda.
    pub fn definir_ritmo(&self, ms: Duration) {
        if self.ritmo.replace(ms) != ms {
            let _ = self.tx.try_send(Sinal::Ritmo);
        }
    }
}
