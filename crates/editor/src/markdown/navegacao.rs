//! Funções puras do Preview: os títulos do sumário e das âncoras, a busca (sem caixa e sem acento), as notas de rodapé
//! e a fonte que o Preview desenha (HTML em linha e `<details>` convertidos para o que o `TextView` sabe desenhar).
use std::cell::RefCell;
use std::fmt::Write;
use std::ops::Range;

/// Início do marcador de HTML em linha convertido para código em linha: `\u{E000}tag\u{E001}conteúdo`.
pub const MARCA_HTML: char = '\u{E000}';
const FIM_MARCA_HTML: char = '\u{E001}';
/// Tags em linha que o Preview desenha (`<kbd>`, `<sup>`, `<sub>`).
const TAGS_EM_LINHA: [(&str, &str, &str); 3] = [("kbd", "<kbd>", "</kbd>"), ("sup", "<sup>", "</sup>"), ("sub", "<sub>", "</sub>")];

#[derive(Debug, Clone, PartialEq)]
pub struct Titulo {
    pub nivel: u8,
    pub texto: String,
    /// O `slug` da âncora, já com o sufixo `-1`, `-2`... dos repetidos (como no GitHub).
    pub ancora: String,
    /// A linha do título na fonte, sem o fim de linha.
    pub faixa: Range<usize>,
}

/// O `slug` de markdown-preview.tsx.
pub fn slug(texto: &str) -> String {
    let limpo: String = texto.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-').collect();
    limpo.split_whitespace().collect::<Vec<_>>().join("-")
}

/// Linhas da fonte fora de blocos cercados e do frontmatter: início em bytes e a linha sem o fim de linha.
fn linhas_de_texto(fonte: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut cerca: Option<&str> = None;
    let mut frontmatter = fonte.starts_with("---\n") || fonte.starts_with("---\r\n");
    let mut pos = 0;
    for (i, bruta) in fonte.split_inclusive('\n').enumerate() {
        let ini = pos;
        pos += bruta.len();
        let linha = bruta.trim_end_matches(['\n', '\r']);
        if frontmatter {
            if i > 0 && (linha == "---" || linha == "...") {
                frontmatter = false;
            }
            continue;
        }
        if consome_cerca(&mut cerca, linha.trim_start()) {
            continue;
        }
        out.push((ini, linha));
    }
    out
}

/// A linha (sem o recuo) abre ou fecha um bloco cercado.
fn eh_cerca(t: &str) -> bool {
    t.starts_with("```") || t.starts_with("~~~")
}

/// Acompanha os blocos cercados linha a linha (`t` sem o recuo): `true` se ela abre, fecha ou está dentro de um.
fn consome_cerca<'a>(cerca: &mut Option<&'a str>, t: &'a str) -> bool {
    if let Some(c) = *cerca {
        if t.starts_with(c) {
            *cerca = None;
        }
        return true;
    }
    let abre = eh_cerca(t);
    if abre {
        *cerca = Some(&t[..3]);
    }
    abre
}

/// A linha sem o recuo, se ele tiver até 3 espaços (com mais, é código).
fn sem_recuo(linha: &str) -> Option<&str> {
    let t = linha.trim_start_matches(' ');
    (linha.len() - t.len() <= 3).then_some(t)
}

/// `texto` começa com `prefixo` (ASCII), sem diferenciar caixa.
pub fn comeca_com(texto: &str, prefixo: &str) -> bool {
    texto.get(..prefixo.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefixo))
}

/// Texto do título como o Preview o mostra: sem as marcas de ênfase, de código e de link.
pub fn texto_limpo(bruto: &str) -> String {
    let mut out = String::with_capacity(bruto.len());
    let cs: Vec<char> = bruto.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            MARCA_HTML => {
                // `\u{E000}tag\u{E001}`: some a tag.
                while i < cs.len() && cs[i] != FIM_MARCA_HTML {
                    i += 1;
                }
            }
            '!' if cs.get(i + 1) == Some(&'[') => {}
            '[' => {
                // `[texto](url)` vira `texto`.
                if let Some(f) = cs[i..].iter().position(|c| *c == ']').map(|p| p + i) {
                    if cs.get(f + 1) == Some(&'(') {
                        if let Some(g) = cs[f..].iter().position(|c| *c == ')').map(|p| p + f) {
                            out.push_str(&texto_limpo(&cs[i + 1..f].iter().collect::<String>()));
                            i = g + 1;
                            continue;
                        }
                    }
                }
                out.push('[');
            }
            '*' | '`' | FIM_MARCA_HTML => {}
            '<' => match cs[i..].iter().position(|c| *c == '>') {
                Some(f) if cs.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == '/') => i += f,
                _ => out.push('<'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Títulos ATX (`#` a `######`) fora de blocos cercados e do frontmatter.
pub fn titulos(fonte: &str) -> Vec<Titulo> {
    let mut out: Vec<Titulo> = Vec::new();
    let mut vistos: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (ini, linha) in linhas_de_texto(fonte) {
        let Some(t) = sem_recuo(linha) else { continue };
        let n = t.bytes().take_while(|b| *b == b'#').count();
        if !(1..=6).contains(&n) || !(t.len() == n || t[n..].starts_with([' ', '\t'])) {
            continue;
        }
        let bruto = t[n..].trim();
        // `## Título ##`: o fechamento só conta separado por espaço.
        let sem_fecho = bruto.trim_end_matches('#');
        let bruto = if sem_fecho.len() < bruto.len() && (sem_fecho.is_empty() || sem_fecho.ends_with([' ', '\t'])) { sem_fecho.trim_end() } else { bruto };
        let texto = texto_limpo(bruto);
        let base = slug(&texto);
        let vezes = vistos.entry(base.clone()).or_insert(0);
        let ancora = if *vezes == 0 { base.clone() } else { format!("{base}-{vezes}") };
        *vezes += 1;
        out.push(Titulo { nivel: n as u8, texto, ancora, faixa: ini..ini + linha.len() });
    }
    out
}

/// [`titulo_em`] lendo os títulos de `fonte`.
#[cfg(test)]
pub fn titulo(fonte: &str, alvo: &str) -> Option<Range<usize>> {
    titulo_em(&titulos(fonte), alvo)
}

/// Faixa da fonte do título (entre os de [`titulos`]) cujo texto ou âncora é `alvo`.
pub fn titulo_em(titulos: &[Titulo], alvo: &str) -> Option<Range<usize>> {
    let alvo_slug = slug(alvo);
    titulos.iter().find(|t| t.texto == alvo || t.ancora == alvo || t.ancora == alvo_slug).map(|t| t.faixa.clone())
}

/// Caixa baixa e sem acento, para a busca.
pub fn dobrar(c: char) -> char {
    let l = c.to_lowercase().next().unwrap_or(c);
    match l {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ý' | 'ÿ' => 'y',
        x => x,
    }
}

/// Ocorrências de `termo` em `texto` (faixas em bytes de `texto`), sem diferenciar caixa nem acento e sem sobreposição.
pub fn ocorrencias(texto: &str, termo: &str) -> Vec<Range<usize>> {
    const TETO: usize = 10_000;
    let alvo: Vec<char> = termo.chars().map(dobrar).collect();
    if alvo.is_empty() {
        return Vec::new();
    }
    let cs: Vec<(usize, char)> = texto.char_indices().map(|(i, c)| (i, dobrar(c))).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + alvo.len() <= cs.len() && out.len() < TETO {
        if cs[i..i + alvo.len()].iter().zip(&alvo).all(|((_, a), b)| a == b) {
            let fim = cs.get(i + alvo.len()).map_or(texto.len(), |(p, _)| *p);
            out.push(cs[i].0..fim);
            i += alvo.len();
        } else {
            i += 1;
        }
    }
    out
}

/// A linha é a definição de uma nota (`[^id]:` com até 3 espaços antes)? Devolve o id.
fn definicao_na_linha(linha: &str) -> Option<&str> {
    let resto = sem_recuo(linha)?.strip_prefix("[^")?;
    let fim = resto.find(']')?;
    let id = &resto[..fim];
    (!id.is_empty() && !id.contains(char::is_whitespace) && resto[fim + 1..].starts_with(':')).then_some(id)
}

/// Trechos da linha fora de código em linha (crases).
fn fora_de_codigo(linha: &str) -> Vec<Range<usize>> {
    let b = linha.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut ini) = (0, 0);
    while i < b.len() {
        if b[i] == b'`' {
            let n = b[i..].iter().take_while(|c| **c == b'`').count();
            let cerca = &linha[i..i + n];
            if let Some(f) = linha[i + n..].find(cerca) {
                out.push(ini..i);
                i = i + n + f + n;
                ini = i;
                continue;
            }
            i += n;
            continue;
        }
        i += 1;
    }
    out.push(ini..b.len());
    out
}

/// Referências `[^id]` (fora das definições e de código): faixa na fonte e id em caixa baixa.
fn referencias(fonte: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    for (ini, linha) in linhas_de_texto(fonte) {
        let pular = definicao_na_linha(linha).and_then(|_| linha.find("]:")).map_or(0, |f| f + 2);
        for trecho in fora_de_codigo(linha) {
            let mut p = trecho.start.max(pular);
            while p < trecho.end {
                let Some(a) = linha[p..trecho.end].find("[^").map(|a| a + p) else { break };
                let Some(f) = linha[a + 2..trecho.end].find(']').map(|f| f + a + 2) else { break };
                let id = &linha[a + 2..f];
                if !id.is_empty() && !id.contains(char::is_whitespace) && !linha[f + 1..].starts_with(':') {
                    out.push((ini + a..ini + f + 1, id.to_lowercase()));
                }
                p = f + 1;
            }
        }
    }
    out
}

/// Ids das notas na ordem da primeira referência (o número que o Preview mostra é a posição + 1).
pub fn ordem_rodapes(fonte: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, id) in referencias(fonte) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Número da nota `id` (1, 2...) pela ordem da primeira referência; sem referência, depois das referenciadas.
pub fn numero_rodape(fonte: &str, id: &str) -> usize {
    thread_local! {
        /// A última fonte vista e a numeração dela: cada nota e referência do documento pergunta por um número.
        static ULTIMA: RefCell<Option<(String, Vec<String>)>> = const { RefCell::new(None) };
    }
    let id = id.to_lowercase();
    ULTIMA.with_borrow_mut(|ultima| {
        if ultima.as_ref().is_some_and(|(f, _)| f != fonte) {
            *ultima = None;
        }
        let (_, ordem) = ultima.get_or_insert_with(|| (fonte.to_string(), numeracao(fonte)));
        ordem.iter().position(|i| *i == id).unwrap_or(ordem.len()) + 1
    })
}

/// [`ordem_rodapes`] seguida das definições sem referência.
fn numeracao(fonte: &str) -> Vec<String> {
    let mut ordem = ordem_rodapes(fonte);
    for (_, linha) in linhas_de_texto(fonte) {
        if let Some(d) = definicao_na_linha(linha).map(str::to_lowercase) {
            if !ordem.contains(&d) {
                ordem.push(d);
            }
        }
    }
    ordem
}

/// Linha da definição da nota `id`.
pub fn faixa_definicao(fonte: &str, id: &str) -> Option<Range<usize>> {
    let id = id.to_lowercase();
    linhas_de_texto(fonte).into_iter().find(|(_, l)| definicao_na_linha(l).is_some_and(|d| d.to_lowercase() == id)).map(|(i, l)| i..i + l.len())
}

/// Primeira referência à nota `id`.
pub fn faixa_referencia(fonte: &str, id: &str) -> Option<Range<usize>> {
    let id = id.to_lowercase();
    referencias(fonte).into_iter().find(|(_, i)| *i == id).map(|(r, _)| r)
}

/// A definição que começa em `inicio` abre o grupo de notas (a linha anterior com texto não é outra nota nem a
/// continuação recuada de uma)?
pub fn primeira_nota(fonte: &str, inicio: usize) -> bool {
    let antes = &fonte[..inicio.min(fonte.len())];
    for linha in antes.lines().rev() {
        if linha.trim().is_empty() || linha.starts_with("    ") || linha.starts_with('\t') {
            continue;
        }
        return definicao_na_linha(linha).is_none();
    }
    true
}

/// Fórmula em linha de verdade, e não preço (`$5 e $10`): como no Pandoc, o conteúdo não começa nem termina com
/// espaço. `fonte` é o trecho com os cifrões.
pub fn parece_formula(fonte: &str) -> bool {
    let n = fonte.bytes().take_while(|b| *b == b'$').count();
    if n == 0 || fonte.len() < 2 * n + 1 || !fonte.ends_with(&"$".repeat(n)) {
        return false;
    }
    let dentro = &fonte[n..fonte.len() - n];
    !dentro.starts_with(char::is_whitespace) && !dentro.ends_with(char::is_whitespace)
}

/// Fonte que o Preview desenha: `<kbd>`, `<sup>` e `<sub>` em linha viram código em linha marcado ([`MARCA_HTML`]),
/// `<br>` no fim da linha vira quebra forçada e `<details>` na coluna 0 vira o bloco `> [!detalhes]` com o resumo em
/// negrito. Blocos cercados e código em linha ficam como estão.
pub fn fonte_para_previa(fonte: &str) -> String {
    let linhas: Vec<&str> = fonte.split_inclusive('\n').collect();
    let mut out = String::with_capacity(fonte.len());
    let mut cerca: Option<&str> = None;
    let mut i = 0;
    while i < linhas.len() {
        let bruta = linhas[i];
        let linha = bruta.trim_end_matches(['\n', '\r']);
        let fim = &bruta[linha.len()..];
        if consome_cerca(&mut cerca, linha.trim_start()) {
            out.push_str(bruta);
            i += 1;
            continue;
        }
        if let Some(n) = detalhes(&linhas, i) {
            out.push_str(&n.texto);
            i = n.proxima;
            continue;
        }
        let proxima_com_texto = linhas.get(i + 1).is_some_and(|l| !l.trim().is_empty());
        out.push_str(&em_linha(linha, proxima_com_texto));
        out.push_str(fim);
        i += 1;
    }
    out
}

struct Detalhes {
    texto: String,
    proxima: usize,
}

/// `<details>` (com ou sem `open`) na coluna 0 até o `</details>` também na coluna 0.
fn detalhes(linhas: &[&str], i: usize) -> Option<Detalhes> {
    let primeira = linhas[i].trim_end();
    if !(comeca_com(primeira, "<details>") || comeca_com(primeira, "<details ")) {
        return None;
    }
    let fecha = (i..linhas.len()).find(|&j| comeca_com(linhas[j].trim_start(), "</details>"))?;
    // O resumo pode estar na mesma linha do `<details>` ou nas seguintes, até antes do conteúdo.
    let corpo: String = linhas[i..fecha].concat();
    let corpo = corpo.trim_start_matches(|c: char| c != '>').trim_start_matches('>');
    let (resumo, resto) = corpo
        .to_ascii_lowercase()
        .find("<summary>")
        .and_then(|a| {
            let depois = &corpo[a + "<summary>".len()..];
            let f = depois.to_ascii_lowercase().find("</summary>")?;
            Some((depois[..f].trim().to_string(), depois[f + "</summary>".len()..].to_string()))
        })
        .unwrap_or_else(|| (String::new(), corpo.to_string()));
    let resumo = if resumo.is_empty() { "Detalhes".to_string() } else { resumo };
    let mut texto = String::from("> [!detalhes]\n");
    let _ = writeln!(texto, "> **{}**\n>", resumo.replace('\n', " "));
    let mut cerca = false;
    for l in resto.trim_matches('\n').split('\n') {
        let l = l.trim_end_matches('\r');
        let delimita = eh_cerca(l.trim_start());
        if delimita {
            cerca = !cerca;
        }
        if l.trim().is_empty() && !cerca {
            texto.push_str(">\n");
        } else {
            texto.push_str("> ");
            texto.push_str(&if cerca || delimita { l.to_string() } else { em_linha(l, true) });
            texto.push('\n');
        }
    }
    // A linha do `</details>` sai; a seguinte em branco separa o bloco do que vem depois.
    texto.push('\n');
    Some(Detalhes { texto, proxima: fecha + 1 })
}

/// HTML em linha de uma linha fora de blocos cercados.
fn em_linha(linha: &str, proxima_com_texto: bool) -> String {
    let mut out = String::with_capacity(linha.len());
    let mut pos = 0;
    for trecho in fora_de_codigo(linha) {
        out.push_str(&linha[pos..trecho.start]);
        out.push_str(&tags_em_linha(&linha[trecho.clone()]));
        pos = trecho.end;
    }
    out.push_str(&linha[pos..]);
    // `<br>` no fim da linha: a quebra de linha da fonte viraria um espaço no começo da seguinte.
    if proxima_com_texto {
        let sem = out.trim_end();
        let baixa = sem.to_ascii_lowercase();
        for br in ["<br>", "<br/>", "<br />"] {
            if baixa.ends_with(br) {
                let corte = sem.len() - br.len();
                return format!("{}\\", &out[..corte]);
            }
        }
    }
    out
}

fn tags_em_linha(s: &str) -> String {
    if !s.contains('<') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let baixa = s.to_ascii_lowercase();
    let mut i = 0;
    while i < s.len() {
        if s.as_bytes()[i] == b'<' {
            if let Some((tag, dentro, tamanho)) = casar_tag(&s[i..], &baixa[i..]) {
                out.push('`');
                out.push(MARCA_HTML);
                out.push_str(tag);
                out.push(FIM_MARCA_HTML);
                out.push_str(dentro);
                out.push('`');
                i += tamanho;
                continue;
            }
        }
        let c = s[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `<tag>dentro</tag>` no começo de `s` (`baixa` é `s` em caixa baixa): a tag, o conteúdo e o tamanho do trecho todo.
fn casar_tag<'a>(s: &'a str, baixa: &str) -> Option<(&'static str, &'a str, usize)> {
    let (tag, abre, fecha) = TAGS_EM_LINHA.into_iter().find(|(_, abre, _)| baixa.starts_with(abre))?;
    let f = baixa[abre.len()..].find(fecha)?;
    let dentro = &s[abre.len()..abre.len() + f];
    (!dentro.is_empty() && !dentro.contains(['`', '<', '\n'])).then_some((tag, dentro, abre.len() + f + fecha.len()))
}

/// Separa o código em linha marcado por [`fonte_para_previa`]: a tag e o conteúdo.
pub fn html_marcado(valor: &str) -> Option<(&str, &str)> {
    let resto = valor.strip_prefix(MARCA_HTML)?;
    let fim = resto.find(FIM_MARCA_HTML)?;
    Some((&resto[..fim], &resto[fim + FIM_MARCA_HTML.len_utf8()..]))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn titulos_do_sumario() {
        let f = "---\ntitulo: x\n---\n# Guia do **App**\n\n```\n# não é título\n```\n## Instalação [rápida](#x) ##\n#semespaco\n## Guia do App\n    # recuado demais\n";
        let t = titulos(f);
        assert_eq!(t.iter().map(|t| (t.nivel, t.texto.as_str(), t.ancora.as_str())).collect::<Vec<_>>(), [
            (1, "Guia do App", "guia-do-app"),
            (2, "Instalação rápida", "instalação-rápida"),
            (2, "Guia do App", "guia-do-app-1"),
        ]);
        assert_eq!(&f[t[1].faixa.clone()], "## Instalação [rápida](#x) ##");
        assert_eq!(titulo(f, "guia-do-app-1"), Some(t[2].faixa.clone()));
        assert_eq!(titulo(f, "Instalação rápida"), Some(t[1].faixa.clone()));
        assert_eq!(titulo(f, "não-é-título"), None);
        assert_eq!(texto_limpo("Use `cargo` e <kbd>F</kbd>"), "Use cargo e F");
    }

    #[test]
    fn busca_sem_caixa_nem_acento() {
        let t = "Ação e acao; AÇÃO.";
        let r = ocorrencias(t, "acao");
        assert_eq!(r.iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(), ["Ação", "acao", "AÇÃO"]);
        assert!(ocorrencias(t, "").is_empty());
        assert_eq!(ocorrencias("aaaa", "aa").len(), 2);
    }

    #[test]
    fn notas_de_rodape() {
        let f = "Texto[^b] e `[^codigo]` e[^a] de novo[^b].\n\n[^a]: Primeira.\n[^b]: Segunda\n    continua.\n[^sobra]: Sem referência.\n";
        assert_eq!(ordem_rodapes(f), ["b", "a"]);
        assert_eq!(numero_rodape(f, "B"), 1);
        assert_eq!(numero_rodape(f, "a"), 2);
        assert_eq!(numero_rodape(f, "sobra"), 3);
        let d = faixa_definicao(f, "b").unwrap();
        assert_eq!(&f[d.clone()], "[^b]: Segunda");
        assert_eq!(&f[faixa_referencia(f, "a").unwrap()], "[^a]");
        assert!(primeira_nota(f, faixa_definicao(f, "a").unwrap().start));
        assert!(!primeira_nota(f, d.start));
        assert!(!primeira_nota(f, faixa_definicao(f, "sobra").unwrap().start));
    }

    #[test]
    fn formula_ou_preco() {
        assert!(parece_formula("$E = mc^2$"));
        assert!(parece_formula("$$x$$"));
        assert!(!parece_formula("$5 e $"));
        assert!(!parece_formula("$ x$"));
        assert!(!parece_formula("$$"));
    }

    #[test]
    fn html_em_linha_e_detalhes() {
        let f = "Teclas <kbd>Ctrl</kbd>+<KBD>F</KBD>, H<sub>2</sub>O, `<sup>x</sup>` e 2<sup>10</sup>.<br>\nSegue.\n";
        let p = fonte_para_previa(f);
        assert_eq!(
            p,
            "Teclas `\u{E000}kbd\u{E001}Ctrl`+`\u{E000}kbd\u{E001}F`, H`\u{E000}sub\u{E001}2`O, `<sup>x</sup>` e 2`\u{E000}sup\u{E001}10`.\\\nSegue.\n"
        );
        assert_eq!(html_marcado("\u{E000}kbd\u{E001}Ctrl"), Some(("kbd", "Ctrl")));
        let d = "<details>\n<summary>Mais</summary>\n\nCorpo com <kbd>K</kbd>.\n\n```\n<kbd>x</kbd>\n```\n</details>\nDepois\n";
        assert_eq!(
            fonte_para_previa(d),
            "> [!detalhes]\n> **Mais**\n>\n> Corpo com `\u{E000}kbd\u{E001}K`.\n>\n> ```\n> <kbd>x</kbd>\n> ```\n\nDepois\n"
        );
        let cercado = "```html\n<details>\n<kbd>a</kbd>\n```\n";
        assert_eq!(fonte_para_previa(cercado), cercado);
    }
}
