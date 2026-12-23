//! Testes da tela Git e das vistas numa janela sem tela, com o simulado.
use crate::comparador::{COLUNA_REGUA, LARGURA_REGUA};
use crate::comum::{Alvo, Lado};
use crate::conflito::{EventoConflito, VisaoConflito};
use crate::conflito_texto::Escolha;
use crate::diff::{EventoDiff, VisaoDiff};
use crate::fonte::{Estado, Fonte, FonteGit, Kind};
use crate::guarda::GuardaGit;
use crate::simulado::{ModoSimulado, Simulado};
use crate::tela::{EstadoHover, EventoGit, ModoCommit, Remoto, TelaGit, Vista};
use crate::diff::Modo;
use crate::fonte::{Branches, CommitHoverDetail};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext, Bounds, Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext,
    WindowBounds, WindowOptions,
};
use orquestrador_ui::tema::cor;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

fn iniciar(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        orquestrador_ui::tema::aplicar(cx);
        crate::init(cx);
    });
}

fn opcoes() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(1400.), px(900.)) })),
        ..Default::default()
    }
}

fn montar(cx: &mut TestAppContext, s: &Arc<Simulado>) -> (AnyWindowHandle, Entity<TelaGit>, Rc<RefCell<Vec<EventoGit>>>) {
    iniciar(cx);
    let fonte: Fonte = s.clone();
    let eventos = Rc::new(RefCell::new(Vec::new()));
    let ev = eventos.clone();
    let (janela, tela) = cx.update(|cx| {
        let (janela, tela) =
            gpui_kit::open_window(opcoes(), cx, move |window, cx| cx.new(|cx| TelaGit::new(fonte, GuardaGit::new(), window, cx)))
                .expect("janela de teste");
        cx.subscribe(&tela, move |_, e: &EventoGit, _| ev.borrow_mut().push(e.clone())).detach();
        (janela, tela)
    });
    cx.run_until_parked();
    (janela, tela, eventos)
}

fn status_de(tela: &Entity<TelaGit>, cx: &mut TestAppContext) -> crate::fonte::Status {
    cx.read(|cx| match tela.read(cx).estado() {
        Some(Estado::Repo { status }) => status.clone(),
        e => panic!("sem repositório: {e:?}"),
    })
}

fn na_janela<R>(cx: &mut TestAppContext, j: AnyWindowHandle, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R) -> R {
    cx.update_window(j, |_, window, cx| f(window, cx)).expect("janela")
}

#[gpui_kit::test]
fn status_lido_com_secoes_e_contagem(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, eventos) = montar(cx, &s);
    let st = status_de(&tela, cx);
    assert_eq!(st.files.len(), 12);
    assert_eq!(st.files.iter().filter(|f| f.staged.is_some()).count(), 4);
    assert_eq!(st.files.iter().filter(|f| f.unstaged.is_some()).count(), 11);
    assert_eq!((st.ahead, st.behind), (1, 0));
    assert!(eventos.borrow().iter().any(|e| matches!(e, EventoGit::Estado(Some(Estado::Repo { .. })))), "badge recebe o estado");
    na_janela(cx, j, |w, cx| {
        w.render_frame(cx);
        assert!(w.find("tela-git").visible());
        assert!(w.find("aba-alteracoes").visible());
    });
}

#[gpui_kit::test]
fn preparar_todas_e_tirar_todas(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.preparar(Vec::new(), false, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_stage"), 1);
    let st = status_de(&tela, cx);
    // Conflito e binário sem texto do Git ficam em Alterações; o não rastreado vira novo no índice.
    assert_eq!(st.files.iter().find(|f| f.path == "docs/rascunho-painel.md").and_then(|f| f.staged), Some(Kind::Added));
    assert!(st.files.iter().filter(|f| f.unstaged == Some(Kind::Conflicted)).count() == 2);
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.preparar(Vec::new(), true, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_unstage"), 1);
    let st = status_de(&tela, cx);
    assert_eq!(st.files.iter().filter(|f| f.staged.is_some()).count(), 0, "tirar todas esvazia as preparadas");
}

#[gpui_kit::test]
fn ctrl_clique_marca_e_prepara_em_lote(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, eventos) = montar(cx, &s);
    let st = status_de(&tela, cx);
    let a = st.files.iter().find(|f| f.path == "README.md").unwrap().clone();
    let b = st.files.iter().find(|f| f.path == "src/sem-quebra.ts").unwrap().clone();
    tela.update(cx, |t, cx| {
        t.escolher_linha(&a, Lado::Alteracoes, true, cx);
        t.escolher_linha(&b, Lado::Alteracoes, true, cx);
    });
    assert!(!eventos.borrow().iter().any(|e| matches!(e, EventoGit::AbrirAlvo { .. })), "Ctrl+clique só marca");
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.preparar_linha(&a, Lado::Alteracoes, w, cx)));
    cx.run_until_parked();
    let st = status_de(&tela, cx);
    for p in ["README.md", "src/sem-quebra.ts"] {
        let f = st.files.iter().find(|f| f.path == p).unwrap();
        assert!(f.staged.is_some() && f.unstaged.is_none(), "{p} preparado no lote");
    }
    // Clique simples abre a revisão em prévia; conflito abre o conflito.
    let c = st.files.iter().find(|f| f.path == "src/conflito.ts").unwrap().clone();
    tela.update(cx, |t, cx| t.escolher_linha(&c, Lado::Alteracoes, false, cx));
    assert!(eventos.borrow().contains(&EventoGit::AbrirAlvo { alvo: Alvo::Conflito { caminho: "src/conflito.ts".into() }, permanente: false }));
}

#[gpui_kit::test]
fn commit_limpa_a_mensagem_e_recarrega_o_grafo(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    let grafo_antes = s.contar("git_graph");
    assert!(grafo_antes >= 1, "o grafo carrega com a tela ativa");
    let head = status_de(&tela, cx).head;
    na_janela(cx, j, |w, cx| {
        tela.update(cx, |t, cx| {
            t.definir_mensagem("Novo commit", w, cx);
            t.commitar(ModoCommit::Commit, w, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(s.contar("git_commit"), 1);
    assert_eq!(s.contar("git_push"), 0);
    assert_eq!(cx.read(|cx| tela.read(cx).mensagem(cx)), "", "commit feito limpa a mensagem");
    assert_ne!(status_de(&tela, cx).head, head);
    assert!(s.contar("git_graph") > grafo_antes, "o grafo recarrega depois do commit");
    let topo = cx.read(|cx| tela.read(cx).grafo_commits().first().map(|c| (c.commit.subject.clone(), c.refs.iter().any(|r| r.name == "main"))));
    assert_eq!(topo, Some(("Novo commit".to_string(), true)), "o commit novo no topo com a etiqueta main");
}

#[gpui_kit::test]
fn commit_e_push_e_falha_mantem_a_mensagem(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    s.falhar("git_commit", Some("recusado"));
    na_janela(cx, j, |w, cx| {
        tela.update(cx, |t, cx| {
            t.definir_mensagem("Mensagem", w, cx);
            t.commitar(ModoCommit::CommitPush, w, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| tela.read(cx).mensagem(cx)), "Mensagem", "commit com erro mantém a mensagem");
    assert!(cx.read(orquestrador_ui::avisos::visiveis).iter().any(|a| a.titulo.as_ref() == "recusado"), "o erro do Git em aviso");
    assert_eq!(s.contar("git_push"), 0, "sem commit, sem push");
    s.falhar("git_commit", None);
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.commitar(ModoCommit::CommitPush, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_push"), 1, "commit e push envia depois do commit");
}

#[gpui_kit::test]
fn sem_mensagem_ou_sem_preparado_nao_commita(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.commitar(ModoCommit::Commit, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_commit"), 0);
}

#[gpui_kit::test]
fn executor_ativo_recusa_receber_e_trocar_branch(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    tela.update(cx, |t, cx| t.definir_travado(true, cx));
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.remoto(Remoto::Pull, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_pull"), 0, "Receber com executor ativo só explica");
    assert!(cx.read(orquestrador_ui::avisos::visiveis).iter().any(|a| a.titulo.as_ref() == crate::comum::TRAVADO));
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.remoto(Remoto::Fetch, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_fetch"), 1, "Buscar continua");
}

#[gpui_kit::test]
fn guarda_compartilhada_recusa_a_segunda_operacao(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    iniciar(cx);
    let fonte: Fonte = s.clone();
    let guarda = GuardaGit::new();
    let g2 = guarda.clone();
    let (j, tela) = cx.update(|cx| {
        gpui_kit::open_window(opcoes(), cx, move |window, cx| cx.new(|cx| TelaGit::new(fonte, g2, window, cx))).unwrap()
    });
    cx.run_until_parked();
    // Outra tela (o editor) está gravando: a lateral espera e avisa.
    let vez = na_janela(cx, j, |w, cx| guarda.entrar(w, cx)).unwrap();
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.preparar(Vec::new(), false, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_stage"), 0);
    assert!(cx.read(orquestrador_ui::avisos::visiveis).iter().any(|a| a.titulo.as_ref() == "Espere a operação do Git em andamento terminar."));
    drop(vez);
    na_janela(cx, j, |w, cx| tela.update(cx, |t, cx| t.preparar(Vec::new(), false, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_stage"), 1);
    assert!(!guarda.ocupada(), "a operação libera a trava no fim");
}

#[gpui_kit::test]
fn sem_repositorio_inicializa_e_volta_ao_normal(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::new(ModoSimulado::SemRepo));
    let (j, tela, _) = montar(cx, &s);
    assert_eq!(cx.read(|cx| tela.read(cx).estado().cloned()), Some(Estado::NoRepo));
    na_janela(cx, j, |w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("aba-alteracoes").is_none(), "sem abas fora do modo repo");
        w.click("inicializar", cx);
    });
    cx.run_until_parked();
    assert_eq!(s.contar("git_init"), 1);
    assert!(matches!(cx.read(|cx| tela.read(cx).estado().cloned()), Some(Estado::Repo { .. })));
    assert_eq!(s.contar("git_graph"), 1, "o grafo só consulta no modo repo");
}

#[gpui_kit::test]
fn git_ausente_e_repositorio_acima_dizem_o_motivo(cx: &mut TestAppContext) {
    for (modo, esperado) in [(ModoSimulado::SemGit, Estado::NoGit), (ModoSimulado::RepoAcima, Estado::RepoAbove { root: "C:\\projetos".into() })] {
        let s = Arc::new(Simulado::new(modo));
        let (j, tela, _) = montar(cx, &s);
        assert_eq!(cx.read(|cx| tela.read(cx).estado().cloned()), Some(esperado));
        na_janela(cx, j, |w, cx| {
            w.render_frame(cx);
            assert!(w.try_find("inicializar").is_none(), "sem botão");
        });
        assert_eq!(s.contar("git_graph") + s.contar("git_history"), 0);
    }
}

#[gpui_kit::test]
fn troca_de_modo_em_execucao_sem_recarregar(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (_, tela, _) = montar(cx, &s);
    s.trocar_modo(ModoSimulado::SemRepo);
    let t = tela.update(cx, |t, cx| t.atualizar(cx));
    cx.run_until_parked();
    drop(t);
    assert_eq!(cx.read(|cx| tela.read(cx).estado().cloned()), Some(Estado::NoRepo));
}

#[gpui_kit::test]
fn grafo_com_os_commits_etiquetas_e_faixas(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (_, tela, _) = montar(cx, &s);
    let commits = cx.read(|cx| tela.read(cx).grafo_commits().to_vec());
    assert_eq!(commits.iter().map(|c| c.commit.short.as_str()).collect::<Vec<_>>(), ["9f3a1c2", "4b2e8d0", "d7e1a9c", "a2c4e6f"]);
    let nomes: Vec<String> = commits.iter().flat_map(|c| c.refs.iter().map(|r| r.name.clone())).collect();
    assert_eq!(nomes, ["main", "v0.1.7", "origin/main", "feat/painel-git"]);
    assert!(commits[0].refs[0].current, "main atual");
    // O merge desenha duas faixas.
    let larguras = cx.read(|cx| tela.read(cx).grafo_larguras());
    assert_eq!(larguras, [1, 2, 2, 2]);
    // Recolher não consulta; abrir de novo com a mesma chave também não.
    let antes = s.contar("git_graph");
    tela.update(cx, |t, cx| t.alternar_grafo(cx));
    tela.update(cx, |t, cx| t.alternar_grafo(cx));
    cx.run_until_parked();
    assert_eq!(s.contar("git_graph"), antes);
}

#[gpui_kit::test]
fn grafo_abre_os_arquivos_do_commit_e_recolhe(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (_, tela, _) = montar(cx, &s);
    let hash = "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11";
    tela.update(cx, |t, cx| t.alternar_commit_do_grafo(hash, cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| tela.read(cx).arquivos_abertos_no_grafo()), Some(4));
    tela.update(cx, |t, cx| t.alternar_commit_do_grafo(hash, cx));
    assert_eq!(cx.read(|cx| tela.read(cx).arquivos_abertos_no_grafo()), None, "clicar de novo recolhe");
    // Detalhe em cache: abrir de novo não relê.
    tela.update(cx, |t, cx| t.alternar_commit_do_grafo(hash, cx));
    cx.run_until_parked();
    assert_eq!(s.contar("git_commit_detail"), 1);
}

#[gpui_kit::test]
fn historico_do_projeto_e_do_arquivo(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (_, tela, _) = montar(cx, &s);
    assert_eq!(s.contar("git_history"), 0, "o histórico só consulta quando aberto");
    tela.update(cx, |t, cx| t.pedir_historico(None, cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| tela.read(cx).vista()), Vista::Historico);
    assert_eq!(cx.read(|cx| tela.read(cx).historico_commits().len()), 4);
    // Voltar à aba não recarrega à toa.
    tela.update(cx, |t, cx| {
        t.mostrar_vista(Vista::Alteracoes, cx);
        t.mostrar_vista(Vista::Historico, cx);
    });
    cx.run_until_parked();
    assert_eq!(s.contar("git_history"), 1);
    tela.update(cx, |t, cx| t.pedir_historico(Some("src/main.tsx".into()), cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| tela.read(cx).historico_commits().len()), 1, "só o commit que mexeu no arquivo");
    tela.update(cx, |t, cx| t.abrir_commit_do_historico("a2c4e6f8b0d2e4f6a8c0b2d4e6f8a0c2e4b6d8f0", cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| tela.read(cx).arquivos_abertos_no_historico()), Some(6));
}

#[gpui_kit::test]
fn poll_igual_nao_avisa_e_cutucar_adianta(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (_, tela, eventos) = montar(cx, &s);
    let n_eventos = eventos.borrow().len();
    let lidas = s.contar("git_status");
    cx.executor().advance_clock(Duration::from_secs(12));
    cx.run_until_parked();
    assert!(s.contar("git_status") > lidas, "o status é relido sozinho");
    assert_eq!(eventos.borrow().len(), n_eventos, "resposta igual não emite estado novo");
    let lidas = s.contar("git_status");
    tela.update(cx, |t, _| t.cutucar());
    cx.run_until_parked();
    assert_eq!(s.contar("git_status"), lidas + 1, "evento de executor adianta a rodada");
    // Rajada de cutucadas vira no máximo uma rodada pendente.
    tela.update(cx, |t, _| {
        for _ in 0..10 {
            t.cutucar();
        }
    });
    cx.run_until_parked();
    assert!(s.contar("git_status") <= lidas + 3);
}

fn montar_vista<V: 'static + gpui_kit::Render>(
    cx: &mut TestAppContext,
    construir: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    iniciar(cx);
    let r = cx.update(|cx| gpui_kit::open_window(opcoes(), cx, move |window, cx| cx.new(|cx| construir(window, cx))).unwrap());
    cx.run_until_parked();
    r
}

fn conferir_liberacao_ao_fechar<V: 'static>(cx: &mut TestAppContext, j: AnyWindowHandle, v: Entity<V>, guarda: &GuardaGit) {
    assert!(guarda.ocupada(), "a operação tomou a trava");
    let fraca = v.downgrade();
    drop(v);
    na_janela(cx, j, |w, _| w.remove_window());
    assert!(fraca.upgrade().is_none(), "a vista continua viva");
    cx.run_until_parked();
    assert!(!guarda.ocupada(), "a trava ficou presa ao fechar a aba");
}

#[gpui_kit::test]
fn diff_libera_a_guarda_ao_fechar_durante_preparo(cx: &mut TestAppContext) {
    let fonte: Fonte = Arc::new(Simulado::default());
    let guarda = GuardaGit::new();
    let g2 = guarda.clone();
    let alvo = Alvo::Diff { lado: Lado::Alteracoes, caminho: "src/editor-workspace.tsx".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, g2, alvo, w, cx));
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.preparar_bloco(0, w, cx)));
    conferir_liberacao_ao_fechar(cx, j, v, &guarda);
}

#[gpui_kit::test]
fn diff_prepara_bloco_com_a_revisao_vista(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Diff { lado: Lado::Alteracoes, caminho: "src/editor-workspace.tsx".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    let eventos = Rc::new(RefCell::new(Vec::new()));
    let ev = eventos.clone();
    cx.update(|cx| cx.subscribe(&v, move |_, e: &EventoDiff, _| ev.borrow_mut().push(e.clone())).detach());
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 2);
    assert_eq!(cx.read(|cx| v.read(cx).modo()), Modo::LadoALado, "lado a lado por padrão");
    let r = cx.read(|cx| v.read(cx).bloco(0)).unwrap();
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.preparar_bloco(0, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_stage_hunk"), 1);
    assert!(eventos.borrow().contains(&EventoDiff::AtualizarGit));
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 1, "o bloco preparado sai do lado das alterações");
    // O bloco antigo (revisão velha) é recusado pelo Git e nada muda.
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.descartar_bloco_confirmado(r, w, cx)));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 1);
    // Rascunho aberto bloqueia o descarte.
    let r = cx.read(|cx| v.read(cx).bloco(0)).unwrap();
    v.update(cx, |v, cx| v.definir_rascunho(true, cx));
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.descartar_bloco_confirmado(r.clone(), w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_discard_hunk"), 1, "só a tentativa com revisão velha chegou ao Git");
    v.update(cx, |v, cx| v.definir_rascunho(false, cx));
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.descartar_bloco_confirmado(r, w, cx)));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 0);
}

#[gpui_kit::test]
fn diff_navega_e_troca_o_modo(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Diff { lado: Lado::Alteracoes, caminho: "src/sem-quebra.ts".into() };
    let (_, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 3, "três blocos, o último sem quebra no fim");
    v.update(cx, |v, cx| {
        v.passo(1, cx);
        v.passo(1, cx);
        v.passo(1, cx);
    });
    assert_eq!(cx.read(|cx| v.read(cx).atual()), Some(2), "Próximo para no último");
    v.update(cx, |v, cx| v.passo(-5, cx));
    assert_eq!(cx.read(|cx| v.read(cx).atual()), Some(0));
    v.update(cx, |v, cx| v.alternar_modo(cx));
    assert_eq!(cx.read(|cx| v.read(cx).modo()), Modo::Unificado);
    // Poll com a resposta igual não refaz o comparador.
    let lidas = s.contar("git_review_diff");
    cx.executor().advance_clock(Duration::from_secs(12));
    cx.run_until_parked();
    assert!(s.contar("git_review_diff") > lidas);
    assert_eq!(cx.read(|cx| v.read(cx).atual()), Some(0));
}

/// O texto ao lado do caminho e os botões, em cada situação; `passo` anda antes de conferir.
#[gpui_kit::test]
fn a_barra_do_diff_diz_onde_se_esta_e_so_oferece_o_que_vale(cx: &mut TestAppContext) {
    const TODOS: [&str; 9] = [
        "anterior", "proximo", "abrir-bloco", "preparar-bloco", "tirar-bloco", "descartar-bloco", "preparar-arquivo", "modo", "descartar-arquivo",
    ];
    let indice = |lado, caminho: &str| Alvo::Diff { lado, caminho: caminho.into() };
    let commit = Alvo::Commit { hash: "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11".into(), caminho: "src/lib/utils.ts".into() };
    let do_bloco = ["anterior", "proximo", "abrir-bloco", "preparar-bloco", "descartar-bloco", "modo", "descartar-arquivo"];
    let casos: [(Alvo, i32, &str, &[&str]); 7] = [
        (indice(Lado::Alteracoes, "src/sem-quebra.ts"), 0, "bloco 1 de 3", &do_bloco),
        (indice(Lado::Alteracoes, "src/sem-quebra.ts"), 1, "bloco 2 de 3", &do_bloco),
        (indice(Lado::Preparadas, "src/App.tsx"), 0, "bloco 1 de 1", &["anterior", "proximo", "abrir-bloco", "tirar-bloco", "modo"]),
        (indice(Lado::Alteracoes, "docs/rascunho-painel.md"), 0, "arquivo novo, não rastreado", &["preparar-arquivo", "descartar-arquivo"]),
        // Binário: sem blocos a contar, e a aba mostra uma nota no lugar da barra.
        (indice(Lado::Alteracoes, "assets/logo.png"), 0, "alterações", &[]),
        (indice(Lado::Preparadas, "assets/logo.png"), 0, "preparadas", &[]),
        (commit, 0, "commit 4b2e8d0 · somente leitura", &["anterior", "proximo", "modo"]),
    ];
    for (alvo, passo, texto, botoes) in casos {
        let fonte: Fonte = Arc::new(Simulado::default());
        let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
        v.update(cx, |v, cx| v.passo(passo, cx));
        assert_eq!(cx.read(|cx| v.read(cx).contador()), texto);
        na_janela(cx, j, |w, cx| {
            w.render_frame(cx);
            let vistos: Vec<&str> = TODOS.into_iter().filter(|id| w.try_find(*id).is_some()).collect();
            assert_eq!(vistos, botoes, "{texto}");
        });
    }
}

#[gpui_kit::test]
fn diff_f8_rola_a_unidade_ao_terco(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Diff { lado: Lado::Alteracoes, caminho: "src/sem-quebra.ts".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    let desenhar = |cx: &mut TestAppContext| {
        na_janela(cx, j, |w, _| w.refresh());
        cx.run_until_parked();
    };
    desenhar(cx);
    assert!(cx.read(|cx| v.read(cx).faixa_atual()).is_some(), "a geometria sai do primeiro desenho");
    for passo in [1, 1, -1] {
        v.update(cx, |v, cx| v.passo(passo, cx));
        desenhar(cx);
        let (topo, _) = cx.read(|cx| v.read(cx).faixa_atual()).unwrap();
        let rolagem = cx.read(|cx| v.read(cx).rolagem());
        // 900 de janela; o corpo é a janela menos a barra de 28 px.
        let alvo = (topo - (900. - 28.) / 3.).max(0.);
        assert!((rolagem - alvo).abs() < 1. || rolagem < alvo, "rolagem {rolagem}, alvo {alvo}");
    }
    // O divisor fica entre 15% e 85% e sobrevive à troca de modo.
    v.update(cx, |v, cx| v.definir_proporcao(95., cx));
    assert_eq!(cx.read(|cx| v.read(cx).proporcao()), 85.);
    v.update(cx, |v, cx| v.alternar_modo(cx));
    desenhar(cx);
    v.update(cx, |v, cx| v.alternar_modo(cx));
    desenhar(cx);
    assert_eq!(cx.read(|cx| v.read(cx).proporcao()), 85.);
}

#[test]
fn comparador_aguenta_milhares_de_linhas() {
    use crate::comparador::Comparador;
    let mut p = String::from("--- a/x.ts
+++ b/x.ts
@@ -1,20000 +1,20000 @@
");
    for i in 0..20_000 {
        if i % 50 == 0 {
            p.push_str(&format!("-const v{i} = antigo({i});
+const v{i} = novo({i}, extra);
"));
        } else {
            p.push_str(&format!(" const v{i} = igual({i});
"));
        }
    }
    let inicio = std::time::Instant::now();
    let cmp = Comparador::new(&p, None);
    assert_eq!(cmp.unidades.len(), 400);
    assert_eq!(cmp.modelo.lado.len(), 20_000);
    assert!(inicio.elapsed() < Duration::from_secs(5), "modelo em {:?}", inicio.elapsed());
}

#[gpui_kit::test]
fn diff_nao_rastreado_so_prepara_o_arquivo(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Diff { lado: Lado::Alteracoes, caminho: "docs/rascunho-painel.md".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 0, "não rastreado não tem blocos do Git");
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.preparar_arquivo(w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_stage"), 1);
}

#[gpui_kit::test]
fn diff_do_commit_le_uma_vez(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Commit { hash: "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11".into(), caminho: "src/lib/utils.ts".into() };
    let (_, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 1);
    cx.executor().advance_clock(Duration::from_secs(12));
    cx.run_until_parked();
    assert_eq!(s.contar("git_commit_diff"), 1, "histórico é imutável: lê uma vez");
}

#[gpui_kit::test]
fn commit_so_renomeado_mostra_comparador_vazio(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    s.patch_de_commit("src/lib/utils.ts", "diff --git a/src/utils.ts b/src/lib/utils.ts\nsimilarity index 100%\nrename from src/utils.ts\nrename to src/lib/utils.ts\n");
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Commit { hash: "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11".into(), caminho: "src/lib/utils.ts".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    // Desenha a vista com o comparador sem fileiras.
    na_janela(cx, j, |w, cx| v.update(cx, |_, cx| { cx.notify(); w.refresh(); }));
    cx.run_until_parked();
    assert!(cx.read(|cx| v.read(cx).tem_comparador()), "renomeação pura não é erro de interpretação");
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 0);
}

const DOIS: &str = "topo\n<<<<<<< ours\natual-1\n=======\nrecebida-1\n>>>>>>> theirs\nmeio\n<<<<<<< ours\natual-2\n=======\nrecebida-2\n>>>>>>> theirs\nfim\n";

#[gpui_kit::test]
fn conflito_libera_a_guarda_ao_fechar_durante_gravacao(cx: &mut TestAppContext) {
    let fonte: Fonte = Arc::new(Simulado::default());
    let guarda = GuardaGit::new();
    let g2 = guarda.clone();
    let (j, v) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, g2, "src/conflito.ts".into(), None, w, cx));
    na_janela(cx, j, |w, cx| {
        v.update(cx, |v, cx| {
            v.escolher(0, Escolha::Atual, w, cx);
            v.salvar(false, w, cx);
        })
    });
    conferir_liberacao_ao_fechar(cx, j, v, &guarda);
}

#[gpui_kit::test]
fn conflito_escolhe_salva_e_marca(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    s.conflito("src/dois.ts", Some("atual-1\natual-2\n"), Some("recebida-1\nrecebida-2\n"), Some(DOIS));
    let fonte: Fonte = s.clone();
    let (j, v) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "src/dois.ts".into(), None, w, cx));
    let eventos = Rc::new(RefCell::new(Vec::new()));
    let ev = eventos.clone();
    cx.update(|cx| cx.subscribe(&v, move |_, e: &EventoConflito, _| ev.borrow_mut().push(e.clone())).detach());
    na_janela(cx, j, |w, cx| {
        v.update(cx, |v, cx| {
            v.escolher(0, Escolha::Atual, w, cx);
            v.escolher(0, Escolha::Recebida, w, cx);
        })
    });
    let texto = cx.read(|cx| v.read(cx).rascunho().unwrap().texto.clone());
    assert_eq!(texto, "topo\natual-1\nmeio\nrecebida-2\nfim\n", "texto fora dos trechos preservado");
    let revisao = cx.read(|cx| v.read(cx).rascunho().unwrap().revisao.clone());
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.salvar(false, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.texto("src/dois.ts").as_deref(), Some("topo\natual-1\nmeio\nrecebida-2\nfim\n"));
    let r = cx.read(|cx| v.read(cx).rascunho().unwrap().clone());
    assert_ne!(r.revisao, revisao, "Salvar atualiza a revisão");
    assert!(!r.sujo());
    let conflitos = s.contar("git_conflict");
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.salvar(true, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_conflict"), conflitos, "marcar não lê o conflito de novo");
    assert!(eventos.borrow().contains(&EventoConflito::Fechar));
    assert_eq!(s.estado().ok().and_then(|e| match e {
        Estado::Repo { status } => status.files.into_iter().find(|f| f.path == "src/dois.ts").map(|f| (f.staged, f.unstaged)),
        _ => None,
    }), Some((Some(Kind::Modified), None)), "resolvido sai do conflito e fica preparado");
}

#[gpui_kit::test]
fn conflito_com_marcadores_nao_marca_e_edicao_externa_deixa_velho(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    s.conflito("src/dois.ts", Some("a\n"), Some("b\n"), Some(DOIS));
    let fonte: Fonte = s.clone();
    let (j, v) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "src/dois.ts".into(), None, w, cx));
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.salvar(true, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_write_resolution"), 0, "ainda há marcadores");
    s.escrever("src/dois.ts", "mudou por fora\n");
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.mostrar(w, cx)));
    cx.run_until_parked();
    assert!(cx.read(|cx| v.read(cx).velho()), "a pasta mudou desde o rascunho");
    assert_eq!(cx.read(|cx| v.read(cx).rascunho().unwrap().texto.clone()), DOIS, "o rascunho fica até a confirmação");
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.carregar(true, w, cx)));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| v.read(cx).rascunho().unwrap().texto.clone()), "mudou por fora\n");
}

#[gpui_kit::test]
fn conflito_sem_o_arquivo_restaura_a_versao_de_um_lado(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    s.conflito("src/sumiu.ts", Some("atual\n"), Some("recebida\n"), None);
    s.conflito("src/so-um.ts", Some("atual\n"), None, None);
    let fonte: Fonte = s.clone();
    let (j, v) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "src/sumiu.ts".into(), None, w, cx));
    na_janela(cx, j, |w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("restaurar-atual").is_some());
        w.click("restaurar-recebida", cx);
    });
    assert_eq!(cx.read(|cx| v.read(cx).rascunho().unwrap().texto.clone()), "recebida\n");
    let fonte: Fonte = s.clone();
    let (j, _) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "src/so-um.ts".into(), None, w, cx));
    na_janela(cx, j, |w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("restaurar-atual").is_some());
        assert!(w.try_find("restaurar-recebida").is_none(), "o lado que apagou não tem o que restaurar");
    });
}

#[gpui_kit::test]
fn conflito_remocao_aceita_apaga(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let (j, v) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "docs/apagado.md".into(), None, w, cx));
    let rev = cx.read(|cx| v.read(cx).revisao_lida()).unwrap();
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.remover_confirmado(rev, w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_accept_deletion"), 1);
    assert!(s.texto("docs/apagado.md").is_none());
}

#[gpui_kit::test]
fn conflito_remocao_respeita_a_guarda_compartilhada(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let fonte: Fonte = s.clone();
    let guarda = GuardaGit::new();
    let g2 = guarda.clone();
    let (j, v) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, g2, "docs/apagado.md".into(), None, w, cx));
    let rev = cx.read(|cx| v.read(cx).revisao_lida()).unwrap();
    let vez = na_janela(cx, j, |w, cx| guarda.entrar(w, cx)).unwrap();
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.remover_confirmado(rev.clone(), w, cx)));
    cx.run_until_parked();
    assert_eq!(s.contar("git_accept_deletion"), 0);
    assert!(cx.read(orquestrador_ui::avisos::visiveis).iter().any(|a| a.titulo.as_ref() == "Espere a operação do Git em andamento terminar."));
    drop(vez);
    na_janela(cx, j, |w, cx| v.update(cx, |v, cx| v.remover_confirmado(rev, w, cx)));
    assert!(guarda.ocupada(), "a remoção tomou a trava");
    cx.run_until_parked();
    assert_eq!(s.contar("git_accept_deletion"), 1);
    assert!(s.texto("docs/apagado.md").is_none());
    assert!(!guarda.ocupada(), "a remoção libera a trava no fim");
}


/// Os polegadores à vista das barras de lista (10 px, numa das cores do tema), em pixels lógicos. Na plataforma de teste
/// o modo é o `Always`: a barra aparece sempre que o conteúdo não cabe.
fn polegadores(cx: &mut TestAppContext, j: AnyWindowHandle) -> Vec<Bounds<Pixels>> {
    polegadores_de(cx, j, orquestrador_ui::barra::LARGURA_LISTA)
}

/// Os polegadores à vista de uma largura: a de lista ou a de código.
fn polegadores_de(cx: &mut TestAppContext, j: AnyWindowHandle, largura: Pixels) -> Vec<Bounds<Pixels>> {
    cx.run_until_parked();
    na_janela(cx, j, |w, cx| {
        w.render_frame(cx);
        let escala = w.scale_factor();
        let cores = [cor::barra_polegador(), cor::barra_polegador_hover(), cor::barra_polegador_arrastando()];
        w.painted_quads()
            .into_iter()
            .filter(|q| {
                q.background.as_solid().is_some_and(|p| p.a > 0. && cores.iter().any(|c| (c.h, c.s, c.l) == (p.h, p.s, p.l)))
            })
            .map(|q| {
                let logico = |v: gpui_kit::ScaledPixels| px(v.as_f32() / escala);
                Bounds::new(point(logico(q.bounds.origin.x), logico(q.bounds.origin.y)), size(logico(q.bounds.size.width), logico(q.bounds.size.height)))
            })
            .filter(|b| b.size.width == largura)
            .collect()
    })
}

#[gpui_kit::test]
fn barra_da_lista_de_arquivos_vale_para_a_lista_inteira(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    for i in 0..300 {
        s.conflito(&format!("zzz-{i:03}.ts"), None, None, None);
    }
    let (j, _, eventos) = montar(cx, &s);
    let barras = polegadores(cx, j);
    assert_eq!(barras.len(), 1, "só a lista de arquivos não cabe: {barras:?}");
    let p = barras[0];
    // A lista virtual só mediu o começo; o polegador é o da lista inteira (no mínimo), não o do trecho medido.
    assert!(p.size.height <= px(60.), "polegador de {:?}", p.size.height);

    // Arrastar o polegador até o fim mostra o último arquivo encostado embaixo.
    let meio = p.center();
    na_janela(cx, j, |w, cx| w.drag(meio, point(meio.x, px(895.)), cx));
    let fim = polegadores(cx, j)[0];
    assert!(fim.top() > p.top(), "o polegador desceu");
    let ultima = point(px(100.), fim.bottom() - px(11.));
    na_janela(cx, j, |w, cx| w.drag(ultima, ultima, cx));
    let alvo = Alvo::Conflito { caminho: "zzz-299.ts".into() };
    assert_eq!(eventos.borrow().last(), Some(&EventoGit::AbrirAlvo { alvo, permanente: false }));
}

#[gpui_kit::test]
fn barras_no_grafo_no_cartao_nas_branches_e_no_historico(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    assert_eq!(polegadores(cx, j), [], "com tudo cabendo, nenhuma barra");

    tela.update(cx, |t, cx| {
        t.altura_grafo = Some(96.);
        cx.notify();
    });
    assert_eq!(polegadores(cx, j).len(), 1, "grafo");

    let hash = cx.read(|cx| tela.read(cx).grafo_commits()[0].commit.hash.clone());
    tela.update(cx, |t, cx| {
        let detalhe = CommitHoverDetail {
            author: "Ana Exemplo".into(),
            date: String::new(),
            message: "linha\n".repeat(60),
            files_changed: 1,
            insertions: 1,
            deletions: 0,
            github_url: None,
        };
        t.hovers.insert(hash.clone(), EstadoHover::Pronto(detalhe));
        t.hover.cartao = Some(hash);
        cx.notify();
    });
    assert_eq!(polegadores(cx, j).len(), 2, "mensagem do cartão");

    tela.update(cx, |t, cx| {
        t.fechar_hover(cx);
        t.branch_aberto = true;
        t.branches = Some(Branches { current: "main".into(), local: (0..20).map(|i| format!("b{i}")).collect() });
    });
    assert_eq!(polegadores(cx, j).len(), 2, "lista de branches e grafo");

    tela.update(cx, |t, cx| {
        t.branch_aberto = false;
        t.pedir_historico(None, cx);
    });
    assert_eq!(polegadores(cx, j), [], "os 4 commits cabem na janela inteira");
    cx.simulate_window_resize(j, size(px(1400.), px(180.)));
    assert_eq!(polegadores(cx, j).len(), 1, "histórico");
}

#[gpui_kit::test]
fn barra_nos_trechos_do_conflito(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let texto = "<<<<<<< ours\natual\n=======\nrecebida\n>>>>>>> theirs\n".repeat(10);
    s.conflito("src/muitos.ts", Some("atual\n"), Some("recebida\n"), Some(&texto));
    let fonte: Fonte = s.clone();
    let (j, _) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "src/muitos.ts".into(), None, w, cx));
    let barras = polegadores(cx, j);
    assert_eq!(barras.len(), 1, "{barras:?}");
    assert!(barras[0].size.height < px(160.));
}

#[gpui_kit::test]
fn barra_no_alerta_de_confirmacao(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, _, _) = montar(cx, &s);
    let corpo = "linha\n".repeat(60);
    na_janela(cx, j, |w, cx| crate::diff::confirmar("Descartar?", corpo, "Descartar", |_, _| {}, w, cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    let barras = polegadores(cx, j);
    assert_eq!(barras.len(), 1, "{barras:?}");
}

/// O editor do conflito tem a barra de 14 px do editor central: uma só, na borda direita, por cima do minimapa.
#[gpui_kit::test]
fn barra_do_editor_do_conflito_fica_por_cima_do_minimapa(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let texto: String = (0..400).map(|i| format!("linha {i}\n")).collect();
    s.conflito("src/longo.ts", Some("atual\n"), Some("recebida\n"), Some(&texto));
    let fonte: Fonte = s.clone();
    let (j, _) = montar_vista(cx, move |w, cx| VisaoConflito::new(fonte, GuardaGit::new(), "src/longo.ts".into(), None, w, cx));
    let largura = orquestrador_ui::barra::LARGURA_CODIGO;
    let barras = polegadores_de(cx, j, largura);
    assert_eq!(barras.len(), 1, "{barras:?}");
    let p = barras[0];
    assert_eq!(p.right(), px(1400.), "na borda direita da área, por cima do minimapa");

    let de = p.center();
    na_janela(cx, j, |w, cx| w.drag(de, point(de.x, de.y + px(200.)), cx));
    let depois = polegadores_de(cx, j, largura);
    assert_eq!(depois.len(), 1, "{depois:?}");
    assert!((depois[0].top() - p.top() - px(200.)).abs() <= px(1.), "o arrasto rola o editor: {p:?} -> {depois:?}");
}

/// O comparador tem a barra de 14 px, que arrasta e salta pelo trilho, numa faixa própria à esquerda da régua, que
/// continua clicável.
#[gpui_kit::test]
fn barra_do_comparador_rola_sem_cobrir_a_regua(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let mut patch = String::from("--- a/src/lib/utils.ts\n+++ b/src/lib/utils.ts\n@@ -1,300 +1,300 @@\n");
    for i in 0..300 {
        patch.push_str(if i == 0 || i == 200 { "-velha\n+nova\n" } else { " igual\n" });
    }
    s.patch_de_commit("src/lib/utils.ts", &patch);
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Commit { hash: "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11".into(), caminho: "src/lib/utils.ts".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    let largura = orquestrador_ui::barra::LARGURA_CODIGO;
    let rolagem = |cx: &mut TestAppContext| cx.read(|cx| v.read(cx).rolagem());
    let barras = polegadores_de(cx, j, largura);
    assert_eq!(barras.len(), 1, "{barras:?}");
    let p = barras[0];
    assert_eq!(p.right(), px(1400. - COLUNA_REGUA), "logo à esquerda da régua");
    assert_eq!(rolagem(cx), 0.);

    let de = p.center();
    na_janela(cx, j, |w, cx| w.drag(de, point(de.x, de.y + px(200.)), cx));
    let depois = polegadores_de(cx, j, largura);
    assert!((depois[0].top() - p.top() - px(200.)).abs() <= px(1.), "o polegador acompanha: {p:?} -> {depois:?}");
    // Lado a lado: 300 fileiras de 19 px e 8 px de margem em cima e embaixo, numa área de 872 px (900 menos a barra
    // da aba). 200 px de polegador são 200 × (conteúdo / área) de rolagem.
    let (conteudo, area) = (16. + 300. * 19., 872.);
    let arrastada = rolagem(cx);
    let esperada = 200. * conteudo / area;
    assert!((arrastada - esperada).abs() < 40., "rolagem {arrastada}, esperada perto de {esperada}");

    // A marca do segundo bloco (fileira 200), na régua, continua escolhendo o bloco.
    let marca = point(px(1395.), px(28. + (8. + 200. * 19.) / conteudo * area + 1.));
    na_janela(cx, j, |w, cx| w.drag(marca, marca, cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| v.read(cx).atual()), Some(1));

    // Clique no trilho, fora das marcas: a rolagem vai ao ponto.
    v.update(cx, |v, cx| v.passo(-1, cx));
    polegadores_de(cx, j, largura);
    let antes = rolagem(cx);
    let trilho = point(px(1382.), px(860.));
    na_janela(cx, j, |w, cx| w.drag(trilho, trilho, cx));
    cx.run_until_parked();
    assert!(rolagem(cx) > antes + 1000., "trilho: de {antes} para {}", rolagem(cx));
}

/// Com muitas branches, as linhas mantêm a altura e a lista rola.
#[gpui_kit::test]
fn linhas_das_branches_nao_encolhem(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let (j, tela, _) = montar(cx, &s);
    tela.update(cx, |t, cx| {
        t.branch_aberto = true;
        t.branches = Some(Branches { current: "main".into(), local: (0..40).map(|i| format!("b{i}")).collect() });
        cx.notify();
    });
    let barras = polegadores(cx, j);
    assert_eq!(barras.len(), 1, "a lista rola: {barras:?}");
    // 40 linhas de 24 px com 2 px entre elas, em 240 px: o polegador diz a altura do conteúdo.
    let esperado = px(240. * 240. / (40. * 24. + 39. * 2.));
    assert!((barras[0].size.height - esperado).abs() <= px(1.), "{barras:?} em vez de {esperado:?}");
}

/// O arquivo novo é um bloco só, e a marca dele ocupa a altura toda da régua: a barra, na faixa ao lado, arrasta por
/// qualquer ponto da largura do polegador e salta pelo trilho, e a marca continua ficando com os cliques dela.
#[gpui_kit::test]
fn barra_do_arquivo_novo_nao_fica_sob_a_regua(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let cabecalho = "diff --git a/src/lib/utils.ts b/src/lib/utils.ts\nnew file mode 100644\n--- /dev/null\n+++ b/src/lib/utils.ts";
    let patch = format!("{cabecalho}\n@@ -0,0 +1,300 @@\n{}", "+linha\n".repeat(300));
    s.patch_de_commit("src/lib/utils.ts", &patch);
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Commit { hash: "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11".into(), caminho: "src/lib/utils.ts".into() };
    let (j, v) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    let largura = orquestrador_ui::barra::LARGURA_CODIGO;
    let rolagem = |cx: &mut TestAppContext| cx.read(|cx| v.read(cx).rolagem());
    let p = polegadores_de(cx, j, largura)[0];
    assert_eq!(cx.read(|cx| v.read(cx).total_unidades()), 1);
    assert_eq!((p.left(), p.right()), (px(1400. - COLUNA_REGUA) - largura, px(1400. - COLUNA_REGUA)));

    // A marca vai quase da barra da aba até embaixo, ao lado do polegador e sem encostar nele.
    let marca = na_janela(cx, j, |w, cx| {
        w.render_frame(cx);
        let escala = w.scale_factor();
        let verde = gpui_kit::Hsla::from(gpui_kit::rgb(0x9ccc2c));
        let q = w.painted_quads().into_iter().find(|q| q.background.as_solid() == Some(verde)).expect("marca");
        let logico = |v: gpui_kit::ScaledPixels| px(v.as_f32() / escala);
        Bounds::new(point(logico(q.bounds.origin.x), logico(q.bounds.origin.y)), size(logico(q.bounds.size.width), logico(q.bounds.size.height)))
    });
    assert_eq!((marca.left(), marca.right()), (px(1400. - LARGURA_REGUA), px(1400.)));
    assert!(marca.size.height > px(850.), "{marca:?}");
    assert!(p.right() < marca.left());

    // 200 px de polegador são 200 × (área / polegador) de rolagem.
    let esperada = 200. * 872. / f32::from(p.size.height);
    let xs = [p.left() + px(0.5), p.center().x, p.right() - px(0.5)];
    for x in xs {
        let (de, ate) = (point(x, p.center().y), point(x, p.center().y + px(200.)));
        na_janela(cx, j, |w, cx| w.drag(de, ate, cx));
        polegadores_de(cx, j, largura);
        assert!((rolagem(cx) - esperada).abs() < 20., "arrasto em {x:?}: {} em vez de {esperada}", rolagem(cx));
        na_janela(cx, j, |w, cx| w.drag(ate, de, cx));
        polegadores_de(cx, j, largura);
        assert!(rolagem(cx) < 1., "de volta ao topo em {x:?}: {}", rolagem(cx));
    }

    for x in xs {
        let (embaixo, em_cima) = (point(x, px(860.)), point(x, px(32.)));
        na_janela(cx, j, |w, cx| w.drag(embaixo, embaixo, cx));
        polegadores_de(cx, j, largura);
        assert!(rolagem(cx) > 4000., "trilho em {x:?}: {}", rolagem(cx));
        na_janela(cx, j, |w, cx| w.drag(em_cima, em_cima, cx));
        polegadores_de(cx, j, largura);
        assert!(rolagem(cx) < 1., "trilho de volta em {x:?}: {}", rolagem(cx));
    }

    // Na mesma altura do clique no trilho, o da régua é da marca: escolhe o bloco, que já é o atual, e não salta.
    let na_regua = point(px(1395.), px(860.));
    na_janela(cx, j, |w, cx| w.drag(na_regua, na_regua, cx));
    polegadores_de(cx, j, largura);
    assert_eq!((rolagem(cx), cx.read(|cx| v.read(cx).atual())), (0., Some(0)));
}

/// Com a barra que se esconde (o Windows padrão), o mouse em qualquer ponto do comparador a revela: no texto, no
/// divisor e na régua, que fica fora da área dela.
#[gpui_kit::test]
fn barra_do_comparador_aparece_com_o_mouse_em_qualquer_ponto_dele(cx: &mut TestAppContext) {
    let s = Arc::new(Simulado::default());
    let mut patch = String::from("--- a/src/lib/utils.ts\n+++ b/src/lib/utils.ts\n@@ -1,300 +1,300 @@\n");
    for i in 0..300 {
        patch.push_str(if i == 0 { "-velha\n+nova\n" } else { " igual\n" });
    }
    s.patch_de_commit("src/lib/utils.ts", &patch);
    let fonte: Fonte = s.clone();
    let alvo = Alvo::Commit { hash: "4b2e8d0a1c3f5e7b9d2a4c6e8f0b1d3a5c7e9f11".into(), caminho: "src/lib/utils.ts".into() };
    let (j, _) = montar_vista(cx, move |w, cx| VisaoDiff::new(fonte, GuardaGit::new(), alvo, w, cx));
    cx.update(|cx| gpui_kit::base::Theme::global_mut(cx).scrollbar = orquestrador_ui::tema::tema_barra(true));
    let largura = orquestrador_ui::barra::LARGURA_CODIGO;
    // Um movimento só, e o que fica à vista passados os fades e a espera da rolagem.
    let ver = |cx: &mut TestAppContext, x: f32, y: f32| {
        polegadores_de(cx, j, largura);
        VisualTestContext::from_window(j, cx).simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
        polegadores_de(cx, j, largura);
        cx.executor().advance_clock(Duration::from_secs(2));
        !polegadores_de(cx, j, largura).is_empty()
    };
    let (texto, divisor, regua, fora) = ((300., 400.), (700., 400.), (1395., 400.), (700., 10.));
    assert!(!ver(cx, fora.0, fora.1), "fora do comparador");
    assert!(ver(cx, texto.0, texto.1), "no texto");
    assert!(ver(cx, divisor.0, divisor.1), "no divisor");
    assert!(ver(cx, regua.0, regua.1), "do divisor para a régua");
    assert!(ver(cx, texto.0, texto.1), "da régua para o texto");
    assert!(!ver(cx, fora.0, fora.1), "saiu");
    assert!(ver(cx, regua.0, regua.1), "de fora direto na régua");
    assert!(!ver(cx, fora.0, fora.1), "saiu pela régua");
}
