//! Markdown: o seletor "Preview | Markdown" na linha do breadcrumb (`markdown-switch.tsx`) e o Preview renderizado,
//! feito para ler por muito tempo os artefatos que os agentes geram. O visual parte do `Markdown` do Lobe UI (com
//! Linear e Fluent como referência): coluna de até 780 px, texto de 15 px abaixo do branco puro, títulos com peso
//! semibold. O fluxo do texto (parágrafos, títulos, listas, citações, seleção) é o `TextView` do Kit; código, tabelas,
//! tarefas e imagens são desenhados em [`blocos`]; alertas, notas de rodapé, frontmatter, fórmulas, Mermaid e HTML em
//! linha em [`extras`]; busca, sumário e "voltar" na vista ([`Previa`]). Link http(s) abre no navegador; relativo abre
//! no editor; âncora rola até o título; imagem relativa vem do disco.
mod blocos;
mod extras;
mod navegacao;
mod texto;
mod vista;

pub use navegacao::Titulo;
pub(crate) use vista::{botoes, registrar_atalhos};
pub use vista::Previa;

use crate::caminhos::normalizar_segmentos;
use orquestrador_ui::caminhos::dividir;
use blocos::paleta;
use navegacao::comeca_com;
use gpui::{div, prelude::*, px, App, ImageSource, SharedString, WeakEntity, Window};
use gpui_kit::base::text::{markdown_ast, InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextViewStyle};
use gpui_kit::TestSupportExt as _;
use orquestrador_ui::tema::{self, cor};

/// O seletor: dois botões de 18 px; o ligado com fundo.
pub(crate) fn seletor(previa: bool, ao_mudar: impl Fn(bool, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let ao_mudar = std::rc::Rc::new(ao_mudar);
    let botao = |id: &'static str, rotulo: &'static str, valor: bool| {
        let f = ao_mudar.clone();
        let ligado = previa == valor;
        div()
            .id(id)
            .flex()
            .items_center()
            .h_full()
            .px(px(6.))
            .rounded(px(2.))
            .text_size(tema::TEXTO_LABEL)
            .line_height(px(12.))
            .when(ligado, |d| d.bg(cor::fill_hover()).text_color(cor::text_primary()))
            .cursor_pointer()
            .when(!ligado, |d| d.text_color(cor::text_secondary()).hover(|s| s.text_color(cor::text_primary())))
            .on_click(move |_, window, cx| f(valor, window, cx))
            .child(rotulo)
            .test_support()
    };
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .h(px(18.))
        .child(botao("md-preview", "Preview", true))
        .child(botao("md-codigo", "Markdown", false))
}

/// Caminho relativo ao projeto a partir da pasta do `.md`; `None` se sair da raiz.
fn resolver(base: &str, alvo: &str) -> Option<String> {
    let pasta: Vec<&str> = if alvo.starts_with('/') { Vec::new() } else { dividir(base).0.split('/').collect() };
    let sem_query = alvo.split(['?', '#']).next().unwrap_or("");
    let decodificado = decodificar(sem_query);
    let partes: Vec<&str> = pasta.into_iter().chain(decodificado.split('/')).collect();
    normalizar_segmentos(partes).map(|v| v.join("/"))
}

fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() && s.is_char_boundary(i + 3) {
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

fn eh_web(url: &str) -> bool {
    ["http://", "https://", "mailto:"].iter().any(|p| comeca_com(url, p))
}

/// Vem pela URL, e não do disco: web, `data:` ou `blob:`.
fn vem_pela_url(url: &str) -> bool {
    eh_web(url) || comeca_com(url, "data:") || comeca_com(url, "blob:")
}

/// Links relativos clicados no Preview, à espera da área (o clique do `TextView` exige `Send`).
static PEDIDOS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn pedidos() -> Vec<String> {
    PEDIDOS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}

/// Para onde um clique dentro do Preview leva.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Destino {
    /// `#titulo`: o texto ou o slug.
    Ancora(String),
    /// A definição da nota de rodapé (clique na referência).
    Nota(String),
    /// A primeira referência à nota (clique no número da definição).
    Referencia(String),
}

/// Destinos pedidos, com o id do Preview, à espera do próximo desenho dele.
static NAVEGACAO: std::sync::Mutex<Vec<(String, Destino)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn pedir(previa: &str, destino: Destino, window: &mut Window) {
    if let Ok(mut v) = NAVEGACAO.lock() {
        v.push((previa.to_string(), destino));
    }
    window.refresh();
}

/// Os destinos pedidos para este Preview.
pub(crate) fn tirar(previa: &str) -> Vec<Destino> {
    NAVEGACAO
        .lock()
        .map(|mut v| v.extract_if(.., |(i, _)| i == previa).map(|(_, d)| d).collect())
        .unwrap_or_default()
}

/// Tamanho do título: 1,75/1,4/1,2/1,05/1 × a fonte.
fn tamanho_titulo(nivel: u8) -> f32 {
    blocos::FONTE
        * match nivel {
            1 => 1.75,
            2 => 1.4,
            3 => 1.2,
            4 => 1.05,
            _ => 1.,
        }
}

/// Espaço a mais acima do título (o bloco de cima já deixa 1 em): mais nos níveis que abrem seções.
fn respiro_titulo(nivel: u8) -> f32 {
    blocos::FONTE
        * match nivel {
            1 => 1.,
            2 => 0.9,
            3 => 0.6,
            _ => 0.4,
        }
}

pub(crate) fn estilo(cx: &App) -> TextViewStyle {
    TextViewStyle::from_theme(&gpui_kit::base::Theme::global(cx))
        .with_foreground(paleta::texto())
        .with_muted_foreground(paleta::texto_secundario())
        .with_link(paleta::info())
        .with_border(paleta::borda())
        // 1 em entre os blocos (rem de 16 px).
        .with_paragraph_gap(gpui::rems(blocos::FONTE / 16.))
        .with_heading(|nivel| {
            let s = gpui::StyleRefinement::default()
                .text_size(px(tamanho_titulo(nivel)))
                .line_height(gpui::relative(1.3))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if nivel >= 5 { paleta::texto_secundario() } else { paleta::titulo() })
                .pt(px(respiro_titulo(nivel)));
            // Os níveis 1 e 2 levam um filete embaixo, como no GitHub: as seções ficam fáceis de achar.
            if nivel <= 2 {
                s.pb(px(blocos::FONTE * 0.3)).mb(px(blocos::FONTE * 0.6)).border_b_1().border_color(paleta::borda())
            } else {
                s.pb(px(blocos::FONTE * 0.35))
            }
        })
        .with_inline_code_style(
            gpui::StyleRefinement::default()
                .font_family(tema::FONTE_MONO)
                .text_size(px(blocos::FONTE_CODIGO))
                .text_color(paleta::codigo_texto())
                .bg(paleta::codigo_fundo())
                .rounded(px(4.))
                .px(px(5.))
                .py(px(1.))
                .mx(px(2.)),
        )
        .with_blockquote_style(
            gpui::StyleRefinement::default().border_l(px(3.)).border_color(gpui::rgb(0x3a3a3a)).pl(px(blocos::FONTE)).text_color(paleta::texto_secundario()),
        )
        .with_list_style(gpui::StyleRefinement::default().text_color(paleta::texto().opacity(0.5)))
}

/// Linguagem de um bloco cercado: a de um arquivo `bloco.<lang>` ou, sem ela, a `reserva`. Devolve também esse caminho
/// falso, que o realce usa para achar a gramática.
fn linguagem_de_bloco(lang: &str, reserva: impl FnOnce() -> Option<String>) -> (String, Option<String>) {
    let falso = format!("bloco.{lang}");
    let lingua = crate::linguagem::linguagem(&falso).or_else(reserva);
    (falso, lingua)
}

/// Realce dos blocos de código do `TextView` padrão do app com o `syntect`/dark-plus do editor. O Preview desenha os
/// próprios blocos com o lobe-theme ([`blocos`]).
pub(crate) fn instalar_realce_de_codigo(cx: &mut App) {
    use gpui_kit::base::text::TextViewDefaults;
    let base = cx.try_global::<TextViewDefaults>().cloned().unwrap_or_default();
    base.with_code_block_highlighter(|bloco| {
        let lang = bloco.lang().map(|l| l.to_string()).unwrap_or_default();
        let (falso, lingua) = linguagem_de_bloco(&lang, || (!lang.is_empty()).then(|| lang.clone()));
        let sintaxe = lingua.as_deref().and_then(|l| crate::realce::sintaxe(l, &falso));
        if sintaxe.is_none() {
            return Vec::new();
        }
        crate::realce::colorir(sintaxe, &bloco.code())
    })
    .install(cx);
}

/// Imagem relativa ao `.md` (sem sair do projeto) lida do disco; http(s), `data:` e
/// `blob:` pela URL.
fn fonte_imagem(projeto: &str, base: &str, url: &str) -> Option<ImageSource> {
    if vem_pela_url(url) {
        return Some(ImageSource::from(url.to_string()));
    }
    let rel = resolver(base, url)?;
    // Um `rel` absoluto (buffer fora do projeto) substitui a raiz no `join`.
    Some(ImageSource::from(std::path::PathBuf::from(projeto).join(rel)))
}

/// A imagem relativa resolvida só ao carregar (fora do render da área, que não pode ser lida no meio do próprio
/// render): já aparece no primeiro quadro.
fn fonte_imagem_viva(ent: WeakEntity<crate::area::AreaEditor>, base: String, url: String) -> ImageSource {
    if vem_pela_url(&url) {
        return ImageSource::from(url);
    }
    ImageSource::Custom(std::sync::Arc::new(move |window: &mut Window, cx: &mut App| {
        let projeto = ent.upgrade().map(|a| a.read(cx).projeto().to_string()).unwrap_or_default();
        match fonte_imagem(&projeto, &base, &url)? {
            ImageSource::Resource(r) => window.use_asset::<gpui::ImgResourceLoader>(&r, cx),
            _ => None,
        }
    }))
}

/// Abre um link do Preview: âncora rola até o título, http(s)/mailto no navegador, relativo no editor.
fn abrir_link(id_previa: &str, base: &str, url: &str, window: &mut Window) {
    if let Some(a) = url.strip_prefix('#') {
        pedir(id_previa, Destino::Ancora(decodificar(a)), window);
    } else if eh_web(url) {
        if let Err(e) = orquestrador_core::platform::open_url(url) {
            eprintln!("{e}");
        }
    } else if let Some(alvo) = resolver(base, url) {
        if let Ok(mut v) = PEDIDOS.lock() {
            v.push(alvo);
        }
        window.refresh();
    }
}

/// Links desenhados pelo Preview: o `TextView` sublinha todo link; aqui ficam sem sublinhado, na cor de link, mais
/// claros no hover.
struct Links {
    id: String,
    base: String,
}

impl MarkdownPlugin for Links {
    fn name(&self) -> &str {
        "orq-md-link"
    }

    fn parse(&self, no: &markdown_ast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let markdown_ast::Node::Link(l) = no else { return None };
        let c = blocos::celula(&l.children);
        let texto = c.texto.clone();
        Some(MarkdownNode::new("orq-md-link", (l.url.clone(), c)).text(texto))
    }

    fn render_inline(&self, no: &MarkdownNode, ctx: &InlineRenderContext, _: &mut Window, _: &mut App) -> Option<InlineElement> {
        let (url, c) = no.data::<(String, blocos::Celula)>()?.clone();
        let chave = no.source_range().map_or(0, |r| r.start);
        let (id, base) = (self.id.clone(), self.base.clone());
        let el = div()
            .id(SharedString::from(format!("md-link-{}-{chave}", self.id)))
            .cursor_pointer()
            .line_height(ctx.line_height())
            .text_color(paleta::info())
            .hover(|s| s.text_color(paleta::info_hover()))
            .on_click(move |_, window, _| abrir_link(&id, &base, &url, window))
            .child(texto::TextoRico::new(SharedString::from(format!("md-link-texto-{}-{chave}", self.id)), c.texto, c.marcas, tema::FONTE_MONO));
        Some(InlineElement::new(el))
    }
}

#[cfg(test)]
mod testes {
    use super::navegacao::{slug, titulo};
    use super::*;

    #[test]
    fn resolve_links_relativos() {
        assert_eq!(resolver("docs/guia.md", "outro.md").as_deref(), Some("docs/outro.md"));
        assert_eq!(resolver("docs/guia.md", "../README.md#x").as_deref(), Some("README.md"));
        assert_eq!(resolver("docs/guia.md", "/src/a%20b.ts").as_deref(), Some("src/a b.ts"));
        assert_eq!(resolver("guia.md", "../../fora.md"), None);
        assert_eq!(resolver("guia.md", "a%20b.md").as_deref(), Some("a b.md"));
    }

    #[test]
    fn ancoras_pelos_titulos() {
        let f = "# Guia do App

```
# não é título
```
## Instalação rápida ##
texto
";
        assert_eq!(slug("Instalação rápida!"), "instalação-rápida");
        assert_eq!(titulo(f, "guia-do-app"), Some(0..13));
        let r = titulo(f, "instalação-rápida").unwrap();
        assert_eq!(&f[r], "## Instalação rápida ##");
        assert_eq!(titulo(f, "não-é-título"), None);
    }

    #[test]
    fn imagens_relativas_ao_arquivo() {
        let caminho = |s: Option<ImageSource>| match s {
            Some(ImageSource::Resource(gpui::Resource::Path(p))) => Some(p.to_string_lossy().replace('\\', "/")),
            Some(ImageSource::Resource(gpui::Resource::Uri(u))) => Some(u.to_string()),
            _ => None,
        };
        assert_eq!(caminho(fonte_imagem("D:/p", "docs/guia.md", "../assets/logo.png")).as_deref(), Some("D:/p/assets/logo.png"));
        assert_eq!(caminho(fonte_imagem("D:/p", "docs/guia.md", "https://x.dev/a.png")).as_deref(), Some("https://x.dev/a.png"));
        assert!(fonte_imagem("D:/p", "guia.md", "../../fora.png").is_none());
    }

    #[test]
    fn escala_dos_titulos() {
        assert_eq!(tamanho_titulo(1), 26.25);
        assert_eq!(tamanho_titulo(2), 21.);
        assert_eq!(tamanho_titulo(6), blocos::FONTE);
        assert!(respiro_titulo(1) > respiro_titulo(3));
    }

    #[test]
    fn navegacao_por_previa() {
        if let Ok(mut v) = NAVEGACAO.lock() {
            v.push(("a".into(), Destino::Nota("1".into())));
            v.push(("b".into(), Destino::Ancora("x".into())));
        }
        assert_eq!(tirar("a"), [Destino::Nota("1".into())]);
        assert_eq!(tirar("a"), []);
        assert_eq!(tirar("b"), [Destino::Ancora("x".into())]);
    }
}
