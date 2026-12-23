//! Testes dos painéis de terminal numa janela sem tela, com PTY real: porte de check-shell-tabs-ui, check-term-links-ui,
//! check-terminal-webgl-ui (no que vale sem WebGL), check-update-clis-ui e do fluxo do orquestrador com o CLI falso
//! (crates/app/examples/fake_cli.rs).
use super::motor::{chave, Registro};
use super::painel::Terminais;
use super::vista::{AbrirLinks, AbrirUrl, Alvo, VistaTerminal};
use crate::apoio_testes::{desenhar, montar, montar_com, Tmp};
use crate::bancada::Bancada;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as TPoint};
use gpui_kit::base::{Root, ScrollbarHandle};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AppContext, Bounds, Entity, EntityInputHandler, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, SharedString, TestAppContext,
    WindowHandle,
};
use orquestrador_core::agents::cli;
use orquestrador_core::config::Choice;
use orquestrador_core::core::ORCHESTRATOR;
use orquestrador_ui::tema::{cor, tema_barra};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// O CLI falso e o executável do app que atende `--hook` e `--mcp` compilados pelo
/// `cargo test --workspace`.
fn falsos() -> Option<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    // Com `build-dir` fora de `target`, o exe do teste não fica sob a pasta do perfil: tenta também `target\<perfil>`.
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target"));
    let pasta = exe
        .ancestors()
        .flat_map(|d| [Some(d.to_path_buf()), d.file_name().map(|n| target.join(n))])
        .flatten()
        .find(|d| d.join("examples").join("fake_cli.exe").is_file() && d.join("orquestrador.exe").is_file())?;
    let (fake, app) = (pasta.join("examples").join("fake_cli.exe"), pasta.join("orquestrador.exe"));
    Some((fake, app))
}

/// Roda o app até `pronto`, dando tempo às threads do PTY e do core.
#[track_caller]
fn esperar(cx: &mut TestAppContext, janela: WindowHandle<Root>, limite: Duration, mut pronto: impl FnMut(&mut TestAppContext) -> bool) {
    let fim = Instant::now() + limite;
    loop {
        cx.run_until_parked();
        desenhar(cx, janela);
        if pronto(cx) {
            return;
        }
        assert!(Instant::now() < fim, "o tempo acabou ({:?})", std::panic::Location::caller());
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn terminais(cx: &mut TestAppContext, b: &Entity<Bancada>) -> Entity<Terminais> {
    cx.update(|cx| b.read(cx).terminais.clone())
}

fn shells(cx: &mut TestAppContext, t: &Entity<Terminais>) -> Vec<String> {
    cx.update(|cx| t.read(cx).projetos.get(&None).map(|p| p.shells.iter().map(|s| s.id.clone()).collect()).unwrap_or_default())
}

fn ativa(cx: &mut TestAppContext, t: &Entity<Terminais>) -> String {
    cx.update(|cx| t.read(cx).projetos[&None].shell_ativa.clone())
}

fn vista(cx: &mut TestAppContext, t: &Entity<Terminais>, id: &str) -> Entity<VistaTerminal> {
    cx.update(|cx| t.read(cx).vistas[&chave(None, id)].clone())
}

fn texto_da_tela(cx: &mut TestAppContext, v: &Entity<VistaTerminal>) -> String {
    cx.update(|cx| {
        let motor = v.read(cx).motor.clone();
        let e = motor.travar();
        let g = e.term.grid();
        let mut s = String::new();
        for l in 0..g.screen_lines() as i32 {
            for c in 0..g.columns() {
                s.push(g[TPoint::new(Line(l), Column(c))].c);
            }
            s.push('\n');
        }
        s
    })
}

/// Abre o painel pelo botão da barra de status e completa `n` shells pelo "+", esperando cada um abrir.
pub(crate) fn abrir_shells(cx: &mut TestAppContext, janela: WindowHandle<Root>, b: &Entity<Bancada>, n: usize) -> Vec<String> {
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("status-terminal", cx)).expect("janela");
    let t = terminais(cx, b);
    for _ in 1..n {
        cx.run_until_parked();
        desenhar(cx, janela);
        cx.update_window(janela.into(), |_, window, cx| window.click("novo-terminal", cx)).expect("janela");
    }
    esperar(cx, janela, Duration::from_secs(20), |cx| {
        let ids = shells(cx, &t);
        ids.len() == n && cx.update(|cx| ids.iter().all(|id| t.read(cx).vistas[&chave(None, id)].read(cx).vivo))
    });
    let ids = shells(cx, &t);
    // O ConPTY repinta a tela com o que o shell imprimiu e apagaria saída injetada antes; espera o prompt e o silêncio.
    let vistas: Vec<_> = ids.iter().map(|id| vista(cx, &t, id)).collect();
    let mut ultimas: Vec<String> = Vec::new();
    let mut desde = Instant::now();
    esperar(cx, janela, Duration::from_secs(30), |cx| {
        let telas: Vec<String> = vistas.iter().map(|v| texto_da_tela(cx, v)).collect();
        if telas != ultimas {
            ultimas = telas;
            desde = Instant::now();
        }
        ultimas.iter().all(|s| !s.trim().is_empty()) && desde.elapsed() >= Duration::from_millis(500)
    });
    ids
}

/// Manda um evento de ponteiro à janela, como o sistema.
fn evento(cx: &mut TestAppContext, janela: WindowHandle<Root>, e: gpui_kit::PlatformInput) {
    cx.update_window(janela.into(), |_, window, cx| {
        window.dispatch_event(e, cx);
    })
    .expect("janela");
    cx.run_until_parked();
    desenhar(cx, janela);
}

#[gpui_kit::test]
fn arrastar_aba_de_shell_como_a_de_projeto(cx: &mut TestAppContext) {
    use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    let tmp = Tmp::new("gpui-term", "arrasto-shell");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 3);
    let t = terminais(cx, &b);
    desenhar(cx, janela);
    let caixa = |cx: &mut TestAppContext, i: usize| {
        cx.update(|cx| t.read(cx).faixa_shells.rolagem().bounds_for_item(i).expect("aba desenhada"))
    };
    // Janela inativa cancela o arrasto.
    cx.update_window(janela.into(), |_, window, _| window.activate_window()).expect("janela");
    cx.run_until_parked();
    let primeira = caixa(cx, 0);
    let y = primeira.center().y;
    let x0 = primeira.origin.x + px(20.);
    let mover = |x| PlatformInput::MouseMove(MouseMoveEvent { position: point(x, y), pressed_button: Some(MouseButton::Left), ..Default::default() });
    evento(cx, janela, PlatformInput::MouseMove(MouseMoveEvent { position: point(x0, y), ..Default::default() }));
    evento(cx, janela, PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: point(x0, y), click_count: 1, ..Default::default() }));
    evento(cx, janela, mover(x0 + px(2.)));
    assert!(cx.update(|cx| !t.read(cx).faixa_shells.arrasto().expect("segurada").movendo), "abaixo de 4 px ainda é clique");
    // Passou dos 4 px: a segurada vira a ativa e as vizinhas abrem espaço.
    let fim = caixa(cx, 2).right();
    evento(cx, janela, mover(fim));
    assert_eq!(ativa(cx, &t), ids[0]);
    let a = cx.update(|cx| t.read(cx).faixa_shells.arrasto()).expect("em arrasto");
    assert!(a.movendo && a.alvo == 2 && a.deslocamento(1) < 0.);
    evento(cx, janela, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: point(fim, y), click_count: 1, ..Default::default() }));
    assert_eq!(shells(cx, &t), vec![ids[1].clone(), ids[2].clone(), ids[0].clone()]);

    // Esc no meio do arrasto devolve tudo, e não chega ao terminal.
    let x0 = caixa(cx, 0).origin.x + px(20.);
    evento(cx, janela, PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: point(x0, y), click_count: 1, ..Default::default() }));
    evento(cx, janela, mover(fim));
    cx.simulate_keystrokes(janela.into(), "escape");
    cx.run_until_parked();
    assert!(cx.update(|cx| t.read(cx).faixa_shells.arrasto().is_none()), "Esc cancelou");
    evento(cx, janela, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: point(fim, y), click_count: 1, ..Default::default() }));
    assert_eq!(shells(cx, &t), vec![ids[1].clone(), ids[2].clone(), ids[0].clone()]);
}

#[gpui_kit::test]
fn lista_de_abas_pelo_teclado(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "lista-teclado");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 3);
    let t = terminais(cx, &b);
    desenhar(cx, janela);
    let aberta = |cx: &mut TestAppContext| cx.update(|cx| t.read(cx).lista_shells.aberta());
    cx.update_window(janela.into(), |_, window, cx| window.click("lista-shells", cx)).expect("janela");
    cx.run_until_parked();
    desenhar(cx, janela);
    assert!(aberta(cx));
    // Seta para baixo destaca a primeira; Delete a fecha e o menu fica.
    cx.simulate_keystrokes(janela.into(), "down delete");
    esperar(cx, janela, Duration::from_secs(10), |cx| shells(cx, &t).len() == 2);
    assert_eq!(shells(cx, &t), vec![ids[1].clone(), ids[2].clone()]);
    assert!(aberta(cx), "fechar uma aba não fecha o menu");
    // End destaca a última e Enter a escolhe, fechando o menu.
    cx.simulate_keystrokes(janela.into(), "home enter");
    cx.run_until_parked();
    assert!(!aberta(cx));
    assert_eq!(ativa(cx, &t), ids[1]);
    cx.update_window(janela.into(), |_, window, cx| window.click("lista-shells", cx)).expect("janela");
    cx.run_until_parked();
    cx.simulate_keystrokes(janela.into(), "escape");
    cx.run_until_parked();
    assert!(!aberta(cx), "Esc fecha");
}

#[gpui_kit::test]
fn abas_de_shell_ordem_selecao_e_vizinha_ao_fechar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "abas");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 3);
    let (a, bb, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
    let t = terminais(cx, &b);
    assert_eq!(ativa(cx, &t), c, "a nova aba é a ativa");
    let numeros: Vec<usize> = cx.update(|cx| t.read(cx).projetos[&None].shells.iter().map(|s| s.n).collect());
    assert_eq!(numeros, vec![1, 2, 3]);

    // Clique seleciona sem mover; arrastar a primeira para depois da última reordena e ela segue ativa.
    t.update(cx, |t, cx| {
        t.selecionar_shell(&None, a.clone(), cx);
        t.mover_shell(&None, &a, 2, cx);
    });
    assert_eq!(shells(cx, &t), vec![bb.clone(), c.clone(), a.clone()]);
    assert_eq!(ativa(cx, &t), a);

    // Fechar a ativa (a última) passa para a vizinha da esquerda na ordem nova.
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click(gpui_kit::SharedString::from(format!("fechar-shell-{a}")), cx))
        .expect("janela");
    esperar(cx, janela, Duration::from_secs(10), |cx| shells(cx, &t).len() == 2);
    assert_eq!(shells(cx, &t), vec![bb.clone(), c.clone()]);
    assert_eq!(ativa(cx, &t), c);

    // Para a esquerda, além da primeira: alcança a posição 0. O número fica: o fechado não renumera.
    t.update(cx, |t, cx| t.mover_shell(&None, &c, 0, cx));
    assert_eq!(shells(cx, &t), vec![c.clone(), bb.clone()]);

    // Fechar a última aba fecha o painel; o shell morreu no core.
    for id in [c, bb] {
        desenhar(cx, janela);
        cx.update_window(janela.into(), |_, window, cx| window.click(gpui_kit::SharedString::from(format!("fechar-shell-{id}")), cx))
            .expect("janela");
        esperar(cx, janela, Duration::from_secs(10), |cx| !shells(cx, &t).contains(&id));
    }
    assert!(cx.update(|cx| !b.read(cx).vista.terminal_aberto), "sem abas o painel se esconde");
}

#[gpui_kit::test]
fn fechar_shell_no_meio_ou_inativa(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "abas-meio");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 4);
    let t = terminais(cx, &b);
    let fechar = |cx: &mut TestAppContext, id: &str| {
        desenhar(cx, janela);
        let alvo = gpui_kit::SharedString::from(format!("fechar-shell-{id}"));
        cx.update_window(janela.into(), |_, window, cx| window.click(alvo, cx)).expect("janela");
        let id = id.to_string();
        esperar(cx, janela, Duration::from_secs(10), |cx| !shells(cx, &t).contains(&id));
    };
    t.update(cx, |t, cx| t.selecionar_shell(&None, ids[1].clone(), cx));
    // Outra que não a ativa: a ativa fica.
    fechar(cx, &ids[3]);
    assert_eq!(ativa(cx, &t), ids[1]);
    // A ativa no meio: a da direita.
    fechar(cx, &ids[1]);
    assert_eq!(ativa(cx, &t), ids[2]);
}

#[test]
fn executor_ativo_que_termina_volta_ao_orquestrador() {
    let mut p = super::painel::Projeto::default();
    let ex = |id: &str, n| super::painel::Executor { id: id.into(), titulo: String::new(), estado: "running".into(), escolha: None, n };
    p.executores = vec![ex("e1", 1), ex("e2", 2), ex("e3", 3)];
    p.aba = "e2".into();
    p.executores.retain(|e| e.id != "e3");
    assert_eq!(p.aba_ativa(), "e2", "outro que termina não troca a aba");
    p.executores.retain(|e| e.id != "e2");
    assert_eq!(p.aba_ativa(), ORCHESTRATOR);
}

#[gpui_kit::test]
fn escondido_nao_desenha_e_ao_voltar_mostra_o_atual_sem_redimensionar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "escondido");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 4);
    let t = terminais(cx, &b);
    let registro = cx.update(|cx| b.read(cx).backend.terminais.clone());
    let vistas: Vec<_> = ids.iter().map(|id| vista(cx, &t, id)).collect();
    let antes: Vec<u64> = cx.update(|cx| vistas.iter().map(|v| v.read(cx).pinturas).collect());
    let tamanhos: Vec<(u16, u16)> = cx.update(|cx| vistas.iter().map(|v| v.read(cx).tamanho()).collect());
    // Saída intensa em todos; a última linha de cada um é a marca.
    let pedaco: String = (0..200).map(|i| format!("linha {i} {}\r\n", "x".repeat(60))).collect();
    for (n, id) in ids.iter().enumerate() {
        for _ in 0..20 {
            registro.receber(None, id, pedaco.as_bytes());
        }
        registro.receber(None, id, format!("MARCA-{n}\r\n").as_bytes());
    }
    cx.run_until_parked();
    desenhar(cx, janela);
    let depois: Vec<u64> = cx.update(|cx| vistas.iter().map(|v| v.read(cx).pinturas).collect());
    let visivel = ids.iter().position(|id| *id == ativa(cx, &t)).expect("ativa");
    for i in 0..4 {
        if i == visivel {
            assert!(depois[i] > antes[i], "o visível desenha");
        } else {
            assert_eq!(depois[i], antes[i], "o escondido {i} não desenha");
        }
    }
    // Trocar de aba: o conteúdo atual aparece, sem mudar colunas e linhas.
    for (i, id) in ids.iter().enumerate() {
        t.update(cx, |t, cx| t.selecionar_shell(&None, id.clone(), cx));
        desenhar(cx, janela);
        assert!(texto_da_tela(cx, &vistas[i]).contains(&format!("MARCA-{i}")));
    }
    let fim: Vec<(u16, u16)> = cx.update(|cx| vistas.iter().map(|v| v.read(cx).tamanho()).collect());
    assert_eq!(fim, tamanhos, "trocar de aba não redimensiona");
}

#[gpui_kit::test]
fn ctrl_sublinha_e_ctrl_clique_abre_caminho_na_linha_e_url(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "links");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(pasta.join("src")).expect("pasta");
    std::fs::write(pasta.join("src").join("App.tsx"), "export function App() {\n}\n").expect("arquivo");
    let (janela, b) = montar(cx, &tmp);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    let projeto = cx.update(|cx| b.read(cx).ativa.clone());
    let abertos: Rc<RefCell<Vec<Alvo>>> = Rc::default();
    let urls: Rc<RefCell<Vec<String>>> = Rc::default();
    let (a2, u2) = (abertos.clone(), urls.clone());
    cx.update(|cx| {
        cx.set_global(AbrirLinks(Rc::new(move |alvo, _, _| a2.borrow_mut().push(alvo.clone()))));
        cx.set_global(AbrirUrl(Rc::new(move |u| u2.borrow_mut().push(u.to_string()))));
    });
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("status-terminal", cx)).expect("janela");
    let t = terminais(cx, &b);
    esperar(cx, janela, Duration::from_secs(20), |cx| {
        cx.update(|cx| {
            let p = t.read(cx).projetos.get(&projeto).map(|p| p.shell_ativa.clone()).unwrap_or_default();
            !p.is_empty() && t.read(cx).vistas[&chave(projeto.as_deref(), &p)].read(cx).vivo
        })
    });
    let id = cx.update(|cx| t.read(cx).projetos[&projeto].shell_ativa.clone());
    let v = cx.update(|cx| t.read(cx).vistas[&chave(projeto.as_deref(), &id)].clone());
    // Limpa a tela do shell e escreve a linha com o caminho e a URL, como a saída simulada do check.
    let registro = cx.update(|cx| b.read(cx).backend.terminais.clone());
    std::thread::sleep(Duration::from_millis(1500));
    registro.receber(projeto.as_deref(), &id, b"\x1b[2J\x1b[Herro em src/App.tsx:3 veja https://example.com/doc.\r\n");
    desenhar(cx, janela);
    // Posição de um caractere na tela, pela geometria que o desenho guardou.
    let pos = |cx: &mut TestAppContext, coluna: usize| -> gpui_kit::Point<gpui_kit::Pixels> {
        cx.update(|cx| {
            let (o, c) = v.read(cx).geometria();
            point(o.x + c.width * (coluna as f32 + 0.5), o.y + c.height * 0.5)
        })
    };
    let caminho = pos(cx, "erro em ".len() + 2);
    let mover = |cx: &mut TestAppContext, p, ctrl: bool| {
        let m = Modifiers { control: ctrl, ..Default::default() };
        v.update(cx, |v, cx| v.mouse_move(&MouseMoveEvent { position: p, pressed_button: None, modifiers: m }, cx));
    };
    mover(cx, caminho, false);
    assert!(cx.update(|cx| v.read(cx).link.is_none()), "sem Ctrl não sublinha");
    mover(cx, caminho, true);
    assert!(cx.update(|cx| v.read(cx).link.is_some()), "com Ctrl o link aparece");
    v.update(cx, |v, cx| v.modificadores(Modifiers::default(), cx));
    assert!(cx.update(|cx| v.read(cx).link.is_none()), "soltar o Ctrl tira o sublinhado");

    let clicar = |cx: &mut TestAppContext, p| {
        let m = Modifiers { control: true, ..Default::default() };
        cx.update_window(janela.into(), |_, window, cx| {
            v.update(cx, |v, cx| {
                v.mouse_down(&MouseDownEvent { button: MouseButton::Left, position: p, modifiers: m, click_count: 1, first_mouse: false }, window, cx)
            })
        })
        .expect("janela");
    };
    clicar(cx, caminho);
    assert_eq!(*abertos.borrow(), vec![Alvo::Arquivo { caminho: "src/App.tsx".into(), linha: Some(3), coluna: None }]);
    assert!(cx.update(|cx| v.read(cx).motor.travar().term.selection.is_none()), "Ctrl+clique não seleciona");

    let url = pos(cx, "erro em src/App.tsx:3 veja ".len() + 4);
    clicar(cx, url);
    assert_eq!(*urls.borrow(), vec!["https://example.com/doc".to_string()]);
}

#[gpui_kit::test]
fn executor_escondido_guarda_a_saida_com_cor_e_aparece_na_aba(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "executor");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(&pasta).expect("pasta");
    let (janela, b) = montar(cx, &tmp);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    let projeto = cx.update(|cx| b.read(cx).ativa.clone());
    let t = terminais(cx, &b);
    // O orquestrador aberto (sem PTY) e um executor chegando pelo evento do core.
    t.update(cx, |t, cx| {
        t.projeto(&projeto).orquestrador = Some(super::painel::Orquestrador { escolha: Some(Choice::new("claude", "", "")), sobre: None });
        let ev = serde_json::json!({ "project": projeto, "id": "exec-1", "batch": "b", "index": 0, "title": "tarefa", "state": "running", "choice": null });
        t.receber("node-added", &ev, cx);
    });
    let registro = cx.update(|cx| b.read(cx).backend.terminais.clone());
    for i in 0..50 {
        registro.receber(projeto.as_deref(), "exec-1", format!("linha {i}\r\n").as_bytes());
    }
    registro.receber(projeto.as_deref(), "exec-1", b"\x1b[31mVERMELHO\x1b[0m\r\n");
    desenhar(cx, janela);
    let v = cx.update(|cx| t.read(cx).vistas[&chave(projeto.as_deref(), "exec-1")].clone());
    assert_eq!(cx.update(|cx| v.read(cx).pinturas), 0, "escondido, não desenhou");
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("aba-exec-1", cx)).expect("janela");
    desenhar(cx, janela);
    assert!(cx.update(|cx| v.read(cx).pinturas) > 0, "na aba, desenha");
    let tela = texto_da_tela(cx, &v);
    assert!(tela.contains("VERMELHO") && tela.contains("linha 49"));
    let vermelho = cx.update(|cx| {
        let motor = v.read(cx).motor.clone();
        let e = motor.travar();
        let g = e.term.grid();
        (0..g.screen_lines() as i32).any(|l| {
            let c = &g[TPoint::new(Line(l), Column(0))];
            c.c == 'V' && super::cores::resolver(c.fg, e.term.colors(), false) == super::cores::indice(1)
        })
    });
    assert!(vermelho, "a cor vem junto");
    // O executor terminou: a aba sai e o terminal some do registro.
    t.update(cx, |t, cx| {
        t.receber("node-state", &serde_json::json!({ "project": projeto, "id": "exec-1", "state": "done", "choice": null }), cx)
    });
    assert!(registro.obter(&chave(projeto.as_deref(), "exec-1")).is_none());
    registro.receber(projeto.as_deref(), "exec-1", b"atrasada");
    assert!(registro.obter(&chave(projeto.as_deref(), "exec-1")).is_none(), "saída atrasada não recria");
}

#[gpui_kit::test]
fn portao_na_fase_clis_mostra_as_linhas_sem_tentar_de_novo(cx: &mut TestAppContext) {
    use super::portao::{Abertura, Portao};
    use orquestrador_core::clis::{Andamento, Passo};
    let tmp = Tmp::new("gpui-term", "portao");
    let (janela, b) = montar(cx, &tmp);
    let abertura = cx.update(|cx| b.read(cx).terminais.read(cx).abertura.clone());
    abertura.update(cx, |a: &mut Abertura, cx| {
        a.estado = Portao::Clis {
            claude: Andamento { step: Passo::Updating, version: Some("2.1.325".into()) },
            codex: Andamento { step: Passo::Installing, version: None },
        };
        cx.notify();
    });
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, _| {
        assert!(window.try_find("portao-status").is_some(), "a tela do portão aparece");
        assert!(window.try_find("portao-tentar").is_none(), "sem Tentar novamente");
    })
    .expect("janela");
    // Bloqueado, nenhum terminal abre.
    let t = terminais(cx, &b);
    t.update(cx, |t, cx| t.adicionar_shell(None, None, cx));
    assert!(shells(cx, &t).is_empty());
}

#[gpui_kit::test]
fn update_que_falhou_vira_notificacao_depois_do_continuar(cx: &mut TestAppContext) {
    use super::portao::{Abertura, Portao};
    use orquestrador_core::clis::{Aviso, Cli};
    use orquestrador_ui::avisos;
    let tmp = Tmp::new("gpui-term", "notificacao");
    let (janela, b) = montar(cx, &tmp);
    let abertura = cx.update(|cx| b.read(cx).terminais.read(cx).abertura.clone());
    let path = Aviso::Path { cli: Cli::Claude, chave: r"c:\x|5".into(), texto: "sem PATH".into() };
    abertura.update(cx, |a: &mut Abertura, cx| {
        a.chegou(Portao::Aviso(vec![path, Aviso::Update("u1".into()), Aviso::Update("u2".into())]), cx);
    });
    assert!(cx.update(|cx| avisos::visiveis(cx)).is_empty(), "nada antes do Continuar");
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("portao-continuar", cx)).expect("janela");
    assert!(abertura.read_with(cx, |a, _| a.pronto()));
    let titulos = |cx: &mut TestAppContext| cx.update(|cx| avisos::visiveis(cx).iter().map(|a| a.titulo.to_string()).collect::<Vec<_>>());
    assert_eq!(titulos(cx), ["u1", "u2"], "empilhadas, na ordem");
    // Fecha pelo id, o que o clique na notificação faria.
    cx.update(|cx| avisos::fechar(0, cx));
    assert_eq!(titulos(cx), ["u2"], "fechar tira só aquela");
    cx.executor().advance_clock(Duration::from_millis(super::portao::NOTIFICACAO_MS - 100));
    assert_eq!(titulos(cx), ["u2"]);
    cx.executor().advance_clock(Duration::from_millis(200));
    assert!(titulos(cx).is_empty(), "some sozinha");
}

#[gpui_kit::test]
fn so_update_libera_na_hora_com_as_notificacoes(cx: &mut TestAppContext) {
    use super::portao::{Abertura, Portao};
    use orquestrador_core::clis::Aviso;
    let tmp = Tmp::new("gpui-term", "so-update");
    let (_janela, b) = montar(cx, &tmp);
    let abertura = cx.update(|cx| b.read(cx).terminais.read(cx).abertura.clone());
    abertura.update(cx, |a: &mut Abertura, cx| a.chegou(Portao::Aviso(vec![Aviso::Update("u".into())]), cx));
    assert!(abertura.read_with(cx, |a, _| a.pronto()));
    let titulos: Vec<String> = cx.update(|cx| orquestrador_ui::avisos::visiveis(cx).iter().map(|a| a.titulo.to_string()).collect());
    assert_eq!(titulos, ["u"]);
}

/// O repositório Git com um commit vazio, para as fotos dos lotes.
fn iniciar_git(pasta: &std::path::Path) {
    let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(pasta).output().expect("git");
    git(&["init", "-q", "-b", "main"]);
    git(&["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "x"]);
}

/// Abre o orquestrador do projeto pelo botão e pelo formulário de escolha e espera a CLI falsa ficar pronta.
fn abrir_orquestrador(
    cx: &mut TestAppContext, janela: WindowHandle<Root>, b: &Entity<Bancada>, projeto: Option<&str>,
) -> Entity<VistaTerminal> {
    let t = terminais(cx, b);
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("abrir-terminal", cx)).expect("janela");
    esperar(cx, janela, Duration::from_secs(60), |cx| cx.update_window(janela.into(), |_, w, _| w.try_find("escolha-confirmar").is_some()).unwrap());
    cx.update_window(janela.into(), |_, window, cx| window.click("ferramenta-claude", cx)).expect("janela");
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("escolha-confirmar", cx)).expect("janela");
    let orq = chave(projeto, ORCHESTRATOR);
    esperar(cx, janela, Duration::from_secs(30), |cx| cx.update(|cx| t.read(cx).vistas.contains_key(&orq)));
    let v = cx.update(|cx| t.read(cx).vistas[&orq].clone());
    esperar(cx, janela, Duration::from_secs(30), |cx| texto_da_tela(cx, &v).contains("orquestrador falso pronto"));
    v
}

/// A janela de escolha é um modal como os outros: a dica dos botões da janela não fica por cima dela.
#[gpui_kit::test]
fn dica_da_janela_some_com_a_janela_de_escolha(cx: &mut TestAppContext) {
    let Some((fake, app)) = falsos() else {
        panic!("falta examples\\fake_cli.exe e o executável do app em target (rode `cargo test --workspace`)");
    };
    let tmp = Tmp::new("gpui-term", "dica-escolha");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(&pasta).expect("pasta");
    iniciar_git(&pasta);
    let exes = cli::Exes::new(fake.display().to_string(), fake.display().to_string(), app.display().to_string());
    let (janela, b) = montar_com(cx, &tmp, exes);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    cx.update_window(janela.into(), |_, window, cx| window.click("abrir-terminal", cx)).expect("janela");
    esperar(cx, janela, Duration::from_secs(60), |cx| cx.update_window(janela.into(), |_, w, _| w.try_find("escolha-confirmar").is_some()).unwrap());
    cx.update_window(janela.into(), |_, window, cx| {
        b.update(cx, |b, cx| {
            b.dica_janela = Some(("Fechar", 0));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("dica-janela").bounds().size.height, px(0.), "a janela de escolha esconde a dica");
    })
    .expect("janela");
}

/// O fluxo inteiro com o CLI falso: abrir o orquestrador, escolher, ver os executores em abas aguardando a escolha, escolher
/// e ver as abas fecharem com o lote entregue.
#[gpui_kit::test]
fn orquestrador_delega_e_executores_aparecem_em_abas(cx: &mut TestAppContext) {
    let Some((fake, app)) = falsos() else {
        panic!("falta examples\\fake_cli.exe e o executável do app em target (rode `cargo test --workspace`)");
    };
    let tmp = Tmp::new("gpui-term", "fluxo");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(&pasta).expect("pasta");
    iniciar_git(&pasta);
    let exes = cli::Exes::new(fake.display().to_string(), fake.display().to_string(), app.display().to_string());
    let (janela, b) = montar_com(cx, &tmp, exes);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    let projeto = cx.update(|cx| b.read(cx).ativa.clone());
    let t = terminais(cx, &b);

    let v = abrir_orquestrador(cx, janela, &b, projeto.as_deref());
    v.update(cx, |v, _| v.escrever("!delegar 2\r"));
    esperar(cx, janela, Duration::from_secs(30), |cx| cx.update(|cx| t.read(cx).projetos[&projeto].executores.len() == 2));
    let estados: Vec<String> = cx.update(|cx| t.read(cx).projetos[&projeto].executores.iter().map(|e| e.estado.clone()).collect());
    assert_eq!(estados, vec!["awaiting-choice", "awaiting-choice"]);
    // A janela de escolha dos executores abre sozinha e não fecha sem confirmar.
    esperar(cx, janela, Duration::from_secs(60), |cx| cx.update_window(janela.into(), |_, w, _| w.try_find("escolha-confirmar").is_some()).unwrap());
    cx.update_window(janela.into(), |_, window, _| assert!(window.try_find("escolha-fechar").is_none())).expect("janela");
    cx.update_window(janela.into(), |_, window, cx| window.click("escolha-confirmar", cx)).expect("janela");
    esperar(cx, janela, Duration::from_secs(60), |cx| {
        cx.update(|cx| {
            let p = &t.read(cx).projetos[&projeto];
            p.executores.is_empty() && p.escolha_executores.is_some()
        })
    });
    esperar(cx, janela, Duration::from_secs(30), |cx| texto_da_tela(cx, &v).contains("lote entregue"));
    // Digitar no orquestrador chega ao CLI.
    v.update(cx, |v, _| v.escrever("ola\r"));
    esperar(cx, janela, Duration::from_secs(10), |cx| texto_da_tela(cx, &v).contains("eco:ola"));
}

// Rota Saúde pelo app.

const ADICIONADO: &str = "Adicionado ao rascunho do Orquestrador.";
const SEM_ORQUESTRADOR: &str = "O Orquestrador não está aberto.";

/// Um projeto TS em que `src/pedidos` depende de 11 pastas, acima do limite de 10, aberto na rota Saúde com a CLI falsa.
struct NaSaude {
    janela: WindowHandle<Root>,
    b: Entity<Bancada>,
    id: String,
    pasta: PathBuf,
    /// Some por último, com a pasta do projeto.
    _tmp: Tmp,
}

/// Faz `src/pedidos/criar.ts` importar `n` das pastas.
fn importar(pasta: &std::path::Path, n: usize) {
    let imports: String = (0..n).map(|i| format!("import {{ x as x{i} }} from '../m{i}/x';\n")).collect();
    std::fs::write(pasta.join("src/pedidos/criar.ts"), imports).expect("criar");
}

fn na_saude(cx: &mut TestAppContext, tag: &str) -> NaSaude {
    let Some((fake, app)) = falsos() else {
        panic!("falta examples\\fake_cli.exe e o executável do app em target (rode `cargo test --workspace`)");
    };
    let tmp = Tmp::new("gpui-term", tag);
    let pasta = tmp.0.join("projeto");
    for i in 0..11 {
        std::fs::create_dir_all(pasta.join(format!("src/m{i}"))).expect("pasta");
        std::fs::write(pasta.join(format!("src/m{i}/x.ts")), "export const x = 1;\n").expect("x");
    }
    std::fs::create_dir_all(pasta.join("src/pedidos")).expect("pasta");
    importar(&pasta, 11);
    iniciar_git(&pasta);
    let exes = cli::Exes::new(fake.display().to_string(), fake.display().to_string(), app.display().to_string());
    let (janela, b) = montar_com(cx, &tmp, exes);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    let id = cx.update(|cx| b.read(cx).ativa.clone()).expect("ativa");
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("nav-saude", cx)).expect("janela");
    // A linha da pasta na lista é o sinal de que a análise terminou.
    esperar(cx, janela, Duration::from_secs(30), |cx| {
        cx.update_window(janela.into(), |_, w, _| w.try_find(("saude-item", 0_usize)).is_some()).expect("janela")
    });
    NaSaude { janela, b, id, pasta, _tmp: tmp }
}

impl NaSaude {
    /// "Adicionar tudo ao Chat". O cálculo roda em tarefa de fundo: até o próximo `run_until_parked` (o do
    /// `esperar`), nada foi colado.
    fn adicionar_ao_chat(&self, cx: &mut TestAppContext) {
        cx.update_window(self.janela.into(), |_, window, cx| window.click("saude-tudo", cx)).expect("janela");
    }

    /// Sai da rota Saúde para a de arquivos.
    fn fechar_rota(&self, cx: &mut TestAppContext) {
        cx.update_window(self.janela.into(), |_, window, cx| window.click("nav-arquivos", cx)).expect("janela");
        desenhar(cx, self.janela);
    }

    #[track_caller]
    fn esperar_aviso(&self, cx: &mut TestAppContext, texto: &str, vezes: usize) {
        esperar(cx, self.janela, Duration::from_secs(30), |cx| avisos_com(cx, texto) == vezes);
    }

    /// O que o resultado de um lote diria agora do que está registrado no core.
    fn secao(&self, cx: &mut TestAppContext) -> String {
        let core = cx.update(|cx| self.b.read(cx).backend.projetos.core(&self.id)).expect("core");
        core.secao_saude()
    }
}

fn avisos_com(cx: &mut TestAppContext, texto: &str) -> usize {
    cx.update(|cx| orquestrador_ui::avisos::visiveis(cx).iter().filter(|a| a.titulo == texto).count())
}

/// Os textos desenhados dentro do botão `id` da barra de navegação.
fn textos_do_botao(cx: &mut TestAppContext, janela: WindowHandle<Root>, id: &'static str) -> Vec<String> {
    let id = gpui_kit::ElementId::from(id);
    cx.update_window(janela.into(), |_, window, _| {
        let dentro = gpui_kit::base::test_support::texts(window).into_iter().filter(|t| t.path().contains(&id));
        dentro.map(|t| t.text().to_string()).collect()
    })
    .expect("janela")
}

/// O ícone da Saúde não leva número: com uma pasta na lista, o botão continua sem texto. O do Git, com um arquivo
/// alterado, leva, o que mostra que o teste enxergaria o número se houvesse um.
#[gpui_kit::test]
fn a_barra_da_saude_nao_leva_numero(cx: &mut TestAppContext) {
    let s = na_saude(cx, "saude-barra");
    std::fs::write(s.pasta.join("novo.txt"), "x\n").expect("novo");
    esperar(cx, s.janela, Duration::from_secs(60), |cx| !textos_do_botao(cx, s.janela, "nav-git").is_empty());
    assert_eq!(textos_do_botao(cx, s.janela, "nav-saude"), Vec::<String>::new());
}

/// A rota Saúde de ponta a ponta: a lista sai da análise, e "Adicionar ao Chat" cola o texto no rascunho do
/// orquestrador com o bracketed paste que a CLI ligou (a sequência atravessa o ConPTY) e registra a partida no core.
#[gpui_kit::test]
fn saude_cola_as_violacoes_no_rascunho_do_orquestrador(cx: &mut TestAppContext) {
    let s = na_saude(cx, "saude");
    // Sem orquestrador, o envio para no aviso, e o botão volta a valer.
    for vezes in 1..=2 {
        s.adicionar_ao_chat(cx);
        desenhar(cx, s.janela);
        assert_eq!(avisos_com(cx, SEM_ORQUESTRADOR), vezes);
    }

    let v = abrir_orquestrador(cx, s.janela, &s.b, Some(&s.id));
    cx.update_window(s.janela.into(), |_, window, _| assert!(window.find("tela-saude").visible())).expect("janela");
    s.adicionar_ao_chat(cx);
    // Fechar a rota logo depois não larga o envio, que o core mede por conta própria.
    s.fechar_rota(cx);
    // A tela fica no fim do texto: a última dependência, na ordem do motor, é a de `src/m9`.
    esperar(cx, s.janela, Duration::from_secs(30), |cx| texto_da_tela(cx, &v).contains("src/m9 (mesmo pacote)"));
    s.esperar_aviso(cx, ADICIONADO, 1);
    let secao = s.secao(cx);
    assert!(secao.contains("src/pedidos: pastas externas 11 → 11; nomes externos 11 → 11; imports curinga 0 → 0; arquivos 1 → 1\n"), "{secao}");
}

/// A partida só é registrada quando o texto chega ao chat: a colagem que falha, o projeto que fecha e o orquestrador
/// que sai no meio do cálculo não registram nada nem mexem na partida anterior.
#[gpui_kit::test]
fn saude_so_registra_a_partida_do_que_chegou_ao_chat(cx: &mut TestAppContext) {
    let s = na_saude(cx, "saude-falha");
    abrir_orquestrador(cx, s.janela, &s.b, Some(&s.id));
    let t = terminais(cx, &s.b);
    let registro = cx.update(|cx| s.b.read(cx).backend.terminais.clone());

    // A colagem falha: a CLI desliga o bracketed paste enquanto o core calcula.
    s.adicionar_ao_chat(cx);
    registro.receber(Some(&s.id), ORCHESTRATOR, b"\x1b[?2004l");
    s.esperar_aviso(cx, "O Orquestrador ainda não está pronto. Tente de novo em instantes.", 1);
    assert_eq!(s.secao(cx), "");
    registro.receber(Some(&s.id), ORCHESTRATOR, b"\x1b[?2004h");

    s.adicionar_ao_chat(cx);
    s.esperar_aviso(cx, ADICIONADO, 1);
    let secao = s.secao(cx);
    assert!(secao.contains("src/pedidos: pastas externas 11 → 11; nomes externos 11 → 11; imports curinga 0 → 0; arquivos 1 → 1\n"), "{secao}");

    // Daqui em diante um envio registrado poria a partida em 2 arquivos; a do primeiro tem 1.
    std::fs::write(s.pasta.join("src/pedidos/outro.ts"), "export const y = 1;\n").expect("outro");
    let anterior = "src/pedidos: pastas externas 11 → 11; nomes externos 11 → 11; imports curinga 0 → 0; arquivos 1 → 2\n";

    // O projeto em fechamento: nem cola nem registra, e não há o que avisar.
    s.adicionar_ao_chat(cx);
    s.b.update(cx, |b, _| b.fechando = Some(s.id.clone()));
    cx.run_until_parked();
    s.b.update(cx, |b, _| b.fechando = None);
    assert_eq!(avisos_com(cx, ADICIONADO), 1);
    let secao = s.secao(cx);
    assert!(secao.contains(anterior), "{secao}");

    // O orquestrador sai no meio. O envio anterior acabou, então o botão voltou a valer.
    s.adicionar_ao_chat(cx);
    let saiu = serde_json::json!({ "project": s.id, "code": 0 });
    t.update(cx, |t, cx| t.receber("orchestrator-exit", &saiu, cx));
    s.esperar_aviso(cx, SEM_ORQUESTRADOR, 1);
    let secao = s.secao(cx);
    assert!(secao.contains(anterior), "{secao}");
    assert_eq!(avisos_com(cx, ADICIONADO), 1);
}

/// O caminho inteiro pelo app: "Adicionar ao Chat", um lote delegado pelo orquestrador e, no resultado que ele recebe,
/// a seção SAÚDE com os números de antes e de depois.
#[gpui_kit::test]
fn saude_compara_antes_e_depois_no_resultado_do_lote(cx: &mut TestAppContext) {
    let s = na_saude(cx, "saude-lote");
    let v = abrir_orquestrador(cx, s.janela, &s.b, Some(&s.id));
    let t = terminais(cx, &s.b);
    s.adicionar_ao_chat(cx);
    s.esperar_aviso(cx, ADICIONADO, 1);
    // A seção do resultado não depende da rota aberta.
    s.fechar_rota(cx);

    // O trabalho: `pedidos` passa a depender de duas pastas e ganha um arquivo. Feito antes do lote, que assim não
    // altera nada e dispensa o revisor.
    importar(&s.pasta, 2);
    std::fs::write(s.pasta.join("src/pedidos/outro.ts"), "export const y = 1;\n").expect("outro");
    v.update(cx, |v, _| v.escrever("!delegar 1\r"));
    let projeto = Some(s.id.clone());
    esperar(cx, s.janela, Duration::from_secs(60), |cx| {
        cx.update(|cx| t.read(cx).projetos[&projeto].executores.len() == 1)
    });
    esperar(cx, s.janela, Duration::from_secs(60), |cx| cx.update_window(s.janela.into(), |_, w, _| w.try_find("escolha-confirmar").is_some()).unwrap());
    cx.update_window(s.janela.into(), |_, window, cx| window.click("escolha-confirmar", cx)).expect("janela");

    let resultado = s.pasta.join("lote.txt");
    esperar(cx, s.janela, Duration::from_secs(120), |_| resultado.is_file());
    let texto = std::fs::read_to_string(&resultado).expect("resultado");
    let secao = "--- SAÚDE ---\n\
        src/pedidos: pastas externas 11 → 2; nomes externos 11 → 2; imports curinga 0 → 0; arquivos 1 → 2\n\
        Pastas que passaram a aparecer: nenhuma\n\
        --- REVISÃO ---\n";
    assert!(texto.contains(secao), "{texto}");
}

#[gpui_kit::test]
fn tab_no_terminal_fica_no_shell(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "tab-shell");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 1);
    let t = terminais(cx, &b);
    let v = vista(cx, &t, &ids[0]);
    let foco = cx.update(|cx| v.read(cx).foco.clone());
    cx.update_window(janela.into(), |_, window, cx| window.focus(&foco, cx)).expect("janela");
    desenhar(cx, janela);
    cx.simulate_keystrokes(janela.into(), "tab shift-tab");
    desenhar(cx, janela);
    let ainda = cx.update_window(janela.into(), |_, window, _| foco.is_focused(window)).expect("janela");
    assert!(ainda, "o Tab global da árvore não tira o foco do terminal");
}

// Lacunas do porte de check-project-tabs-ui.mjs e check-titlebar-ui.mjs.

#[gpui_kit::test]
fn shell_sem_projeto_morre_ao_abrir_pasta_e_abre_de_novo_ao_fechar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "shell-sem-projeto");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(&pasta).expect("pasta");
    let (janela, b) = montar(cx, &tmp);
    let t = terminais(cx, &b);
    let primeiro = abrir_shells(cx, janela, &b, 1);
    assert_eq!(primeiro.len(), 1);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    // Com a pasta aberta, os shells sem projeto saem do painel (e morrem no core, `soltar_sem_projeto`).
    esperar(cx, janela, Duration::from_secs(10), |cx| shells(cx, &t).is_empty());
    assert!(cx.update(|cx| !t.read(cx).vistas.contains_key(&chave(None, &primeiro[0]))));
    let id = cx.update(|cx| b.read(cx).ativa.clone()).expect("ativa");
    if cx.update(|cx| b.read(cx).vista.terminal_aberto) {
        b.update(cx, |b, cx| b.alternar_terminal(cx));
    }
    b.update(cx, |b, cx| b.fechar_confirmado(&id, cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).abas.is_empty()));
    if cx.update(|cx| b.read(cx).vista.terminal_aberto) {
        b.update(cx, |b, cx| b.alternar_terminal(cx));
    }
    let novo = abrir_shells(cx, janela, &b, 1);
    assert_eq!(novo.len(), 1, "a aba do shell novo continua");
    assert_ne!(novo, primeiro, "id novo, sem colidir com o que morreu");
    let v = vista(cx, &t, &novo[0]);
    assert!(cx.update(|cx| v.read(cx).vivo), "o shell novo abre sem erro");
}

#[gpui_kit::test]
fn executor_em_execucao_nao_muda_o_titulo_e_marca_a_aba(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "executor-titulo");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(&pasta).expect("pasta");
    let (janela, b) = montar(cx, &tmp);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    let projeto = cx.update(|cx| b.read(cx).ativa.clone());
    let id = projeto.clone().expect("ativa");
    let t = terminais(cx, &b);
    t.update(cx, |t, cx| {
        t.projeto(&projeto).orquestrador = Some(super::painel::Orquestrador { escolha: Some(Choice::new("claude", "", "")), sobre: None });
        let ev = serde_json::json!({ "project": projeto, "id": "exec-1", "batch": "b", "index": 0, "title": "Teste", "state": "running", "choice": null });
        t.receber("node-added", &ev, cx);
    });
    desenhar(cx, janela);
    assert_eq!(cx.update(|cx| b.read(cx).titulo()), "projeto - Orquestrador", "o título nativo não mostra o executor");
    assert_eq!(cx.update(|cx| b.read(cx).ocupacao(&id, cx)), 1);
    cx.update_window(janela.into(), |_, window, _| {
        assert!(window.find(gpui_kit::SharedString::from(format!("ocupado-{id}"))).visible(), "ponto na aba");
    })
    .expect("janela");
    t.update(cx, |t, cx| {
        t.receber("node-state", &serde_json::json!({ "project": projeto, "id": "exec-1", "state": "done", "choice": null }), cx)
    });
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, _| {
        assert!(window.try_find(gpui_kit::SharedString::from(format!("ocupado-{id}"))).is_none());
    })
    .expect("janela");
}

#[gpui_kit::test]
fn iniciando_mostra_o_giro_ate_o_primeiro_texto_visivel(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "iniciando");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 1);
    let t = terminais(cx, &b);
    let v = vista(cx, &t, &ids[0]);
    let registro = cx.update(|cx| b.read(cx).backend.terminais.clone());
    // Motor sem PTY do outro lado: só chega o que o teste manda.
    let k = chave(None, "iniciando");
    let motor = registro.recriar(&k, 80, 24);
    v.update(cx, |v, cx| {
        v.trocar_motor(motor, cx);
        v.cli = Some(super::colar::Cli::Codex);
        v.ligar(cx);
    });
    let giro = |cx: &mut TestAppContext| cx.update_window(janela.into(), |_, w, _| w.try_find("terminal-iniciando").is_some()).unwrap();
    desenhar(cx, janela);
    assert!(giro(cx), "o giro aparece ao ligar");
    assert!(texto_da_tela(cx, &v).trim().is_empty());
    registro.receber(None, "iniciando", b"\x1b[?9001h\x1b[?1004h");
    desenhar(cx, janela);
    desenhar(cx, janela);
    assert!(cx.update(|cx| v.read(cx).iniciando) && giro(cx), "só controle não desliga");
    registro.receber(None, "iniciando", b"Codex pronto");
    desenhar(cx, janela);
    desenhar(cx, janela);
    assert!(!cx.update(|cx| v.read(cx).iniciando) && !giro(cx), "texto visível desliga");
}

#[gpui_kit::test]
fn ligar_shell_sem_cli_nao_mostra_o_giro(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "iniciando-shell");
    let (janela, b) = montar(cx, &tmp);
    let ids = abrir_shells(cx, janela, &b, 1);
    let t = terminais(cx, &b);
    let v = vista(cx, &t, &ids[0]);
    v.update(cx, |v, cx| v.ligar(cx));
    desenhar(cx, janela);
    assert!(!cx.update(|cx| v.read(cx).iniciando));
    assert!(cx.update_window(janela.into(), |_, w, _| w.try_find("terminal-iniciando").is_none()).unwrap());
}

#[gpui_kit::test]
fn abrir_terminal_fica_ocupado_ate_o_formulario_e_ignora_o_segundo_clique(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "ocupado");
    let pasta = tmp.0.join("projeto");
    std::fs::create_dir_all(&pasta).expect("pasta");
    let (janela, b) = montar(cx, &tmp);
    b.update(cx, |b, cx| b.abrir(pasta.clone(), cx));
    esperar(cx, janela, Duration::from_secs(10), |cx| cx.update(|cx| b.read(cx).ativa.is_some()));
    let projeto = cx.update(|cx| b.read(cx).ativa.clone());
    let t = terminais(cx, &b);
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("abrir-terminal", cx)).expect("janela");
    assert!(cx.update(|cx| t.read(cx).projetos[&projeto].carregando), "ocupado logo no clique");
    desenhar(cx, janela);
    cx.update_window(janela.into(), |_, window, cx| window.click("abrir-terminal", cx)).expect("janela");
    esperar(cx, janela, Duration::from_secs(60), |cx| cx.update(|cx| t.read(cx).form_aberto().is_some()));
    let form = cx.update(|cx| t.read(cx).form_aberto());
    assert!(!cx.update(|cx| t.read(cx).projetos[&projeto].carregando), "a marca sai com o formulário");
    for _ in 0..10 {
        cx.run_until_parked();
        desenhar(cx, janela);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(cx.update(|cx| t.read(cx).form_aberto()), form, "um formulário só");
}

// Barra de rolagem.

/// Um shell aberto cuja vista passa a um motor sem PTY, o `rolagem`: só chega à tela o que o teste manda.
fn vista_sem_pty(cx: &mut TestAppContext, tmp: &Tmp) -> (WindowHandle<Root>, Entity<VistaTerminal>, Arc<Registro>) {
    let (janela, b) = montar(cx, tmp);
    let ids = abrir_shells(cx, janela, &b, 1);
    let t = terminais(cx, &b);
    let v = vista(cx, &t, &ids[0]);
    let registro = cx.update(|cx| b.read(cx).backend.terminais.clone());
    let motor = registro.recriar(&chave(None, "rolagem"), 80, 24);
    v.update(cx, |v, cx| v.trocar_motor(motor, cx));
    desenhar(cx, janela);
    (janela, v, registro)
}

fn saida(cx: &mut TestAppContext, janela: WindowHandle<Root>, v: &Entity<VistaTerminal>, registro: &Registro, texto: &str) {
    registro.receber(None, "rolagem", texto.as_bytes());
    v.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    desenhar(cx, janela);
}

fn linhas(n: usize) -> String {
    (0..n).map(|i| format!("linha {i}\r\n")).collect()
}

/// Linhas no histórico e quantas delas estão abaixo da vista.
fn historico(cx: &mut TestAppContext, v: &Entity<VistaTerminal>) -> (usize, usize) {
    cx.update(|cx| {
        let e = v.read(cx).motor.travar();
        (e.term.grid().history_size(), e.term.grid().display_offset())
    })
}

/// O terminal inteiro na tela.
fn area(cx: &mut TestAppContext, janela: WindowHandle<Root>, v: &Entity<VistaTerminal>) -> Bounds<Pixels> {
    let id = SharedString::from(format!("term-{}", cx.update(|cx| v.read(cx).chave.1.clone())));
    cx.update_window(janela.into(), |_, window, _| window.find(id).bounds()).expect("janela")
}

/// O polegador da barra deste terminal, se está pintado: na faixa de 14 px da borda direita.
fn polegador(cx: &mut TestAppContext, janela: WindowHandle<Root>, v: &Entity<VistaTerminal>) -> Option<Bounds<Pixels>> {
    let area = area(cx, janela, v);
    cx.update_window(janela.into(), |_, window, _| {
        let escala = window.scale_factor();
        let cores = [cor::barra_polegador(), cor::barra_polegador_hover(), cor::barra_polegador_arrastando()];
        let logico = |v: f32| px(v / escala);
        window.painted_quads().into_iter().find_map(|q| {
            let pintada = q.background.as_solid()?;
            let do_polegador = pintada.a > 0. && cores.iter().any(|c| (c.h, c.s, c.l) == (pintada.h, pintada.s, pintada.l));
            let b = Bounds::new(
                point(logico(q.bounds.origin.x.as_f32()), logico(q.bounds.origin.y.as_f32())),
                size(logico(q.bounds.size.width.as_f32()), logico(q.bounds.size.height.as_f32())),
            );
            let na_faixa = (b.origin.x - (area.right() - px(14.))).abs() < px(1.)
                && b.origin.y > area.origin.y - px(1.)
                && b.bottom() < area.bottom() + px(1.);
            (do_polegador && na_faixa).then_some(b)
        })
    })
    .expect("janela")
}

fn mover(cx: &mut TestAppContext, janela: WindowHandle<Root>, position: Point<Pixels>, pressed_button: Option<MouseButton>) {
    evento(cx, janela, PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, ..Default::default() }));
}

fn apertar(cx: &mut TestAppContext, janela: WindowHandle<Root>, position: Point<Pixels>) {
    mover(cx, janela, position, None);
    let e = MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() };
    evento(cx, janela, PlatformInput::MouseDown(e));
}

fn soltar(cx: &mut TestAppContext, janela: WindowHandle<Root>, position: Point<Pixels>) {
    let e = MouseUpEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() };
    evento(cx, janela, PlatformInput::MouseUp(e));
}

/// Roda do mouse; `linhas` positivas sobem no histórico.
fn roda(cx: &mut TestAppContext, janela: WindowHandle<Root>, position: Point<Pixels>, linhas: f32) {
    mover(cx, janela, position, None);
    let e = ScrollEvent { position, delta: ScrollDelta::Lines(point(0., linhas)), ..Default::default() };
    evento(cx, janela, PlatformInput::Scroll(e));
}

/// Um ponto dentro da grade.
fn na_grade(cx: &mut TestAppContext, v: &Entity<VistaTerminal>) -> Point<Pixels> {
    let (origem, _) = cx.update(|cx| v.read(cx).geometria());
    point(origem.x + px(40.), origem.y + px(40.))
}

#[gpui_kit::test]
fn faixa_da_barra_reservada_nao_muda_as_colunas(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "barra-colunas");
    let (janela, v, registro) = vista_sem_pty(cx, &tmp);
    let area = area(cx, janela, &v);
    let (_, celula) = cx.update(|cx| v.read(cx).geometria());
    let tamanho = cx.update(|cx| v.read(cx).tamanho());
    // 12 px de recuo à esquerda e os 14 px da barra à direita.
    assert_eq!(tamanho.0, ((area.size.width - px(26.)) / celula.width).floor() as u16);
    assert!(polegador(cx, janela, &v).is_none(), "sem histórico não há barra");
    saida(cx, janela, &v, &registro, &linhas(100));
    assert!(polegador(cx, janela, &v).is_some());
    assert_eq!(cx.update(|cx| v.read(cx).tamanho()), tamanho, "a barra não muda as colunas");
    // A tela alternativa não tem histórico: a barra some, a faixa fica.
    saida(cx, janela, &v, &registro, "\x1b[?1049h");
    assert!(polegador(cx, janela, &v).is_none());
    assert_eq!(cx.update(|cx| v.read(cx).tamanho()), tamanho);
    saida(cx, janela, &v, &registro, "\x1b[?1049l");
    assert!(polegador(cx, janela, &v).is_some());
}

#[gpui_kit::test]
fn historico_vira_offset_e_tamanho_e_o_offset_volta_em_linhas(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "barra-offset");
    let (janela, v, registro) = vista_sem_pty(cx, &tmp);
    saida(cx, janela, &v, &registro, &linhas(100));
    let area = area(cx, janela, &v);
    let ch = cx.update(|cx| v.read(cx).geometria().1.height);
    let barra = cx.update(|cx| v.read(cx).rolagem_barra());
    let (h, abaixo) = historico(cx, &v);
    assert!(h > 50 && abaixo == 0);
    let viewport = barra.viewport_bounds();
    assert!((viewport.origin.x - area.origin.x).abs() < px(0.5) && (viewport.origin.y - area.origin.y).abs() < px(0.5));
    assert!((viewport.size.width - area.size.width).abs() < px(0.5));
    assert!((viewport.size.height - area.size.height).abs() < px(0.5));
    // O intervalo de rolagem é o histórico, e no fim o offset é o mais negativo.
    assert_eq!(barra.content_size().height, viewport.size.height + ch * h as f32);
    let fim = point(px(0.), -(ch * h as f32));
    assert_eq!(barra.offset(), fim);

    barra.set_offset(point(px(0.), px(0.)));
    assert_eq!(historico(cx, &v), (h, h), "topo");
    assert_eq!(barra.offset().y, px(0.));
    barra.set_offset(point(px(0.), -(ch * (h - 3) as f32) - ch * 0.4));
    assert_eq!(historico(cx, &v), (h, 3), "linhas inteiras");
    assert_eq!(barra.offset().y, -(ch * (h - 3) as f32));
    // Saída entre o desenho e o arrasto: o fim do trilho continua sendo o fim.
    registro.receber(None, "rolagem", linhas(5).as_bytes());
    barra.set_offset(fim);
    assert_eq!(historico(cx, &v), (h + 5, 0));
}

#[gpui_kit::test]
fn saida_nova_nao_revela_a_barra_e_a_volta_ao_fim_revela(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "barra-atividade");
    let (janela, v, registro) = vista_sem_pty(cx, &tmp);
    saida(cx, janela, &v, &registro, &linhas(100));
    // A plataforma de teste pede barras sempre visíveis; o esconde-e-mostra é o do Windows padrão.
    cx.update(|cx| gpui_kit::base::Theme::global_mut(cx).scrollbar = tema_barra(true));
    mover(cx, janela, point(px(1.), px(1.)), None);
    let passar = |cx: &mut TestAppContext, ms| {
        desenhar(cx, janela);
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
        desenhar(cx, janela);
    };
    passar(cx, 2000);
    passar(cx, 1000);
    assert!(polegador(cx, janela, &v).is_none());
    let barra = cx.update(|cx| v.read(cx).rolagem_barra());
    let antes = barra.scroll_activity();
    let digitar = |cx: &mut TestAppContext| {
        cx.update_window(janela.into(), |_, window, cx| v.update(cx, |v, cx| v.replace_text_in_range(None, "x", window, cx)))
            .expect("janela");
    };
    saida(cx, janela, &v, &registro, &linhas(10));
    digitar(cx);
    passar(cx, 200);
    assert_eq!(barra.scroll_activity(), antes, "saída nova e tecla no fim não são rolagem");
    assert!(polegador(cx, janela, &v).is_none());
    // Rolado para cima, a saída nova também não conta.
    let (h, _) = historico(cx, &v);
    let ch = cx.update(|cx| v.read(cx).geometria().1.height);
    barra.content_size();
    barra.set_offset(point(px(0.), -(ch * (h / 2) as f32)));
    saida(cx, janela, &v, &registro, &linhas(10));
    assert!(historico(cx, &v).1 > 0);
    assert_eq!(barra.scroll_activity(), antes);
    digitar(cx);
    assert_eq!(historico(cx, &v).1, 0, "digitar volta ao fim");
    assert_ne!(barra.scroll_activity(), antes);
    passar(cx, 200);
    assert!(polegador(cx, janela, &v).is_some(), "a volta ao fim revela a barra");
    passar(cx, 500);
    passar(cx, 1000);
    assert!(polegador(cx, janela, &v).is_none(), "e ela some sozinha");
}

#[gpui_kit::test]
fn roda_e_selecao_no_historico_contam_e_roda_do_programa_nao(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "barra-roda");
    let (janela, v, registro) = vista_sem_pty(cx, &tmp);
    saida(cx, janela, &v, &registro, &linhas(100));
    let area = area(cx, janela, &v);
    let p = na_grade(cx, &v);
    let barra = cx.update(|cx| v.read(cx).rolagem_barra());
    let mut antes = barra.scroll_activity();
    let mut contou = || {
        let agora = barra.scroll_activity();
        std::mem::replace(&mut antes, agora) != agora
    };
    roda(cx, janela, p, -3.);
    assert!(!contou(), "no fim, a roda para baixo não rola");
    roda(cx, janela, p, 3.);
    assert_eq!(historico(cx, &v).1, 3);
    assert!(contou());
    // Sobre a faixa da barra a roda também rola.
    roda(cx, janela, point(area.right() - px(5.), p.y), 2.);
    assert_eq!(historico(cx, &v).1, 5);
    assert!(contou());
    // Arrastar a seleção para cima da grade rola uma linha.
    apertar(cx, janela, p);
    mover(cx, janela, point(p.x, area.origin.y + px(2.)), Some(MouseButton::Left));
    assert_eq!(historico(cx, &v).1, 6);
    assert!(contou());
    soltar(cx, janela, p);
    // O programa que pede o mouse recebe a roda: o histórico fica onde está.
    saida(cx, janela, &v, &registro, "\x1b[?1000h\x1b[?1006h");
    roda(cx, janela, p, 3.);
    assert_eq!(historico(cx, &v).1, 6);
    assert!(!contou());
}

#[gpui_kit::test]
fn polegador_e_trilho_rolam_e_a_faixa_nao_seleciona_nem_vai_ao_programa(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "barra-arrasto");
    let (janela, v, registro) = vista_sem_pty(cx, &tmp);
    saida(cx, janela, &v, &registro, &linhas(200));
    let area = area(cx, janela, &v);
    let (h, _) = historico(cx, &v);
    let p = na_grade(cx, &v);
    let livre = |cx: &mut TestAppContext| {
        cx.update(|cx| !v.read(cx).relatando_mouse() && v.read(cx).motor.travar().term.selection.is_none())
    };
    // Com o programa pedindo o mouse, o clique na grade vai para ele; o da faixa, não.
    saida(cx, janela, &v, &registro, "\x1b[?1000h");
    apertar(cx, janela, p);
    assert!(cx.update(|cx| v.read(cx).relatando_mouse()));
    soltar(cx, janela, p);

    let pol = polegador(cx, janela, &v).expect("barra");
    assert!((pol.bottom() - area.bottom()).abs() < px(1.), "no fim do histórico o polegador encosta embaixo");
    apertar(cx, janela, pol.center());
    assert!(livre(cx));
    let topo = point(pol.center().x, area.origin.y - px(40.));
    mover(cx, janela, topo, Some(MouseButton::Left));
    soltar(cx, janela, topo);
    assert_eq!(historico(cx, &v).1, h, "arrastado até o topo");

    // Clique no trilho: vai para o ponto clicado.
    let meio = point(topo.x, area.center().y);
    apertar(cx, janela, meio);
    assert!(livre(cx));
    soltar(cx, janela, meio);
    let abaixo = historico(cx, &v).1;
    assert!(abaixo > h / 4 && abaixo < h * 3 / 4, "{abaixo} de {h}");

    // Sem o programa: o clique na faixa não começa seleção.
    saida(cx, janela, &v, &registro, "\x1b[?1000l");
    apertar(cx, janela, meio);
    mover(cx, janela, point(meio.x, meio.y + px(30.)), Some(MouseButton::Left));
    assert!(livre(cx));
    soltar(cx, janela, meio);
}

#[gpui_kit::test]
fn clique_na_faixa_da_barra_foca_o_terminal(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-term", "barra-foco");
    let (janela, v, registro) = vista_sem_pty(cx, &tmp);
    let foco = cx.update(|cx| v.read(cx).foco.clone());
    // Com o programa pedindo o mouse: o clique da faixa não pode ir para ele.
    saida(cx, janela, &v, &registro, "\x1b[?1000h");
    let area = area(cx, janela, &v);
    let clicar_sem_foco = |cx: &mut TestAppContext, ponto: Point<Pixels>| {
        cx.update_window(janela.into(), |_, window, cx| window.blur(cx)).expect("janela");
        desenhar(cx, janela);
        let focado = |cx: &mut TestAppContext| {
            cx.update_window(janela.into(), |_, window, _| foco.is_focused(window)).expect("janela")
        };
        assert!(!focado(cx));
        apertar(cx, janela, ponto);
        assert!(focado(cx), "clique em {ponto:?}");
        assert!(cx.update(|cx| !v.read(cx).relatando_mouse() && v.read(cx).motor.travar().term.selection.is_none()));
        soltar(cx, janela, ponto);
    };
    // A faixa reservada, ainda sem histórico nem barra.
    clicar_sem_foco(cx, point(area.right() - px(7.), area.center().y));
    saida(cx, janela, &v, &registro, &linhas(200));
    let pol = polegador(cx, janela, &v).expect("barra");
    // O polegador e o trilho: a barra consome o clique.
    clicar_sem_foco(cx, pol.center());
    clicar_sem_foco(cx, point(pol.center().x, area.center().y));
}
