//! Gancho de `cargo xtask medir`, ligado por `ORQ_MEDIR_DIR` (uma pasta). No primeiro quadro desenhado grava em
//! `abertura.txt` o instante (µs desde a época Unix). Com `roteiro.txt` na pasta, abre o painel Terminal com um shell por
//! linha e, com todos vivos, escreve cada linha no seu shell; o último fica ativo e focado para receber as teclas.
use crate::bancada::Bancada;
use gpui_kit::{AsyncApp, Context, WeakEntity, Window};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn pasta() -> Option<PathBuf> {
    std::env::var_os("ORQ_MEDIR_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Chamado em todo `render` da bancada; só age no primeiro.
pub fn quadro(window: &mut Window, cx: &mut Context<Bancada>) {
    static FEITO: AtomicBool = AtomicBool::new(false);
    if FEITO.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(dir) = pasta() else { return };
    let d = dir.clone();
    window.on_next_frame(move |_, _| {
        let us = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);
        let _ = std::fs::write(d.join("abertura.txt"), us.to_string());
    });
    let Ok(texto) = std::fs::read_to_string(dir.join("roteiro.txt")) else { return };
    let comandos: Vec<String> = texto.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
    if comandos.is_empty() {
        return;
    }
    cx.spawn(async move |this: WeakEntity<Bancada>, cx| {
        if insistir(&this, cx, 1200, |b, cx| abrir_shells(b, comandos.len(), cx)).await.is_ok() {
            let _ = insistir(&this, cx, 600, |b, cx| escrever_comandos(b, &comandos, cx)).await;
        }
    })
    .detach();
}

/// Repete `passo` a cada 100 ms até ele dar certo, no máximo `vezes`. O erro é a bancada ter sumido.
async fn insistir(
    bancada: &WeakEntity<Bancada>, cx: &mut AsyncApp, vezes: usize, mut passo: impl FnMut(&mut Bancada, &mut Context<Bancada>) -> bool,
) -> gpui_kit::Result<()> {
    for _ in 0..vezes {
        if bancada.update(cx, |b, cx| passo(b, cx))? {
            break;
        }
        cx.background_executor().timer(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Abre o painel e cria os `n` shells um por vez: o shell só nasce quando a aba ativa é desenhada. Devolve se já estão todos.
fn abrir_shells(b: &mut Bancada, n: usize, cx: &mut Context<Bancada>) -> bool {
    if b.ativa.is_none() {
        return false;
    }
    if !b.vista.terminal_aberto {
        b.alternar_terminal(cx);
    }
    let (ativa, raiz) = b.ativa_e_raiz();
    b.terminais.update(cx, |t, cx| {
        let ultimo = t.projeto(&ativa).shells.last().map(|s| crate::terminal::motor::chave(ativa.as_deref(), &s.id));
        let ultimo_vivo = ultimo.is_none_or(|k| t.vistas.get(&k).is_some_and(|v| v.read(cx).vivo));
        if ultimo_vivo && t.projeto(&ativa).shells.len() < n {
            t.adicionar_shell(ativa.clone(), raiz, cx);
        }
        t.projeto(&ativa).shells.len() >= n
    })
}

/// Escreve cada comando no seu shell quando todos estiverem vivos; devolve se escreveu.
fn escrever_comandos(b: &mut Bancada, comandos: &[String], cx: &mut Context<Bancada>) -> bool {
    let ativa = b.ativa.clone();
    b.terminais.update(cx, |t, cx| {
        let ids: Vec<String> = t.projeto(&ativa).shells.iter().map(|s| s.id.clone()).collect();
        let vistas: Vec<_> = ids
            .iter()
            .filter_map(|id| t.vistas.get(&crate::terminal::motor::chave(ativa.as_deref(), id)).cloned())
            .collect();
        if vistas.len() < comandos.len() || !vistas.iter().all(|v| v.read(cx).vivo) {
            return false;
        }
        for (v, c) in vistas.iter().zip(comandos) {
            v.read(cx).escrever(&format!("{c}\r"));
        }
        true
    })
}
