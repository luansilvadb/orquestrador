#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// A saída dos macros do GPUI aponta para `gpui::`; o alias resolve tudo pelo Kit.
extern crate gpui_kit as gpui;

#[cfg(test)]
mod apoio_testes;
mod atualizacao;
mod backend;
mod bancada;
mod concluidos;
mod estado;
mod fechamento;
mod instancia;
mod medir;
mod migracao;
mod moldura;
mod paineis;
mod telas;
use orquestrador_ui::{recursos, tema};
mod terminal;
mod uso;
#[cfg(test)]
mod testes;

use bancada::Bancada;
use gpui_kit::{px, size, AppContext, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions};
use std::rc::Rc;

fn main() {
    // Chamado pelo Cargo no lugar do compilador, a pedido da Saúde, ele só compila e sai.
    if let Some(codigo) = orquestrador_core::ide::saude::compilar() {
        std::process::exit(codigo);
    }
    // Chamado pelos CLIs dos agentes, o executável só faz o serviço do hook e sai, sem janela.
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--hook") => std::process::exit(orquestrador_core::agents::hook::run(&args[1..])),
        Some("--allow") => {
            // O pedido vem por stdin e é lido inteiro, para o CLI não escrever num pipe já fechado.
            let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
            println!("{}", orquestrador_core::agents::cli::ALLOW);
        }
        Some("--mcp") => std::process::exit(orquestrador_core::agents::mcp::serve(&args[1..])),
        // Ganchos do Velopack, antes da instância única: com o app aberto, a segunda instância só repassaria os
        // argumentos, e o gancho se perderia. Sem auto-apply, para o gancho da versão velha não aplicar de novo o pacote
        // pendente. O `run` pode voltar num gancho sem função; o processo termina aqui, sem janela.
        Some(a) if a.starts_with("--veloapp-") => atualizacao::ganchos().set_auto_apply_on_startup(false).run(),
        _ => {
            let cwd = std::env::current_dir().unwrap_or_default();
            // A instância única vale só no build de release.
            let guarda = if cfg!(debug_assertions) {
                None
            } else {
                match instancia::reivindicar(&args, &cwd) {
                    instancia::Instancia::Repassada => return,
                    instancia::Instancia::Principal(guarda) => Some(guarda),
                }
            };
            atualizacao::iniciar(guarda.as_ref().is_some_and(instancia::Guarda::unica));
            migracao::executar();
            let paths = orquestrador_core::open_paths::extract_paths(&args, &cwd);
            abrir_janela(paths, guarda.is_some());
        }
    }
}

/// `atender_pipe`: a janela recebe os caminhos repassados por outras instâncias.
fn abrir_janela(iniciais: Vec<std::path::PathBuf>, atender_pipe: bool) {
    gpui_kit::application().with_assets(recursos::Recursos).run(move |cx| {
        gpui_kit::init(cx);
        tema::aplicar(cx);
        let (backend, remetente, eventos) = backend::Backend::real();
        if atender_pipe {
            instancia::escutar(remetente);
        }
        let backend = Rc::new(backend);
        // As pastas de compilação que a Saúde deixou nos projetos e ninguém usa há dias.
        let estado::Projetos { recentes, .. } = backend.estado.borrow().ler();
        std::thread::spawn(move || recentes.iter().for_each(|p| orquestrador_core::ide::saude::largar_compilacao_parada(p.as_ref())));
        let bounds = Bounds::centered(None, size(px(tema::JANELA_LARGURA), px(tema::JANELA_ALTURA)), cx);
        let opcoes = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Orquestrador".into()), appears_transparent: true, traffic_light_position: None }),
            window_background: WindowBackgroundAppearance::Opaque,
            window_min_size: Some(size(px(640.), px(400.))),
            app_id: Some("orquestrador".into()),
            ..Default::default()
        };
        let aberta = gpui_kit::open_window(opcoes, cx, move |window, cx| {
            let view = cx.new(|cx| Bancada::new(backend, eventos, iniciais, cx));
            window.focus(&view.read(cx).foco.clone(), cx);
            if let Ok(raw_window_handle::RawWindowHandle::Win32(h)) =
                raw_window_handle::HasWindowHandle::window_handle(window).map(|h| h.as_raw())
            {
                terminal::motor::ligar_janela(h.hwnd.get());
            }
            // Fechar a janela com arquivos não salvos ou terminais trabalhando pergunta antes (fechamento.rs).
            let v = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                v.update(cx, |b, cx| b.pode_fechar_janela(window, cx)).unwrap_or(true)
            });
            view
        });
        if let Err(e) = aberta {
            eprintln!("A janela não abriu: {e}");
            cx.quit();
        }
        // Fechar a única janela encerra o app e os terminais do core (o `Drop` de `Projects`).
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
