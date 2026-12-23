//! Comparador próprio do editor central, no lugar do `Diff` do GPUI Kit: reproduz o `FileDiff` do `@pierre/diffs` 1.2.12
//! com esta configuração (Consolas 14 px em linhas de 19 px, quebra de linha, calha com o número e o
//! sinal −/+, vão de 40 px no lado a lado, células vazias hachuradas, realce por palavra `word-alt`). A geometria é
//! calculada, não medida: cada fileira tem a altura das suas linhas quebradas, e só as fileiras visíveis são moldadas.
pub mod modelo;
pub mod palavras;

use crate::realce;
use gpui_kit::base::ScrollbarHandle;
use gpui_kit::{
    fill, font, point, px, size, App, Bounds, ClipboardItem, ContentMask, CursorStyle, DispatchPhase, Element, ElementId, EntityId,
    Font, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, ScrollEvent,
    ShapedLine, SharedString, Size, Style, TextAlign, TextRun, Window,
};
use crate::comparar::{self, Intervalo, Linha, Tipo};
use modelo::{Celula, Modelo};
use orquestrador_editor::realce::Trechos;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// Medidas do código no tema (as do `unsafeCSS` do app, na largura que o Chromium desenha).
pub const LINHA: f32 = orquestrador_ui::tema::LINHA_CODIGO;
pub const TAMANHO: f32 = orquestrador_ui::tema::TAMANHO_CODIGO;
pub const FONTE: &str = orquestrador_ui::tema::FONTE_CODIGO;
/// Vão entre as colunas do lado a lado.
pub const VAO: f32 = 40.;
/// `padding-block` da `pre` no lado a lado com quebra.
pub const MARGEM_LADO: f32 = 8.;
/// Régua de marcas, na borda direita do comparador.
pub const LARGURA_REGUA: f32 = 10.;
/// O que a barra de rolagem deixa livre à direita: a régua e o contorno de 1 px da marca atual, que sai para fora dela.
pub const COLUNA_REGUA: f32 = LARGURA_REGUA + 1.;
/// Divisor: cada lado com pelo menos 15%.
pub const MIN_PCT: f32 = 15.;
pub const MAX_PCT: f32 = 85.;
/// `text-wrap: pretty`: linhas finais refeitas e a fração da largura abaixo da qual a última linha é curta.
const MAX_LINHAS_PRETTY: usize = 4;
const ULTIMA_LINHA_MINIMA: f32 = 0.25;
/// Menor medida do layout do Chromium (`LayoutUnit`).
const UNIDADE: f32 = 1. / 64.;
/// Pixels por linha de roda do mouse (o Chromium rola 100 px por entalhe de 3 linhas).
const PIXELS_POR_LINHA: f32 = 100. / 3.;
/// A borda à direita da calha e a margem do sinal −/+.
const BORDA_CALHA: f32 = 2.;
const MARGEM_SINAL: f32 = 4.;

pub fn limitar_pct(p: f32) -> f32 {
    p.clamp(MIN_PCT, MAX_PCT)
}

/// Cores do `unsafeCSS` do app e as que o pacote calcula para o tema escuro.
pub mod cores {
    use gpui_kit::{rgb, rgba, Hsla};
    /// As do editor: o comparador usa as mesmas.
    pub use orquestrador_editor::documento::cor::{fundo, numero, selecao};
    pub use orquestrador_editor::realce::cor_texto as texto;
    /// `#ff000033` e `#9bb95533` sobre o fundo.
    pub fn linha_removida() -> Hsla {
        rgb(0x4c1919).into()
    }
    pub fn linha_incluida() -> Hsla {
        rgb(0x383e2a).into()
    }
    /// Segunda camada do trecho alterado: `#ff000033` e `#9ccc2c33`.
    pub fn enfase_removida() -> Hsla {
        rgba(0xff000033).into()
    }
    pub fn enfase_incluida() -> Hsla {
        rgba(0x9ccc2c33).into()
    }
    /// Calha das linhas mudadas: o fundo misturado com a cor base e o número nela.
    pub fn calha_removida() -> Hsla {
        rgb(0x322422).into()
    }
    pub fn calha_incluida() -> Hsla {
        rgb(0x232c24).into()
    }
    pub fn numero_removido() -> Hsla {
        rgb(0xff2e3f).into()
    }
    pub fn numero_incluido() -> Hsla {
        rgb(0x0dbe4e).into()
    }
    pub fn borda() -> Hsla {
        rgb(0x3c3c3c).into()
    }
    pub fn hachura() -> Hsla {
        rgba(0xcccccc33).into()
    }
    pub fn atual() -> Hsla {
        rgb(0x007fd4).into()
    }
}

/// Faixas coloridas de cada linha do patch, já no texto exibido (com as tabulações expandidas).
pub type Realce = Vec<Trechos>;

/// Texto exibido de uma linha: tabulação com `tab-size: 2`, e o mapa de bytes do original para o exibido.
#[derive(Clone, Debug, Default)]
struct Exibido {
    texto: String,
    /// `None` quando igual ao original.
    mapa: Option<Vec<usize>>,
}

impl Exibido {
    fn de(original: &str) -> Exibido {
        if !original.contains('\t') {
            return Exibido { texto: original.to_string(), mapa: None };
        }
        let mut texto = String::with_capacity(original.len() + 8);
        let mut mapa = Vec::with_capacity(original.len() + 1);
        let mut coluna = 0;
        for c in original.chars() {
            for _ in 0..c.len_utf8() {
                mapa.push(texto.len());
            }
            if c == '\t' {
                let n = 2 - coluna % 2;
                texto.extend(std::iter::repeat_n(' ', n));
                coluna += n;
            } else {
                texto.push(c);
                coluna += 1;
            }
        }
        mapa.push(texto.len());
        Exibido { texto, mapa: Some(mapa) }
    }

    fn para_exibido(&self, i: usize) -> usize {
        self.mapa.as_ref().map_or(i, |m| m[i.min(m.len() - 1)])
    }

    /// Uma faixa do original no texto exibido.
    fn faixa(&self, r: &Range<usize>) -> Range<usize> {
        self.para_exibido(r.start)..self.para_exibido(r.end)
    }

    /// Byte do original de uma posição exibida (dentro de uma tabulação, o início dela).
    fn para_original(&self, d: usize) -> usize {
        match &self.mapa {
            None => d,
            Some(m) => m.partition_point(|&x| x <= d).saturating_sub(1),
        }
    }
}

/// `totalLines` do `DiffHunksRenderer`: o fim do último bloco em cada lado e as linhas de cada lado no patch.
fn total_linhas(patch: &str, modelo: &Modelo) -> usize {
    let fim = patch.rsplit('\n').find_map(comparar::cabecalho).map_or(0, |b| (b.novo + b.novo_n).max(b.antigo + b.antigo_n));
    let novas = modelo.linhas.iter().filter(|l| l.tipo != Tipo::Removida).count();
    let antigas = modelo.linhas.iter().filter(|l| l.tipo != Tipo::Incluida).count();
    fim.max(novas).max(antigas)
}

/// Quebra de linha do Chromium com `white-space: pre-wrap`, `word-break: break-word` e o `text-wrap: pretty` que o
/// tema do Lobe UI põe no `html` (herdado pelo diff): quebra depois de espaços e de hífen antes de letra; os espaços no
/// fim da linha ficam pendurados; a palavra que não cabe sozinha quebra no último caractere que cabe. Devolve o início
/// (byte) de cada linha depois da primeira.
fn quebrar_linha(texto: &str, util: f32, largura: &mut dyn FnMut(char) -> f32) -> Vec<usize> {
    let cs: Vec<(usize, char)> = texto.char_indices().collect();
    let seg = segmentos(&cs, largura);
    let Gulosa { mut quebras, linhas, forcada } = quebra_gulosa(&cs, &seg, util, largura);
    // `text-wrap: pretty` (o `ScoreLineBreaker` do Chromium): sem palavra cortada e com a última linha curta, as
    // últimas 4 linhas são refeitas.
    if forcada || linhas.len() < 2 || largura_da_linha(&seg[linhas[linhas.len() - 1]..]) >= util * ULTIMA_LINHA_MINIMA {
        return quebras;
    }
    let base = linhas[linhas.len().saturating_sub(MAX_LINHAS_PRETTY)];
    let Some(inicios) = menor_custo(&seg, base, util) else { return quebras };
    let byte = |s: usize| cs[seg[s].ini].0;
    let corte = byte(base);
    quebras.retain(|&q| q <= corte);
    quebras.extend(inicios.into_iter().map(byte));
    quebras
}

/// O que não se separa: uma palavra e os espaços depois dela.
struct Segmento {
    /// Início e fim da palavra, por índice nos caracteres do texto.
    ini: usize,
    fim: usize,
    palavra: f32,
    espacos: f32,
}

fn segmentos(cs: &[(usize, char)], largura: &mut dyn FnMut(char) -> f32) -> Vec<Segmento> {
    let mut seg = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let ini = i;
        while i < cs.len() && cs[i].1 != ' ' {
            let hifen = cs[i].1 == '-' && i > ini && cs.get(i + 1).is_some_and(|c| c.1.is_alphabetic());
            i += 1;
            if hifen {
                break;
            }
        }
        let fim = i;
        while i < cs.len() && cs[i].1 == ' ' {
            i += 1;
        }
        let palavra = cs[ini..fim].iter().map(|c| largura(c.1)).sum();
        let espacos = cs[fim..i].iter().map(|c| largura(c.1)).sum();
        seg.push(Segmento { ini, fim, palavra, espacos });
    }
    seg
}

/// A largura de uma linha com os segmentos `seg`: os espaços do fim não contam.
fn largura_da_linha(seg: &[Segmento]) -> f32 {
    seg.iter().map(|s| s.palavra + s.espacos).sum::<f32>() - seg[seg.len() - 1].espacos
}

/// Cada linha com o que couber.
struct Gulosa {
    /// Início (byte) de cada linha depois da primeira.
    quebras: Vec<usize>,
    /// O segmento que abre cada linha, sem contar as quebras dentro de palavra.
    linhas: Vec<usize>,
    /// Alguma palavra foi cortada.
    forcada: bool,
}

fn quebra_gulosa(cs: &[(usize, char)], seg: &[Segmento], util: f32, largura: &mut dyn FnMut(char) -> f32) -> Gulosa {
    let mut g = Gulosa { quebras: Vec::new(), linhas: vec![0], forcada: false };
    let mut w = 0.;
    for (n, s) in seg.iter().enumerate() {
        if w > 0. && w + s.palavra > util {
            g.quebras.push(cs[s.ini].0);
            g.linhas.push(n);
            w = 0.;
        }
        if w == 0. && s.palavra > util {
            // `break-word`: a palavra é cortada onde a linha enche (ao menos um caractere por linha).
            g.forcada = true;
            for &(b, ch) in &cs[s.ini..s.fim] {
                let c = largura(ch);
                if w > 0. && w + c > util {
                    g.quebras.push(b);
                    w = 0.;
                }
                w += c;
            }
        } else {
            w += s.palavra;
        }
        w += s.espacos;
    }
    g
}

/// As linhas do segmento `base` ao fim com o menor custo (folga² de cada linha; a última só conta se ficar curta): o
/// segmento que abre cada uma depois da primeira. `None` se nenhuma distribuição cabe.
fn menor_custo(seg: &[Segmento], base: usize, util: f32) -> Option<Vec<usize>> {
    let n = seg.len();
    // custo[j]: menor custo das linhas de `base` até o segmento `j` (exclusivo), começando linha em `j`.
    let mut custo = vec![f32::INFINITY; n + 1];
    let mut de = vec![usize::MAX; n + 1];
    custo[base] = 0.;
    for b in base + 1..=n {
        for a in base..b {
            let lw = largura_da_linha(&seg[a..b]);
            if !custo[a].is_finite() || lw > util {
                continue;
            }
            let folga = util - lw;
            let c = if b == n && lw >= util * ULTIMA_LINHA_MINIMA { 0. } else { folga * folga };
            if custo[a] + c < custo[b] {
                custo[b] = custo[a] + c;
                de[b] = a;
            }
        }
    }
    if !custo[n].is_finite() {
        return None;
    }
    let mut inicios: Vec<usize> = std::iter::successors(Some(de[n]), |&b| (b != base).then(|| de[b])).filter(|&a| a != base).collect();
    inicios.reverse();
    Some(inicios)
}

/// Uma unidade de navegação: as fileiras (inclusive) que ela ocupa em cada modo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaixaUnidade {
    pub lado: Option<(usize, usize)>,
    pub unificado: Option<(usize, usize)>,
}

/// Colunas da grade (x em relação ao palco).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Colunas {
    pub num_a: (f32, f32),
    pub txt_a: (f32, f32),
    pub num_b: (f32, f32),
    pub txt_b: (f32, f32),
    /// Centro do vão (o `--compare-center-x`).
    pub centro: f32,
}

impl Colunas {
    /// A coluna de texto que contém o `x` do palco: `true` na modificada, que só existe no lado a lado.
    fn texto_em(&self, lado: bool, x: f32) -> Option<bool> {
        let dentro = |(ini, fim): (f32, f32)| x >= ini && x < fim;
        if lado && dentro(self.txt_b) { Some(true) } else { dentro(self.txt_a).then_some(false) }
    }
}

/// Geometria de um modo numa largura: colunas e o topo de cada fileira no palco.
#[derive(Clone, Debug, Default)]
pub struct Geometria {
    pub lado: bool,
    pub largura: f32,
    pub pct: f32,
    pub colunas: Colunas,
    /// As medidas da fonte com que a grade foi calculada.
    medidas: Medidas,
    /// Topo de cada fileira e, no fim, a base da última.
    pub topos: Vec<f32>,
    /// Início das linhas quebradas de cada célula (bytes do texto exibido), sem o 0.
    quebras: Vec<[Vec<usize>; 2]>,
    /// Altura do conteúdo (com as margens).
    pub altura: f32,
}

impl Geometria {
    /// Fileira no y do palco.
    pub fn fileira_em(&self, y: f32) -> Option<usize> {
        let n = self.topos.len().saturating_sub(1);
        if n == 0 || y < self.topos[0] || y >= self.topos[n] {
            return None;
        }
        Some(self.topos.partition_point(|&t| t <= y).saturating_sub(1).min(n - 1))
    }
}

/// Medidas da fonte que a grade usa.
#[derive(Clone, Copy, Debug, Default)]
struct Medidas {
    ch: f32,
    sinal: f32,
}

/// `padding-right` da calha: 4 px no lado a lado, 1ch no unificado.
fn pad_d(lado: bool, m: Medidas) -> f32 {
    if lado { 4. } else { m.ch }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ponto {
    pub fileira: usize,
    pub byte: usize,
}

/// Seleção de texto num lado (`b` é a coluna modificada; no unificado, sempre `false`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selecao {
    pub b: bool,
    pub ancora: Ponto,
    pub foco: Ponto,
}

impl Selecao {
    pub fn ordenada(&self) -> (Ponto, Ponto) {
        if self.ancora <= self.foco { (self.ancora, self.foco) } else { (self.foco, self.ancora) }
    }
}

enum Arraste {
    Texto { inicio: Point<Pixels>, moveu: bool },
    Divisor { x: f32, pct: f32, largura: f32 },
}

/// Estado do comparador, guardado pela vista entre os quadros.
pub struct Comparador {
    pub modelo: Arc<Modelo>,
    exibidos: Vec<Exibido>,
    pub unidades: Vec<FaixaUnidade>,
    pub lado: bool,
    pub pct: f32,
    pub rolagem: f32,
    pub atual: Option<usize>,
    /// Rolar até a unidade atual assim que houver geometria.
    pub pular: bool,
    /// O realce dos lados antigo e novo.
    realce: Option<(Realce, Realce)>,
    pub geo: Option<Rc<Geometria>>,
    larguras: Option<Rc<[f32]>>,
    medidas: Option<Medidas>,
    pub caixa: Bounds<Pixels>,
    /// Largura mínima do número em dígitos: os do total de linhas (`--diffs-min-number-column-width-default`).
    digitos_min: usize,
    pub selecao: Option<Selecao>,
    arraste: Option<Arraste>,
}

impl Comparador {
    /// O comparador de um patch; `blocos` são os do Git (-U3), que definem as unidades (ver `comparar::ler`).
    pub fn new(patch: &str, blocos: Option<&[Intervalo]>) -> Comparador {
        let modelo = modelo::montar(comparar::ler(patch, blocos));
        let exibidos = modelo.linhas.iter().map(|l| Exibido::de(&l.texto)).collect();
        let mut faixas = vec![FaixaUnidade { lado: None, unificado: None }; modelo.unidades.len()];
        for (i, l) in modelo.linhas.iter().enumerate() {
            let Some(u) = l.unidade else { continue };
            let Some(f) = faixas.get_mut(u) else { continue };
            let (l, un) = (modelo.fileira_lado[i], modelo.fileira_unificado[i]);
            f.lado = Some(f.lado.map_or((l, l), |(a, b)| (a.min(l), b.max(l))));
            f.unificado = Some(f.unificado.map_or((un, un), |(a, b)| (a.min(un), b.max(un))));
        }
        let lado = !modelo.arquivo_novo;
        let digitos_min = total_linhas(patch, &modelo).to_string().len();
        Comparador {
            modelo: Arc::new(modelo),
            exibidos,
            unidades: faixas,
            lado,
            pct: 50.,
            rolagem: 0.,
            atual: None,
            pular: true,
            realce: None,
            geo: None,
            larguras: None,
            medidas: None,
            caixa: Bounds::default(),
            digitos_min,
            selecao: None,
            arraste: None,
        }
    }

    /// Os dois textos completos (original e modificado) que o realce lê.
    fn textos(linhas: &[Linha]) -> (String, String) {
        let (mut a, mut b) = (String::new(), String::new());
        for l in linhas {
            if l.tipo != Tipo::Incluida {
                a.push_str(&l.texto);
                a.push('\n');
            }
            if l.tipo != Tipo::Removida {
                b.push_str(&l.texto);
                b.push('\n');
            }
        }
        (a, b)
    }

    /// Realce de sintaxe dos dois lados (`realce::realcar` sobre `textos`), por linha, um lado em cada thread. Bloqueia:
    /// roda em segundo plano.
    pub fn realcar(caminho: &str, linhas: &[Linha]) -> (Realce, Realce) {
        let (antigo, novo) = Self::textos(linhas);
        // `fora` é o tipo de linha que o texto do lado não tem.
        let por_linha = |texto: &str, fora: Tipo| -> Realce {
            let faixas = realce::realcar(caminho, texto);
            let mut v: Realce = vec![Vec::new(); linhas.len()];
            let mut base = 0;
            for (i, l) in linhas.iter().enumerate() {
                if l.tipo == fora {
                    continue;
                }
                let fim = base + l.texto.len();
                let k = faixas.partition_point(|(r, _)| r.end <= base);
                v[i] = faixas[k..]
                    .iter()
                    .take_while(|(r, _)| r.start < fim)
                    .map(|(r, s)| (r.start.max(base) - base..r.end.min(fim) - base, *s))
                    .collect();
                base = fim + 1;
            }
            v
        };
        std::thread::scope(|s| {
            let do_antigo = s.spawn(|| por_linha(&antigo, Tipo::Incluida));
            let do_novo = por_linha(&novo, Tipo::Removida);
            (do_antigo.join().unwrap_or_else(|p| std::panic::resume_unwind(p)), do_novo)
        })
    }

    pub fn definir_realce(&mut self, antigo: Realce, novo: Realce) {
        let mapear = |r: Realce| -> Realce {
            r.into_iter().zip(&self.exibidos).map(|(v, e)| v.into_iter().map(|(f, s)| (e.faixa(&f), s)).collect()).collect()
        };
        self.realce = Some((mapear(antigo), mapear(novo)));
    }

    pub fn definir_lado(&mut self, lado: bool) {
        let lado = lado && !self.modelo.arquivo_novo;
        if self.lado != lado {
            self.lado = lado;
            self.selecao = None;
            self.pular = true;
        }
    }

    /// Refeito na releitura, mantém a vista do comparador anterior: proporção, rolagem, unidade, caixa e modo. A rolagem
    /// só muda se a unidade mudar.
    pub fn herdar_vista(&mut self, anterior: &Comparador) {
        self.pct = anterior.pct;
        self.rolagem = anterior.rolagem;
        self.atual = anterior.atual;
        self.caixa = anterior.caixa;
        self.definir_lado(anterior.lado);
        self.pular = false;
    }

    pub fn escolher(&mut self, unidade: Option<usize>) {
        self.atual = unidade;
        self.pular = true;
    }

    /// A geometria do modo atual (`None` antes do primeiro desenho e logo depois de trocar de modo).
    pub fn geo_atual(&self) -> Option<&Rc<Geometria>> {
        self.geo.as_ref().filter(|g| g.lado == self.lado)
    }

    /// Faixa (topo, base) da unidade no palco, no modo atual.
    pub fn faixa(&self, u: usize) -> Option<(f32, f32)> {
        let g = self.geo_atual()?;
        let f = self.unidades.get(u)?;
        let (a, b) = if self.lado { f.lado? } else { f.unificado? };
        Some((g.topos[a], g.topos[b + 1]))
    }

    /// Altura do palco: o conteúdo, ou a área visível se ela for maior (`min-height: 100%`).
    pub fn altura_palco(&self) -> f32 {
        let vis = f32::from(self.caixa.size.height);
        self.geo.as_ref().map_or(vis, |g| g.altura.max(vis))
    }

    pub fn max_rolagem(&self) -> f32 {
        (self.altura_palco() - f32::from(self.caixa.size.height)).max(0.)
    }

    pub fn rolar_para(&mut self, y: f32) {
        self.rolagem = y.clamp(0., self.max_rolagem());
    }

    /// Texto selecionado, com as quebras de linha (o original, com as tabulações).
    pub fn texto_selecionado(&self) -> Option<String> {
        let s = self.selecao?;
        let (a, b) = s.ordenada();
        if a == b {
            return None;
        }
        let fileiras = self.modelo.fileiras(self.lado);
        let mut partes = Vec::new();
        for (f, fila) in fileiras.iter().enumerate().take(b.fileira + 1).skip(a.fileira) {
            let Celula::Linha(i) = fila.celula(s.b) else { continue };
            let e = &self.exibidos[i];
            let ini = if f == a.fileira { a.byte } else { 0 };
            let fim = if f == b.fileira { b.byte } else { e.texto.len() };
            let original = &self.modelo.linhas[i].texto;
            let (x, y) = (e.para_original(ini).min(original.len()), e.para_original(fim).min(original.len()));
            partes.push(original[x..y.max(x)].to_string());
        }
        Some(partes.join("\n"))
    }

    pub fn copiar(&self, cx: &mut App) {
        if let Some(t) = self.texto_selecionado() {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
    }

    fn medidas(&mut self, window: &mut Window) -> Medidas {
        if let Some(m) = self.medidas {
            return m;
        }
        let ts = window.text_system().clone();
        let f = fonte();
        let id = ts.resolve_font(&f);
        let tam = px(TAMANHO);
        // O `ch` do CSS é o avanço do "0" (o `ch_width` do GPUI mede outro glyph e dá 7,2 px contra 8,5 no Consolas).
        let ch = ts.advance(id, tam, '0').map(|s| f32::from(s.width)).unwrap_or(TAMANHO * 0.55);
        // O sinal (U+2212 pode vir de outra fonte) é medido moldado, como o navegador o desenha.
        let largura = |s: &str| {
            f32::from(ts.shape_line(SharedString::from(s.to_string()), tam, &[corrida(s.len(), &f, cores::numero())], None).width)
        };
        let m = Medidas {
            ch,
            sinal: largura("−").max(largura("+")),
        };
        self.medidas = Some(m);
        m
    }

    /// Largura de cada linha (sem quebra), uma vez por texto: com ela, só as linhas maiores que a coluna passam pelo
    /// quebrador.
    fn larguras(&mut self, avanco: &mut dyn FnMut(char) -> f32) -> Rc<[f32]> {
        self.larguras.get_or_insert_with(|| self.exibidos.iter().map(|e| e.texto.chars().map(&mut *avanco).sum()).collect()).clone()
    }

    /// Calha de uma coluna: `padding-left: 2ch`, número com no mínimo os dígitos do total de linhas, o sinal −/+ com 4 px de margem nas linhas
    /// mudadas, `padding-right` (4 px no lado a lado, 1ch no unificado) e a borda de 2 px. No lado a lado, a do lado novo
    /// tem 1 px a mais: medido na referência, os números do lado novo ficam ~0,5 px à direita e as quebras do lado novo
    /// só batem com a coluna de texto 1 px mais estreita.
    fn largura_calha(&self, m: Medidas, b: bool) -> f32 {
        let fileiras = self.modelo.fileiras(self.lado);
        let pad_d = pad_d(self.lado, m);
        let mut maior: f32 = 0.;
        for f in fileiras {
            let c = f.celula(b);
            let w = match c {
                Celula::Linha(i) => {
                    let n = self.modelo.numero(c, b, self.lado).unwrap_or(0);
                    let digitos = n.max(1).ilog10() as f32 + 1.;
                    let mudada = self.modelo.linhas[i].tipo != Tipo::Contexto;
                    2. * m.ch + digitos.max(self.digitos_min as f32) * m.ch + if mudada { MARGEM_SINAL + m.sinal } else { 0. } + pad_d
                }
                // `[data-gutter-buffer]`: 2ch, o mínimo do número e 1ch.
                Celula::SemQuebra(_) | Celula::Vazia => (3 + self.digitos_min) as f32 * m.ch,
                Celula::Nada => 0.,
            };
            maior = maior.max(w);
        }
        maior + BORDA_CALHA + if self.lado && b { 1. } else { 0. }
    }

    fn geometria(&mut self, window: &mut Window) -> Rc<Geometria> {
        let largura = f32::from(self.caixa.size.width);
        if let Some(g) = &self.geo {
            if g.lado == self.lado && g.largura == largura && (!self.lado || g.pct == self.pct) {
                return g.clone();
            }
        }
        let m = self.medidas(window);
        let mut avanco = avancos(window);
        let larguras = self.larguras(&mut avanco);
        let mut quebrar = |texto: &str, util: f32| quebrar_linha(texto, util, &mut avanco);
        self.calcular(largura, m, &larguras, &mut quebrar)
    }

    /// A geometria numa largura do palco. `larguras` é a largura sem quebra de cada linha; `quebrar(texto, util)` dá os
    /// inícios das linhas quebradas.
    fn calcular(&mut self, largura: f32, m: Medidas, larguras: &[f32], quebrar: &mut dyn FnMut(&str, f32) -> Vec<usize>) -> Rc<Geometria> {
        self.medidas = Some(m);
        let mut colunas = Colunas::default();
        if self.lado {
            let (na, nb) = (self.largura_calha(m, false), self.largura_calha(m, true));
            let resto = (largura - na - nb - VAO).max(0.);
            let la = resto * self.pct / 100.;
            colunas.num_a = (0., na);
            colunas.txt_a = (na, na + la);
            colunas.num_b = (na + la + VAO, na + la + VAO + nb);
            colunas.txt_b = (colunas.num_b.1, largura.max(colunas.num_b.1));
            colunas.centro = colunas.txt_a.1 + VAO / 2.;
        } else {
            let n = self.largura_calha(m, false);
            colunas.num_a = (0., n);
            colunas.txt_a = (n, largura.max(n));
            colunas.centro = largura / 2.;
        }
        // Largura útil do texto: `padding-inline: 1ch` e, à esquerda do lado a lado, a borda de 1 px. O Chromium mede em
        // unidades de 1/64 px: um texto exatamente da largura útil já não cabe.
        let util_a = (colunas.txt_a.1 - colunas.txt_a.0 - 2. * m.ch - if self.lado { 1. } else { 0. } - UNIDADE).max(m.ch);
        let util_b = (colunas.txt_b.1 - colunas.txt_b.0 - 2. * m.ch - UNIDADE).max(m.ch);
        let fileiras = self.modelo.fileiras(self.lado);
        let mut quebras = Vec::with_capacity(fileiras.len());
        let mut topos = Vec::with_capacity(fileiras.len() + 1);
        let margem = if self.lado { MARGEM_LADO } else { 0. };
        let mut y = margem;
        for f in fileiras {
            let mut q: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
            let mut linhas = 1;
            for (k, c) in [f.a, f.b].into_iter().enumerate() {
                let util = if k == 0 { util_a } else { util_b };
                let (texto, w) = match c {
                    Celula::Linha(i) => (self.exibidos[i].texto.as_str(), larguras[i]),
                    Celula::SemQuebra(_) => (SEM_QUEBRA, SEM_QUEBRA.len() as f32 * m.ch),
                    _ => continue,
                };
                if w > util {
                    q[k] = quebrar(texto, util);
                }
                linhas = linhas.max(q[k].len() + 1);
            }
            topos.push(y);
            y += linhas as f32 * LINHA;
            quebras.push(q);
        }
        topos.push(y);
        let anterior = self.geo.take();
        let g = Rc::new(Geometria { lado: self.lado, largura, pct: self.pct, colunas, medidas: m, topos, quebras, altura: y + margem });
        // Âncora de rolagem: a fileira do topo continua no topo quando as quebras mudam a altura das fileiras.
        if let Some(a) = anterior.filter(|a| a.lado == g.lado && a.topos.len() == g.topos.len()) {
            if let Some(r) = a.fileira_em(self.rolagem) {
                let dentro = self.rolagem - a.topos[r];
                self.rolagem = g.topos[r] + dentro.min(g.topos[r + 1] - g.topos[r]);
            }
        }
        self.geo = Some(g.clone());
        self.rolar_para(self.rolagem);
        g
    }

    /// Aplica o pedido de rolagem da navegação: a primeira linha da unidade atual a um terço da altura visível.
    pub fn aplicar_pulo(&mut self) {
        if !self.pular || self.geo_atual().is_none() {
            return;
        }
        if let Some((topo, _)) = self.atual.and_then(|u| self.faixa(u)) {
            let alvo = (topo - f32::from(self.caixa.size.height) / 3.).max(0.);
            self.rolar_para(alvo);
        }
        self.pular = false;
    }

    /// Fileira e byte sob um ponto do palco, numa coluna.
    fn ponto_em(&self, g: &Geometria, b: bool, x: f32, y: f32, window: &mut Window) -> Ponto {
        let n = g.topos.len() - 1;
        if n == 0 || y < g.topos[0] {
            return Ponto { fileira: 0, byte: 0 };
        }
        let Some(f) = g.fileira_em(y) else {
            let fim = self.texto_celula(n - 1, b).map_or(0, |t| t.len());
            return Ponto { fileira: n - 1, byte: fim };
        };
        let Some(texto) = self.texto_celula(f, b) else { return Ponto { fileira: f, byte: 0 } };
        let q = &g.quebras[f][b as usize];
        let seg = (((y - g.topos[f]) / LINHA) as usize).min(q.len());
        let ini = if seg == 0 { 0 } else { q[seg - 1] };
        let fim = q.get(seg).copied().unwrap_or(texto.len());
        let ch = g.medidas.ch;
        let col = if b { g.colunas.txt_b.0 } else { g.colunas.txt_a.0 };
        let linha = window.text_system().shape_line(
            SharedString::from(texto[ini..fim].to_string()),
            px(TAMANHO),
            &[corrida(fim - ini, &fonte(), cores::texto())],
            None,
        );
        let i = linha.closest_index_for_x(px(x - col - ch));
        Ponto { fileira: f, byte: ini + i }
    }

    fn texto_celula(&self, f: usize, b: bool) -> Option<&str> {
        match self.modelo.fileiras(self.lado).get(f)?.celula(b) {
            Celula::Linha(i) => Some(&self.exibidos[i].texto),
            _ => None,
        }
    }

    /// Unidade de uma linha de mudança na fileira e coluna (o `onLineClick`).
    pub fn unidade_em(&self, f: usize, b: bool) -> Option<usize> {
        match self.modelo.fileiras(self.lado).get(f)?.celula(b) {
            Celula::Linha(i) if self.modelo.linhas[i].tipo != Tipo::Contexto => self.modelo.linhas[i].unidade,
            _ => None,
        }
    }

    /// Começa a arrastar o divisor (o `pointerdown` do `.compare-sash`).
    pub fn iniciar_divisor(&mut self, x: f32) {
        let largura = self.geo.as_ref().map_or(1., |g| (g.colunas.txt_a.1 - g.colunas.txt_a.0) + (g.colunas.txt_b.1 - g.colunas.txt_b.0));
        self.arraste = Some(Arraste::Divisor { x, pct: self.pct, largura: largura.max(1.) });
    }

    pub fn arrastando_divisor(&self) -> bool {
        matches!(self.arraste, Some(Arraste::Divisor { .. }))
    }
}

/// A rolagem do comparador para a barra: o offset é o negativo de `rolagem`, o viewport é a caixa do último quadro sem a
/// coluna da régua (a barra fica logo à esquerda dela) e o conteúdo, a altura do palco. A própria barra redesenha a
/// vista depois de mudar o offset.
#[derive(Clone)]
pub struct RolagemComparador(pub Rc<RefCell<Comparador>>);

impl ScrollbarHandle for RolagemComparador {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        let mut caixa = self.0.borrow().caixa;
        caixa.size.width -= px(COLUNA_REGUA);
        caixa
    }

    fn offset(&self) -> Point<Pixels> {
        point(px(0.), px(-self.0.borrow().rolagem))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.0.borrow_mut().rolar_para(-f32::from(offset.y));
    }

    fn content_size(&self) -> Size<Pixels> {
        size(self.viewport_bounds().size.width, px(self.0.borrow().altura_palco()))
    }
}

pub const SEM_QUEBRA: &str = "No newline at end of file";

fn fonte() -> Font {
    font(FONTE)
}

fn corrida(len: usize, f: &Font, cor: Hsla) -> TextRun {
    TextRun { len, font: f.clone(), color: cor, background_color: None, underline: None, strikethrough: None }
}

/// O avanço de cada caractere na fonte do código, medido uma vez por caractere.
fn avancos(window: &Window) -> impl FnMut(char) -> f32 {
    let ts = window.text_system().clone();
    let id = ts.resolve_font(&fonte());
    let mut cache: std::collections::HashMap<char, f32> = std::collections::HashMap::new();
    move |c| *cache.entry(c).or_insert_with(|| ts.advance(id, px(TAMANHO), c).map_or(TAMANHO, |s| f32::from(s.width)))
}

/// Corridas de um pedaço `[ini, fim)` do texto com as faixas de realce.
fn corridas(ini: usize, fim: usize, faixas: Option<&Trechos>) -> Vec<TextRun> {
    let base = fonte();
    let mut v = Vec::new();
    let mut pos = ini;
    let por = |a: usize, b: usize, s: Option<&HighlightStyle>, v: &mut Vec<TextRun>| {
        if b <= a {
            return;
        }
        let mut f = base.clone();
        if let Some(s) = s {
            if let Some(w) = s.font_weight {
                f.weight = w;
            }
            if let Some(st) = s.font_style {
                f.style = st;
            }
        }
        let cor = s.and_then(|s| s.color).unwrap_or_else(cores::texto);
        v.push(corrida(b - a, &f, cor));
    };
    if let Some(faixas) = faixas {
        let k = faixas.partition_point(|(r, _)| r.end <= ini);
        for (r, s) in &faixas[k..] {
            if r.start >= fim {
                break;
            }
            let (a, b) = (r.start.max(pos), r.end.min(fim));
            if a > pos {
                por(pos, a, None, &mut v);
            }
            if b > a {
                por(a, b, Some(s), &mut v);
                pos = b;
            }
        }
    }
    por(pos, fim, None, &mut v);
    v
}

/// Elemento que desenha o comparador. Os eventos mexem no estado e avisam a vista (`vista`).
pub struct Corpo {
    estado: Rc<RefCell<Comparador>>,
    vista: EntityId,
    ao_escolher: AoEscolher,
    ao_focar: AoFocar,
}

type AoEscolher = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type AoFocar = Rc<dyn Fn(&mut Window, &mut App)>;

impl Corpo {
    pub fn new(
        estado: Rc<RefCell<Comparador>>,
        vista: EntityId,
        ao_escolher: impl Fn(usize, &mut Window, &mut App) + 'static,
        ao_focar: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Corpo {
        Corpo { estado, vista, ao_escolher: Rc::new(ao_escolher), ao_focar: Rc::new(ao_focar) }
    }
}

impl IntoElement for Corpo {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// O ponto do palco sob o ponteiro.
fn no_palco(pos: Point<Pixels>, bounds: Bounds<Pixels>, rolagem: f32) -> (f32, f32) {
    (f32::from(pos.x - bounds.origin.x), f32::from(pos.y - bounds.origin.y) + rolagem)
}

/// O que o `prepaint` deixa para o `paint`.
pub struct Preparo {
    hitbox: Hitbox,
    geo: Rc<Geometria>,
    visiveis: Range<usize>,
}

impl Element for Corpo {
    type RequestLayoutState = ();
    type PrepaintState = Preparo;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = gpui_kit::relative(1.).into();
        style.size.height = gpui_kit::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Preparo {
        let mut e = self.estado.borrow_mut();
        let mudou = e.caixa.size != bounds.size;
        e.caixa = bounds;
        let rolagem = e.rolagem;
        let g = e.geometria(window);
        e.aplicar_pulo();
        if mudou || e.rolagem != rolagem {
            // A vista posiciona a régua e as ações do vão pela geometria deste quadro.
            cx.notify(self.vista);
        }
        let topo = e.rolagem;
        let base = topo + f32::from(bounds.size.height);
        let ini = g.topos.partition_point(|&t| t <= topo).saturating_sub(1);
        let fim = g.topos.partition_point(|&t| t < base).min(g.topos.len().saturating_sub(1));
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        Preparo { hitbox, geo: g, visiveis: ini..fim.max(ini) }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        p: &mut Preparo,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, cores::fundo()));
            let e = self.estado.borrow();
            pintar(&e, &p.geo, p.visiveis.clone(), bounds, window, cx);
        });
        self.definir_cursor(p, bounds, window);
        self.ouvir_roda(p, window);
        self.ouvir_aperto(p, bounds, window);
        self.ouvir_movimento(p, bounds, window);
        self.ouvir_soltura(p, bounds, window);
    }
}

/// O cursor e os eventos do mouse.
impl Corpo {
    /// De redimensionar arrastando o divisor, de mão sobre as linhas (`[data-interactive-lines]`).
    fn definir_cursor(&self, p: &Preparo, bounds: Bounds<Pixels>, window: &mut Window) {
        let e = self.estado.borrow();
        if e.arrastando_divisor() {
            window.set_window_cursor_style(CursorStyle::ResizeLeftRight);
        } else if p.hitbox.is_hovered(window) {
            let (x, y) = no_palco(window.mouse_position(), bounds, e.rolagem);
            let sob = p.geo.fileira_em(y).zip(p.geo.colunas.texto_em(e.lado, x));
            if sob.is_some_and(|(f, b)| e.texto_celula(f, b).is_some()) {
                window.set_cursor_style(CursorStyle::PointingHand, &p.hitbox);
            }
        }
    }

    fn ouvir_roda(&self, p: &Preparo, window: &mut Window) {
        let (vista, estado, hitbox) = (self.vista, self.estado.clone(), p.hitbox.clone());
        window.on_mouse_event(move |ev: &ScrollEvent, fase, window, cx| {
            if fase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                return;
            }
            let d = ev.delta.pixel_delta(px(PIXELS_POR_LINHA));
            let mut e = estado.borrow_mut();
            let antes = e.rolagem;
            e.rolar_para(antes - f32::from(d.y));
            if e.rolagem != antes {
                cx.stop_propagation();
                cx.notify(vista);
                window.refresh();
            }
        });
    }

    fn ouvir_aperto(&self, p: &Preparo, bounds: Bounds<Pixels>, window: &mut Window) {
        let (estado, focar, hitbox, g) = (self.estado.clone(), self.ao_focar.clone(), p.hitbox.clone(), p.geo.clone());
        window.on_mouse_event(move |ev: &MouseDownEvent, fase, window, cx| {
            if fase != DispatchPhase::Bubble || ev.button != MouseButton::Left || !hitbox.is_hovered(window) {
                return;
            }
            focar(window, cx);
            estado.borrow_mut().comecar_selecao(ev, bounds, &g, window);
            window.refresh();
        });
    }

    fn ouvir_movimento(&self, p: &Preparo, bounds: Bounds<Pixels>, window: &mut Window) {
        let (vista, estado, g) = (self.vista, self.estado.clone(), p.geo.clone());
        window.on_mouse_event(move |ev: &MouseMoveEvent, fase, window, cx| {
            if fase == DispatchPhase::Bubble && estado.borrow_mut().arrastar(ev, bounds, &g, window) {
                cx.notify(vista);
                window.refresh();
            }
        });
    }

    fn ouvir_soltura(&self, p: &Preparo, bounds: Bounds<Pixels>, window: &mut Window) {
        let (vista, estado, escolher, g) = (self.vista, self.estado.clone(), self.ao_escolher.clone(), p.geo.clone());
        window.on_mouse_event(move |ev: &MouseUpEvent, fase, window, cx| {
            if fase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            let mut e = estado.borrow_mut();
            match e.arraste.take() {
                Some(Arraste::Divisor { .. }) => {
                    cx.notify(vista);
                    window.refresh();
                }
                Some(Arraste::Texto { moveu: false, .. }) => {
                    // Clique sem arrastar: limpa a seleção e escolhe a unidade da linha de mudança.
                    e.selecao = None;
                    let (x, y) = no_palco(ev.position, bounds, e.rolagem);
                    let u = g.fileira_em(y).zip(g.colunas.texto_em(e.lado, x)).and_then(|(f, b)| e.unidade_em(f, b));
                    drop(e);
                    if let Some(u) = u {
                        escolher(u, window, cx);
                    }
                    window.refresh();
                }
                _ => {}
            }
        });
    }
}

/// O mouse sobre o texto e o divisor. `bounds` é a área do comparador na janela.
impl Comparador {
    /// O botão apertou: a seleção começa ali; com Shift, vai até ali.
    fn comecar_selecao(&mut self, ev: &MouseDownEvent, bounds: Bounds<Pixels>, g: &Geometria, window: &mut Window) {
        let (x, y) = no_palco(ev.position, bounds, self.rolagem);
        let b = self.lado && x >= g.colunas.num_b.0;
        let ponto = self.ponto_em(g, b, x, y, window);
        // O duplo clique pega a palavra da fileira; o triplo, o texto todo.
        let pontas = match ev.click_count {
            2 => Some(palavra_em(self.texto_celula(ponto.fileira, b).unwrap_or(""), ponto.byte)),
            n if n >= 3 => Some(0..self.texto_celula(ponto.fileira, b).map_or(0, str::len)),
            _ => None,
        };
        let selecao = match (pontas, self.selecao) {
            (Some(r), _) => Selecao { b, ancora: Ponto { byte: r.start, ..ponto }, foco: Ponto { byte: r.end, ..ponto } },
            (None, Some(s)) if ev.modifiers.shift && s.b == b => Selecao { foco: ponto, ..s },
            _ => Selecao { b, ancora: ponto, foco: ponto },
        };
        self.selecao = Some(selecao);
        self.arraste = Some(Arraste::Texto { inicio: ev.position, moveu: ev.click_count > 1 });
    }

    /// O ponteiro andou: leva o divisor ou a seleção que está sendo arrastada. Devolve se é para redesenhar.
    fn arrastar(&mut self, ev: &MouseMoveEvent, bounds: Bounds<Pixels>, g: &Geometria, window: &mut Window) -> bool {
        match self.arraste {
            Some(Arraste::Divisor { x, pct, largura }) => {
                if ev.dragging() {
                    self.pct = limitar_pct(pct + (f32::from(ev.position.x) - x) / largura * 100.);
                } else {
                    self.arraste = None;
                }
                ev.dragging()
            }
            Some(Arraste::Texto { inicio, moveu }) if ev.dragging() => {
                let moveu = moveu || (ev.position - inicio).magnitude() > 3.0;
                self.arraste = Some(Arraste::Texto { inicio, moveu });
                self.estender_selecao(ev.position, bounds, g, window)
            }
            _ => false,
        }
    }

    /// Leva o fim da seleção até o ponteiro; devolve se há seleção.
    fn estender_selecao(&mut self, pos: Point<Pixels>, bounds: Bounds<Pixels>, g: &Geometria, window: &mut Window) -> bool {
        // Fora da área, rola na direção do ponteiro, como o navegador ao selecionar.
        let y_vis = f32::from(pos.y - bounds.origin.y);
        let alto = f32::from(bounds.size.height);
        if y_vis < 0. {
            self.rolar_para(self.rolagem + y_vis);
        } else if y_vis > alto {
            self.rolar_para(self.rolagem + (y_vis - alto));
        }
        let Some(s) = self.selecao else { return false };
        let x = f32::from(pos.x - bounds.origin.x);
        let c = g.colunas;
        // A seleção fica na coluna em que começou.
        let x = if s.b { x.max(c.txt_b.0) } else if self.lado { x.min(c.txt_a.1 - 1.) } else { x };
        let foco = self.ponto_em(g, s.b, x, y_vis + self.rolagem, window);
        self.selecao = Some(Selecao { foco, ..s });
        true
    }
}

/// Palavra sob o byte (duplo clique), pelas mesmas fichas do realce por palavra.
fn palavra_em(t: &str, byte: usize) -> Range<usize> {
    let mut pos = 0;
    for f in palavras::fichas(t) {
        let fim = pos + f.len();
        if byte < fim || fim == t.len() {
            return pos..fim;
        }
        pos = fim;
    }
    t.len()..t.len()
}

/// Lado (b), número (x, largura) e texto (x, largura) de uma coluna.
type Coluna = (bool, (f32, f32), (f32, f32));

fn pintar(e: &Comparador, g: &Geometria, visiveis: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let p = Pintor { e, g, bounds, ox: f32::from(bounds.origin.x), oy: f32::from(bounds.origin.y) - e.rolagem, fonte: fonte() };
    let c = g.colunas;
    let colunas: &[Coluna] =
        if e.lado { &[(false, c.num_a, c.txt_a), (true, c.num_b, c.txt_b)] } else { &[(false, c.num_a, c.txt_a)] };
    for r in visiveis {
        for coluna in colunas {
            p.celula(r, coluna, window, cx);
        }
    }
    // A borda direita do texto original (só onde há fileiras).
    if e.lado && !g.topos.is_empty() {
        let (y0, y1) = (g.topos[0], *g.topos.last().unwrap());
        window.paint_quad(fill(p.caixa((c.txt_a.1 - 1., c.txt_a.1), (y0, y1)), cores::borda()));
    }
    // A unidade atual: barra azul de 3 px à esquerda.
    if let Some(faixa) = e.atual.and_then(|u| e.faixa(u)) {
        window.paint_quad(fill(p.caixa((0., 3.), faixa), cores::atual()));
    }
}

/// O desenho das células. As posições são as do palco; (`ox`, `oy`) é a origem dele na janela, já com a rolagem.
struct Pintor<'a> {
    e: &'a Comparador,
    g: &'a Geometria,
    bounds: Bounds<Pixels>,
    ox: f32,
    oy: f32,
    fonte: Font,
}

impl Pintor<'_> {
    fn caixa(&self, (x0, x1): (f32, f32), (y0, y1): (f32, f32)) -> Bounds<Pixels> {
        Bounds::new(point(px(self.ox + x0), px(self.oy + y0)), size(px(x1 - x0), px(y1 - y0)))
    }

    /// `texto` numa cor só.
    fn moldar(&self, texto: impl Into<SharedString>, cor: Hsla, window: &Window) -> ShapedLine {
        let texto = texto.into();
        let corrida = corrida(texto.len(), &self.fonte, cor);
        window.text_system().shape_line(texto, px(TAMANHO), &[corrida], None)
    }

    fn escrever(&self, linha: &ShapedLine, x: f32, y: f32, window: &mut Window, cx: &mut App) {
        let _ = linha.paint(point(px(self.ox + x), px(self.oy + y)), px(LINHA), TextAlign::Left, None, window, cx);
    }

    /// A célula de uma coluna na fileira `r`: o fundo, o texto e a calha.
    fn celula(&self, r: usize, &(b, num, txt): &Coluna, window: &mut Window, cx: &mut App) {
        let altura = (self.g.topos[r], self.g.topos[r + 1]);
        let celula = self.e.modelo.fileiras(self.e.lado)[r].celula(b);
        // No lado a lado, o texto original para antes da borda.
        let txt = (txt.0, if self.e.lado && !b { txt.1 - 1. } else { txt.1 });
        // Fundo da calha e do texto, só nas linhas mudadas.
        let fundos = match self.e.modelo.tipo(celula) {
            Some(Tipo::Removida) => Some((cores::calha_removida(), cores::linha_removida())),
            Some(Tipo::Incluida) => Some((cores::calha_incluida(), cores::linha_incluida())),
            _ => None,
        };
        if let Some((fundo_calha, fundo_texto)) = fundos {
            window.paint_quad(fill(self.caixa((num.0, num.1 - BORDA_CALHA), altura), fundo_calha));
            window.paint_quad(fill(self.caixa(txt, altura), fundo_texto));
        }
        let x = txt.0 + self.g.medidas.ch;
        match celula {
            Celula::Linha(i) => self.linha(r, b, i, x, window, cx),
            Celula::SemQuebra(_) => {
                let mut cor = cores::texto();
                cor.a *= 0.6;
                let aviso = self.moldar(SEM_QUEBRA, cor, window);
                self.escrever(&aviso, x, altura.0, window, cx);
            }
            Celula::Vazia => hachurar(self.caixa(txt, altura), window),
            Celula::Nada => {}
        }
        self.calha(celula, b, num.1 - BORDA_CALHA, altura.0, window, cx);
    }

    /// O texto da linha `i` do patch a partir de `x`, com a seleção e o trecho alterado por baixo: só os pedaços à vista.
    fn linha(&self, r: usize, b: bool, i: usize, x: f32, window: &mut Window, cx: &mut App) {
        let (e, g) = (self.e, self.g);
        let texto = &e.exibidos[i].texto;
        let faixas = e.realce.as_ref().and_then(|(antigo, novo)| {
            let lado = if e.modelo.lado_novo(i, b, e.lado) { novo } else { antigo };
            lado.get(i)
        });
        let enfase: Vec<Range<usize>> = e.modelo.enfase[i].iter().map(|x| e.exibidos[i].faixa(x)).collect();
        let cor_enfase = if e.modelo.linhas[i].tipo == Tipo::Removida { cores::enfase_removida() } else { cores::enfase_incluida() };
        // O fundo do `<span>` no Chromium cobre a área de conteúdo do Consolas (winAscent + winDescent, 1,171 em): 18 px a
        // 15,5 px, como na referência; ascent + descent do DirectWrite dá só 10.
        let altura_caixa = (TAMANHO * 1.171).round().min(LINHA);
        let meio = (LINHA - altura_caixa) / 2.;
        let q = &g.quebras[r][b as usize];
        for s in 0..=q.len() {
            let ini = if s == 0 { 0 } else { q[s - 1] };
            let fim = q.get(s).copied().unwrap_or(texto.len());
            let y = g.topos[r] + s as f32 * LINHA;
            if self.oy + y > f32::from(self.bounds.bottom()) || self.oy + y + LINHA < f32::from(self.bounds.top()) {
                continue;
            }
            let pedaco = SharedString::from(texto[ini..fim].to_string());
            let linha = window.text_system().shape_line(pedaco, px(TAMANHO), &corridas(ini, fim, faixas), None);
            let xi = |i: usize| x + f32::from(linha.x_for_index(i.saturating_sub(ini).min(fim - ini)));
            // Seleção (a altura da linha inteira).
            if let Some((de, ate, continua)) = self.selecionado(r, b, ini..fim, s == q.len()) {
                let x1 = xi(ate) + if continua { g.medidas.ch / 2. } else { 0. };
                window.paint_quad(fill(self.caixa((xi(de), x1), (y, y + LINHA)), cores::selecao()));
            }
            // O trecho alterado: caixa arredondada na altura da fonte, repetida em cada pedaço quebrado.
            for faixa in &enfase {
                let (de, ate) = (faixa.start.max(ini), faixa.end.min(fim));
                if ate > de {
                    let caixa = self.caixa((xi(de), xi(ate)), (y + meio, y + meio + altura_caixa));
                    window.paint_quad(fill(caixa, cor_enfase).corner_radii(px(3.)));
                }
            }
            self.escrever(&linha, x, y, window, cx);
        }
    }

    /// O que está selecionado no `pedaco` (bytes) da fileira `r`: de onde, até onde, e se a seleção continua na fileira de
    /// baixo, o que só o `ultimo` pedaço mostra.
    fn selecionado(&self, r: usize, b: bool, pedaco: Range<usize>, ultimo: bool) -> Option<(usize, usize, bool)> {
        let (a, z) = self.e.selecao.filter(|s| s.b == b)?.ordenada();
        if r < a.fileira || r > z.fileira {
            return None;
        }
        let de = if r == a.fileira { a.byte.max(pedaco.start) } else { pedaco.start };
        let ate = if r == z.fileira { z.byte.min(pedaco.end) } else { pedaco.end };
        let continua = r < z.fileira && ultimo;
        (ate > de || (continua && de <= pedaco.end)).then_some((de, ate, continua))
    }

    /// Número e sinal, alinhados à `direita` da calha.
    fn calha(&self, celula: Celula, b: bool, direita: f32, y: f32, window: &mut Window, cx: &mut App) {
        let Some(n) = self.e.modelo.numero(celula, b, self.e.lado) else { return };
        let direita = direita - pad_d(self.e.lado, self.g.medidas);
        let (cor, sinal) = match self.e.modelo.tipo(celula) {
            Some(Tipo::Removida) => (cores::numero_removido(), Some("−")),
            Some(Tipo::Incluida) => (cores::numero_incluido(), Some("+")),
            _ => (cores::numero(), None),
        };
        let x_sinal = direita - self.g.medidas.sinal;
        let numero = self.moldar(n.to_string(), cor, window);
        let fim = if sinal.is_some() { x_sinal - MARGEM_SINAL } else { direita };
        self.escrever(&numero, fim - f32::from(numero.width), y, window, cx);
        if let Some(sinal) = sinal {
            let sinal = self.moldar(sinal, cores::numero(), window);
            self.escrever(&sinal, x_sinal, y, window, cx);
        }
    }
}

/// Espaço de alinhamento: listras diagonais de 2 px a cada 8 px (`linear-gradient(-45deg, #cccccc33 12.5%, ...)` em
/// ladrilhos de 8 px a partir de `background-position: 5px 0`).
fn hachurar(b: Bounds<Pixels>, window: &mut Window) {
    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let mut p = PathBuilder::fill();
    // Listra onde (x - 5 + y) mod 8 ∈ [6, 8): retas x + y = c com c ≡ 3 (mod 8), 2 px de largura em x.
    let mut c = 3. - 8. * ((h / 8.).ceil() + 1.);
    while c < w + h {
        let (a, z) = (c, c + 2.);
        p.move_to(point(px(x0 + a), px(y0)));
        p.line_to(point(px(x0 + z), px(y0)));
        p.line_to(point(px(x0 + z - h), px(y0 + h)));
        p.line_to(point(px(x0 + a - h), px(y0 + h)));
        p.close();
        c += 8.;
    }
    window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
        window.paint_quad(fill(b, cores::fundo()));
        if let Ok(path) = p.build() {
            window.paint_path(path, cores::hachura());
        }
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn tabulacao_com_tab_size_2() {
        let e = Exibido::de("\tx\ty");
        assert_eq!(e.texto, "  x y");
        assert_eq!(e.para_exibido(1), 2);
        assert_eq!(e.para_exibido(3), 4);
        assert_eq!(e.para_original(1), 0);
        assert_eq!(e.para_original(4), 3);
    }

    #[test]
    fn unidades_por_fileira() {
        let patch = "--- a/x\n+++ b/x\n@@ -1,6 +1,7 @@\n a\n-b\n+B\n+B2\n c\n d\n-e\n f\n";
        let cmp = Comparador::new(patch, None);
        assert_eq!(cmp.unidades[0], FaixaUnidade { lado: Some((1, 2)), unificado: Some((1, 3)) });
        assert_eq!(cmp.unidades[1], FaixaUnidade { lado: Some((5, 5)), unificado: Some((6, 6)) });
        assert_eq!(cmp.unidade_em(1, true), Some(0));
        assert_eq!(cmp.unidade_em(0, false), None);
    }

    #[test]
    fn troca_sem_quebra_e_uma_unidade() {
        let patch = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n";
        let mut cmp = Comparador::new(patch, None);
        assert_eq!(cmp.modelo.unidades, [comparar::Unidade { linha: 1, tipo: comparar::TipoUnidade::Troca }]);
        // No unificado, -a e +b ficam nas fileiras 0 e 2 (cada uma seguida do aviso); a unidade cobre as duas.
        assert_eq!(cmp.unidades, [FaixaUnidade { lado: Some((0, 0)), unificado: Some((0, 2)) }]);
        assert_eq!(cmp.unidade_em(0, true), Some(0));
        cmp.definir_lado(false);
        assert_eq!(cmp.unidade_em(2, false), Some(0));
    }

    /// Fonte monoespaçada de 8 px e quebra por contagem de caracteres.
    fn medir(c: &mut Comparador, largura: f32, alto: f32) -> Rc<Geometria> {
        let m = Medidas { ch: 8., sinal: 8. };
        let larguras: Vec<f32> = c.exibidos.iter().map(|e| e.texto.chars().count() as f32 * 8.).collect();
        c.caixa = Bounds::new(point(px(0.), px(0.)), size(px(largura), px(alto)));
        let mut quebrar = |t: &str, util: f32| quebrar_linha(t, util, &mut |_| 8.);
        c.calcular(largura, m, &larguras, &mut quebrar)
    }

    const LONGO: &str = "--- a/x
+++ b/x
@@ -1,5 +1,5 @@
 a
-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
+c
 d
 e
-f
";

    #[test]
    fn geometria_do_lado_a_lado() {
        let mut c = Comparador::new(LONGO, None);
        let g = medir(&mut c, 500., 300.);
        // Calha: 2ch + 1ch (6 linhas no total: um dígito) + 4 + sinal + 4 + borda 2 = 42 (43 no lado novo); o resto
        // dividido 50/50 depois do vão de 40.
        assert_eq!(g.colunas.num_a, (0., 42.));
        assert_eq!(g.colunas.txt_a, (42., 42. + 187.5));
        assert_eq!(g.colunas.num_b, (269.5, 312.5));
        assert_eq!(g.colunas.centro, 249.5);
        // Margem de 8 px; a linha de 50 caracteres quebra em 187,5 - 16 - 1 = 170,5 px úteis (21 caracteres): 3 linhas.
        assert_eq!(g.topos[0], 8.);
        assert_eq!(g.topos[1], 27.);
        assert_eq!(g.topos[2] - g.topos[1], 3. * LINHA, "a fileira tem a altura do lado mais alto");
        assert_eq!(g.altura, g.topos[g.topos.len() - 1] + 8.);
        // Divisor a 30%: o original encolhe e o vão acompanha.
        c.pct = 30.;
        let g = medir(&mut c, 500., 300.);
        assert!((g.colunas.txt_a.1 - (42. + 375. * 0.3)).abs() < 0.01);
        assert!((g.colunas.centro - (g.colunas.txt_a.1 + 20.)).abs() < 0.01);
    }

    #[test]
    fn numero_tem_os_digitos_do_total_de_linhas() {
        // Bloco até a linha 120: três dígitos de mínimo, mesmo nas linhas de um dígito.
        let mut c = Comparador::new("--- a/x
+++ b/x
@@ -118,2 +118,2 @@
 a
-b
+c
", None);
        let g = medir(&mut c, 500., 300.);
        assert_eq!(g.colunas.num_a, (0., 16. + 24. + 4. + 8. + 4. + 2.));
        // Arquivo de 9 linhas: o fim do bloco (1 + 9) já pede dois.
        let mut p = String::from("--- a/x
+++ b/x
@@ -1,9 +1,9 @@
-a
+b
");
        for _ in 0..8 {
            p.push_str(" x
");
        }
        let mut c = Comparador::new(&p, None);
        assert_eq!(medir(&mut c, 500., 300.).colunas.num_a.1, 16. + 16. + 4. + 8. + 4. + 2.);
    }

    #[test]
    fn geometria_do_unificado_sem_margem() {
        let mut c = Comparador::new(LONGO, None);
        c.definir_lado(false);
        let g = medir(&mut c, 500., 300.);
        // Calha do unificado: padding-right de 1ch.
        assert_eq!(g.colunas.num_a, (0., 16. + 8. + 4. + 8. + 8. + 2.));
        assert_eq!(g.topos[0], 0.);
        assert_eq!(g.topos.len(), 7);
        assert_eq!(g.altura, g.topos[6]);
    }

    #[test]
    fn navegacao_rola_ao_terco_e_ancora_a_rolagem() {
        let mut linhas = String::from("--- a/x
+++ b/x
@@ -1,60 +1,60 @@
");
        for i in 0..60 {
            if i == 40 {
                linhas.push_str("-velha
+nova
");
            } else {
                linhas.push_str(&format!(" linha {i}
"));
            }
        }
        let mut c = Comparador::new(&linhas, None);
        medir(&mut c, 500., 300.);
        c.escolher(Some(0));
        c.aplicar_pulo();
        let (topo, base) = c.faixa(0).unwrap();
        assert_eq!(topo, 8. + 40. * LINHA);
        assert_eq!(base - topo, LINHA);
        assert_eq!(c.rolagem, topo - 100.);
        assert!(!c.pular, "o pulo acontece uma vez");
        // Estreitar a coluna quebra linhas: a fileira do topo continua no topo.
        let antes = c.geo.as_ref().unwrap().fileira_em(c.rolagem).unwrap();
        medir(&mut c, 200., 300.);
        assert_eq!(c.geo.as_ref().unwrap().fileira_em(c.rolagem).unwrap(), antes);
        // Rolagem limitada à altura do palco.
        c.rolar_para(1e9);
        assert_eq!(c.rolagem, c.altura_palco() - 300.);
    }

    #[test]
    fn selecao_copia_o_original() {
        let mut c = Comparador::new("--- a/x
+++ b/x
@@ -1,2 +1,2 @@
-	a
+	b
 x
", None);
        medir(&mut c, 500., 300.);
        c.selecao = Some(Selecao { b: true, ancora: Ponto { fileira: 0, byte: 0 }, foco: Ponto { fileira: 1, byte: 1 } });
        assert_eq!(c.texto_selecionado().as_deref(), Some("	b
x"));
    }

    #[test]
    fn quebra_como_o_chromium() {
        let q = |t: &str, n: f32| quebrar_linha(t, n * 8., &mut |_| 8.);
        // O espaço na quebra fica pendurado na linha de cima.
        assert_eq!(q("itor:<project>`), validada ao ler;", 17.), vec![18]);
        // Sem quebra depois da barra; depois do hífen, sim.
        assert_eq!(q("'@lobehub/ui/base-ui';", 17.), vec![17]);
        assert_eq!(q("'@lobehub/ui/base-ui';", 18.), vec![18]);
        assert_eq!(q("a - b", 1.), vec![2, 4]);
        // Texto exatamente da largura cabe.
        assert_eq!(q("abcd", 4.), Vec::<usize>::new());
        assert_eq!(q("abcde", 2.), vec![2, 4]);
        // `text-wrap: pretty`: a última linha curta puxa a palavra de cima (casos das capturas, 49 colunas).
        let t = "// layout externo, salvo na recuperação), `onRestoreLayout` (chamado uma vez na montagem com o layout salvo), `onReveal` (revelar no Explorer),";
        let linhas = |t: &str, q: Vec<usize>| {
            let mut v = Vec::new();
            let mut a = 0;
            for b in q.into_iter().chain([t.len()]) {
                v.push(t[a..b].trim_end().to_string());
                a = b;
            }
            v
        };
        assert_eq!(linhas(t, q(t, 49.4)).last().unwrap(), "no Explorer),");
        let t = "import { MediaView, mediaOf } from './media-view';";
        assert_eq!(linhas(t, q(t, 49.4)), ["import { MediaView, mediaOf } from", "'./media-view';"]);
        // Com palavra cortada, fica a passada gulosa.
        let t = "// Recuperação: localStorage por projeto (`orquestrador.editor:<project>`), validada ao ler; nunca grava no disco.";
        assert_eq!(linhas(t, q(t, 17.9)).last().unwrap(), "disco.");
    }

    #[test]
    fn palavra_do_duplo_clique() {
        assert_eq!(palavra_em("import { useMemo }", 11), 9..16);
        assert_eq!(palavra_em("a  b", 1), 1..3);
    }
}
