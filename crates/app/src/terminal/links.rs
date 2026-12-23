//! Acha URLs e caminhos de arquivo numa linha lógica do terminal (porte de `src/terminal/term-link-parse.ts`). As
//! posições são índices de `char`, que é como a linha do terminal é montada.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Url { inicio: usize, fim: usize, url: String },
    Caminho { inicio: usize, fim: usize, caminho: String, linha: Option<u32>, coluna: Option<u32> },
}

impl Link {
    pub fn intervalo(&self) -> (usize, usize) {
        match self {
            Link::Url { inicio, fim, .. } | Link::Caminho { inicio, fim, .. } => (*inicio, *fim),
        }
    }
}

/// `\w` do JavaScript sem a flag `u`: só ASCII.
fn palavra(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `[\w.\-@+~$%#]`, um caractere de segmento de caminho.
fn de_segmento(c: char) -> bool {
    palavra(c) || ".-@+~$%#".contains(c)
}

fn separador(c: char) -> bool {
    c == '\\' || c == '/'
}

/// O que não pode vir logo antes do começo de um caminho: impede começar no meio de outro token.
fn bloqueia_inicio(c: char) -> bool {
    de_segmento(c) || separador(c) || c == ':'
}

fn fim_de_url(c: char) -> bool {
    c.is_whitespace() || "<>\"'`".contains(c)
}

/// URL sem a pontuação final; `)` fica se fecha um `(` da própria URL.
fn aparar_url(url: &[char]) -> usize {
    let mut fim = url.len();
    while fim > 0 {
        let ultimo = url[fim - 1];
        if !".,;:!?'\"`])}>".contains(ultimo) {
            break;
        }
        if ultimo == ')' {
            let abre = url[..fim].iter().filter(|&&c| c == '(').count();
            let fecha = url[..fim].iter().filter(|&&c| c == ')').count();
            if abre >= fecha {
                break;
            }
        }
        fim -= 1;
    }
    fim
}

fn digitos(t: &[char], i: usize) -> usize {
    let mut j = i;
    while j < t.len() && t[j].is_ascii_digit() {
        j += 1;
    }
    j
}

/// O número que começa em `i`: onde ele acaba e o valor, `None` se não cabe em 32 bits. Sem dígito em `i`, `None`.
fn numero_em(t: &[char], i: usize) -> Option<(usize, Option<u32>)> {
    let fim = digitos(t, i);
    (fim > i).then(|| (fim, t[i..fim].iter().collect::<String>().parse().ok()))
}

/// O corpo do caminho a partir de `i` (sem prefixo): segmentos separados por uma barra, terminando num segmento.
fn corpo(t: &[char], mut i: usize) -> Option<usize> {
    let mut fim = None;
    loop {
        let comeco = i;
        while i < t.len() && de_segmento(t[i]) {
            i += 1;
        }
        if i == comeco {
            return fim;
        }
        fim = Some(i);
        if i + 1 < t.len() && separador(t[i]) && de_segmento(t[i + 1]) {
            i += 1;
        } else {
            return fim;
        }
    }
}

/// Onde acaba a posição escrita depois de um caminho, a linha e a coluna.
type Posicao = (usize, Option<u32>, Option<u32>);

/// `l`, `l:c` ou `l-l2` a partir de `i`, depois do `:`.
fn posicao_com_dois_pontos(t: &[char], i: usize) -> Option<Posicao> {
    let (fim, linha) = numero_em(t, i)?;
    let segundo = t.get(fim).filter(|&&c| c == ':' || c == '-').and_then(|_| numero_em(t, fim + 1));
    Some(match segundo {
        Some((fim_do_segundo, numero)) => (fim_do_segundo, linha, numero.filter(|_| t[fim] == ':')),
        None => (fim, linha, None),
    })
}

/// `l)` ou `l,c)` a partir de `i`, depois do `(`.
fn posicao_entre_parenteses(t: &[char], i: usize) -> Option<Posicao> {
    let (fim, linha) = numero_em(t, i)?;
    match t.get(fim)? {
        ')' => Some((fim + 1, linha, None)),
        ',' => {
            let espaco = t.get(fim + 1).is_some_and(|c| c.is_whitespace());
            let (fim, coluna) = numero_em(t, fim + 1 + usize::from(espaco))?;
            (t.get(fim) == Some(&')')).then_some((fim + 1, linha, coluna))
        }
        _ => None,
    }
}

/// Um caminho achado no texto.
struct Casado {
    fim_caminho: usize,
    /// O mesmo que `fim_caminho` quando não há posição depois dele.
    fim: usize,
    linha: Option<u32>,
    coluna: Option<u32>,
}

/// Casamento do caminho em `i`, com a posição: `:l`, `:l:c`, `:l-l2` ou `(l,c)`.
fn casar_caminho(t: &[char], i: usize) -> Option<Casado> {
    let mut prefixos = Vec::new();
    if i + 2 < t.len() && t[i].is_ascii_alphabetic() && t[i + 1] == ':' && separador(t[i + 2]) {
        prefixos.push(i + 3);
    }
    let pontos = t[i..].iter().take(2).take_while(|&&c| c == '.').count();
    for n in (1..=pontos).rev() {
        if i + n < t.len() && separador(t[i + n]) {
            prefixos.push(i + n + 1);
        }
    }
    prefixos.push(i);
    let fim_caminho = prefixos.into_iter().find_map(|p| corpo(t, p))?;
    let posicao = match t.get(fim_caminho) {
        Some(':') => posicao_com_dois_pontos(t, fim_caminho + 1),
        Some('(') => posicao_entre_parenteses(t, fim_caminho + 1),
        _ => None,
    };
    let (fim, linha, coluna) = posicao.unwrap_or((fim_caminho, None, None));
    Some(Casado { fim_caminho, fim, linha, coluna })
}

fn tem_extensao(p: &[char]) -> bool {
    // `\.[A-Za-z]\w{0,9}$`
    let Some(ponto) = p.iter().rposition(|&c| c == '.') else { return false };
    let ext = &p[ponto + 1..];
    !ext.is_empty() && ext.len() <= 10 && ext[0].is_ascii_alphabetic() && ext.iter().all(|&c| palavra(c))
}

/// Onde acaba o `http://` ou `https://` que começa em `i`; `None` se não há um ali ou se ele é o fim de outra palavra.
fn depois_do_esquema(t: &[char], i: usize) -> Option<usize> {
    if i > 0 && palavra(t[i - 1]) {
        return None;
    }
    let esquema = ["http://", "https://"].into_iter().find(|e| t[i..].iter().copied().take(e.len()).eq(e.chars()))?;
    Some(i + esquema.len())
}

fn urls(t: &[char]) -> Vec<Link> {
    let mut saida = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let fim_do_texto = depois_do_esquema(t, i).and_then(|corpo| {
            let n = t[corpo..].iter().take_while(|&&c| !fim_de_url(c)).count();
            (n > 0).then_some(corpo + n)
        });
        let Some(proximo) = fim_do_texto else {
            i += 1;
            continue;
        };
        let fim = i + aparar_url(&t[i..proximo]);
        if fim - i > "https://".len() {
            saida.push(Link::Url { inicio: i, fim, url: t[i..fim].iter().collect() });
        }
        i = proximo;
    }
    saida
}

/// O link do que casou em `inicio`; `None` se é só uma palavra ou só pontos.
fn link_do_caminho(t: &[char], inicio: usize, casado: &Casado) -> Option<Link> {
    let &Casado { fim_caminho, mut fim, linha, coluna } = casado;
    let mut caminho = &t[inicio..fim_caminho];
    // Sem posição depois, o ponto e o hífen do fim são da frase.
    if fim == fim_caminho {
        while let [resto @ .., '.' | '-'] = caminho {
            caminho = resto;
        }
        fim = inicio + caminho.len();
    }
    let sem_barra = match caminho {
        [resto @ .., '\\' | '/'] => resto,
        _ => caminho,
    };
    let de_arquivo = caminho.iter().any(|&c| separador(c)) || tem_extensao(caminho);
    let link = Link::Caminho { inicio, fim, caminho: caminho.iter().collect(), linha, coluna };
    (de_arquivo && !matches!(sem_barra, ['.'] | ['.', '.'])).then_some(link)
}

pub fn achar_links(texto: &str) -> Vec<Link> {
    let t: Vec<char> = texto.chars().collect();
    let urls = urls(&t);
    let em_url = |p: usize| urls.iter().any(|l| (l.intervalo().0..l.intervalo().1).contains(&p));
    let mut caminhos = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let livre = i == 0 || !bloqueia_inicio(t[i - 1]);
        let Some(casado) = livre.then(|| casar_caminho(&t, i)).flatten() else {
            i += 1;
            continue;
        };
        if !em_url(i) {
            caminhos.extend(link_do_caminho(&t, i, &casado));
        }
        i = casado.fim.max(i + 1);
    }
    let mut saida = urls;
    saida.extend(caminhos);
    saida.sort_by_key(|l| l.intervalo().0);
    saida
}

/// `.` e `..` resolvidos; `None` se sobe acima do começo.
fn normalizar(segmentos: &[&str]) -> Option<Vec<String>> {
    let mut saida: Vec<String> = Vec::new();
    for s in segmentos {
        match *s {
            "" | "." => {}
            ".." => {
                saida.pop()?;
            }
            outro => saida.push(outro.to_string()),
        }
    }
    Some(saida)
}

/// Absoluto com `/`, ou relativo a `raiz` normalizado. `None` se relativo sem raiz ou se sai acima da unidade.
pub fn resolver_caminho(caminho: &str, raiz: Option<&str>) -> Option<String> {
    let p = caminho.replace('\\', "/");
    let b = p.as_bytes();
    let absoluto = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/';
    let abs = if absoluto {
        p
    } else {
        let raiz = raiz?.replace('\\', "/");
        format!("{}/{}", raiz.trim_end_matches('/'), p)
    };
    let mut partes = abs.split('/');
    let unidade = partes.next()?.to_string();
    let resto: Vec<&str> = partes.collect();
    let mut tudo = vec![unidade];
    tudo.extend(normalizar(&resto)?);
    Some(tudo.join("/"))
}

pub fn eh_url_web(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

#[cfg(test)]
mod testes {
    // Porte de tests/check-term-links.mjs.
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Um {
        Caminho { caminho: String, linha: Option<u32>, coluna: Option<u32>, texto: String },
        Url { url: String, texto: String },
    }

    fn um(texto: &str) -> Um {
        let links = achar_links(texto);
        assert_eq!(links.len(), 1, "{texto}: {links:?}");
        let chars: Vec<char> = texto.chars().collect();
        let fatia = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
        match links.into_iter().next().unwrap() {
            Link::Url { inicio, fim, url } => Um::Url { url, texto: fatia(inicio, fim) },
            Link::Caminho { inicio, fim, caminho, linha, coluna } => Um::Caminho { caminho, linha, coluna, texto: fatia(inicio, fim) },
        }
    }

    fn cam(caminho: &str, linha: Option<u32>, coluna: Option<u32>, texto: &str) -> Um {
        Um::Caminho { caminho: caminho.into(), linha, coluna, texto: texto.into() }
    }

    fn texto(u: Um) -> String {
        match u {
            Um::Caminho { texto, .. } | Um::Url { texto, .. } => texto,
        }
    }

    #[test]
    fn relativos() {
        assert_eq!(um("veja src/app.tsx agora"), cam("src/app.tsx", None, None, "src/app.tsx"));
        assert_eq!(um("./src/app.tsx"), cam("./src/app.tsx", None, None, "./src/app.tsx"));
        assert_eq!(um("em ..\\x\\y.ts"), cam("..\\x\\y.ts", None, None, "..\\x\\y.ts"));
        assert_eq!(um("README.md"), cam("README.md", None, None, "README.md"));
    }

    #[test]
    fn absolutos_do_windows() {
        assert!(matches!(um("D:\\orquestrador\\src\\app.tsx"), Um::Caminho { caminho, .. } if caminho == "D:\\orquestrador\\src\\app.tsx"));
        assert!(matches!(um("at (D:/orquestrador/src/app.tsx:3:4)"), Um::Caminho { caminho, .. } if caminho == "D:/orquestrador/src/app.tsx"));
    }

    #[test]
    fn sufixos_de_posicao() {
        assert_eq!(um("src/a.ts:12"), cam("src/a.ts", Some(12), None, "src/a.ts:12"));
        assert_eq!(um("src/a.ts:12:5"), cam("src/a.ts", Some(12), Some(5), "src/a.ts:12:5"));
        assert_eq!(um("src/a.ts(12,5)"), cam("src/a.ts", Some(12), Some(5), "src/a.ts(12,5)"));
        assert_eq!(um("src/a.ts:12-20"), cam("src/a.ts", Some(12), None, "src/a.ts:12-20"));
    }

    #[test]
    fn pontuacao_final() {
        for t in ["src/a.ts.", "src/a.ts,", "(src/a.ts)", "'src/a.ts'", "\"src/a.ts\"", "`src/a.ts`"] {
            assert_eq!(texto(um(t)), "src/a.ts", "{t}");
        }
        assert_eq!(texto(um("src/a.ts:3.")), "src/a.ts:3");
    }

    #[test]
    fn urls() {
        assert_eq!(
            um("abra https://example.com/a?b=1."),
            Um::Url { url: "https://example.com/a?b=1".into(), texto: "https://example.com/a?b=1".into() }
        );
        assert!(matches!(um("(veja https://example.com/x)"), Um::Url { url, .. } if url == "https://example.com/x"));
        assert!(matches!(um("https://en.wikipedia.org/wiki/A_(b)"), Um::Url { url, .. } if url == "https://en.wikipedia.org/wiki/A_(b)"));
        assert!(matches!(um("http://localhost:5173/src/a.ts,"), Um::Url { url, .. } if url == "http://localhost:5173/src/a.ts"));
    }

    #[test]
    fn texto_sem_link() {
        for t in ["", "olá mundo", "versão 1.5 e 2.0", "a: b", "..."] {
            assert_eq!(achar_links(t), vec![], "{t}");
        }
    }

    #[test]
    fn resolucao() {
        assert_eq!(resolver_caminho("./src/../a.ts", Some("D:\\proj")).as_deref(), Some("D:/proj/a.ts"));
        assert_eq!(resolver_caminho("D:\\x\\y.ts", Some("C:\\p")).as_deref(), Some("D:/x/y.ts"));
        assert_eq!(resolver_caminho("a.ts", None), None);
        assert_eq!(resolver_caminho("../../a", Some("C:/p")), None);
    }
}
