//! Um terminal na tela: a grade do motor desenhada por um elemento próprio, com teclado (IME incluso), seleção, cópia,
//! colagem, rolagem, eventos de mouse para os programas que pedem e Ctrl+clique em links (porte de term.ts e
//! term-links.ts) e barra de rolagem pelo histórico. Só os terminais visíveis passam pelo desenho; os escondidos seguem
//! só no motor.
use super::colar::{self, Cli, Colagem};
use super::cores;
use super::links::{self, Link};
use super::motor::{Chave, Motor, Registro};
use super::rolagem::{Medidas, RolagemTerminal};
use super::teclas;
use orquestrador_ui::widgets as ui;
use gpui_kit::TestSupportExt;
use crate::tema::{self, cor};
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{RenderableCursor, Term, TermMode};
use alacritty_terminal::vte::ansi::CursorShape;
use gpui_kit::{
    div, fill, font, outline, point, prelude::*, px, size, App, BorderStyle, Bounds, ClipboardEntry, ClipboardItem,
    Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, Font, FontFallbacks,
    FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, KeyDownEvent, LayoutId,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent,
    ShapedLine, SharedString, Size, StrikethroughStyle, Style, Task, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window,
};
use orquestrador_core::core::projects::Projects;
use orquestrador_core::trava::travar;
use orquestrador_ui::barra;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Fonte e medidas do xterm de term.ts: Cascadia Mono 13 px, `lineHeight: 1.15`.
pub const FONTE: &str = "Cascadia Mono";
const RESERVAS: [&str; 3] = ["Cascadia Code", "Consolas", "Courier New"];
pub const TAMANHO_FONTE: f32 = 13.;
const ALTURA_LINHA: f32 = 1.15;
/// Recuos do terminal em volta da grade. O da direita é a faixa da barra de rolagem, reservada mesmo com ela escondida:
/// assim as colunas não mudam quando ela aparece (mudar redimensionaria o PTY e o programa redesenharia a tela).
const RECUO_TOPO: Pixels = px(8.);
const RECUO_DIREITA: Pixels = barra::LARGURA_CODIGO;
const RECUO_BASE: Pixels = px(4.);
const RECUO_ESQUERDA: Pixels = px(12.);
/// Intervalo do piscar do xterm.
const PISCAR: Duration = Duration::from_millis(600);
/// Quanto tempo a existência de um caminho fica guardada (o hover pede a mesma linha várias vezes).
const VALIDADE_CAMINHO: Duration = Duration::from_secs(5);

/// Medição opcional de latência de digitação, ligada por `ORQ_MEDIR`: grava p50/p95 em `%TEMP%\orq-latencia.txt` a cada 50
/// amostras.
pub mod medir {
    use orquestrador_core::trava::travar;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    pub fn ligado() -> bool {
        static L: OnceLock<bool> = OnceLock::new();
        *L.get_or_init(|| std::env::var_os("ORQ_MEDIR").is_some())
    }

    /// `d`: tecla até o quadro; `saida`: tecla até a saída processada pelo motor (o resto é a janela).
    pub fn amostra(d: Duration, saida: Option<Duration>) {
        static A: Mutex<Vec<(f64, f64)>> = Mutex::new(Vec::new());
        let mut a = travar(&A);
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        a.push((ms(d), saida.map_or(0., ms)));
        if a.len().is_multiple_of(50) {
            let est = |f: &dyn Fn(&(f64, f64)) -> f64| {
                let mut o: Vec<f64> = a.iter().map(f).collect();
                o.sort_by(|x, y| x.total_cmp(y));
                let p = |q: f64| o[((o.len() as f64 - 1.) * q).round() as usize];
                format!("p50={:.2} p95={:.2} max={:.2}", p(0.5), p(0.95), o[o.len() - 1])
            };
            let linha = format!("n={} total[{}] pty[{}] janela[{}]
", a.len(), est(&|x| x.0), est(&|x| x.1), est(&|x| x.0 - x.1));
            let arq = std::env::temp_dir().join("orq-latencia.txt");
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(arq).and_then(|mut f| std::io::Write::write_all(&mut f, linha.as_bytes()));
        }
    }
}

/// O que um link abre. `Arquivo` e `Pasta` vão ao editor e à árvore pela extensão `AbrirLinks`.
#[derive(Clone, Debug, PartialEq)]
pub enum Alvo {
    Arquivo { caminho: String, linha: Option<u32>, coluna: Option<u32> },
    /// Pasta dentro do projeto, relativa a ele.
    Pasta(String),
}

/// Ponto de extensão para a fase de Arquivos: quem abre arquivo no editor (na linha) e revela pasta na árvore. Sem
/// ele, Ctrl+clique em caminho não faz nada; URL abre sempre.
pub struct AbrirLinks(pub AoAbrir);

pub type AoAbrir = Rc<dyn Fn(&Alvo, &mut Window, &mut App)>;

impl gpui_kit::Global for AbrirLinks {}

/// Troca quem abre URL (os testes); sem ela, o navegador padrão pelo core.
pub struct AbrirUrl(pub AoAbrirUrl);

pub type AoAbrirUrl = Rc<dyn Fn(&str)>;

impl gpui_kit::Global for AbrirUrl {}

/// Erros dos terminais (colagem impossível, falha do core) para o aviso da janela.
pub struct AvisarErro(pub AoAvisar);

pub type AoAvisar = Rc<dyn Fn(String, &mut Window, &mut App)>;

impl gpui_kit::Global for AvisarErro {}

pub fn avisar(msg: String, window: &mut Window, cx: &mut App) {
    let f = cx.try_global::<AvisarErro>().map(|a| a.0.clone());
    match f {
        Some(f) => f(msg, window, cx),
        None => eprintln!("{msg}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    Arquivo,
    Pasta,
}

/// Existência por caminho absoluto, guardada por pouco tempo.
fn tipo_do_caminho(abs: &str) -> Option<Tipo> {
    type Cache = Mutex<HashMap<String, (Instant, Option<Tipo>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let chave = abs.to_lowercase();
    let agora = Instant::now();
    if let Some((quando, tipo)) = travar(cache).get(&chave) {
        if agora.duration_since(*quando) < VALIDADE_CAMINHO {
            return *tipo;
        }
    }
    let tipo = std::fs::metadata(Path::new(abs)).ok().map(|m| if m.is_dir() { Tipo::Pasta } else { Tipo::Arquivo });
    let mut c = travar(cache);
    if c.len() > 500 {
        c.retain(|_, (q, _)| agora.duration_since(*q) < VALIDADE_CAMINHO);
    }
    c.insert(chave, (agora, tipo));
    tipo
}

/// Link sob o mouse, de célula a célula (inclusive), em linhas absolutas da grade.
#[derive(Clone, Debug)]
pub(crate) struct LinkSob {
    inicio: TPoint,
    fim: TPoint,
    abrir: Abrir,
}

#[derive(Clone, Debug)]
enum Abrir {
    Url(String),
    Caminho { abs: String, tipo: Tipo, linha: Option<u32>, coluna: Option<u32> },
}

#[derive(Clone, Copy, Default)]
struct Geometria {
    origem: gpui_kit::Point<Pixels>,
    celula: Size<Pixels>,
}

impl Geometria {
    /// O canto de cima, à esquerda, da célula na `coluna` e na `linha` da tela.
    fn canto(&self, coluna: usize, linha: usize) -> gpui_kit::Point<Pixels> {
        point(self.origem.x + self.celula.width * coluna as f32, self.origem.y + self.celula.height * linha as f32)
    }
}

pub struct VistaTerminal {
    pub chave: Chave,
    pub motor: Arc<Motor>,
    registro: Arc<Registro>,
    projetos: Arc<Projects>,
    /// Com teclado (orquestrador e shells); o executor é só leitura.
    pub escrevivel: bool,
    /// O CLI fixo do terminal (o do orquestrador); `None` pergunta ao core a cada colagem.
    pub cli: Option<Cli>,
    /// Pasta do projeto, para os caminhos relativos dos links.
    pub raiz: Option<String>,
    pub foco: FocusHandle,
    /// Há PTY do outro lado para receber o tamanho.
    pub vivo: bool,
    /// A aba, o painel e o projeto aparecem.
    pub visivel: bool,
    /// Do `ligar` até o CLI escrever o primeiro caractere visível: mostra o giro no lugar da tela preta.
    pub iniciando: bool,
    _giro: Option<Task<()>>,
    cursor_aceso: bool,
    focado: bool,
    geo: Geometria,
    selecionando: bool,
    botao: Option<MouseButton>,
    ctrl: bool,
    pub(crate) link: Option<LinkSob>,
    /// Fração de linha que sobrou da roda.
    rolagem: f32,
    medidas_barra: Rc<Medidas>,
    mouse: gpui_kit::Point<Pixels>,
    marcado: Option<String>,
    /// Foco pedido sem a janela à mão (abrir o painel, trocar de aba): aplicado no próximo desenho.
    pub pedir_foco: bool,
    medido: bool,
    /// Quantas vezes a grade foi preparada para desenho (os testes conferem que o escondido não desenha).
    pub pinturas: u64,
    /// Medição (`ORQ_MEDIR`): quando a última tecla saiu e a assinatura da linha do cursor naquela hora.
    tecla_em: Option<(Instant, u64)>,
    _piscar: Task<()>,
}

pub enum EventoVista {
    /// O primeiro desenho mediu a grade: o shell pode abrir com o tamanho certo.
    Medido,
}

impl gpui_kit::EventEmitter<EventoVista> for VistaTerminal {}

impl Focusable for VistaTerminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl VistaTerminal {
    pub fn new(
        registro: Arc<Registro>, projetos: Arc<Projects>, motor: Arc<Motor>, escrevivel: bool, raiz: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let piscar = cx.spawn(async move |this: gpui_kit::WeakEntity<Self>, cx| loop {
            cx.background_executor().timer(PISCAR).await;
            let vivo = this.update(cx, |v, cx| {
                if v.escrevivel && v.visivel && v.focado && v.cursor_pisca() {
                    v.cursor_aceso = !v.cursor_aceso;
                    cx.notify();
                }
            });
            if vivo.is_err() {
                break;
            }
        });
        VistaTerminal {
            chave: motor.chave.clone(),
            motor,
            registro,
            projetos,
            escrevivel,
            cli: None,
            raiz,
            foco: cx.focus_handle(),
            vivo: false,
            visivel: false,
            iniciando: false,
            _giro: None,
            cursor_aceso: true,
            focado: false,
            geo: Geometria::default(),
            selecionando: false,
            botao: None,
            ctrl: false,
            link: None,
            rolagem: 0.,
            medidas_barra: Rc::default(),
            mouse: Default::default(),
            marcado: None,
            pedir_foco: false,
            medido: false,
            pinturas: 0,
            tecla_em: None,
            _piscar: piscar,
        }
    }

    fn cursor_pisca(&self) -> bool {
        self.motor.travar().term.cursor_style().blinking
    }

    /// Troca o motor (outra sessão no mesmo lugar) e zera o que dependia do anterior.
    pub fn trocar_motor(&mut self, motor: Arc<Motor>, cx: &mut Context<Self>) {
        self.motor = motor;
        self.link = None;
        self.marcado = None;
        cx.notify();
    }

    /// Origem da grade e tamanho da célula no último desenho.
    #[cfg(test)]
    pub fn geometria(&self) -> (gpui_kit::Point<Pixels>, Size<Pixels>) {
        (self.geo.origem, self.geo.celula)
    }

    /// Há um botão do mouse repassado ao programa.
    #[cfg(test)]
    pub fn relatando_mouse(&self) -> bool {
        self.botao.is_some()
    }

    pub fn tamanho(&self) -> (u16, u16) {
        self.motor.tamanho()
    }

    /// Marca que o PTY existe e manda o tamanho atual.
    pub fn ligar(&mut self, cx: &mut Context<Self>) {
        self.vivo = true;
        // Só a abertura do orquestrador define `cli`; shells e executores não mostram o giro.
        if self.cli.is_some() {
            self.iniciando = true;
            self._giro = Some(ui::laco_giro(cx, |v, cx| {
                if v.iniciando && v.visivel {
                    cx.notify();
                }
                v.iniciando
            }));
        }
        self.mandar_tamanho(cx);
    }

    fn mandar_tamanho(&self, cx: &mut App) {
        if !self.vivo {
            return;
        }
        let (c, l) = self.motor.tamanho();
        let (projetos, (projeto, id)) = (self.projetos.clone(), self.chave.clone());
        cx.background_spawn(async move {
            if let Ok(core) = projetos.shell_core(projeto.as_deref()) {
                let _ = core.term_resize(&id, c, l);
            }
        })
        .detach();
    }

    pub fn escrever(&self, texto: &str) {
        if self.escrevivel && !texto.is_empty() {
            self.registro.escrever(&self.chave, texto.to_string());
        }
    }

    /// O histórico deste terminal como área rolável da barra.
    pub(crate) fn rolagem_barra(&self) -> RolagemTerminal {
        RolagemTerminal { motor: self.motor.clone(), medidas: self.medidas_barra.clone() }
    }

    /// Rolagem do usuário pelo histórico. Só conta para a barra aparecer quando a posição muda.
    fn rolar_historico(&self, rolar: Scroll) {
        let mut e = self.motor.travar();
        let antes = e.term.grid().display_offset();
        e.term.scroll_display(rolar);
        if e.term.grid().display_offset() != antes {
            let rolagens = &self.medidas_barra.rolagens;
            rolagens.set(rolagens.get() + 1);
        }
    }

    /// Entrada do usuário: volta ao fim do histórico e o cursor acende, como no xterm.
    fn digitar(&mut self, texto: &str, cx: &mut Context<Self>) {
        if !self.escrevivel {
            return;
        }
        if medir::ligado() {
            self.tecla_em = Some((Instant::now(), self.motor.assinatura_cursor()));
        }
        self.rolar_historico(Scroll::Bottom);
        self.cursor_aceso = true;
        self.motor.esperar_eco();
        self.escrever(texto);
        cx.notify();
    }

    fn modo(&self) -> TermMode {
        *self.motor.travar().term.mode()
    }

    // ---------- teclado ----------

    pub(crate) fn tecla(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let so_ctrl = m.control && !m.alt && !m.platform;
        // Ctrl+C com seleção copia; Ctrl+V cola (term.ts).
        if so_ctrl && !m.shift && k.key == "c" && self.copiar(cx) {
            cx.stop_propagation();
            return;
        }
        if so_ctrl && k.key == "v" {
            cx.stop_propagation();
            self.colar(window, cx);
            return;
        }
        // Ctrl+R e F5 recarregariam o webview e são bloqueados sempre (App.tsx).
        let recarrega = match k.key.as_str() {
            "r" => so_ctrl,
            "f5" => !m.alt,
            _ => false,
        };
        if recarrega {
            cx.stop_propagation();
            return;
        }
        if !self.escrevivel {
            return;
        }
        if let Some(seq) = teclas::sequencia(k, self.modo().contains(TermMode::APP_CURSOR)) {
            cx.stop_propagation();
            self.digitar(&String::from_utf8_lossy(&seq), cx);
        }
    }

    fn copiar(&mut self, cx: &mut Context<Self>) -> bool {
        let texto = self.motor.travar().term.selection_to_string().filter(|t| !t.is_empty());
        match texto {
            Some(t) => {
                cx.write_to_clipboard(ClipboardItem::new_string(t));
                true
            }
            None => false,
        }
    }

    /// Arquivo ou imagem no clipboard: o que vai ao terminal sai de `colar::colagem`, com o CLI que roda nele agora. Só
    /// texto vai pela colagem comum. O que não dá para colar aparece num aviso.
    fn colar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.escrevivel {
            return;
        }
        let item = cx.read_from_clipboard();
        let mut imagem = false;
        let mut texto = String::new();
        let mut arquivos: Vec<String> = Vec::new();
        if let Some(item) = &item {
            for entrada in item.entries() {
                match entrada {
                    ClipboardEntry::String(s) => texto.push_str(s.text()),
                    ClipboardEntry::Image(_) => imagem = true,
                    ClipboardEntry::ExternalPaths(p) => {
                        arquivos.extend(p.paths().iter().map(|p| p.display().to_string()));
                    }
                }
            }
        }
        // O Explorer põe os arquivos no formato próprio do Windows: o core lê na hora, na ordem.
        // Com o clipboard ocupado por outro programa, fica o que o GPUI leu.
        let snap = orquestrador_core::platform::snapshot().unwrap_or_default();
        if !snap.paths.is_empty() {
            arquivos = snap.paths.iter().map(|p| p.display().to_string()).collect();
        }
        if arquivos.is_empty() && !imagem {
            if !texto.is_empty() {
                let bracketed = self.modo().contains(TermMode::BRACKETED_PASTE);
                self.digitar(&colar::texto_colado(&texto, bracketed), cx);
            }
            return;
        }
        let cli = self.cli.or_else(|| {
            let (projeto, id) = &self.chave;
            self.projetos.shell_core(projeto.as_deref()).ok()?.term_cli(id).ok().flatten().and_then(Cli::de)
        });
        self.colar_arquivos(cli, &arquivos, imagem, &texto, window, cx);
    }

    /// Cola caminhos como arquivos copiados no Explorer (o "copiar caminho para o orquestrador"). Não manda Enter.
    pub fn colar_caminhos(&mut self, caminhos: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.colar_arquivos(self.cli, &caminhos, false, "", window, cx);
    }

    /// Escreve ou cola o que `colar::colagem` decidir para a CLI; o que não dá para colar vira aviso.
    fn colar_arquivos(
        &mut self, cli: Option<Cli>, arquivos: &[String], imagem: bool, texto: &str, window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bracketed = self.modo().contains(TermMode::BRACKETED_PASTE);
        match colar::colagem(cli, arquivos, imagem, texto, bracketed) {
            Colagem::Escrever(s) => self.digitar(&s, cx),
            Colagem::Colar(s) => self.digitar(&colar::texto_colado(&s, bracketed), cx),
            Colagem::Erro(msg) => avisar(msg, window, cx),
        }
    }

    // ---------- mouse ----------

    /// Célula da grade sob a posição (linha absoluta, com o deslocamento do histórico) e o lado dela.
    fn celula(&self, pos: gpui_kit::Point<Pixels>) -> (TPoint, Side) {
        let e = self.motor.travar();
        let g = e.term.grid();
        let Geometria { origem, celula } = self.geo;
        let cw = f32::from(celula.width).max(1.);
        let ch = f32::from(celula.height).max(1.);
        let x = (f32::from(pos.x - origem.x) / cw).max(0.);
        let y = (f32::from(pos.y - origem.y) / ch).floor() as i32;
        let col = (x.floor() as usize).min(g.columns() - 1);
        let lado = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        let linha = y.clamp(0, g.screen_lines() as i32 - 1) - g.display_offset() as i32;
        (TPoint::new(Line(linha), Column(col)), lado)
    }

    /// Coordenadas do mouse 1-based na tela, para os relatórios.
    fn celula_tela(&self, pos: gpui_kit::Point<Pixels>) -> (usize, usize) {
        let Geometria { origem, celula } = self.geo;
        let e = self.motor.travar();
        let g = e.term.grid();
        let x = (f32::from(pos.x - origem.x) / f32::from(celula.width).max(1.)).floor().max(0.) as usize;
        let y = (f32::from(pos.y - origem.y) / f32::from(celula.height).max(1.)).floor().max(0.) as usize;
        (x.min(g.columns() - 1) + 1, y.min(g.screen_lines() - 1) + 1)
    }

    fn relata_mouse(&self, shift: bool) -> bool {
        self.escrevivel && !shift && self.modo().intersects(TermMode::MOUSE_MODE)
    }

    /// Relatório do mouse: SGR (1006) ou o formato normal (X10), com modificadores.
    fn relatar(&self, mut codigo: u8, soltou: bool, pos: gpui_kit::Point<Pixels>, m: gpui_kit::Modifiers) {
        let (x, y) = self.celula_tela(pos);
        if m.shift {
            codigo += 4;
        }
        if m.alt {
            codigo += 8;
        }
        if m.control {
            codigo += 16;
        }
        let modo = self.modo();
        let s = if modo.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{codigo};{x};{y}{}", if soltou { 'm' } else { 'M' })
        } else {
            let b = if soltou { 3 + (codigo & !3) } else { codigo };
            if x > 223 || y > 223 {
                return;
            }
            let c = |v: u32| char::from_u32(v).unwrap_or(' ');
            format!("\x1b[M{}{}{}", c(32 + b as u32), c(32 + x as u32), c(32 + y as u32))
        };
        self.escrever(&s);
    }

    fn codigo_botao(b: MouseButton) -> Option<u8> {
        match b {
            MouseButton::Left => Some(0),
            MouseButton::Middle => Some(1),
            MouseButton::Right => Some(2),
            _ => None,
        }
    }

    pub(crate) fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.foco, cx);
        self.mouse = e.position;
        if e.button == MouseButton::Left && e.modifiers.control {
            self.ctrl = true;
            self.atualizar_link(cx);
            if let Some(link) = self.link.clone() {
                self.abrir(link.abrir, window, cx);
                return;
            }
        }
        if self.relata_mouse(e.modifiers.shift) {
            if let Some(c) = Self::codigo_botao(e.button) {
                self.botao = Some(e.button);
                self.relatar(c, false, e.position, e.modifiers);
            }
            return;
        }
        if e.button != MouseButton::Left {
            return;
        }
        let (p, lado) = self.celula(e.position);
        let tipo = match e.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        {
            let mut est = self.motor.travar();
            est.term.selection = Some(Selection::new(tipo, p, lado));
        }
        self.selecionando = true;
        cx.notify();
    }

    pub(crate) fn mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.mouse = e.position;
        if self.ctrl != e.modifiers.control {
            self.ctrl = e.modifiers.control;
        }
        if self.selecionando {
            let Geometria { origem, celula } = self.geo;
            let (_, l) = self.motor.tamanho();
            let fundo = origem.y + celula.height * l as f32;
            // Arrastar para fora rola o histórico, como no xterm.
            let rolar = if e.position.y < origem.y { 1 } else if e.position.y > fundo { -1 } else { 0 };
            let (p, lado) = self.celula(e.position);
            if rolar != 0 {
                self.rolar_historico(Scroll::Delta(rolar));
            }
            let mut est = self.motor.travar();
            if let Some(sel) = est.term.selection.as_mut() {
                sel.update(p, lado);
            }
            drop(est);
            cx.notify();
            return;
        }
        if self.relata_mouse(e.modifiers.shift) {
            let modo = self.modo();
            match (self.botao, e.pressed_button) {
                (Some(b), Some(_)) if modo.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => {
                    if let Some(c) = Self::codigo_botao(b) {
                        self.relatar(c + 32, false, e.position, e.modifiers);
                    }
                }
                (_, None) if modo.contains(TermMode::MOUSE_MOTION) => self.relatar(3 + 32, false, e.position, e.modifiers),
                _ => {}
            }
        }
        self.atualizar_link(cx);
    }

    pub(crate) fn mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(b) = self.botao.take() {
            if b == e.button {
                if let Some(c) = Self::codigo_botao(b) {
                    self.relatar(c, true, e.position, e.modifiers);
                }
            }
        }
        if self.selecionando {
            self.selecionando = false;
            let mut est = self.motor.travar();
            if est.term.selection.as_ref().is_some_and(|s| s.is_empty()) {
                est.term.selection = None;
            }
            drop(est);
            cx.notify();
        }
    }

    fn rolar(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let ch = self.geo.celula.height.max(px(1.));
        let delta = e.delta.pixel_delta(ch);
        self.rolagem += f32::from(delta.y) / f32::from(ch);
        let linhas = self.rolagem.trunc() as i32;
        if linhas == 0 {
            return;
        }
        self.rolagem -= linhas as f32;
        let modo = self.modo();
        if self.relata_mouse(e.modifiers.shift) {
            let codigo = if linhas > 0 { 64 } else { 65 };
            for _ in 0..linhas.unsigned_abs() {
                self.relatar(codigo, false, e.position, e.modifiers);
            }
            return;
        }
        if modo.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && self.escrevivel {
            let app = modo.contains(TermMode::APP_CURSOR);
            let seta = match (linhas > 0, app) {
                (true, true) => "\x1bOA",
                (true, false) => "\x1b[A",
                (false, true) => "\x1bOB",
                (false, false) => "\x1b[B",
            };
            self.escrever(&seta.repeat(linhas.unsigned_abs() as usize));
            return;
        }
        self.rolar_historico(Scroll::Delta(linhas));
        self.atualizar_link(cx);
        cx.notify();
    }

    pub(crate) fn modificadores(&mut self, m: gpui_kit::Modifiers, cx: &mut Context<Self>) {
        if self.ctrl != m.control {
            self.ctrl = m.control;
            self.atualizar_link(cx);
            cx.notify();
        }
    }

    // ---------- links ----------

    /// Recalcula o link sob o mouse (só com Ctrl): a linha lógica (as linhas quebradas juntas), os links dela e a existência
    /// do caminho. Hiperlink OSC 8 da célula vale antes.
    fn atualizar_link(&mut self, cx: &mut Context<Self>) {
        let antes = self.link.as_ref().map(|l| (l.inicio, l.fim));
        self.link = if self.ctrl && self.geo.celula.width > px(0.) { self.link_em(self.mouse) } else { None };
        if antes != self.link.as_ref().map(|l| (l.inicio, l.fim)) {
            cx.notify();
        }
    }

    fn link_em(&self, pos: gpui_kit::Point<Pixels>) -> Option<LinkSob> {
        let Geometria { origem, celula } = self.geo;
        let (c, l) = self.motor.tamanho();
        let dentro = pos.x >= origem.x
            && pos.y >= origem.y
            && pos.x < origem.x + celula.width * c as f32
            && pos.y < origem.y + celula.height * l as f32;
        if !dentro {
            return None;
        }
        let (alvo, _) = self.celula(pos);
        let est = self.motor.travar();
        let g = est.term.grid();
        if let Some(h) = g[alvo].hyperlink() {
            let abrir = abrir_uri(h.uri())?;
            return Some(LinkSob { inicio: alvo, fim: alvo, abrir });
        }
        let (texto, celulas) = linha_logica(g, alvo.line);
        drop(est);
        let indice = celulas.iter().position(|(p, _)| *p == alvo)?;
        let link = links::achar_links(&texto).into_iter().find(|l| {
            let (a, b) = l.intervalo();
            indice >= a && indice < b
        })?;
        let (a, b) = link.intervalo();
        let inicio = celulas.get(a)?.0;
        let (p_fim, w) = *celulas.get(b - 1)?;
        let fim = TPoint::new(p_fim.line, Column(p_fim.column.0 + w - 1));
        let abrir = match link {
            Link::Url { url, .. } => Abrir::Url(url),
            Link::Caminho { caminho, linha, coluna, .. } => {
                let abs = links::resolver_caminho(&caminho, self.raiz.as_deref())?;
                let tipo = tipo_do_caminho(&abs)?;
                Abrir::Caminho { abs, tipo, linha, coluna }
            }
        };
        Some(LinkSob { inicio, fim, abrir })
    }

    fn abrir(&mut self, abrir: Abrir, window: &mut Window, cx: &mut Context<Self>) {
        let alvo = match abrir {
            Abrir::Url(url) => {
                if let Some(f) = cx.try_global::<AbrirUrl>().map(|a| a.0.clone()) {
                    f(&url);
                    return;
                }
                cx.background_spawn(async move {
                    let _ = orquestrador_core::platform::open_url(&url);
                })
                .detach();
                return;
            }
            Abrir::Caminho { abs, tipo, linha, coluna } => {
                let dentro = self.raiz.as_deref().and_then(|r| orquestrador_ui::caminhos::relativo_a(r, &abs));
                match tipo {
                    Tipo::Pasta => match dentro {
                        Some(rel) => Alvo::Pasta(rel),
                        None => return,
                    },
                    Tipo::Arquivo => Alvo::Arquivo { caminho: dentro.unwrap_or(abs), linha, coluna },
                }
            }
        };
        let f = cx.try_global::<AbrirLinks>().map(|a| a.0.clone());
        if let Some(f) = f {
            f(&alvo, window, cx);
        }
    }
}

/// A linha lógica de `linha` (as linhas que a quebra automática separou, juntas): o texto e, por caractere, a célula em que
/// ele começa e quantas ocupa.
fn linha_logica(g: &Grid<Cell>, linha: Line) -> (String, Vec<(TPoint, usize)>) {
    let ultima = Column(g.columns() - 1);
    let topo = -(g.history_size() as i32);
    let fundo = g.screen_lines() as i32 - 1;
    let continua = |linha: i32| g[Line(linha)][ultima].flags.contains(Flags::WRAPLINE);
    let mut primeira = linha.0;
    while primeira > topo && continua(primeira - 1) {
        primeira -= 1;
    }
    let mut final_ = linha.0;
    while final_ < fundo && continua(final_) {
        final_ += 1;
    }
    let mut texto = String::new();
    let mut celulas: Vec<(TPoint, usize)> = Vec::new();
    for linha in primeira..=final_ {
        let row = &g[Line(linha)];
        for col in 0..g.columns() {
            let cel = &row[Column(col)];
            if cel.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let largura = if cel.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            texto.push(cel.c);
            celulas.push((TPoint::new(Line(linha), Column(col)), largura));
        }
    }
    (texto, celulas)
}

/// OSC 8: URL web abre no navegador; `file://` vira caminho absoluto.
fn abrir_uri(uri: &str) -> Option<Abrir> {
    if links::eh_url_web(uri) {
        return Some(Abrir::Url(uri.to_string()));
    }
    let resto = uri.strip_prefix("file://").or_else(|| uri.strip_prefix("FILE://"))?;
    let resto = resto.strip_prefix("localhost").unwrap_or(resto);
    let resto = resto.strip_prefix('/').unwrap_or(resto);
    let resto = resto.split(['?', '#']).next().unwrap_or("");
    let decodificado = decodificar(resto);
    let abs = links::resolver_caminho(&decodificado, None)?;
    let tipo = tipo_do_caminho(&abs)?;
    Some(Abrir::Caminho { abs, tipo, linha: None, coluna: None })
}

fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && s.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl EntityInputHandler for VistaTerminal {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marcado.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marcado = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, texto: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marcado = None;
        self.digitar(texto, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self, _: Option<Range<usize>>, texto: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>,
    ) {
        self.marcado = (!texto.is_empty()).then(|| texto.to_string());
        cx.notify();
    }

    /// A janela do IME aparece junto do cursor.
    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let est = self.motor.travar();
        let c = est.term.grid().cursor.point;
        let off = est.term.grid().display_offset() as i32;
        let Geometria { origem, celula } = self.geo;
        let y = (c.line.0 + off) as f32;
        Some(Bounds::new(point(origem.x + celula.width * c.column.0 as f32, origem.y + celula.height * y), celula))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for VistaTerminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pedir_foco && self.visivel {
            self.pedir_foco = false;
            let foco = self.foco.clone();
            window.defer(cx, move |window, cx| window.focus(&foco, cx));
        }
        // 12 px à esquerda: o texto começa na coluna dos cabeçalhos dos painéis.
        div()
            .id(SharedString::from(format!("term-{}", self.chave.1)))
            .test_support()
            .key_context("Terminal")
            .track_focus(&self.foco)
            .on_key_down(cx.listener(Self::tecla))
            .size_full()
            .pt(RECUO_TOPO)
            .pr(RECUO_DIREITA)
            .pb(RECUO_BASE)
            .pl(RECUO_ESQUERDA)
            .bg(cores::hsla(cores::FUNDO))
            .relative()
            .child(GradeTerminal { vista: cx.entity() })
            .when_some(self.cli.filter(|_| self.iniciando), |d, cli| {
                let rotulo = match cli {
                    Cli::Codex => "Abrindo Codex…",
                    Cli::Claude => "Abrindo Claude Code…",
                };
                d.child(
                    div()
                        .id("terminal-iniciando")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .text_size(tema::TEXTO_BODY)
                        .text_color(cor::text_secondary())
                        .child(ui::icone_estado("running", "icons/loader-circle.svg", 16., cor::text_secondary()))
                        .child(rotulo)
                        .test_support(),
                )
            })
            // Por último, por cima: na faixa reservada à direita.
            .child(barra::codigo_vertical(&self.rolagem_barra()))
    }
}

/// O elemento que desenha a grade.
pub struct GradeTerminal {
    vista: Entity<VistaTerminal>,
}

impl IntoElement for GradeTerminal {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// Caixa, forma, foco e o caractere sob o cursor (posição e linha moldada).
type Cursor = (Bounds<Pixels>, CursorShape, bool, Option<(gpui_kit::Point<Pixels>, ShapedLine)>);

pub struct Pintura {
    hitbox: Hitbox,
    /// A faixa da barra, fora da grade: recebe a roda e o clique só foca (sem seleção nem relato ao programa).
    faixa: Hitbox,
    fundos: Vec<(Bounds<Pixels>, Hsla)>,
    linhas: Vec<(gpui_kit::Point<Pixels>, ShapedLine)>,
    cursor: Option<Cursor>,
    marcado: Option<(Bounds<Pixels>, gpui_kit::Point<Pixels>, ShapedLine)>,
    altura: Pixels,
    mouse_relatado: bool,
    mao: bool,
}

/// Medidas da célula: largura do avanço do "m" e a altura do xterm (altura da fonte × 1,15, arredondada para baixo).
pub fn medir_celula(window: &Window) -> (Font, Size<Pixels>) {
    let fonte = fonte_base();
    let ts = window.text_system();
    let id = ts.resolve_font(&fonte);
    let tam = px(TAMANHO_FONTE);
    let largura = ts.advance(id, tam, 'm').map(|s| s.width).unwrap_or(px(7.8));
    let alto = f32::from(ts.ascent(id, tam)) + f32::from(ts.descent(id, tam)).abs();
    let altura = (alto.ceil() * ALTURA_LINHA).floor();
    (fonte, size(largura, px(altura)))
}

// Montada uma vez: a medida roda a cada preparação de desenho.
fn fonte_base() -> Font {
    static FONTE_BASE: std::sync::LazyLock<Font> = std::sync::LazyLock::new(|| Font {
        fallbacks: Some(FontFallbacks::from_fonts(RESERVAS.iter().map(|s| s.to_string()).collect())),
        ..font(FONTE)
    });
    FONTE_BASE.clone()
}

#[derive(Clone, PartialEq)]
struct Estilo {
    cor: Hsla,
    negrito: bool,
    italico: bool,
    sublinhado: Option<(Hsla, bool)>,
    riscado: bool,
}

struct Lote {
    coluna: usize,
    texto: String,
    runs: Vec<TextRun>,
    ultimo: Option<Estilo>,
}

impl Lote {
    fn novo(coluna: usize) -> Lote {
        Lote { coluna, texto: String::new(), runs: Vec::new(), ultimo: None }
    }

    fn empurrar(&mut self, s: &str, estilo: &Estilo, fonte: &Font) {
        if self.ultimo.as_ref() == Some(estilo) {
            if let Some(r) = self.runs.last_mut() {
                r.len += s.len();
            }
        } else {
            let mut f = fonte.clone();
            if estilo.negrito {
                f.weight = FontWeight::BOLD;
            }
            if estilo.italico {
                f.style = FontStyle::Italic;
            }
            self.runs.push(TextRun {
                len: s.len(),
                font: f,
                color: estilo.cor,
                background_color: None,
                underline: estilo.sublinhado.map(|(cor, ondulado)| UnderlineStyle { thickness: px(1.), color: Some(cor), wavy: ondulado }),
                strikethrough: estilo.riscado.then(|| StrikethroughStyle { thickness: px(1.), color: Some(estilo.cor) }),
            });
            self.ultimo = Some(estilo.clone());
        }
        self.texto.push_str(s);
    }

    /// Sem os espaços do fim, que não precisam de forma; `None` se não sobra nada.
    fn aparado(mut self) -> Option<Lote> {
        let tamanho = self.texto.trim_end_matches(' ').len();
        let mut sobra = self.texto.len() - tamanho;
        self.texto.truncate(tamanho);
        while sobra > 0 {
            let Some(r) = self.runs.last_mut() else { break };
            let tira = sobra.min(r.len);
            r.len -= tira;
            sobra -= tira;
            if r.len == 0 {
                self.runs.pop();
            }
        }
        (tamanho > 0).then_some(self)
    }
}

/// As células da grade viram retângulos de fundo e lotes de texto, uma linha da tela por vez.
struct Montagem<'a> {
    grade: &'a Grid<Cell>,
    trocadas: &'a Colors,
    selecao: Option<SelectionRange>,
    cor_selecao: Hsla,
    /// O link sob o mouse, com o Ctrl apertado.
    link: Option<&'a LinkSob>,
    fonte: &'a Font,
    geo: Geometria,
    fundos: Vec<(Bounds<Pixels>, Hsla)>,
    /// Cada lote com a linha da tela em que fica.
    lotes: Vec<(usize, Lote)>,
    /// O programa já escreveu algo na tela.
    visto: bool,
}

impl Montagem<'_> {
    /// O estilo do texto e a cor do fundo da célula `p`.
    fn aparencia(&self, p: TPoint) -> (Estilo, Option<Hsla>) {
        let cel = &self.grade[p];
        let f = cel.flags;
        let negrito = f.contains(Flags::BOLD);
        let mut fg = cores::resolver(cel.fg, self.trocadas, negrito);
        let mut bg = cores::resolver(cel.bg, self.trocadas, false);
        if f.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        let mut cor = cores::hsla(fg);
        if f.contains(Flags::DIM) {
            cor.a *= 0.5;
        }
        if f.contains(Flags::HIDDEN) {
            cor = cores::hsla(bg);
        }
        let fundo = if self.selecao.is_some_and(|s| s.contains(p)) {
            Some(self.cor_selecao)
        } else {
            (bg != cores::FUNDO || f.contains(Flags::INVERSE)).then(|| cores::hsla(bg))
        };
        let sublinhado = if self.link.is_some_and(|l| (l.inicio..=l.fim).contains(&p)) {
            Some((cor, false))
        } else if f.intersects(Flags::ALL_UNDERLINES) {
            let cu = cel.underline_color().map(|u| cores::hsla(cores::resolver(u, self.trocadas, false))).unwrap_or(cor);
            Some((cu, f.contains(Flags::UNDERCURL)))
        } else {
            None
        };
        (Estilo { cor, negrito, italico: f.contains(Flags::ITALIC), sublinhado, riscado: f.contains(Flags::STRIKEOUT) }, fundo)
    }

    /// O fundo passa a ser `cor` na coluna `c`; `atual` é o que vinha até ali, com a coluna em que começou. Só a troca de cor
    /// fecha um retângulo.
    fn trocar_fundo(&mut self, atual: &mut Option<(usize, Hsla)>, r: usize, c: usize, cor: Option<Hsla>) {
        if atual.map(|(_, a)| a) == cor {
            return;
        }
        if let Some((de, antes)) = std::mem::replace(atual, cor.map(|b| (c, b))) {
            let celula = self.geo.celula;
            self.fundos.push((Bounds::new(self.geo.canto(de, r), size(celula.width * (c - de) as f32, celula.height)), antes));
        }
    }

    /// Junta a linha `r` da tela.
    fn linha(&mut self, r: usize) {
        let grade = self.grade;
        let linha = Line(r as i32 - grade.display_offset() as i32);
        let mut buf = [0u8; 4];
        let mut lote = Lote::novo(0);
        let mut fundo: Option<(usize, Hsla)> = None;
        let mut c = 0;
        while c < grade.columns() {
            let cel = &grade[linha][Column(c)];
            if cel.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) && c > 0 && lote.texto.is_empty() {
                c += 1;
                lote.coluna = c;
                continue;
            }
            let (estilo, cor_fundo) = self.aparencia(TPoint::new(linha, Column(c)));
            self.trocar_fundo(&mut fundo, r, c, cor_fundo);
            let ch = if matches!(cel.c, '\0' | '\t') { ' ' } else { cel.c };
            self.visto |= ch != ' ';
            if cel.flags.contains(Flags::WIDE_CHAR) {
                // Caractere largo em lote próprio: a largura forçada vale por glifo.
                let antes = std::mem::replace(&mut lote, Lote::novo(c + 2));
                if !antes.texto.is_empty() {
                    self.lotes.push((r, antes));
                }
                let mut largo = Lote::novo(c);
                largo.empurrar(ch.encode_utf8(&mut buf), &estilo, self.fonte);
                self.lotes.push((r, largo));
                c += 2;
                continue;
            }
            c += 1;
            let simples = ch == ' ' && estilo.sublinhado.is_none() && !estilo.riscado;
            if simples && lote.texto.is_empty() {
                lote.coluna = c;
                continue;
            }
            lote.empurrar(ch.encode_utf8(&mut buf), &estilo, self.fonte);
            for z in cel.zerowidth().into_iter().flatten() {
                lote.empurrar(z.encode_utf8(&mut buf), &estilo, self.fonte);
            }
        }
        self.trocar_fundo(&mut fundo, r, grade.columns(), None);
        self.lotes.extend(lote.aparado().map(|lote| (r, lote)));
    }
}

/// `texto` numa cor só, na fonte do terminal. `largura` força a de cada caractere.
fn moldar(
    texto: SharedString, fonte: &Font, cor: Hsla, underline: Option<UnderlineStyle>, largura: Option<Pixels>, window: &Window,
) -> ShapedLine {
    let run = TextRun { len: texto.len(), font: fonte.clone(), color: cor, background_color: None, underline, strikethrough: None };
    window.text_system().shape_line(texto, px(TAMANHO_FONTE), &[run], largura)
}

/// Cursor: forma do DECSCUSR, piscando como o xterm; sem foco, contorno. `None` se está escondido, fora da tela ou na parte
/// apagada do piscar (`aceso`).
fn cursor<T: EventListener>(term: &Term<T>, geo: Geometria, fonte: &Font, focado: bool, aceso: bool, window: &Window) -> Option<Cursor> {
    let RenderableCursor { shape: forma, point: ponto } = term.renderable_content().cursor;
    let g = term.grid();
    let linha = usize::try_from(ponto.line.0 + g.display_offset() as i32).ok().filter(|&l| l < g.screen_lines())?;
    let mostrar = aceso || !focado || !term.cursor_style().blinking;
    if forma == CursorShape::Hidden || !mostrar {
        return None;
    }
    let largo = g[ponto].flags.contains(Flags::WIDE_CHAR);
    let largura = geo.celula.width * if largo { 2. } else { 1. };
    let caixa = Bounds::new(geo.canto(ponto.column.0, linha), size(largura, geo.celula.height));
    let ch = g[ponto].c;
    let coberto = focado && forma == CursorShape::Block && !matches!(ch, ' ' | '\0');
    let texto = coberto.then(|| {
        let cor = cores::hsla(cores::CURSOR_TEXTO);
        (caixa.origin, moldar(ch.to_string().into(), fonte, cor, None, Some(geo.celula.width), window))
    });
    Some((caixa, forma, focado, texto))
}

impl GradeTerminal {
    /// Põe na vista as medidas e o foco deste quadro; o motor e o programa sabem do que mudou.
    fn atualizar_vista(&self, bounds: Bounds<Pixels>, area: Bounds<Pixels>, celula: Size<Pixels>, focado: bool, cx: &mut App) {
        let colunas = ((f32::from(bounds.size.width) / f32::from(celula.width)).floor() as u16).max(2);
        let linhas = ((f32::from(bounds.size.height) / f32::from(celula.height)).floor() as u16).max(1);
        self.vista.update(cx, |v, cx| {
            v.geo = Geometria { origem: bounds.origin, celula };
            v.medidas_barra.area.set(area);
            v.medidas_barra.linha.set(celula.height);
            v.pinturas += 1;
            if v.motor.redimensionar(colunas, linhas) {
                v.mandar_tamanho(cx);
            }
            if !v.medido {
                v.medido = true;
                cx.emit(EventoVista::Medido);
            }
            // Foco no terminal (modo 1004): o programa recebe `CSI I`/`CSI O`.
            if v.focado != focado {
                v.focado = focado;
                v.cursor_aceso = true;
                if v.escrevivel && v.modo().contains(TermMode::FOCUS_IN_OUT) {
                    v.escrever(if focado { "\x1b[I" } else { "\x1b[O" });
                }
            }
        });
    }

    /// Tecla → eco no quadro: a primeira preparação de desenho com saída nova depois da tecla.
    fn medir_eco(&self, cx: &mut App) {
        let v = self.vista.read(cx);
        let Some((t0, g0)) = v.tecla_em else { return };
        if v.motor.assinatura_cursor() != g0 {
            let p = *travar(&v.motor.processado_em);
            medir::amostra(t0.elapsed(), p.map(|p| p.saturating_duration_since(t0)));
            self.vista.update(cx, |v, _| v.tecla_em = None);
        }
    }

    /// Clique, movimento e soltura sobre a grade.
    fn ouvir_ponteiro(&self, p: &Pintura, window: &mut Window) {
        let (hitbox, v) = (p.hitbox.clone(), self.vista.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, fase, window, cx| {
            if fase.bubble() && hitbox.is_hovered(window) {
                cx.stop_propagation();
                v.update(cx, |v, cx| v.mouse_down(e, window, cx));
            }
        });
        let (hitbox, v) = (p.hitbox.clone(), self.vista.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, fase, window, cx| {
            if !fase.bubble() {
                return;
            }
            let ativo = {
                let r = v.read(cx);
                r.selecionando || r.botao.is_some()
            };
            if ativo || hitbox.is_hovered(window) {
                v.update(cx, |v, cx| v.mouse_move(e, cx));
            } else if v.read(cx).link.is_some() {
                v.update(cx, |v, cx| {
                    v.link = None;
                    cx.notify();
                });
            }
        });
        let v = self.vista.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, fase, _, cx| {
            if fase.bubble() {
                v.update(cx, |v, cx| v.mouse_up(e, cx));
            }
        });
    }

    /// O clique na faixa da barra e a roda, que vale nela e na grade.
    fn ouvir_faixa_e_roda(&self, p: &Pintura, foco: FocusHandle, window: &mut Window) {
        // O clique na faixa foca, como o da grade. Na captura e sem consumir: a barra, que vem depois, engole o evento
        // antes do foco do `div`.
        let faixa = p.faixa.clone();
        window.on_mouse_event(move |_: &MouseDownEvent, fase, window, cx| {
            if fase.capture() && faixa.is_hovered(window) {
                window.focus(&foco, cx);
            }
        });
        let (hitbox, faixa, v) = (p.hitbox.clone(), p.faixa.clone(), self.vista.clone());
        window.on_mouse_event(move |e: &ScrollEvent, fase, window, cx| {
            if fase.bubble() && (hitbox.is_hovered(window) || faixa.is_hovered(window)) {
                cx.stop_propagation();
                v.update(cx, |v, cx| v.rolar(e, cx));
            }
        });
    }
}

impl Pintura {
    fn pintar_cursor(&self, window: &mut Window, cx: &mut App) {
        let Some((caixa, forma, focado, texto)) = &self.cursor else { return };
        let cor = cores::hsla(cores::CURSOR);
        match (forma, focado) {
            (CursorShape::Block, true) => {
                window.paint_quad(fill(*caixa, cor));
                if let Some((origem, linha)) = texto {
                    let _ = linha.paint(*origem, self.altura, TextAlign::Left, None, window, cx);
                }
            }
            (CursorShape::Beam, _) => {
                window.paint_quad(fill(Bounds::new(caixa.origin, size(px(1.), caixa.size.height)), cor));
            }
            (CursorShape::Underline, _) => {
                let y = caixa.origin.y + caixa.size.height - px(1.);
                window.paint_quad(fill(Bounds::new(point(caixa.origin.x, y), size(caixa.size.width, px(1.))), cor));
            }
            _ => window.paint_quad(outline(*caixa, cor, BorderStyle::Solid)),
        }
    }
}

impl Element for GradeTerminal {
    type RequestLayoutState = ();
    type PrepaintState = Pintura;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut estilo = Style::default();
        estilo.size.width = gpui_kit::relative(1.).into();
        estilo.size.height = gpui_kit::relative(1.).into();
        (window.request_layout(estilo, [], cx), ())
    }

    fn prepaint(
        &mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (),
        window: &mut Window, cx: &mut App,
    ) -> Pintura {
        let (fonte, celula) = medir_celula(window);
        // O terminal inteiro: a grade com os recuos.
        let area = Bounds::new(
            point(bounds.origin.x - RECUO_ESQUERDA, bounds.origin.y - RECUO_TOPO),
            size(bounds.size.width + RECUO_ESQUERDA + RECUO_DIREITA, bounds.size.height + RECUO_TOPO + RECUO_BASE),
        );
        let geo = Geometria { origem: bounds.origin, celula };
        let focado = self.vista.read(cx).foco.is_focused(window);
        self.atualizar_vista(bounds, area, celula, focado, cx);
        let v = self.vista.read(cx);
        let (link, ctrl, aceso, escrevivel, marcado) = (v.link.clone(), v.ctrl, v.cursor_aceso, v.escrevivel, v.marcado.clone());
        // Sem PTY (o diálogo do orquestrador ainda aberto) não há cursor.
        let com_cursor = escrevivel && v.vivo;
        let iniciando = v.iniciando;
        let motor = v.motor.clone();
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let faixa = Bounds::new(point(bounds.right(), area.origin.y), size(RECUO_DIREITA, area.size.height));
        let faixa = window.insert_hitbox(faixa, HitboxBehavior::Normal);

        motor.limpar();
        self.medir_eco(cx);
        let est = motor.travar();
        let term = &est.term;
        let grade = term.grid();
        let mut montagem = Montagem {
            grade,
            trocadas: term.colors(),
            selecao: term.selection.as_ref().and_then(|s| s.to_range(term)),
            cor_selecao: cores::hsla(if focado { cores::SELECAO } else { cores::SELECAO_INATIVA }),
            link: link.as_ref().filter(|_| ctrl),
            fonte: &fonte,
            geo,
            fundos: Vec::new(),
            lotes: Vec::new(),
            visto: false,
        };
        for r in 0..grade.screen_lines() {
            montagem.linha(r);
        }
        let Montagem { fundos, lotes, visto, .. } = montagem;
        let cursor = if com_cursor { cursor(term, geo, &fonte, focado, aceso, window) } else { None };
        // O texto que o IME ainda compõe, sobre o cursor.
        let marcado = marcado.map(|m| {
            let ponto = term.renderable_content().cursor.point;
            let linha_tela = ponto.line.0 + grade.display_offset() as i32;
            let origem = geo.canto(ponto.column.0, linha_tela.max(0) as usize);
            let sublinhado = UnderlineStyle { thickness: px(1.), color: None, wavy: false };
            let linha = moldar(m.into(), &fonte, cores::hsla(cores::TEXTO), Some(sublinhado), None, window);
            (Bounds::new(origem, size(linha.width(), celula.height)), origem, linha)
        });
        let modo = *term.mode();
        drop(est);
        if iniciando && visto {
            self.vista.update(cx, |v, cx| {
                v.iniciando = false;
                cx.notify();
            });
        }

        let linhas = lotes
            .into_iter()
            .map(|(r, lote)| {
                let origem = geo.canto(lote.coluna, r);
                (origem, window.text_system().shape_line(lote.texto.into(), px(TAMANHO_FONTE), &lote.runs, Some(celula.width)))
            })
            .collect();
        Pintura {
            hitbox,
            faixa,
            fundos,
            linhas,
            cursor,
            marcado,
            altura: celula.height,
            mouse_relatado: escrevivel && modo.intersects(TermMode::MOUSE_MODE),
            mao: ctrl && link.is_some(),
        }
    }

    fn paint(
        &mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (),
        p: &mut Pintura, window: &mut Window, cx: &mut App,
    ) {
        let estilo_cursor = if p.mao {
            gpui_kit::CursorStyle::PointingHand
        } else if p.mouse_relatado {
            gpui_kit::CursorStyle::Arrow
        } else {
            gpui_kit::CursorStyle::IBeam
        };
        window.set_cursor_style(estilo_cursor, &p.hitbox);
        window.with_content_mask(Some(gpui_kit::ContentMask { bounds }), |window| {
            for (caixa, cor) in &p.fundos {
                window.paint_quad(fill(*caixa, *cor));
            }
            for (origem, linha) in &p.linhas {
                let _ = linha.paint(*origem, p.altura, TextAlign::Left, None, window, cx);
            }
            p.pintar_cursor(window, cx);
            if let Some((caixa, origem, linha)) = &p.marcado {
                window.paint_quad(fill(*caixa, cores::hsla(cores::FUNDO)));
                let _ = linha.paint(*origem, p.altura, TextAlign::Left, None, window, cx);
            }
        });

        let vista = self.vista.clone();
        let foco = vista.read(cx).foco.clone();
        window.handle_input(&foco, ElementInputHandler::new(bounds, vista.clone()), cx);
        self.ouvir_ponteiro(p, window);
        self.ouvir_faixa_e_roda(p, foco, window);
        window.on_key_event(move |e: &ModifiersChangedEvent, fase, _, cx| {
            if fase.bubble() {
                vista.update(cx, |v, cx| v.modificadores(e.modifiers, cx));
            }
        });
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn uri_file_vira_caminho_e_web_vira_url() {
        assert!(matches!(abrir_uri("https://example.com"), Some(Abrir::Url(u)) if u == "https://example.com"));
        let dir = std::env::temp_dir();
        let uri = format!("file:///{}", dir.display().to_string().replace('\\', "/").replace(' ', "%20"));
        assert!(matches!(abrir_uri(&uri), Some(Abrir::Caminho { tipo: Tipo::Pasta, .. })));
        assert!(abrir_uri("ftp://x").is_none());
    }

    #[test]
    fn decodifica_porcento() {
        assert_eq!(decodificar("a%20b%C3%A7"), "a bç");
        assert_eq!(decodificar("100%"), "100%");
    }
}
