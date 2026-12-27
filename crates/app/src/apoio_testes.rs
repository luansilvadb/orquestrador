//! Apoios comuns aos testes: pasta temporária, bancada com o core em pastas temporárias e desenho da janela sem tela.
use crate::backend::{Backend, Receptor};
use crate::bancada::Bancada;
use crate::uso::Leitores;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{px, size, AppContext, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowHandle, WindowOptions};
use orquestrador_core::agents::{cli, session};
use orquestrador_core::core::maquina::Recursos;
use orquestrador_core::uso::{self, Resultado};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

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

/// Caminhos de CLIs que não existem: nem o app nem os testes abrem o `claude.exe` ou o `codex.exe` do PATH.
fn exes_padrao(tmp: &Tmp) -> cli::Exes {
    let sem = |nome: &str| tmp.0.join("sem-cli").join(nome).to_string_lossy().into_owned();
    cli::Exes::new(sem("claude.exe"), sem("codex.exe"), "orquestrador.exe")
}

/// Leitores que não dão anel nenhum: sem plano nos CLIs e sem dado da máquina.
fn leitores_mudos() -> Leitores {
    let maquina = Recursos { nome: String::new(), nucleos: 1, memoria_total: 0, memoria_usada: 0, cpu: None };
    Leitores {
        plano: Arc::new(|_, _| Resultado::SemPlano),
        maquina: Arc::new(move |_| maquina.clone()),
        agora: Arc::new(uso::agora),
    }
}

/// O backend com a sessão, a config e o `interface.json` dentro de `tmp`.
pub fn backend(cx: &mut TestAppContext, tmp: &Tmp, exes: cli::Exes, leitores: Leitores) -> (Rc<Backend>, Receptor) {
    let places = session::Places { temp: tmp.0.join("temp"), codex_rules: tmp.0.join("rules"), copias: tmp.0.join("copias") };
    for p in [&places.temp, &places.codex_rules] {
        std::fs::create_dir_all(p).expect("pasta da sessão");
    }
    let (backend, _tx, eventos) =
        Backend::com(exes, places, tmp.0.join("config.json"), Some(tmp.0.join("interface.json")), leitores);
    // Abrir um terminal cria um shell de verdade: as threads do PTY e do core acordam tarefas da janela, como no app.
    cx.executor().allow_parking();
    (Rc::new(backend), eventos)
}

/// A bancada numa janela sem tela do tamanho inicial do app, com os CLIs padrão.
pub fn montar(cx: &mut TestAppContext, tmp: &Tmp) -> (WindowHandle<Root>, Entity<Bancada>) {
    montar_com(cx, tmp, exes_padrao(tmp))
}

/// O `montar` com outros executáveis.
pub fn montar_com(cx: &mut TestAppContext, tmp: &Tmp, exes: cli::Exes) -> (WindowHandle<Root>, Entity<Bancada>) {
    montar_com_leitores(cx, tmp, exes, leitores_mudos())
}

/// O `montar_com` com os leitores dos anéis de uso.
pub fn montar_com_leitores(
    cx: &mut TestAppContext, tmp: &Tmp, exes: cli::Exes, leitores: Leitores,
) -> (WindowHandle<Root>, Entity<Bancada>) {
    let (backend, eventos) = backend(cx, tmp, exes, leitores);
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
    let (backend, eventos) = backend(cx, tmp, exes_padrao(tmp), leitores_mudos());
    cx.update(|cx| cx.new(|cx| Bancada::new(backend, eventos, Vec::new(), cx)))
}

/// Um quadro da janela.
pub fn desenhar(cx: &mut TestAppContext, janela: WindowHandle<Root>) {
    cx.update_window(janela.into(), |_, window, cx| window.render_frame(cx)).expect("janela");
}
