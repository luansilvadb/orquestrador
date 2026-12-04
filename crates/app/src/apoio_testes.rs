//! Apoios comuns aos testes: pasta temporária, bancada com o core em pastas temporárias e desenho da janela sem tela.
use crate::backend::{Backend, Receptor};
use crate::bancada::Bancada;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{px, size, AppContext, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowHandle, WindowOptions};
use orquestrador_core::agents::{cli, session};
use std::path::PathBuf;
use std::rc::Rc;

/// Pasta temporária própria do teste; some no fim, mesmo com falha. `grupo` separa os módulos que repetem a `tag`.
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(grupo: &str, tag: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("orq-{grupo}-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pasta temporária");
        Tmp(dir)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn exes_padrao() -> cli::Exes {
    cli::Exes::new("claude.exe", "codex.exe", "orquestrador.exe")
}

/// O backend com a sessão, a config e o `interface.json` dentro de `tmp`.
fn backend(cx: &mut TestAppContext, tmp: &Tmp, exes: cli::Exes) -> (Rc<Backend>, Receptor) {
    let places = session::Places { temp: tmp.0.join("temp"), codex_rules: tmp.0.join("rules") };
    for p in [&places.temp, &places.codex_rules] {
        std::fs::create_dir_all(p).expect("pasta da sessão");
    }
    let (backend, _tx, eventos) =
        Backend::com(exes, places, tmp.0.join("config.json"), Some(tmp.0.join("interface.json")));
    // Abrir um terminal cria um shell de verdade: as threads do PTY e do core acordam tarefas da janela, como no app.
    cx.executor().allow_parking();
    (Rc::new(backend), eventos)
}

/// A bancada numa janela sem tela do tamanho inicial do app, com os CLIs padrão.
pub fn montar(cx: &mut TestAppContext, tmp: &Tmp) -> (WindowHandle<Root>, Entity<Bancada>) {
    montar_com(cx, tmp, exes_padrao())
}

/// O `montar` com outros executáveis.
pub fn montar_com(cx: &mut TestAppContext, tmp: &Tmp, exes: cli::Exes) -> (WindowHandle<Root>, Entity<Bancada>) {
    let (backend, eventos) = backend(cx, tmp, exes);
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::tema::aplicar(cx);
        let opcoes = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(crate::tema::JANELA_LARGURA), px(crate::tema::JANELA_ALTURA)),
            })),
            ..Default::default()
        };
        let (janela, bancada) =
            gpui_kit::open_window(opcoes, cx, move |_, cx| cx.new(|cx| Bancada::new(backend, eventos, Vec::new(), cx)))
                .expect("janela de teste");
        (janela.downcast::<Root>().expect("Root do Kit"), bancada)
    })
}

/// Bancada sem janela: com o Terminal aberto e desenhado, shells de verdade rodariam fora do executor de teste.
pub fn bancada_sem_janela(cx: &mut TestAppContext, tmp: &Tmp) -> Entity<Bancada> {
    let (backend, eventos) = backend(cx, tmp, exes_padrao());
    cx.update(|cx| cx.new(|cx| Bancada::new(backend, eventos, Vec::new(), cx)))
}

/// Um quadro da janela.
pub fn desenhar(cx: &mut TestAppContext, janela: WindowHandle<Root>) {
    cx.update_window(janela.into(), |_, window, cx| window.render_frame(cx)).expect("janela");
}
