//! As linguagens que a Saúde lê: que arquivos são de cada uma, quanto se lê deles e a árvore de cada texto.
use super::caminho::{extensao, nome_de, pasta_de};
use super::funcoes::{Gramatica, GO, RUST, TS, TSX};
use regex::Regex;
use std::cell::RefCell;
use std::sync::LazyLock;
use tree_sitter::{Language, Parser, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Lingua {
    Rust,
    Go,
    /// `.ts`, `.mts` e `.cts`, que têm `<T>x`, e a gramática com JSX não o lê.
    Ts,
    /// O resto de TypeScript e todo o JavaScript.
    Tsx,
}

/// Até quantos bytes se lê um arquivo de código. O JavaScript que passa de 1 MiB é quase sempre um pacote montado, como o
/// Yarn que o projeto guarda em `.yarn/releases`.
const TETO: u64 = 4 * 1024 * 1024;
const TETO_DO_JS: u64 = 1024 * 1024;

impl Lingua {
    /// A do arquivo, pela extensão. `None` também para o que não é código do projeto: o que está instalado nele
    /// (`node_modules`, mesmo quando o Git o lista) e o que a ferramenta do Go não compila (`testdata` e o que começa por
    /// `_` ou `.`).
    pub(super) fn de(caminho: &str) -> Option<Lingua> {
        let lingua = match extensao(caminho).as_str() {
            "rs" => Lingua::Rust,
            "go" => Lingua::Go,
            "ts" | "mts" | "cts" => Lingua::Ts,
            "tsx" | "js" | "jsx" | "mjs" | "cjs" => Lingua::Tsx,
            _ => return None,
        };
        let fora = match lingua {
            Lingua::Rust => false,
            Lingua::Go => {
                let ignorada = |parte: &str| parte == "testdata" || parte.starts_with(['_', '.']);
                pasta_de(caminho).split('/').any(ignorada) || nome_de(caminho).starts_with(['_', '.'])
            }
            Lingua::Ts | Lingua::Tsx => caminho.split('/').any(|pasta| pasta == "node_modules"),
        };
        (!fora).then_some(lingua)
    }

    pub(super) fn e_ts(self) -> bool {
        matches!(self, Lingua::Ts | Lingua::Tsx)
    }

    pub(super) fn teto(self) -> u64 {
        if self == Lingua::Tsx { TETO_DO_JS } else { TETO }
    }

    pub(super) fn gramatica(self) -> &'static Gramatica {
        match self {
            Lingua::Rust => &RUST,
            Lingua::Go => &GO,
            Lingua::Ts => &TS,
            Lingua::Tsx => &TSX,
        }
    }

    /// A árvore de `texto`, já com o que a gramática não sabe ler trocado por algo do mesmo tamanho, que ela sabe: as
    /// posições são as de `texto`.
    pub(super) fn analisar(self, texto: &str) -> Option<Tree> {
        match self {
            Lingua::Go => com_new_de_valor(texto).or_else(|| arvore_de(self, texto.as_bytes())),
            Lingua::Tsx => {
                let arvore = arvore_de(self, texto.as_bytes())?;
                let refeita = arvore.root_node().has_error().then(|| sem_e_comercial(texto)).flatten();
                Some(refeita.unwrap_or(arvore))
            }
            Lingua::Rust | Lingua::Ts => arvore_de(self, texto.as_bytes()),
        }
    }
}

fn parser(gramatica: Language) -> RefCell<Parser> {
    let mut parser = Parser::new();
    parser.set_language(&gramatica).expect("a gramática é da versão do tree-sitter");
    RefCell::new(parser)
}

fn arvore_de(lingua: Lingua, texto: &[u8]) -> Option<Tree> {
    // Um `Parser` por thread e por gramática, reaproveitado.
    thread_local! {
        static PARSERS: [RefCell<Parser>; 4] = [
            parser(tree_sitter_rust::LANGUAGE.into()),
            parser(tree_sitter_go::LANGUAGE.into()),
            parser(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
            parser(tree_sitter_typescript::LANGUAGE_TSX.into()),
        ];
    }
    PARSERS.with(|parsers| parsers[lingua as usize].borrow_mut().parse(texto, None))
}

/// Desde o Go 1.26 o `new` também aceita um valor (`new(500)`, `new(T(x))`), e a gramática só conhece o tipo: o erro se
/// espalharia pelo arquivo. Vale a árvore de uma cópia em que esses `new` são um identificador comum, se nela não sobrar
/// erro. `None` quando não há nenhum deles, ou quando o arquivo tem outro erro.
fn com_new_de_valor(texto: &str) -> Option<Tree> {
    let com_valor = news_com_valor(texto);
    if com_valor.is_empty() {
        return None;
    }
    let mut copia = texto.as_bytes().to_vec();
    for em in com_valor {
        copia[em..em + 3].copy_from_slice(b"NEW");
    }
    arvore_de(Lingua::Go, &copia).filter(|a| !a.root_node().has_error())
}

/// O byte de cada `new` chamado com um valor, ou seja, com o que a gramática não aceita como tipo. Acha os `new(` nos
/// tokens, e não na árvore com erro, em que o trecho errado pode ser o arquivo todo.
fn news_com_valor(texto: &str) -> Vec<usize> {
    let bytes = texto.as_bytes();
    let mut achados = Vec::new();
    // Os parênteses abertos: o `new` de que cada um é, e se há outro `new(` dentro.
    let mut abertos: Vec<(Option<usize>, bool)> = Vec::new();
    // O token de antes: se é um ponto (`x.new` é um método) e, se é um `new`, onde ele começa.
    let (mut ponto, mut novo) = (false, None);
    let mut i = 0;
    while i < bytes.len() {
        let inicio = i;
        let (fim, token) = trecho_em(texto, inicio);
        i = fim;
        if !token {
            continue;
        }
        let era_novo = novo;
        novo = (!ponto && bytes.get(inicio..fim) == Some(b"new")).then_some(inicio);
        ponto = bytes[inicio] == b'.';
        if bytes[inicio] == b'(' {
            abertos.push((era_novo, false));
        } else if let Some((deste, tem_outro)) = abertos.pop_if(|_| bytes[inicio] == b')') {
            // O que tem outro `new(` dentro é um valor (`new(T{p: new(5)})`): só o mais interno se analisa, e nada se lê
            // duas vezes, por mais fundo que seja.
            achados.extend(deste.filter(|&em| tem_outro || !aceita_tipo(&texto[em..fim])));
            if let Some(de_fora) = abertos.last_mut().filter(|_| tem_outro || deste.is_some()) {
                de_fora.1 = true;
            }
        }
    }
    achados
}

/// Onde acaba o que começa em `i` num texto de Go, e se é um token: espaço e comentário não são.
fn trecho_em(texto: &str, i: usize) -> (usize, bool) {
    let bytes = texto.as_bytes();
    // O fim do que vai até `fim`, inclusive; sem ele, o do texto.
    let ate = |de: usize, fim: &str| texto.get(de..).and_then(|resto| resto.find(fim)).map_or(bytes.len(), |n| de + n + fim.len());
    match bytes[i] {
        b if b.is_ascii_whitespace() => (i + 1, false),
        b'/' if bytes[i..].starts_with(b"//") => (ate(i, "\n"), false),
        b'/' if bytes[i..].starts_with(b"/*") => (ate(i + 2, "*/"), false),
        b'`' => (ate(i + 1, "`"), true),
        aspa @ (b'"' | b'\'') => (fim_da_string(bytes, i, aspa), true),
        b if de_nome(b) => (i + bytes[i..].iter().take_while(|&&b| de_nome(b)).count(), true),
        _ => (i + 1, true),
    }
}

/// O byte depois da string aberta em `i` por `aspa`. Sem fim, ela acaba com a linha.
fn fim_da_string(bytes: &[u8], i: usize, aspa: u8) -> usize {
    let mut i = i + 1;
    while i < bytes.len() && bytes[i] != aspa && bytes[i] != b'\n' {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    i + 1
}

/// Se o byte é de um identificador ou de um número.
fn de_nome(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || !b.is_ascii()
}

/// Se a gramática entende `chamada`, um `new(…)` inteiro.
fn aceita_tipo(chamada: &str) -> bool {
    arvore_de(Lingua::Go, format!("package p\nvar _ = {chamada}\n").as_bytes()).is_some_and(|a| !a.root_node().has_error())
}

/// A árvore do texto com cada `&` de um atributo (`href="?x=1&y=2"`) trocado por uma letra. Ali o `&` solto é texto, mas a
/// gramática o toma pelo começo de um `&amp;`, e o erro se espalha pela declaração em volta. A troca não muda posição
/// nenhuma, e só vale se todo `&` trocado caiu mesmo num texto: num código (`a = "x" & b`), a árvore seria de outro
/// programa.
fn sem_e_comercial(texto: &str) -> Option<Tree> {
    static ATRIBUTO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"=\s*(?:"[^"]*"|'[^']*')"#).expect("a expressão é fixa"));
    let mut bytes = texto.as_bytes().to_vec();
    let mut trocados = Vec::new();
    for atributo in ATRIBUTO.find_iter(texto) {
        trocados.extend(atributo.range().filter(|&i| bytes[i] == b'&'));
    }
    if trocados.is_empty() {
        return None;
    }
    for &i in &trocados {
        bytes[i] = b'_';
    }
    let arvore = arvore_de(Lingua::Tsx, &bytes)?;
    let e_texto = |&i: &usize| {
        let no = arvore.root_node().descendant_for_byte_range(i, i + 1);
        no.is_some_and(|no| matches!(no.kind(), "string_fragment" | "jsx_text" | "comment" | "regex_pattern"))
    };
    trocados.iter().all(e_texto).then_some(arvore)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cada_arquivo_na_sua_linguagem_e_o_instalado_em_nenhuma() {
        for (caminho, lingua) in [
            ("src/a.rs", Some(Lingua::Rust)),
            ("a.go", Some(Lingua::Go)),
            ("a.MTS", Some(Lingua::Ts)),
            ("a.d.ts", Some(Lingua::Ts)),
            ("a.mjs", Some(Lingua::Tsx)),
            ("a.py", None),
            ("Makefile", None),
            ("p/node_modules/x/a.js", None),
            ("p/testdata/a.go", None),
            ("_rascunho.go", None),
            ("_rascunho.ts", Some(Lingua::Ts)),
        ] {
            assert_eq!(Lingua::de(caminho), lingua, "{caminho}");
        }
    }

    #[test]
    fn so_o_new_com_valor_e_trocado_e_os_de_tipo_seguem_lidos() {
        let com_erro = |corpo: &str| Lingua::Go.analisar(&format!("package m\nvar ação = {corpo}\n")).unwrap().root_node().has_error();
        // No mesmo arquivo, os de tipo, que trocados dariam erro.
        for tipo in ["new([]int)", "new(map[string]int)", "new(chan int)", "new(struct{ a int })", "new(func(int) string)", "new(*[2]a.T)", "new(a.T[int])"] {
            assert!(!com_erro(&format!("f({tipo}, \"é\", new(500))")), "{tipo}");
        }
        for valor in ["\"new(\"", "`)`", "')'", "/* ) */ 5", "-5", "int64(42)", "a.b.c", "T{p: new([]int), q: new(5)}", "func() *int { return new(int) }()"] {
            assert!(!com_erro(&format!("[]any{{new([]int), new({valor}), new(T)}}")), "{valor}");
        }
        // O `new` dentro de texto ou de comentário e o de um método não são o da linguagem.
        assert_eq!(news_com_valor("x.new(5); a(\"new(5)\", `new(5)`) // new(5)\n/* new(5) */ renew(5) new(5"), Vec::<usize>::new());
        assert_eq!(news_com_valor("é new(5) + new(T) + new(T{new(int)})"), [3, 21]);
        // Com outro erro no arquivo, a árvore é a do texto como está.
        let texto = "package m\nfunc f() { g(new(500)) }\nfunc h( {\n";
        assert_eq!(Lingua::Go.analisar(texto).unwrap().root_node().to_sexp(), arvore_de(Lingua::Go, texto.as_bytes()).unwrap().root_node().to_sexp());
    }

    #[test]
    fn o_e_comercial_solto_num_atributo_e_texto_e_o_de_codigo_nao() {
        let com_erro = |texto: &str| Lingua::Tsx.analisar(texto).unwrap().root_node().has_error();
        assert!(!com_erro("const T = () => <a href=\"https://t.io/?x=1&b=2&amp;c=3&z\" title='a&b'>{f(b & 1)}</a>;\n"));
        assert!(com_erro("const T = () => <p>x = 'y</p>;\nconst n = b & 1;\nf('a');\nlet x: = ;\n"));
    }
}
