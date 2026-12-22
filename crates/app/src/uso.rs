//! O monitoramento de uso no rodapé da navegação: três anéis (máquina, Claude e Codex, de cima para baixo), cada um com um
//! cartão que abre no hover ou no clique. A leitura é do core (`uso` e `core::maquina`); aqui ficam os tiques, a agenda e a
//! interface.
//!
//! É uma entidade própria: os tiques dela notificam só ela, nunca a `Bancada` nem os terminais. O GPUI ainda desenha o
//! quadro inteiro a cada notificação (os ancestrais de uma view suja ficam sujos, e view sem cache é redesenhada), por isso
//! o tique da máquina só notifica quando muda o que está na tela.
mod anel;
mod cartao;
#[cfg(test)]
mod testes;

use crate::backend::Backend;
use crate::recursos::icone as ic;
use crate::tema::{self, cor};
use crate::terminal::portao::Abertura;
pub use anel::Desenho;
use gpui_kit::TestSupportExt;
use gpui_kit::{
    anchored, deferred, div, prelude::*, px, Anchor, AnyWindowHandle, AppContext, Context, Entity, HoverListenerMode,
    Hsla, Subscription, Task, Window,
};
use orquestrador_core::agents::cli::Exes;
use orquestrador_core::clis::{self, Cli};
use orquestrador_core::core::maquina::{self, AmostradorCpu, Recursos};
use orquestrador_core::uso::{self as plano, Agenda, Leitura, Resultado};
use orquestrador_ui::widgets::{icone, laco_giro};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const TIQUE_MAQUINA: Duration = Duration::from_secs(3);
/// Confere as agendas e atualiza os textos "Redefinição em".
const TIQUE_RELOGIO: Duration = Duration::from_secs(30);
/// Quanto o mouse fica no anel até o cartão abrir.
const ESPERA_ABRIR: Duration = Duration::from_millis(300);
/// Quanto depois de o mouse sair do anel e do cartão ele fecha.
const ESPERA_FECHAR: Duration = Duration::from_millis(200);

/// A leitura do uso do plano: bloqueia, e roda numa thread de fundo.
pub type LeitorPlano = Arc<dyn Fn(Cli, &Path) -> Resultado + Send + Sync>;
/// A leitura de memória e CPU.
pub type LeitorMaquina = Arc<dyn Fn(&mut AmostradorCpu) -> Recursos + Send + Sync>;

/// O que a máquina põe na tela: memória e CPU em por cento inteiro, com o tom (a cor muda em 74,6% → 75,2%, que mostram o
/// mesmo "75%"), a memória em GB, os núcleos e o nome.
type Retrato = (Option<(i64, maquina::Tom)>, Option<(i64, maquina::Tom)>, String, usize, String);

/// O que a entidade lê de fora, trocável nos testes (nenhum teste abre um CLI de verdade).
#[derive(Clone)]
pub struct Leitores {
    pub plano: LeitorPlano,
    /// Recebe o amostrador da entidade, sempre o mesmo.
    pub maquina: LeitorMaquina,
    /// O relógio, em segundos Unix.
    pub agora: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Leitores {
    pub fn reais() -> Leitores {
        Leitores {
            plano: Arc::new(|cli, exe| plano::ler(cli, exe, plano::PRAZO)),
            maquina: Arc::new(Recursos::ler),
            agora: Arc::new(plano::agora),
        }
    }
}

/// Um dos três anéis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qual {
    Maquina,
    Claude,
    Codex,
}

impl Qual {
    fn cli(self) -> Option<Cli> {
        match self {
            Qual::Maquina => None,
            Qual::Claude => Some(Cli::Claude),
            Qual::Codex => Some(Cli::Codex),
        }
    }
}

/// O uso de um CLI.
#[derive(Default)]
struct UsoDoCli {
    agenda: Agenda,
    /// Uma leitura por vez: a agenda não sabe da que está em curso.
    lendo: bool,
    /// Como terminou a última; `None` antes da primeira e com o CLI não instalado.
    resultado: Option<Resultado>,
    /// A última que trouxe números: é ela que fica na tela quando a seguinte falha.
    leitura: Option<Leitura>,
}

/// O que o anel e o cartão de um CLI mostram.
enum Situacao {
    /// Sem anel: antes do primeiro resultado, CLI não instalado ou sem cota de plano.
    Ausente,
    SemLogin,
    /// Só as janelas vigentes; `falhou` quando a releitura falhou e os números são da anterior.
    Numeros { leitura: Leitura, falhou: bool },
    Falha,
}

impl UsoDoCli {
    fn situacao(&self, agora: i64) -> Situacao {
        match &self.resultado {
            None | Some(Resultado::SemPlano) => Situacao::Ausente,
            Some(Resultado::SemLogin) => Situacao::SemLogin,
            // Todas as janelas vencidas antes da releitura: ficam só os trilhos.
            Some(Resultado::Plano(l)) => Situacao::Numeros {
                leitura: l.vigente(agora).unwrap_or_else(|| Leitura { janelas: Vec::new(), ..l.clone() }),
                falhou: false,
            },
            Some(Resultado::Falha(_)) => match self.leitura.as_ref().and_then(|l| l.vigente(agora)) {
                Some(leitura) => Situacao::Numeros { leitura, falhou: true },
                None => Situacao::Falha,
            },
        }
    }
}

/// A cor do que resta de uma cota: `normal` até o aviso.
fn cor_do_resto(restante: f32, normal: Hsla) -> Hsla {
    match plano::tom_restante(restante) {
        plano::Tom::Normal => normal,
        plano::Tom::Aviso => cor::medidor_aviso(),
        plano::Tom::Critico => cor::medidor_critico(),
    }
}

/// A cor de um percentual de uso da máquina: `normal` até o aviso.
fn cor_do_uso(pct: f32, normal: Hsla) -> Hsla {
    match maquina::tom_uso(pct) {
        maquina::Tom::Normal => normal,
        maquina::Tom::Aviso => cor::medidor_aviso(),
        maquina::Tom::Critico => cor::medidor_critico(),
    }
}

/// O executável a ler, ou `None` com o CLI não instalado: o caminho que existe ou, para um nome solto, o que
/// `clis::localizar` acha no PATH ou no local do instalador.
fn instalado(exe: &str, cli: Cli) -> Option<PathBuf> {
    let caminho = Path::new(exe);
    if caminho.components().count() > 1 {
        return caminho.is_file().then(|| caminho.to_path_buf());
    }
    clis::localizar(&clis::Real, cli)
}

/// Chama `passo` a cada `intervalo` enquanto a entidade existir.
fn tique(intervalo: Duration, passo: fn(&mut PainelUso, &mut Context<PainelUso>), cx: &mut Context<PainelUso>) -> Task<()> {
    cx.spawn(async move |this, cx| loop {
        cx.background_executor().timer(intervalo).await;
        if this.update(cx, passo).is_err() {
            break;
        }
    })
}

/// Chama `fim` depois de `espera`; largar a tarefa cancela.
fn depois(
    espera: Duration, cx: &mut Context<PainelUso>, fim: impl FnOnce(&mut PainelUso, &mut Context<PainelUso>) + 'static,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(espera).await;
        let _ = this.update(cx, fim);
    })
}

pub struct PainelUso {
    leitores: Leitores,
    exes: Exes,
    /// Nada é lido antes de o portão liberar: só então os caminhos dos CLIs valem.
    abertura: Entity<Abertura>,
    claude: UsoDoCli,
    codex: UsoDoCli,
    amostrador: AmostradorCpu,
    recursos: Option<Recursos>,
    /// O cartão aberto, um por vez.
    aberto: Option<Qual>,
    /// Aberto pelo clique: não fecha quando o mouse sai.
    fixado: bool,
    sobre_anel: Option<Qual>,
    sobre_cartao: bool,
    espera_abrir: Option<Task<()>>,
    espera_fechar: Option<Task<()>>,
    /// O giro do botão atualizar; só existe com o cartão que lê à vista.
    giro: Option<Task<()>>,
    /// A janela em que os anéis foram desenhados: o Esc de outra (o vídeo destacado) não é daqui.
    janela: Option<AnyWindowHandle>,
    /// Quadros que desenharam o painel.
    #[cfg(test)]
    quadros: u32,
    _tarefas: Vec<Task<()>>,
    _assinaturas: Vec<Subscription>,
}

impl PainelUso {
    pub fn new(backend: &Backend, abertura: Entity<Abertura>, cx: &mut Context<Self>) -> Self {
        let eu = cx.weak_entity();
        let assinaturas = vec![
            cx.observe(&abertura, |p, _, cx| p.conferir(cx)),
            // Esc fecha o cartão fixado antes de chegar a quem tem o foco (um terminal, por exemplo). O aberto só pelo
            // hover não toca em tecla nenhuma: o Esc que interrompe o agente não se perde com o mouse parado no anel.
            cx.intercept_keystrokes(move |e, window, cx| {
                if e.keystroke.key != "escape" || e.keystroke.modifiers.modified() {
                    return;
                }
                let janela = Some(window.window_handle());
                let fechou = eu.update(cx, |p, cx| {
                    let fecha = p.fixado && p.janela == janela;
                    if fecha {
                        p.fechar(cx);
                    }
                    fecha
                });
                if fechou.unwrap_or(false) {
                    cx.stop_propagation();
                }
            }),
        ];
        let mut painel = PainelUso {
            leitores: backend.leitores.clone(),
            exes: backend.projetos.exes().clone(),
            abertura,
            claude: Default::default(),
            codex: Default::default(),
            amostrador: Default::default(),
            recursos: None,
            aberto: None,
            fixado: false,
            sobre_anel: None,
            sobre_cartao: false,
            espera_abrir: None,
            espera_fechar: None,
            giro: None,
            janela: None,
            #[cfg(test)]
            quadros: 0,
            _tarefas: vec![
                tique(TIQUE_MAQUINA, Self::medir, cx),
                tique(
                    TIQUE_RELOGIO,
                    |p, cx| {
                        p.conferir(cx);
                        cx.notify();
                    },
                    cx,
                ),
            ],
            _assinaturas: assinaturas,
        };
        painel.medir(cx);
        painel.conferir(cx);
        painel
    }

    fn agora(&self) -> i64 {
        (self.leitores.agora)()
    }

    fn do_cli(&self, cli: Cli) -> &UsoDoCli {
        match cli {
            Cli::Claude => &self.claude,
            Cli::Codex => &self.codex,
        }
    }

    fn do_cli_mut(&mut self, cli: Cli) -> &mut UsoDoCli {
        match cli {
            Cli::Claude => &mut self.claude,
            Cli::Codex => &mut self.codex,
        }
    }

    // ---------- leitura ----------

    /// Lê os usos que a agenda pede.
    fn conferir(&mut self, cx: &mut Context<Self>) {
        let agora = self.agora();
        for cli in [Cli::Claude, Cli::Codex] {
            if self.do_cli(cli).agenda.deve_ler(agora) {
                self.ler(cli, cx);
            }
        }
    }

    /// Uma leitura numa thread de fundo, se o portão já liberou e não há outra deste CLI em curso.
    fn ler(&mut self, cli: Cli, cx: &mut Context<Self>) {
        if !self.abertura.read(cx).pronto() || self.do_cli(cli).lendo {
            return;
        }
        self.do_cli_mut(cli).lendo = true;
        let exe = match cli {
            Cli::Claude => self.exes.claude(),
            Cli::Codex => self.exes.codex(),
        };
        let ler = self.leitores.plano.clone();
        let tarefa = cx.background_spawn(async move { instalado(&exe, cli).map(|exe| ler(cli, &exe)) });
        cx.spawn(async move |this, cx| {
            let resultado = tarefa.await;
            let _ = this.update(cx, |p, cx| p.chegou(cli, resultado, cx));
        })
        .detach();
        self.girar(cx);
        cx.notify();
    }

    /// O fim de uma leitura; `None` é o CLI não instalado, que o tique do relógio volta a procurar.
    fn chegou(&mut self, cli: Cli, resultado: Option<Resultado>, cx: &mut Context<Self>) {
        let agora = self.agora();
        let uso = self.do_cli_mut(cli);
        uso.lendo = false;
        if let Some(r) = &resultado {
            uso.agenda.registrar(r, agora);
        }
        match &resultado {
            Some(Resultado::Plano(l)) => uso.leitura = Some(l.clone()),
            Some(Resultado::Falha(_)) => {}
            // Sem login, sem plano ou sem CLI: os números antigos eram de outra conta.
            _ => uso.leitura = None,
        }
        uso.resultado = resultado;
        self.fechar_se_sumiu(cx);
        cx.notify();
    }

    /// O botão atualizar do cartão.
    fn atualizar(&mut self, cli: Cli, cx: &mut Context<Self>) {
        self.do_cli_mut(cli).agenda.forcar();
        self.ler(cli, cx);
    }

    /// Lê a máquina e só redesenha se mudou o que está na tela.
    fn medir(&mut self, cx: &mut Context<Self>) {
        let antes = self.retrato();
        self.recursos = Some((self.leitores.maquina)(&mut self.amostrador));
        if self.retrato() != antes {
            self.fechar_se_sumiu(cx);
            cx.notify();
        }
    }

    /// O que a máquina põe na tela; `None` sem o anel.
    fn retrato(&self) -> Option<Retrato> {
        let r = self.recursos.as_ref().filter(|_| self.anel_da_maquina())?;
        let visto = |p: f32| (p.round() as i64, maquina::tom_uso(p));
        let memoria = maquina::formatar_memoria(r.memoria_usada, r.memoria_total);
        Some((r.memoria_pct().map(visto), r.cpu.map(visto), memoria, r.nucleos, r.nome.clone()))
    }

    // ---------- o que se desenha ----------

    /// Se há o anel da máquina: ele aparece sempre que há dado dela.
    fn anel_da_maquina(&self) -> bool {
        self.recursos.as_ref().is_some_and(|r| maquina::mostrar_anel(r.memoria_pct(), r.cpu))
    }

    /// O anel de `qual` agora; `None` sem anel.
    fn desenho(&self, qual: Qual, agora: i64) -> Option<Desenho> {
        // A cor dos dois arcos no tom normal; o aviso e o crítico valem para cada arco, pelo próprio valor.
        let dono = match qual {
            Qual::Maquina => cor::medidor_maquina(),
            Qual::Claude => cor::marca_claude(),
            Qual::Codex => cor::medidor_codex(),
        };
        let Some(cli) = qual.cli() else {
            let r = self.recursos.as_ref().filter(|_| self.anel_da_maquina())?;
            let arco = |pct: f32| (pct / 100.0, cor_do_uso(pct, dono));
            return Some(Desenho::Duplo { fora: r.memoria_pct().map(arco), dentro: r.cpu.map(arco) });
        };
        match self.do_cli(cli).situacao(agora) {
            Situacao::Ausente => None,
            Situacao::SemLogin | Situacao::Falha => Some(Desenho::Tracejado),
            Situacao::Numeros { leitura, .. } => {
                let arco = |j: &plano::Janela| (j.restante() / 100.0, cor_do_resto(j.restante(), dono));
                Some(Desenho::Duplo { fora: leitura.sessao().map(arco), dentro: leitura.semana_do_anel().map(arco) })
            }
        }
    }

    // ---------- abrir e fechar ----------

    /// Sem cartão aberto, o hover abre depois de [`ESPERA_ABRIR`]; com um aberto por hover, o anel em que o mouse entra
    /// toma o lugar na hora. Assim nunca há abertura pendente com cartão aberto, que o fechamento dele cancelaria.
    fn passou_no_anel(&mut self, qual: Qual, dentro: bool, cx: &mut Context<Self>) {
        if dentro {
            self.sobre_anel = Some(qual);
            if self.aberto == Some(qual) {
                self.espera_fechar = None;
            } else if !self.fixado {
                if self.aberto.is_some() {
                    self.abrir(qual, false, cx);
                } else {
                    self.espera_abrir = Some(depois(ESPERA_ABRIR, cx, move |p, cx| {
                        if p.sobre_anel == Some(qual) && !p.fixado {
                            p.abrir(qual, false, cx);
                        }
                    }));
                }
            }
            return;
        }
        if self.sobre_anel == Some(qual) {
            self.sobre_anel = None;
            self.espera_abrir = None;
        }
        if self.aberto == Some(qual) {
            self.agendar_fechar(cx);
        }
    }

    fn passou_no_cartao(&mut self, dentro: bool, cx: &mut Context<Self>) {
        self.sobre_cartao = dentro;
        if dentro {
            self.espera_fechar = None;
        } else {
            self.agendar_fechar(cx);
        }
    }

    /// Fecha em [`ESPERA_FECHAR`], se até lá o mouse não voltar ao anel nem ao cartão.
    fn agendar_fechar(&mut self, cx: &mut Context<Self>) {
        if self.fixado || self.aberto.is_none() {
            return;
        }
        self.espera_fechar = Some(depois(ESPERA_FECHAR, cx, |p, cx| {
            if !p.fixado && !p.sobre_cartao && p.sobre_anel != p.aberto {
                p.fechar(cx);
            }
        }));
    }

    /// Clique no anel: fixa o cartão; no anel do já fixado, fecha.
    fn clicar(&mut self, qual: Qual, cx: &mut Context<Self>) {
        if self.aberto == Some(qual) && self.fixado {
            self.fechar(cx);
        } else {
            self.abrir(qual, true, cx);
        }
    }

    /// Clique fora do cartão fecha; sobre um anel, quem decide é o clique dele.
    fn clicou_fora(&mut self, cx: &mut Context<Self>) {
        if self.sobre_anel.is_none() {
            self.fechar(cx);
        }
    }

    /// Abre o cartão no lugar de outro e, num CLI com leitura de mais de 1 min, relê.
    fn abrir(&mut self, qual: Qual, fixado: bool, cx: &mut Context<Self>) {
        let novo = self.aberto != Some(qual);
        self.aberto = Some(qual);
        self.fixado = fixado;
        self.espera_abrir = None;
        self.espera_fechar = None;
        if novo {
            self.sobre_cartao = false;
            self.giro = None;
            if let Some(cli) = qual.cli() {
                if self.do_cli(cli).agenda.reler_no_hover(self.agora()) {
                    self.ler(cli, cx);
                }
            }
            self.girar(cx);
        }
        cx.notify();
    }

    fn fechar(&mut self, cx: &mut Context<Self>) {
        self.aberto = None;
        self.fixado = false;
        self.sobre_cartao = false;
        self.espera_abrir = None;
        self.espera_fechar = None;
        self.giro = None;
        cx.notify();
    }

    /// Um anel que sumiu leva o cartão junto.
    fn fechar_se_sumiu(&mut self, cx: &mut Context<Self>) {
        let agora = self.agora();
        if self.sobre_anel.is_some_and(|q| self.desenho(q, agora).is_none()) {
            self.sobre_anel = None;
        }
        if self.aberto.is_some_and(|q| self.desenho(q, agora).is_none()) {
            self.fechar(cx);
        }
    }

    fn lendo_no_cartao(&self) -> bool {
        self.aberto.and_then(Qual::cli).is_some_and(|cli| self.do_cli(cli).lendo)
    }

    /// Gira o botão atualizar enquanto o cartão aberto lê.
    fn girar(&mut self, cx: &mut Context<Self>) {
        if self.giro.is_some() || !self.lendo_no_cartao() {
            return;
        }
        self.giro = Some(laco_giro(cx, |p, cx| {
            cx.notify();
            let segue = p.lendo_no_cartao();
            if !segue {
                p.giro = None;
            }
            segue
        }));
    }

    /// O botão redondo de 36 px com o anel e o logo; aberto, traz o cartão ancorado à direita da barra.
    fn botao_anel(&self, qual: Qual, desenho: Desenho, agora: i64, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, caminho, tinta) = match qual {
            Qual::Maquina => ("uso-maquina", ic::MEDIDOR, cor::medidor_maquina_icone()),
            Qual::Claude => ("uso-claude", ic::CLAUDE, cor::marca_claude()),
            Qual::Codex => ("uso-codex", ic::CODEX, cor::text_primary()),
        };
        let aberto = self.aberto == Some(qual);
        div()
            .relative()
            .flex()
            .justify_center()
            .w_full()
            .child(
                div()
                    .id(id)
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(tema::BOTAO)
                    .rounded_full()
                    .cursor_pointer()
                    .when(aberto, |d| d.bg(cor::fill_muted()))
                    .hover(|s| s.bg(cor::fill_muted()))
                    .on_hover(cx.listener(move |p, dentro: &bool, _, cx| p.passou_no_anel(qual, *dentro, cx)))
                    // Digitar num terminal não conta como tirar o mouse daqui.
                    .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                    .on_click(cx.listener(move |p, _, _, cx| p.clicar(qual, cx)))
                    .child(anel::anel(desenho))
                    .child(div().absolute().inset_0().flex().items_center().justify_center().child(icone(caminho, 14., tinta)))
                    .test_support(),
            )
            .when(aberto, |d| {
                // A âncora fica 8 px depois da borda da barra, na base do anel; sem espaço, o cartão sobe.
                let cartao = anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(self.cartao(qual, agora, cx));
                d.child(div().absolute().left(tema::NAV + px(8.)).bottom(px(1.)).child(deferred(cartao).with_priority(1)))
            })
    }
}

impl Render for PainelUso {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.janela = Some(window.window_handle());
        #[cfg(test)]
        {
            self.quadros += 1;
        }
        let agora = self.agora();
        // A margem de cima automática encosta os anéis embaixo da barra.
        let mut aneis = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .mt_auto()
            .w_full()
            // Olhar o uso não tira o foco de quem está digitando, com botão nenhum.
            .capture_any_mouse_down(|_, window, _| window.prevent_default());
        for qual in [Qual::Maquina, Qual::Claude, Qual::Codex] {
            if let Some(desenho) = self.desenho(qual, agora) {
                aneis = aneis.child(self.botao_anel(qual, desenho, agora, cx));
            }
        }
        aneis
    }
}
