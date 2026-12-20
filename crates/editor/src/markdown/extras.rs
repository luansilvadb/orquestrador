//! Construções além do básico do `TextView`: alertas do GitHub (`> [!NOTE]`...), o bloco de `<details>`, notas de
//! rodapé, frontmatter YAML, fórmulas (RaTeX, KaTeX em Rust puro), diagramas Mermaid (merman) e o HTML em linha que
//! [`navegacao::fonte_para_previa`] marca (`<kbd>`, `<sup>`, `<sub>`).
use super::blocos::{no_codigo, paleta, FONTE, LINHA};
#[cfg(test)]
use super::blocos::NOME_CODIGO;
use super::navegacao;
use gpui::{div, prelude::*, px, AnyElement, App, Div, FontWeight, Hsla, ScrollHandle, SharedString, Window};
use gpui_kit::component::text::{markdown_ast as md, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin};
use orquestrador_ui::barra;
use orquestrador_ui::tema;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};

pub const NOME_NOTA: &str = "orq-md-nota";
pub const NOME_PROPRIEDADES: &str = "orq-md-propriedades";
pub const NOME_FORMULA_BLOCO: &str = "orq-md-formula-bloco";
const NOME_REF_NOTA: &str = "orq-md-nota-ref";
const NOME_FORMULA: &str = "orq-md-formula";
const NOME_HTML: &str = "orq-md-html";

// ---- alertas ----

/// Os alertas do GitHub: nome do marcador, título, ícone e cor.
pub const ALERTAS: [(&str, &str, &str, u32); 5] = [
    ("note", "Nota", "icons/info.svg", 0x4493f8),
    ("tip", "Dica", "icons/lightbulb.svg", 0x3fb950),
    ("important", "Importante", "icons/message-square-warning.svg", 0xab7df8),
    ("warning", "Atenção", "icons/triangle-alert.svg", 0xd29922),
    ("caution", "Cuidado", "icons/octagon-alert.svg", 0xf85149),
];

/// Caixa do alerta: filete colorido à esquerda, fundo da mesma cor bem leve, ícone e título.
pub fn alerta(titulo: &'static str, icone: &'static str, cor: u32) -> impl Fn(&mut Window, &mut App) -> Div + Send + Sync + 'static {
    move |_, _| {
        let c: Hsla = gpui::rgb(cor).into();
        div()
            .flex()
            .flex_col()
            .pl(px(16.))
            .pr(px(16.))
            .py(px(10.))
            .border_l(px(3.))
            .border_color(c)
            .rounded_r(px(6.))
            .bg(c.opacity(0.07))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(c)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(gpui::svg().path(icone).size(px(16.)).text_color(c))
                    .child(titulo),
            )
    }
}

/// O `<details>` convertido: caixa com contorno; o resumo em negrito é o primeiro parágrafo. Fica sempre aberto.
pub fn detalhes(_: &mut Window, _: &mut App) -> Div {
    div().flex().flex_col().px(px(16.)).py(px(12.)).rounded(px(8.)).border_1().border_color(paleta::borda()).bg(paleta::fill_quaternario())
}

// ---- análise dos blocos ----

/// Nota de rodapé: id, número mostrado, se abre o grupo de notas e o Markdown do conteúdo.
#[derive(Debug, Clone, PartialEq)]
pub struct Nota {
    pub id: String,
    pub numero: usize,
    pub primeira: bool,
    pub markdown: String,
}

/// Frontmatter: pares chave/valor do mapa YAML.
#[derive(Debug, Clone, PartialEq)]
pub struct Propriedades(pub Vec<(String, String)>);

/// Fórmula em bloco (`$$ ... $$`).
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaBloco(pub String);

/// Converte os blocos que este módulo desenha.
pub fn analisar(no: &md::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    analisar_na_fonte(no, cx.source())
}

/// [`analisar`] com a fonte do trecho (as posições dos nós são relativas a ela).
fn analisar_na_fonte(no: &md::Node, fonte: &str) -> Option<MarkdownNode> {
    match no {
        md::Node::FootnoteDefinition(d) => {
            let a = d.children.first()?.position()?;
            let b = d.children.last()?.position()?;
            let bruto = fonte.get(a.start.offset..b.end.offset).unwrap_or_default();
            // As linhas de continuação vêm recuadas em até 4 espaços.
            let markdown = bruto
                .split('\n')
                .enumerate()
                .map(|(i, l)| if i == 0 { l } else { l.strip_prefix("    ").or_else(|| l.strip_prefix('\t')).unwrap_or(l) })
                .collect::<Vec<_>>()
                .join("\n");
            let inicio = d.position.as_ref().map_or(0, |p| p.start.offset);
            let nota = Nota {
                id: d.identifier.clone(),
                numero: navegacao::numero_rodape(fonte, &d.identifier),
                primeira: navegacao::primeira_nota(fonte, inicio),
                markdown: markdown.clone(),
            };
            let texto = format!("{}. {}", nota.numero, markdown);
            Some(MarkdownNode::new(NOME_NOTA, nota).text(texto))
        }
        md::Node::Yaml(y) => match serde_yaml::from_str::<serde_yaml::Value>(&y.value) {
            Ok(serde_yaml::Value::Mapping(m)) if !m.is_empty() => {
                let pares: Vec<(String, String)> = m.iter().map(|(k, v)| (valor_yaml(k), valor_yaml(v))).collect();
                let texto = pares.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n");
                Some(MarkdownNode::new(NOME_PROPRIEDADES, Propriedades(pares)).text(texto.clone()).markdown(format!("---\n{}\n---", y.value)))
            }
            _ => Some(no_codigo("yaml", &y.value)),
        },
        md::Node::Math(m) => {
            if ratex_parser::parse(&m.value).is_ok() {
                Some(MarkdownNode::new(NOME_FORMULA_BLOCO, FormulaBloco(m.value.clone())).text(m.value.clone()))
            } else {
                Some(no_codigo("latex", &m.value))
            }
        }
        _ => None,
    }
}

/// Valor YAML numa linha: listas separadas por vírgula, mapas como `chave: valor`.
fn valor_yaml(v: &serde_yaml::Value) -> String {
    use serde_yaml::Value as V;
    match v {
        V::Null => "—".into(),
        V::Bool(b) => if *b { "sim" } else { "não" }.into(),
        V::Number(n) => n.to_string(),
        V::String(s) => s.clone(),
        V::Sequence(s) => s.iter().map(valor_yaml).collect::<Vec<_>>().join(", "),
        V::Mapping(m) => m.iter().map(|(k, v)| format!("{}: {}", valor_yaml(k), valor_yaml(v))).collect::<Vec<_>>().join("; "),
        V::Tagged(t) => valor_yaml(&t.value),
    }
}

// ---- desenho dos blocos ----

/// Nota de rodapé: o número (que volta à referência), o conteúdo em letra menor e, na primeira do grupo, um filete
/// acima. `conteudo` desenha o Markdown da nota (links clicáveis).
pub fn desenhar_nota(
    previa: &str, no: &MarkdownNode, conteudo: &dyn Fn(&str, &str, &mut Window, &mut App) -> AnyElement, window: &mut Window, cx: &mut App,
) -> AnyElement {
    let Some(n) = no.data::<Nota>() else { return div().into_any_element() };
    let chave = format!("md-nota-{previa}-{}", n.id);
    let (p, id) = (previa.to_string(), n.id.clone());
    div()
        .flex()
        .flex_col()
        .when(n.primeira, |d| d.child(div().h(px(1.)).mb(px(FONTE * 0.75)).bg(paleta::borda())))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .text_size(px(FONTE - 1.5))
                .line_height(px((FONTE - 1.5) * LINHA))
                .text_color(paleta::texto_secundario())
                .child(
                    div()
                        .id(SharedString::from(format!("{chave}-voltar")))
                        .flex_none()
                        .min_w(px(24.))
                        .cursor_pointer()
                        .text_color(paleta::info())
                        .hover(|s| s.text_color(paleta::info_hover()))
                        .child(format!("{}.", n.numero))
                        .on_click(move |_, window, _| super::pedir(&p, super::Destino::Referencia(id.clone()), window)),
                )
                .child(div().flex_1().min_w_0().child(conteudo(&chave, &n.markdown, window, cx))),
        )
        .into_any_element()
}

/// Frontmatter: tabela compacta de propriedades.
pub fn desenhar_propriedades(no: &MarkdownNode, _: &mut Window, _: &mut App) -> AnyElement {
    let Some(Propriedades(pares)) = no.data::<Propriedades>() else { return div().into_any_element() };
    let n = pares.len();
    div()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(paleta::borda())
        .bg(paleta::fill_quaternario())
        .text_size(px(FONTE - 2.))
        .line_height(px((FONTE - 2.) * 1.6))
        .children(pares.iter().enumerate().map(|(i, (k, v))| {
            div()
                .flex()
                .gap(px(16.))
                .px(px(14.))
                .py(px(6.))
                .when(i + 1 < n, |d| d.border_b_1().border_color(paleta::borda_secundaria()))
                .child(div().flex_none().w(px(140.)).font_family(tema::FONTE_MONO).text_color(paleta::texto_terciario()).child(k.clone()))
                .child(div().flex_1().min_w_0().text_color(paleta::texto()).child(v.clone()))
        }))
        .into_any_element()
}

/// Fórmula em bloco, centrada; a larga rola para o lado.
pub fn desenhar_formula_bloco(previa: &str, no: &MarkdownNode, window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(FormulaBloco(latex)) = no.data::<FormulaBloco>() else { return div().into_any_element() };
    let chave = no.source_range().map_or(0, |r| r.start);
    match formula(latex, true, FONTE * 1.15) {
        Ok(svg) => {
            let id = format!("md-formula-{previa}-{chave}");
            let rolagem = window.use_keyed_state(SharedString::from(format!("{id}-posicao")), cx, |_, _| ScrollHandle::new()).read(cx).clone();
            div()
                .relative()
                .w_full()
                .child(
                    div()
                        .id(SharedString::from(id.clone()))
                        .w_full()
                        .flex()
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&rolagem)
                        .py(px(4.))
                        .child(div().mx_auto().flex_none().child(imagem_svg(&svg))),
                )
                .child(barra::lista_horizontal(&rolagem).id(SharedString::from(format!("{id}-barra"))))
                .into_any_element()
        }
        Err(_) => div().font_family(tema::FONTE_MONO).text_color(paleta::texto_secundario()).child(latex.clone()).into_any_element(),
    }
}

// ---- plugins em linha ----

/// Referência a uma nota: o número sobrescrito, que leva à definição.
pub struct RefNota {
    pub previa: String,
}

impl MarkdownPlugin for RefNota {
    fn name(&self) -> &str {
        NOME_REF_NOTA
    }

    fn parse(&self, no: &md::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let md::Node::FootnoteReference(r) = no else { return None };
        let numero = navegacao::numero_rodape(cx.source(), &r.identifier);
        Some(MarkdownNode::new(NOME_REF_NOTA, (r.identifier.clone(), numero)).text(numero.to_string()))
    }

    fn render_inline(&self, no: &MarkdownNode, ctx: &InlineRenderContext, _: &mut Window, _: &mut App) -> Option<InlineElement> {
        let (id, numero) = no.data::<(String, usize)>()?.clone();
        let chave = no.source_range().map_or(0, |r| r.start);
        let previa = self.previa.clone();
        let (el, base) = sobrescrito(ctx, numero.to_string());
        let el = el
            .id(SharedString::from(format!("md-nota-ref-{previa}-{chave}")))
            .cursor_pointer()
            .text_color(paleta::info())
            .hover(|s| s.text_color(paleta::info_hover()))
            .on_click(move |_, window, _| super::pedir(&previa, super::Destino::Nota(id.clone()), window));
        Some(InlineElement::new(el).with_baseline(base))
    }
}

/// Tamanho e altura de linha do texto de `<sup>`, `<sub>` e das referências a notas, numa fonte `f`.
fn pequeno(f: f32) -> (f32, f32) {
    let tam = (f * 0.72).round();
    (tam, (tam * 1.2).round())
}

/// Texto pequeno acima da linha: o elemento e a linha de base que o eleva.
fn sobrescrito(ctx: &InlineRenderContext, texto: String) -> (Div, gpui::Pixels) {
    let f = f32::from(ctx.font_size());
    let (tam, alto) = pequeno(f);
    // A linha de base fica no pé da caixa; o espaço vazio embaixo eleva o texto.
    let elevar = (f * 0.4).round();
    let el = div().pl(px(1.)).pb(px(elevar)).text_size(px(tam)).line_height(px(alto)).font_weight(FontWeight::MEDIUM).child(texto);
    (el, px(alto + elevar))
}

/// Fórmula em linha (`$...$`), quando parece fórmula e o RaTeX a entende; senão fica o texto da fonte.
pub struct FormulaEmLinha;

impl MarkdownPlugin for FormulaEmLinha {
    fn name(&self) -> &str {
        NOME_FORMULA
    }

    fn parse(&self, no: &md::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let md::Node::InlineMath(m) = no else { return None };
        let fonte = cx.node_source(no)?;
        if !navegacao::parece_formula(fonte) || ratex_parser::parse(&m.value).is_err() {
            return None;
        }
        Some(MarkdownNode::new(NOME_FORMULA, m.value.clone()).text(fonte.to_string()))
    }

    fn render_inline(&self, no: &MarkdownNode, ctx: &InlineRenderContext, _: &mut Window, _: &mut App) -> Option<InlineElement> {
        let latex = no.data::<String>()?;
        // 1,12 em, perto do 1,21 em do KaTeX: os glifos de Computer Modern são mais finos que os do texto.
        let svg = formula(latex, false, (f32::from(ctx.font_size()) * 1.12).round()).ok()?;
        Some(InlineElement::new(div().px(px(1.)).child(imagem_svg(&svg))).with_baseline(px(svg.base)))
    }
}

/// `<kbd>`, `<sup>` e `<sub>` marcados por [`navegacao::fonte_para_previa`].
pub struct HtmlEmLinha;

impl MarkdownPlugin for HtmlEmLinha {
    fn name(&self) -> &str {
        NOME_HTML
    }

    fn parse(&self, no: &md::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let md::Node::InlineCode(c) = no else { return None };
        let (tag, texto) = navegacao::html_marcado(&c.value)?;
        Some(MarkdownNode::new(NOME_HTML, (tag.to_string(), texto.to_string())).text(texto.to_string()))
    }

    fn render_inline(&self, no: &MarkdownNode, ctx: &InlineRenderContext, _: &mut Window, _: &mut App) -> Option<InlineElement> {
        let (tag, texto) = no.data::<(String, String)>()?.clone();
        let f = f32::from(ctx.font_size());
        match tag.as_str() {
            "kbd" => {
                let tam = (f * 0.8).round();
                let alto = (tam * 1.5).round();
                let el = div()
                    .mx(px(2.))
                    .px(px(5.))
                    .h(px(alto))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_b_2()
                    .border_color(paleta::fill_secundario())
                    .bg(paleta::fill_terciario())
                    .font_family(tema::FONTE_MONO)
                    .text_size(px(tam))
                    .text_color(paleta::codigo_texto())
                    .child(texto);
                Some(InlineElement::new(el).with_baseline(px(alto * 0.72)))
            }
            "sup" => {
                let (el, base) = sobrescrito(ctx, texto);
                Some(InlineElement::new(el).with_baseline(base))
            }
            _ => {
                let (tam, alto) = pequeno(f);
                let el = div().pl(px(1.)).text_size(px(tam)).line_height(px(alto)).child(texto);
                Some(InlineElement::new(el).with_baseline(px(alto * 0.45)))
            }
        }
    }
}

// ---- SVG das fórmulas e dos diagramas ----

/// SVG pronto para o `img` do GPUI, com o tamanho em px e a linha de base (fórmulas em linha).
pub struct Svg {
    pub imagem: Arc<gpui::Image>,
    pub largura: f32,
    pub altura: f32,
    pub base: f32,
}

/// Desenhos já feitos, pela fonte: digitar no editor com o Preview aberto não desenha de novo o que não mudou.
static FEITOS: LazyLock<Mutex<HashMap<String, Desenho>>> = LazyLock::new(Default::default);

/// Desenho pronto ou o motivo de não ter saído.
type Desenho = Result<Arc<Svg>, String>;

fn em_cache(chave: String, fazer: impl FnOnce() -> Result<Svg, String>) -> Result<Arc<Svg>, String> {
    if let Some(r) = FEITOS.lock().ok().and_then(|m| m.get(&chave).cloned()) {
        return r;
    }
    let r = fazer().map(Arc::new);
    if let Ok(mut m) = FEITOS.lock() {
        if m.len() > 400 {
            m.clear();
        }
        m.insert(chave, r.clone());
    }
    r
}

pub fn imagem_svg(svg: &Svg) -> impl IntoElement {
    gpui::img(gpui::ImageSource::Image(svg.imagem.clone())).w(px(svg.largura)).h(px(svg.altura)).flex_none()
}

/// O SVG no tamanho natural ou, se a coluna for mais estreita, encolhido na mesma proporção.
pub fn imagem_ajustada(svg: &Svg) -> impl IntoElement {
    gpui::img(gpui::ImageSource::Image(svg.imagem.clone())).w_full().max_w(px(svg.largura)).aspect_ratio(svg.largura / svg.altura)
}

/// Faixa da tag `<svg>` raiz, sem o `>`.
fn tag_raiz(svg: &str) -> Option<Range<usize>> {
    let ini = svg.find("<svg")?;
    Some(ini..ini + svg[ini..].find('>')?)
}

/// Largura e altura do elemento `<svg>` raiz (atributos em px ou o `viewBox`).
fn tamanho_svg(svg: &str) -> Option<(f32, f32)> {
    let tag = &svg[tag_raiz(svg)?];
    let attr = |nome: &str| -> Option<&str> {
        let p = tag.find(&format!(" {nome}=\""))? + nome.len() + 3;
        let f = tag[p..].find('"')?;
        Some(&tag[p..p + f])
    };
    let num = |v: &str| v.trim().trim_end_matches("px").parse::<f32>().ok().filter(|n| *n > 0.);
    if let (Some(w), Some(h)) = (attr("width").and_then(num), attr("height").and_then(num)) {
        return Some((w, h));
    }
    let vb: Vec<f32> = attr("viewBox")?.split([' ', ',']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    (vb.len() == 4 && vb[2] > 0. && vb[3] > 0.).then(|| (vb[2], vb[3]))
}

/// Troca `width`/`height` do `<svg>` raiz por valores em px (o Mermaid usa `100%`, que o usvg não resolve).
fn fixar_tamanho(svg: &str, largura: f32, altura: f32) -> String {
    let Some(Range { start: ini, end: fim }) = tag_raiz(svg) else { return svg.to_string() };
    let mut tag = svg[ini..fim].to_string();
    for nome in ["width", "height"] {
        let chave = format!(" {nome}=\"");
        if let Some(p) = tag.find(&chave) {
            if let Some(f) = tag[p + chave.len()..].find('"') {
                tag.replace_range(p..p + chave.len() + f + 1, "");
            }
        }
    }
    format!("{}{tag} width=\"{largura}\" height=\"{altura}\"{}", &svg[..ini], &svg[fim..])
}

/// Fórmula do RaTeX em SVG só de contornos (fontes KaTeX embutidas), na cor do texto do Preview.
pub fn formula(latex: &str, exibicao: bool, tamanho: f32) -> Result<Arc<Svg>, String> {
    em_cache(format!("formula\u{0}{exibicao}\u{0}{tamanho}\u{0}{latex}"), || {
        use ratex_types::{color::Color, math_style::MathStyle};
        let ast = ratex_parser::parse(latex).map_err(|e| e.to_string())?;
        let cor = gpui::Rgba::from(paleta::texto());
        let opcoes = ratex_layout::LayoutOptions::default()
            .with_style(if exibicao { MathStyle::Display } else { MathStyle::Text })
            .with_color(Color { r: cor.r, g: cor.g, b: cor.b, a: 1. });
        let caixa = ratex_layout::layout(&ast, &opcoes);
        let lista = ratex_layout::to_display_list(&caixa);
        let folga = 1.;
        let opcoes_svg = ratex_svg::SvgOptions {
            font_size: tamanho as f64,
            padding: folga,
            stroke_width: (tamanho as f64 * 0.04).max(0.6),
            embed_glyphs: true,
            font_dir: String::new(),
        };
        let svg = ratex_svg::render_to_svg(&lista, &opcoes_svg);
        let (largura, altura) = tamanho_svg(&svg).ok_or("SVG sem tamanho")?;
        let base = (folga + lista.height * tamanho as f64) as f32;
        Ok(Svg { imagem: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, svg.into_bytes())), largura, altura, base })
    })
}

/// Diagrama Mermaid do merman no tema escuro, com os rótulos em `<text>` (o `resvg_safe`: o usvg ignora
/// `<foreignObject>`).
pub fn mermaid(fonte: &str) -> Result<Arc<Svg>, String> {
    em_cache(format!("mermaid\u{0}{fonte}"), || {
        let site = merman::SourcePresentationConfig::from_value(serde_json::json!({
            "theme": "dark",
            "themeVariables": { "edgeLabelBackground": "#1a1a1a" }
        }));
        let renderer = merman::Renderer::new().with_presentation_engine(merman::MermaidEngine::new().with_site_config(site));
        let pedido = merman::SvgRequest { pipeline: Some(merman::svg::SvgPipeline::resvg_safe()), ..Default::default() };
        let controle = merman::OperationControl::new().with_deadline(std::time::Duration::from_secs(3));
        let saida = renderer.render(merman::RenderRequest::svg(fonte, controle, pedido)).map_err(|e| e.to_string())?;
        let merman::RenderOutput::Svg(Some(svg)) = saida else { return Err("nenhum diagrama reconhecido".into()) };
        let texto = svg.svg();
        let (largura, altura) = tamanho_svg(texto).ok_or("SVG sem tamanho")?;
        let texto = fixar_tamanho(texto, largura, altura);
        Ok(Svg { imagem: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, texto.into_bytes())), largura, altura, base: altura })
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn arvore(fonte: &str) -> md::Node {
        let mut o = markdown::ParseOptions::gfm();
        o.constructs.frontmatter = true;
        o.constructs.math_flow = true;
        o.constructs.math_text = true;
        markdown::to_mdast(fonte, &o).unwrap()
    }

    fn filhos(n: &md::Node) -> Vec<md::Node> {
        n.children().cloned().unwrap_or_default()
    }

    #[test]
    fn frontmatter_vira_propriedades() {
        let f = "---\ntitulo: Vitrine\ntags: [a, b]\nok: true\n---\n# x\n";
        let n = filhos(&arvore(f));
        let no = analisar_na_fonte(&n[0], f).unwrap();
        assert_eq!(
            no.data::<Propriedades>().unwrap().0,
            [("titulo".into(), "Vitrine".into()), ("tags".into(), "a, b".into()), ("ok".into(), "sim".into())]
        );
        let lista = "---\n- a\n---\n";
        let no = analisar_na_fonte(&filhos(&arvore(lista))[0], lista).unwrap();
        assert_eq!(no.name(), NOME_CODIGO);
    }

    #[test]
    fn notas_numeradas_pela_referencia() {
        let f = "Um[^b] dois[^a].\n\n[^a]: Nota A com [link](https://x.dev).\n[^b]: Nota B\n    continua.\n";
        let n = filhos(&arvore(f));
        let notas: Vec<Nota> = n.iter().filter_map(|n| analisar_na_fonte(n, f)).filter_map(|n| n.data::<Nota>().cloned()).collect();
        assert_eq!(notas.iter().map(|n| (n.id.as_str(), n.numero, n.primeira)).collect::<Vec<_>>(), [("a", 2, true), ("b", 1, false)]);
        assert_eq!(notas[0].markdown, "Nota A com [link](https://x.dev).");
        assert_eq!(notas[1].markdown, "Nota B\ncontinua.");
    }

    #[test]
    fn formulas_e_diagramas_viram_svg() {
        let f = formula("\\frac{n(n+1)}{2}", false, 15.).unwrap();
        assert!(f.largura > 10. && f.altura > 15. && f.base > 0. && f.base < f.altura);
        assert!(formula("\\frac{", false, 15.).is_err());
        let d = mermaid("flowchart LR\n  A[Um] --> B(Dois)\n").unwrap();
        assert!(d.largura > 50. && d.altura > 20.);
        let svg = String::from_utf8_lossy(d.imagem.bytes()).to_string();
        assert!(!svg.contains("foreignObject"), "rótulos em <text>");
        assert!(svg.contains(&format!("width=\"{}\"", d.largura)));
        assert!(mermaid("isto não é mermaid").is_err());
    }

    #[test]
    fn tamanho_do_svg() {
        assert_eq!(tamanho_svg("<svg width=\"10px\" height=\"20\">"), Some((10., 20.)));
        assert_eq!(tamanho_svg("<svg width=\"100%\" viewBox=\"0 0 300 150\" style=\"x\">"), Some((300., 150.)));
        assert_eq!(fixar_tamanho("<?xml?><svg width=\"100%\" a=\"b\"><g/></svg>", 3., 4.), "<?xml?><svg a=\"b\" width=\"3\" height=\"4\"><g/></svg>");
    }
}
