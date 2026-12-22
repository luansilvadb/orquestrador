//! Testes de tela dos anéis de uso, numa janela sem tela, com leitores falsos: o "CLI instalado" é um arquivo vazio na
//! pasta temporária, e nenhum processo de CLI é aberto.
use super::{Desenho, Leitores, PainelUso, Qual};
use crate::apoio_testes::{backend, desenhar, montar_com_leitores, Tmp};
use crate::bancada::Bancada;
use crate::estado::Paineis;
use crate::tema::cor;
use crate::terminal::motor::chave;
use crate::terminal::portao::{Abertura, Portao};
use crate::terminal::testes::abrir_shells;
use alacritty_terminal::grid::{Dimensions, Scroll};
use chrono::TimeZone;
use gpui_kit::base::test_support::texts;
use gpui_kit::base::Root;
use gpui_kit::test::{ClickOptions, TestWindowExt};
use gpui_kit::{px, AppContext, ElementId, Entity, FocusHandle, MouseButton, TestAppContext, Window, WindowHandle};
use orquestrador_core::agents::cli::Exes;
use orquestrador_core::clis::Cli;
use orquestrador_core::core::maquina::Recursos;
use orquestrador_core::uso::{self, Janela, Leitura, Resultado, TipoJanela};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CONTA: &str = "pessoa@exemplo.com";
const GB: u64 = 1 << 30;

/// O que os leitores falsos devolvem e quantas vezes cada CLI foi lido.
struct Falso {
    claude: Mutex<Resultado>,
    codex: Mutex<Resultado>,
    maquina: Mutex<Recursos>,
    chamadas_claude: AtomicUsize,
    chamadas_codex: AtomicUsize,
    /// Segundos somados ao relógio.
    adiantado: AtomicI64,
}

impl Falso {
    /// Claude e Codex com plano; a máquina com 55% de memória e 16% de CPU.
    fn new() -> Arc<Falso> {
        Arc::new(Falso {
            claude: Mutex::new(plano(&[("Sessão", TipoJanela::Sessao, 10.), ("Semana", TipoJanela::Semana, 40.)])),
            codex: Mutex::new(plano(&[("Sessão", TipoJanela::Sessao, 3.), ("Semana", TipoJanela::Semana, 25.)])),
            maquina: Mutex::new(maquina(55, 16.)),
            chamadas_claude: Default::default(),
            chamadas_codex: Default::default(),
            adiantado: Default::default(),
        })
    }

    fn leitores(self: &Arc<Self>) -> Leitores {
        let (plano, maquina, relogio) = (self.clone(), self.clone(), self.clone());
        Leitores {
            plano: Arc::new(move |cli, exe| {
                assert!(exe.starts_with(std::env::temp_dir()), "só o arquivo falso: {}", exe.display());
                let (chamadas, resultado) = match cli {
                    Cli::Claude => (&plano.chamadas_claude, &plano.claude),
                    Cli::Codex => (&plano.chamadas_codex, &plano.codex),
                };
                chamadas.fetch_add(1, Ordering::SeqCst);
                resultado.lock().unwrap().clone()
            }),
            maquina: Arc::new(move |_| maquina.maquina.lock().unwrap().clone()),
            agora: Arc::new(move || uso::agora() + relogio.adiantado.load(Ordering::SeqCst)),
        }
    }

    /// Chamadas ao leitor, (Claude, Codex).
    fn chamadas(&self) -> (usize, usize) {
        (self.chamadas_claude.load(Ordering::SeqCst), self.chamadas_codex.load(Ordering::SeqCst))
    }
}

/// Uma leitura com as janelas dadas (rótulo, tipo, usado): a sessão volta em 4 h 6 min, as semanais em 2 d 4 h.
fn plano(janelas: &[(&str, TipoJanela, f32)]) -> Resultado {
    let agora = uso::agora();
    let janelas = janelas
        .iter()
        .map(|&(rotulo, tipo, usado)| {
            let falta = if tipo == TipoJanela::Sessao { 4 * 3600 + 6 * 60 + 30 } else { 2 * 86_400 + 4 * 3600 + 30 * 60 };
            Janela { rotulo: rotulo.into(), tipo, usado, reset: Some(agora + falta), duracao_min: None }
        })
        .collect();
    Resultado::Plano(Leitura { conta: Some(CONTA.into()), janelas, lida_em: agora })
}

fn maquina(memoria_pct: u64, cpu: f32) -> Recursos {
    Recursos {
        nome: "PC-TESTE".into(),
        nucleos: 24,
        memoria_total: 100 * GB,
        memoria_usada: memoria_pct * GB,
        cpu: Some(cpu),
    }
}

/// Os `Exes` com um arquivo vazio para cada CLI "instalado".
fn exes(tmp: &Tmp, instalados: &[&str]) -> Exes {
    let pasta = tmp.0.join("cli");
    std::fs::create_dir_all(&pasta).expect("pasta dos CLIs falsos");
    for nome in instalados {
        std::fs::write(pasta.join(nome), b"").expect("CLI falso");
    }
    let caminho = |nome: &str| pasta.join(nome).to_string_lossy().into_owned();
    Exes::new(caminho("claude.exe"), caminho("codex.exe"), "orquestrador.exe")
}

/// A bancada com os dois CLIs instalados, já com a primeira leitura desenhada.
fn montar(cx: &mut TestAppContext, tmp: &Tmp, falso: &Arc<Falso>) -> (WindowHandle<Root>, Entity<Bancada>) {
    let (janela, bancada) = montar_com_leitores(cx, tmp, exes(tmp, &["claude.exe", "codex.exe"]), falso.leitores());
    cx.run_until_parked();
    desenhar(cx, janela);
    (janela, bancada)
}

fn painel(cx: &mut TestAppContext, bancada: &Entity<Bancada>) -> Entity<PainelUso> {
    cx.update(|cx| bancada.read(cx).uso.clone())
}

fn desenho(cx: &mut TestAppContext, bancada: &Entity<Bancada>, qual: Qual) -> Option<Desenho> {
    let painel = painel(cx, bancada);
    cx.update(|cx| painel.read(cx).desenho(qual, painel.read(cx).agora()))
}

/// Uma ação na janela, seguida do que ela disparou e de um quadro.
fn na_janela(cx: &mut TestAppContext, janela: WindowHandle<Root>, f: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
    cx.update_window(janela.into(), |_, window, cx| f(window, cx)).expect("janela");
    cx.run_until_parked();
    desenhar(cx, janela);
}

fn clicar(cx: &mut TestAppContext, janela: WindowHandle<Root>, id: &'static str) {
    na_janela(cx, janela, |window, cx| window.click(id, cx));
}

fn passar(cx: &mut TestAppContext, janela: WindowHandle<Root>, id: &'static str) {
    cx.update_window(janela.into(), |_, window, cx| window.hover(id, cx)).expect("janela");
}

fn avancar(cx: &mut TestAppContext, janela: WindowHandle<Root>, milissegundos: u64) {
    cx.executor().advance_clock(Duration::from_millis(milissegundos));
    desenhar(cx, janela);
}

fn existe(cx: &mut TestAppContext, janela: WindowHandle<Root>, id: &'static str) -> bool {
    cx.update_window(janela.into(), |_, window, _| window.try_find(id).is_some()).expect("janela")
}

/// O cartão à vista, se houver um (nunca dois).
fn cartao(cx: &mut TestAppContext, janela: WindowHandle<Root>) -> Option<&'static str> {
    let abertos: Vec<_> = ["uso-cartao-maquina", "uso-cartao-claude", "uso-cartao-codex"]
        .into_iter()
        .filter(|id| existe(cx, janela, id))
        .collect();
    assert!(abertos.len() <= 1, "um cartão por vez: {abertos:?}");
    abertos.first().copied()
}

/// Os textos desenhados dentro do cartão.
fn textos(cx: &mut TestAppContext, janela: WindowHandle<Root>) -> Vec<String> {
    cx.update_window(janela.into(), |_, window, cx| {
        window.render_frame(cx);
        texts(window)
            .iter()
            .filter(|t| t.path().iter().any(|id| matches!(id, ElementId::Name(n) if n.starts_with("uso-cartao"))))
            .map(|t| t.text().to_string())
            .collect()
    })
    .expect("janela")
}

#[gpui_kit::test]
fn tres_aneis_na_ordem_no_rodape_da_navegacao(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "ordem");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    cx.update_window(janela.into(), |_, window, _| {
        let [git, maquina, claude, codex] = ["nav-git", "uso-maquina", "uso-claude", "uso-codex"].map(|id| {
            let el = window.find(id);
            assert!(el.visible(), "{id}");
            el.bounds()
        });
        assert!(git.bottom() < maquina.top() && maquina.bottom() < claude.top() && claude.bottom() < codex.top());
        for anel in [maquina, claude, codex] {
            assert_eq!(anel.size.width, crate::tema::BOTAO);
            assert!(anel.left() >= px(0.) && anel.right() <= crate::tema::NAV, "dentro da barra: {anel:?}");
        }
        // Encostados embaixo: o último fica a 8 px da barra de status.
        let base = window.viewport_size().height - crate::tema::STATUS_BAR - px(8.);
        assert!((codex.bottom() - base).abs() < px(1.5), "{codex:?} × {base:?}");
    })
    .expect("janela");
    assert_eq!(falso.chamadas(), (1, 1));
    assert_eq!(cartao(cx, janela), None);
    // Máquina: o uso; CLIs: o que resta, a sessão por fora e a semana por dentro. Os dois arcos na cor do dono.
    let duplo = |fora: f32, dentro: f32, dono| {
        Some(Desenho::Duplo { fora: Some((fora, dono)), dentro: Some((dentro, dono)) })
    };
    assert_eq!(desenho(cx, &bancada, Qual::Maquina), duplo(0.55, 0.16, cor::medidor_maquina()));
    assert_eq!(desenho(cx, &bancada, Qual::Claude), duplo(0.9, 0.6, cor::marca_claude()));
    assert_eq!(desenho(cx, &bancada, Qual::Codex), duplo(0.97, 0.75, cor::medidor_codex()));
}

#[gpui_kit::test]
fn aneis_mudam_de_cor_no_aviso_e_no_critico(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "tons");
    let falso = Falso::new();
    // Resta 25% na sessão (aviso) e 10% na semana mais apertada (crítico), que é a de um modelo.
    *falso.claude.lock().unwrap() = plano(&[
        ("Sessão", TipoJanela::Sessao, 75.),
        ("Semana", TipoJanela::Semana, 50.),
        ("Semana · Fable", TipoJanela::SemanaModelo, 90.),
    ]);
    *falso.maquina.lock().unwrap() = maquina(75, 90.);
    let (_janela, bancada) = montar(cx, &tmp, &falso);
    let duplo = |fora, dentro| Some(Desenho::Duplo { fora: Some(fora), dentro: Some(dentro) });
    assert_eq!(
        desenho(cx, &bancada, Qual::Claude),
        duplo((0.25, cor::medidor_aviso()), (0.1, cor::medidor_critico()))
    );
    assert_eq!(
        desenho(cx, &bancada, Qual::Maquina),
        duplo((0.75, cor::medidor_aviso()), (0.9, cor::medidor_critico()))
    );
}

#[gpui_kit::test]
fn arco_em_aviso_ou_critico_nao_muda_a_cor_do_outro(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "tom-por-arco");
    let falso = Falso::new();
    // Aviso só por fora no Claude, crítico só por dentro no Codex e na máquina.
    *falso.claude.lock().unwrap() = plano(&[("Sessão", TipoJanela::Sessao, 75.), ("Semana", TipoJanela::Semana, 40.)]);
    *falso.codex.lock().unwrap() = plano(&[("Sessão", TipoJanela::Sessao, 3.), ("Semana", TipoJanela::Semana, 90.)]);
    *falso.maquina.lock().unwrap() = maquina(55, 90.);
    let (_janela, bancada) = montar(cx, &tmp, &falso);
    let duplo = |fora, dentro| Some(Desenho::Duplo { fora: Some(fora), dentro: Some(dentro) });
    assert_eq!(
        desenho(cx, &bancada, Qual::Claude),
        duplo((0.25, cor::medidor_aviso()), (0.6, cor::marca_claude()))
    );
    assert_eq!(
        desenho(cx, &bancada, Qual::Codex),
        duplo((0.97, cor::medidor_codex()), (0.1, cor::medidor_critico()))
    );
    assert_eq!(
        desenho(cx, &bancada, Qual::Maquina),
        duplo((0.55, cor::medidor_maquina()), (0.9, cor::medidor_critico()))
    );
}

#[gpui_kit::test]
fn clique_fixa_o_cartao_e_fecha_com_clique_esc_ou_fora(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "clique");
    let falso = Falso::new();
    *falso.claude.lock().unwrap() = plano(&[
        ("Semana · Fable", TipoJanela::SemanaModelo, 16.),
        ("Semana", TipoJanela::Semana, 40.),
        ("Sessão", TipoJanela::Sessao, 10.),
    ]);
    let (janela, _bancada) = montar(cx, &tmp, &falso);

    clicar(cx, janela, "uso-claude");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"));
    assert_eq!(
        textos(cx, janela),
        [
            "Claude",
            CONTA,
            "90%",
            "Sessão restante",
            "Redefinição em 4 h 6 min",
            "60%",
            "Semana restante",
            "Redefinição em 2 d 4 h",
            "84%",
            "Semana · Fable restante",
            "Redefinição em 2 d 4 h",
        ]
    );
    cx.update_window(janela.into(), |_, window, _| {
        let (anel, cartao) = (window.find("uso-claude").bounds(), window.find("uso-cartao-claude").bounds());
        assert!((cartao.left() - (crate::tema::NAV + px(8.))).abs() < px(1.), "8 px depois da barra: {cartao:?}");
        assert!((cartao.bottom() - (anel.bottom() - px(1.))).abs() < px(1.), "base com base: {cartao:?} × {anel:?}");
        assert_eq!(cartao.size.width, px(280.));
        assert!(window.find("uso-atualizar").visible());
        assert!(window.find("uso-conta").visible());
    })
    .expect("janela");

    // Fixado, não fecha quando o mouse sai.
    passar(cx, janela, "area-editor");
    avancar(cx, janela, 2_000);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"));

    clicar(cx, janela, "uso-claude");
    assert_eq!(cartao(cx, janela), None, "novo clique no anel fecha");

    clicar(cx, janela, "uso-claude");
    na_janela(cx, janela, |window, cx| window.press("escape", cx));
    assert_eq!(cartao(cx, janela), None, "Esc fecha");

    clicar(cx, janela, "uso-claude");
    clicar(cx, janela, "uso-codex");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-codex"), "o do Codex fecha o do Claude");
    assert!(textos(cx, janela).contains(&"Codex".to_string()));

    clicar(cx, janela, "area-editor");
    assert_eq!(cartao(cx, janela), None, "clique fora fecha");

    clicar(cx, janela, "uso-maquina");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-maquina"));
    assert_eq!(
        textos(cx, janela),
        ["PC-TESTE", "Memória", "55%", "55,0 GB de 100,0 GB", "CPU", "16%", "24 núcleos"]
    );
}

#[gpui_kit::test]
fn hover_abre_em_300_ms_e_fecha_200_ms_depois_de_sair(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "hover");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);

    // Sair antes dos 300 ms não abre.
    passar(cx, janela, "uso-claude");
    avancar(cx, janela, 250);
    passar(cx, janela, "area-editor");
    avancar(cx, janela, 500);
    assert_eq!(cartao(cx, janela), None);

    passar(cx, janela, "uso-claude");
    avancar(cx, janela, 299);
    assert_eq!(cartao(cx, janela), None, "antes dos 300 ms");
    avancar(cx, janela, 1);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"));

    // Do anel para o cartão: segue aberto.
    passar(cx, janela, "uso-cartao-claude");
    avancar(cx, janela, 2_000);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"), "o mouse está no cartão");

    // Sai e volta antes dos 200 ms.
    passar(cx, janela, "area-editor");
    avancar(cx, janela, 150);
    passar(cx, janela, "uso-cartao-claude");
    avancar(cx, janela, 500);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"));

    passar(cx, janela, "area-editor");
    avancar(cx, janela, 199);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"), "antes dos 200 ms");
    avancar(cx, janela, 1);
    assert_eq!(cartao(cx, janela), None);

    // O clique fixa o que o hover abriu.
    passar(cx, janela, "uso-codex");
    avancar(cx, janela, 300);
    clicar(cx, janela, "uso-codex");
    passar(cx, janela, "area-editor");
    avancar(cx, janela, 1_000);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-codex"));
}

/// Os anéis: (quem, id do anel, id do cartão).
const ANEIS: [(Qual, &str, &str); 3] = [
    (Qual::Maquina, "uso-maquina", "uso-cartao-maquina"),
    (Qual::Claude, "uso-claude", "uso-cartao-claude"),
    (Qual::Codex, "uso-codex", "uso-cartao-codex"),
];

#[gpui_kit::test]
fn hover_noutro_anel_troca_o_cartao_na_hora(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "troca");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);
    let [maquina, claude, codex] = ANEIS;

    // Direto de um anel ao outro, e passando antes pelo vão, fora de todos.
    for vao in [false, true] {
        for ((_, de, cartao_de), (_, para, cartao_para)) in [(claude, codex), (codex, maquina), (maquina, claude)] {
            let caso = format!("{de} → {para}, vão: {vao}");
            passar(cx, janela, de);
            avancar(cx, janela, 299);
            assert_eq!(cartao(cx, janela), None, "{caso}: sem cartão aberto, são 300 ms");
            avancar(cx, janela, 1);
            assert_eq!(cartao(cx, janela), Some(cartao_de), "{caso}");

            if vao {
                passar(cx, janela, "area-editor");
                avancar(cx, janela, 100);
                assert_eq!(cartao(cx, janela), Some(cartao_de), "{caso}: no vão, ainda o anterior");
            }
            passar(cx, janela, para);
            assert_eq!(cartao(cx, janela), Some(cartao_para), "{caso}: na hora");
            // Com o mouse parado, aos 200 ms, aos 300 ms e a 1 s.
            for ms in [200, 100, 700] {
                avancar(cx, janela, ms);
                assert_eq!(cartao(cx, janela), Some(cartao_para), "{caso}: {ms} ms depois");
            }

            passar(cx, janela, cartao_para);
            avancar(cx, janela, 1_000);
            assert_eq!(cartao(cx, janela), Some(cartao_para), "{caso}: no cartão");
            passar(cx, janela, "area-editor");
            avancar(cx, janela, 199);
            assert_eq!(cartao(cx, janela), Some(cartao_para), "{caso}: antes dos 200 ms");
            avancar(cx, janela, 1);
            assert_eq!(cartao(cx, janela), None, "{caso}: fora de tudo, fecha");
        }
    }
}

#[gpui_kit::test]
fn cartao_fixado_nao_troca_no_hover(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "fixado");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);

    clicar(cx, janela, "uso-claude");
    passar(cx, janela, "uso-codex");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"), "na hora");
    avancar(cx, janela, 1_000);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"), "nem depois");
    passar(cx, janela, "area-editor");
    avancar(cx, janela, 1_000);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"));

    clicar(cx, janela, "uso-codex");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-codex"), "o clique fixa o outro");
    passar(cx, janela, "area-editor");
    avancar(cx, janela, 1_000);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-codex"));
}

#[gpui_kit::test]
fn sem_login_traceja_e_pede_para_entrar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "sem-login");
    let falso = Falso::new();
    *falso.claude.lock().unwrap() = Resultado::SemLogin;
    *falso.codex.lock().unwrap() = Resultado::SemLogin;
    let (janela, bancada) = montar(cx, &tmp, &falso);
    for (qual, anel, texto) in [
        (Qual::Claude, "uso-claude", "Entre no Claude pelo terminal para ver o uso"),
        (Qual::Codex, "uso-codex", "Entre no Codex pelo terminal para ver o uso"),
    ] {
        assert_eq!(desenho(cx, &bancada, qual), Some(Desenho::Tracejado));
        clicar(cx, janela, anel);
        assert!(textos(cx, janela).contains(&texto.to_string()), "{texto}");
    }
}

#[gpui_kit::test]
fn sem_plano_nao_tem_anel(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "sem-plano");
    let falso = Falso::new();
    *falso.claude.lock().unwrap() = Resultado::SemPlano;
    let (janela, bancada) = montar(cx, &tmp, &falso);
    assert!(!existe(cx, janela, "uso-claude"));
    assert!(existe(cx, janela, "uso-codex"));
    assert_eq!(falso.chamadas(), (1, 1));

    // Quem tinha plano e passa a não ter perde o anel e o cartão.
    clicar(cx, janela, "uso-codex");
    *falso.codex.lock().unwrap() = Resultado::SemPlano;
    clicar(cx, janela, "uso-atualizar");
    assert_eq!(desenho(cx, &bancada, Qual::Codex), None);
    assert!(!existe(cx, janela, "uso-codex"));
    assert_eq!(cartao(cx, janela), None);
}

#[gpui_kit::test]
fn falha_mantem_os_numeros_vigentes_ou_traceja(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "falha");
    let falso = Falso::new();
    *falso.codex.lock().unwrap() = Resultado::Falha("Codex: não respondeu em 20 s.".into());
    let Resultado::Plano(leitura) = falso.claude.lock().unwrap().clone() else { panic!("plano") };
    let (janela, bancada) = montar(cx, &tmp, &falso);

    // Sem leitura anterior.
    assert_eq!(desenho(cx, &bancada, Qual::Codex), Some(Desenho::Tracejado));
    clicar(cx, janela, "uso-codex");
    assert_eq!(textos(cx, janela), ["Codex", "Não foi possível ler o uso"]);
    assert!(existe(cx, janela, "uso-atualizar"));

    // Depois de uma leitura que deu certo.
    let antes = desenho(cx, &bancada, Qual::Claude);
    clicar(cx, janela, "uso-claude");
    *falso.claude.lock().unwrap() = Resultado::Falha("Claude Code: não respondeu em 20 s.".into());
    clicar(cx, janela, "uso-atualizar");
    assert_eq!(falso.chamadas().0, 2);
    assert_eq!(desenho(cx, &bancada, Qual::Claude), antes, "os números ficam");
    let hora = chrono::Local.timestamp_opt(leitura.lida_em, 0).single().expect("hora").format("%H:%M").to_string();
    let textos = textos(cx, janela);
    assert!(textos.contains(&"90%".to_string()), "{textos:?}");
    assert_eq!(textos.last(), Some(&format!("Última leitura às {hora} · não foi possível atualizar")));

    // Vencidas todas as janelas, o número velho sai.
    falso.adiantado.store(8 * 86_400, Ordering::SeqCst);
    assert_eq!(desenho(cx, &bancada, Qual::Claude), Some(Desenho::Tracejado));
}

#[gpui_kit::test]
fn cli_nao_instalado_nao_e_lido_e_nao_tem_anel(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "ausente");
    let falso = Falso::new();
    let (janela, _bancada) = montar_com_leitores(cx, &tmp, exes(&tmp, &["codex.exe"]), falso.leitores());
    cx.run_until_parked();
    desenhar(cx, janela);
    assert!(!existe(cx, janela, "uso-claude"));
    assert!(existe(cx, janela, "uso-codex"));
    assert_eq!(falso.chamadas(), (0, 1));
    // O tique do relógio procura de novo, sem ler o que não existe.
    avancar(cx, janela, 30_000);
    assert_eq!(falso.chamadas().0, 0);
}

#[gpui_kit::test]
fn atualizar_le_de_novo_uma_vez_por_vez(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "atualizar");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);
    clicar(cx, janela, "uso-claude");
    assert_eq!(falso.chamadas(), (1, 1), "leitura nova: abrir não relê");
    clicar(cx, janela, "uso-atualizar");
    assert_eq!(falso.chamadas(), (2, 1));
    // Dois cliques antes de a leitura terminar valem uma.
    na_janela(cx, janela, |window, cx| {
        window.click("uso-atualizar", cx);
        window.click("uso-atualizar", cx);
    });
    assert_eq!(falso.chamadas(), (3, 1));
}

#[gpui_kit::test]
fn agenda_rele_no_tique_e_ao_abrir(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "agenda");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);
    avancar(cx, janela, 30_000);
    assert_eq!(falso.chamadas(), (1, 1), "antes dos 5 min");

    // Mais de 1 min depois, abrir o cartão relê só o CLI dele.
    falso.adiantado.store(90, Ordering::SeqCst);
    clicar(cx, janela, "uso-codex");
    assert_eq!(falso.chamadas(), (1, 2));

    falso.adiantado.store(6 * 60, Ordering::SeqCst);
    avancar(cx, janela, 30_000);
    cx.run_until_parked();
    assert_eq!(falso.chamadas(), (2, 2), "o do Claude venceu; o do Codex, não");
}

#[gpui_kit::test]
fn nada_e_lido_antes_de_o_portao_liberar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "portao");
    let falso = Falso::new();
    let exes = exes(&tmp, &["claude.exe", "codex.exe"]);
    let (backend, _eventos) = backend(cx, &tmp, exes.clone(), falso.leitores());
    let abertura = cx.update(|cx| cx.new(|cx| Abertura::new(exes, cx)));
    abertura.update(cx, |a, _| a.estado = Portao::Falhou("sem rede".into()));
    let painel = cx.update(|cx| cx.new(|cx| PainelUso::new(&backend, abertura.clone(), cx)));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(90));
    painel.update(cx, |p, cx| p.atualizar(Cli::Claude, cx));
    cx.run_until_parked();
    assert_eq!(falso.chamadas(), (0, 0));

    abertura.update(cx, |a, cx| a.chegou(Portao::Pronto, cx));
    cx.run_until_parked();
    assert_eq!(falso.chamadas(), (1, 1), "lê assim que libera");
}

#[gpui_kit::test]
fn anel_da_maquina_aparece_longe_e_perto_do_critico(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "maquina-sempre");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);
    assert!(existe(cx, janela, "uso-maquina"), "55% e 16%");
    for (memoria, cpu) in [(95, 16.), (55, 95.), (55, 16.)] {
        *falso.maquina.lock().unwrap() = maquina(memoria, cpu);
        avancar(cx, janela, 3_000);
        assert!(existe(cx, janela, "uso-maquina"), "{memoria}% e {cpu}%");
    }
}

#[gpui_kit::test]
fn cartao_da_maquina_nao_tem_interruptor(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "sem-interruptor");
    let falso = Falso::new();
    let (janela, _bancada) = montar(cx, &tmp, &falso);
    clicar(cx, janela, "uso-maquina");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-maquina"));
    assert!(!existe(cx, janela, "uso-sempre") && !existe(cx, janela, "uso-sempre-chave"));
    assert!(!textos(cx, janela).iter().any(|t| t.contains("Sempre mostrar")));
}

#[gpui_kit::test]
fn sem_memoria_nem_cpu_a_maquina_nao_tem_anel(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "maquina-sem-dado");
    let falso = Falso::new();
    let so_cpu = |cpu| Recursos { memoria_total: 0, memoria_usada: 0, cpu, ..maquina(55, 16.) };
    *falso.maquina.lock().unwrap() = so_cpu(None);
    let (janela, bancada) = montar(cx, &tmp, &falso);
    assert!(!existe(cx, janela, "uso-maquina"));
    assert_eq!(desenho(cx, &bancada, Qual::Maquina), None);

    // Basta um dos dois.
    for um_so in [so_cpu(Some(16.)), Recursos { cpu: None, ..maquina(55, 16.) }] {
        *falso.maquina.lock().unwrap() = um_so.clone();
        avancar(cx, janela, 3_000);
        assert!(existe(cx, janela, "uso-maquina"), "{um_so:?}");
    }

    // Perdidos os dois com o cartão aberto, ele vai junto com o anel.
    clicar(cx, janela, "uso-maquina");
    *falso.maquina.lock().unwrap() = so_cpu(None);
    avancar(cx, janela, 3_000);
    assert!(!existe(cx, janela, "uso-maquina"));
    assert_eq!(cartao(cx, janela), None);
}

/// A preferência de esconder a máquina deixou de existir; o arquivo de quem a gravou segue valendo no resto.
#[gpui_kit::test]
fn interface_json_com_a_chave_antiga_abre_normalmente(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "chave-antiga");
    let arquivo = tmp.0.join("interface.json");
    std::fs::write(
        &arquivo,
        r#"{"monitorUso":{"versao":1,"dados":{"sempreMostrarMaquina":false}},
            "paineis":{"versao":1,"dados":{"larguraLateral":300}}}"#,
    )
    .expect("interface.json antigo");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    assert!(existe(cx, janela, "uso-maquina"), "a escolha antiga de esconder não vale mais");
    assert_eq!(cx.update(|cx| bancada.read(cx).vista.largura_lateral), 300., "as outras seções são lidas");

    // A seção que ninguém mais conhece não impede a gravação das outras, e fica no arquivo.
    cx.update(|cx| orquestrador_ui::estado::gravar(&Paineis { terminal_aberto: true, ..Default::default() }, cx));
    let texto = std::fs::read_to_string(&arquivo).expect("interface.json");
    let json: serde_json::Value = serde_json::from_str(&texto).expect("JSON");
    assert_eq!(json["paineis"]["dados"]["terminalAberto"], true);
    assert_eq!(json["monitorUso"]["dados"]["sempreMostrarMaquina"], false);
}

#[gpui_kit::test]
fn tique_da_maquina_so_notifica_o_painel(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "isolamento");
    let falso = Falso::new();
    let (_janela, bancada) = montar(cx, &tmp, &falso);
    let painel = painel(cx, &bancada);
    let notificacoes = Rc::new(Cell::new((0, 0, 0)));
    let _assinaturas = cx.update(|cx| {
        let terminais = bancada.read(cx).terminais.clone();
        let (b, t, p) = (notificacoes.clone(), notificacoes.clone(), notificacoes.clone());
        [
            cx.observe(&bancada, move |_, _| b.set((b.get().0 + 1, b.get().1, b.get().2))),
            cx.observe(&terminais, move |_, _| t.set((t.get().0, t.get().1 + 1, t.get().2))),
            cx.observe(&painel, move |_, _| p.set((p.get().0, p.get().1, p.get().2 + 1))),
        ]
    });
    let quadros = |cx: &mut TestAppContext| cx.update(|cx| painel.read(cx).quadros);

    // Com os valores mudando, só o painel é notificado.
    let antes = quadros(cx);
    for cpu in [30., 45., 60.] {
        *falso.maquina.lock().unwrap() = maquina(55, cpu);
        cx.executor().advance_clock(Duration::from_secs(3));
    }
    assert_eq!(notificacoes.get(), (0, 0, 3), "(bancada, terminais, painel)");
    // O GPUI desenha um quadro a cada notificação, e o painel (como os ancestrais dele) é redesenhado.
    assert_eq!(quadros(cx) - antes, 3);

    // A cor muda sem o número mudar (74,6% e 75,2% mostram "75%"): redesenha nos dois.
    let antes = quadros(cx);
    for cpu in [74.6, 75.2] {
        *falso.maquina.lock().unwrap() = maquina(55, cpu);
        cx.executor().advance_clock(Duration::from_secs(3));
    }
    assert_eq!(quadros(cx) - antes, 2);

    // Sem mudança na tela, o tique não pede quadro nenhum: nem a bancada é redesenhada.
    let antes = quadros(cx);
    cx.executor().advance_clock(Duration::from_secs(9));
    assert_eq!(notificacoes.get(), (0, 0, 5));
    assert_eq!(quadros(cx), antes);

    // O contador da bancada conta de verdade.
    bancada.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(notificacoes.get().0, 1);
}

fn focar(cx: &mut TestAppContext, janela: WindowHandle<Root>, foco: &FocusHandle) {
    na_janela(cx, janela, |window, cx| window.focus(foco, cx));
}

#[track_caller]
fn com_foco(cx: &mut TestAppContext, janela: WindowHandle<Root>, foco: &FocusHandle, momento: &str) {
    let focado = cx.update_window(janela.into(), |_, window, _| foco.is_focused(window)).expect("janela");
    assert!(focado, "o foco saiu: {momento}");
}

/// Um clique com `botao` no centro de `id`.
fn clicar_com(cx: &mut TestAppContext, janela: WindowHandle<Root>, id: &'static str, botao: MouseButton) {
    na_janela(cx, janela, |window, cx| window.click_with_options(id, ClickOptions::new().with_button(botao), cx));
}

const BOTOES: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

/// Clica em tudo dos anéis e dos cartões, com os três botões, sem o foco sair de `foco`.
fn clicar_em_tudo(cx: &mut TestAppContext, janela: WindowHandle<Root>, falso: &Arc<Falso>, foco: &FocusHandle) {
    com_foco(cx, janela, foco, "antes");
    let lidas = falso.chamadas().0;
    for (_, anel, cartao_do_anel) in ANEIS {
        // O esquerdo fixa; o direito e o do meio no anel não mexem no cartão.
        for botao in BOTOES {
            clicar_com(cx, janela, anel, botao);
            assert_eq!(cartao(cx, janela), Some(cartao_do_anel), "{anel}: {botao:?}");
            com_foco(cx, janela, foco, &format!("{anel}: {botao:?}"));
        }
        for botao in BOTOES {
            clicar_com(cx, janela, cartao_do_anel, botao);
            com_foco(cx, janela, foco, &format!("{cartao_do_anel}: {botao:?}"));
        }
        if anel == "uso-claude" {
            for (id, botao) in ["uso-atualizar", "uso-conta"].into_iter().flat_map(|id| BOTOES.map(|b| (id, b))) {
                clicar_com(cx, janela, id, botao);
                com_foco(cx, janela, foco, &format!("{id}: {botao:?}"));
            }
        }
        clicar(cx, janela, anel);
        assert_eq!(cartao(cx, janela), None, "{anel}: o segundo clique fecha");
        com_foco(cx, janela, foco, anel);
    }
    assert_eq!(falso.chamadas().0, lidas + 1, "o botão atualizar leu, só com o esquerdo");
}

#[gpui_kit::test]
fn anel_e_cartao_nao_tiram_o_foco_da_bancada(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "foco-bancada");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    let foco = cx.update(|cx| bancada.read(cx).foco.clone());
    focar(cx, janela, &foco);
    clicar_em_tudo(cx, janela, &falso, &foco);
    assert!(cx.update(|cx| bancada.read(cx).acorde_k.is_none()));
    cx.simulate_keystrokes(janela.into(), "ctrl-k");
    assert!(cx.update(|cx| bancada.read(cx).acorde_k.is_some()), "o Ctrl+K chega à bancada");
}

/// Um shell de verdade aberto e focado, com histórico para rolar: (id, foco).
fn terminal_focado(cx: &mut TestAppContext, janela: WindowHandle<Root>, bancada: &Entity<Bancada>) -> (String, FocusHandle) {
    let id = abrir_shells(cx, janela, bancada, 1).remove(0);
    let registro = cx.update(|cx| bancada.read(cx).backend.terminais.clone());
    let linhas: String = (0..200).map(|i| format!("linha {i}\r\n")).collect();
    registro.receber(None, &id, linhas.as_bytes());
    cx.run_until_parked();
    let terminais = cx.update(|cx| bancada.read(cx).terminais.clone());
    let foco = cx.update(|cx| terminais.read(cx).vistas[&chave(None, &id)].read(cx).foco.clone());
    focar(cx, janela, &foco);
    (id, foco)
}

#[gpui_kit::test]
fn anel_e_cartao_nao_tiram_o_foco_do_terminal(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "foco-terminal");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    let (_, foco) = terminal_focado(cx, janela, &bancada);
    clicar_em_tudo(cx, janela, &falso, &foco);
}

#[gpui_kit::test]
fn anel_e_cartao_nao_tiram_o_foco_do_editor(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "foco-editor");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    let da_bancada = cx.update(|cx| bancada.read(cx).foco.clone());
    focar(cx, janela, &da_bancada);
    // Um arquivo novo leva o foco ao editor.
    cx.simulate_keystrokes(janela.into(), "ctrl-n");
    cx.run_until_parked();
    desenhar(cx, janela);
    let do_editor = cx.update_window(janela.into(), |_, window, cx| window.focused(cx)).expect("janela");
    let do_editor = do_editor.expect("foco no editor");
    assert!(do_editor != da_bancada, "o foco foi para o editor");
    clicar_em_tudo(cx, janela, &falso, &do_editor);
}

#[gpui_kit::test]
fn esc_passa_com_o_cartao_no_hover_e_e_consumido_com_ele_fixado(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "esc");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    // Só veem a tecla que nenhum interceptador consumiu.
    let escapes = Rc::new(Cell::new(0));
    let contador = escapes.clone();
    let _assinatura = cx.update(|cx| {
        cx.observe_keystrokes(move |e, _, _| {
            if e.keystroke.key == "escape" {
                contador.set(contador.get() + 1);
            }
        })
    });
    let foco = cx.update(|cx| bancada.read(cx).foco.clone());
    focar(cx, janela, &foco);

    passar(cx, janela, "uso-claude");
    avancar(cx, janela, 300);
    na_janela(cx, janela, |window, cx| window.press("escape", cx));
    assert_eq!(escapes.get(), 1, "cartão no hover: o Esc segue");
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"), "e o cartão continua");

    clicar(cx, janela, "uso-claude");
    na_janela(cx, janela, |window, cx| window.press("escape", cx));
    assert_eq!(escapes.get(), 1, "cartão fixado: o Esc é consumido");
    assert_eq!(cartao(cx, janela), None, "e fecha o cartão");
}

#[gpui_kit::test]
fn esc_chega_ao_terminal_com_o_cartao_no_hover(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "esc-terminal");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    let (id, foco) = terminal_focado(cx, janela, &bancada);
    let motor = cx.update(|cx| {
        let terminais = bancada.read(cx).terminais.clone();
        terminais.read(cx).vistas[&chave(None, &id)].read(cx).motor.clone()
    });
    // Uma tecla que chega ao terminal leva a rolagem de volta ao fim do histórico.
    let rolar = || {
        let mut estado = motor.travar();
        assert!(estado.term.grid().history_size() > 20, "há histórico");
        estado.term.scroll_display(Scroll::Delta(20));
        assert!(estado.term.grid().display_offset() > 0);
    };
    let rolado = || motor.travar().term.grid().display_offset() > 0;

    rolar();
    passar(cx, janela, "uso-claude");
    avancar(cx, janela, 300);
    assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"));
    na_janela(cx, janela, |window, cx| window.press("escape", cx));
    assert!(!rolado(), "o Esc chegou ao terminal");

    clicar(cx, janela, "uso-claude");
    rolar();
    na_janela(cx, janela, |window, cx| window.press("escape", cx));
    assert!(rolado(), "com o cartão fixado, o Esc não chega ao terminal");
    assert_eq!(cartao(cx, janela), None);
    com_foco(cx, janela, &foco, "depois do Esc");
}

#[gpui_kit::test]
fn clique_direito_num_anel_nao_abre_menu_nem_tira_o_foco(cx: &mut TestAppContext) {
    let tmp = Tmp::new("gpui-uso", "direito");
    let falso = Falso::new();
    let (janela, bancada) = montar(cx, &tmp, &falso);
    let (_, foco) = terminal_focado(cx, janela, &bancada);
    for (_, anel, _) in ANEIS {
        clicar_com(cx, janela, anel, MouseButton::Right);
        assert!(!existe(cx, janela, "popup-menu"), "{anel}");
        assert_eq!(cartao(cx, janela), None, "{anel}: o direito não abre o cartão");
        com_foco(cx, janela, &foco, anel);
        passar(cx, janela, "area-editor");
    }

    // Um cartão fixado continua aberto, mesmo com o direito noutro anel.
    clicar(cx, janela, "uso-claude");
    for anel in ["uso-claude", "uso-codex"] {
        clicar_com(cx, janela, anel, MouseButton::Right);
        assert!(!existe(cx, janela, "popup-menu"), "{anel}");
        assert_eq!(cartao(cx, janela), Some("uso-cartao-claude"), "{anel}");
        com_foco(cx, janela, &foco, anel);
    }
}
