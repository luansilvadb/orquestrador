//! Diferença por palavra do comparador, como o `lineDiffType: 'word-alt'` do `@pierre/diffs` 1.2.12: o
//! `diffWordsWithSpace` do jsdiff 9 (Myers sobre palavras, espaços e pontuação) e a junção do `pushOrJoinSpan`, que cola
//! num só realce as mudanças separadas por um caractere igual. Devolve as faixas (em bytes) a realçar em cada linha.
use std::ops::Range;

/// Linhas maiores que isto (unidades UTF-16, como o `length` do JavaScript) não ganham realce por palavra.
pub const MAX_LINHA: usize = 1000;

fn letra(c: char) -> bool {
    matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '\u{AD}' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2C6}'
        | '\u{2C8}'..='\u{2D7}' | '\u{2DE}'..='\u{2FF}' | '\u{1E00}'..='\u{1EFF}')
}

/// Espaço que não é quebra de linha (`[^\S\n\r]`).
fn espaco(c: char) -> bool {
    c.is_whitespace() && c != '\n' && c != '\r'
}

/// O `tokenize` do `WordsWithSpaceDiff`: `(\r?\n)|[letras]+|[^\S\n\r]+|[^letras]`.
pub fn fichas(texto: &str) -> Vec<&str> {
    let mut v = Vec::new();
    let mut it = texto.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let mut fim = i + c.len_utf8();
        if c == '\r' && matches!(it.peek(), Some((_, '\n'))) {
            fim += 1;
            it.next();
        } else if letra(c) {
            while let Some(&(j, d)) = it.peek() {
                if !letra(d) {
                    break;
                }
                fim = j + d.len_utf8();
                it.next();
            }
        } else if espaco(c) {
            while let Some(&(j, d)) = it.peek() {
                if !espaco(d) {
                    break;
                }
                fim = j + d.len_utf8();
                it.next();
            }
        }
        v.push(&texto[i..fim]);
    }
    v
}

/// Um componente do resultado: `n` fichas seguidas iguais, incluídas ou removidas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Componente {
    pub n: usize,
    pub incluida: bool,
    pub removida: bool,
}

#[derive(Clone, Copy)]
struct No {
    comp: Componente,
    anterior: Option<usize>,
}

#[derive(Clone, Copy)]
struct Caminho {
    antigo: isize,
    ultimo: Option<usize>,
}

/// Os caminhos do Myers sobre as fichas dos dois lados.
struct Busca<'a> {
    antigas: &'a [&'a str],
    novas: &'a [&'a str],
    nos: Vec<No>,
}

impl Busca<'_> {
    /// Anda pelas fichas iguais à frente de `c`, na `diagonal`; devolve onde ele fica no lado novo.
    fn extrair(&mut self, c: &mut Caminho, diagonal: isize) -> isize {
        let novo = c.antigo - diagonal;
        let (antigas, novas) = (&self.antigas[(c.antigo + 1) as usize..], &self.novas[(novo + 1) as usize..]);
        let comuns = novas.iter().zip(antigas).take_while(|(n, a)| n == a).count();
        if comuns > 0 {
            self.nos.push(No { comp: Componente { n: comuns, incluida: false, removida: false }, anterior: c.ultimo });
            c.ultimo = Some(self.nos.len() - 1);
        }
        c.antigo += comuns as isize;
        novo + comuns as isize
    }

    /// O caminho `c` com mais uma ficha incluída ou removida.
    fn somar(&mut self, c: Caminho, removida: bool) -> Caminho {
        let incluida = !removida;
        let (n, anterior) = match c.ultimo.map(|i| self.nos[i]) {
            Some(u) if u.comp.incluida == incluida && u.comp.removida == removida => (u.comp.n + 1, u.anterior),
            _ => (1, c.ultimo),
        };
        self.nos.push(No { comp: Componente { n, incluida, removida }, anterior });
        Caminho { antigo: c.antigo + isize::from(removida), ultimo: Some(self.nos.len() - 1) }
    }

    /// O passo até a diagonal `d`: da de baixo, removendo uma ficha, ou da de cima, incluindo uma. `None` se nenhum cabe.
    fn avancar(&mut self, de_baixo: Option<Caminho>, de_cima: Option<Caminho>, d: isize) -> Option<Caminho> {
        let (n_novo, n_antigo) = (self.novas.len() as isize, self.antigas.len() as isize);
        let remover = de_baixo.filter(|c| c.antigo + 1 < n_antigo);
        let incluir = de_cima.filter(|c| (0..n_novo).contains(&(c.antigo - d)));
        match (remover, incluir) {
            (Some(r), Some(i)) if r.antigo < i.antigo => Some(self.somar(i, false)),
            (Some(r), _) => Some(self.somar(r, true)),
            (None, Some(i)) => Some(self.somar(i, false)),
            (None, None) => None,
        }
    }

    /// Os componentes do caminho que acaba no nó `ultimo`, do começo ao fim.
    fn construir(&self, ultimo: Option<usize>) -> Vec<Componente> {
        let mut v: Vec<Componente> =
            std::iter::successors(ultimo, |&i| self.nos[i].anterior).map(|i| self.nos[i].comp).collect();
        v.reverse();
        v
    }
}

/// O `Diff.diffWithOptionsObj` do jsdiff, com os mesmos desempates, sobre fichas já separadas.
pub fn componentes(antigas: &[&str], novas: &[&str]) -> Vec<Componente> {
    let (n_novo, n_antigo) = (novas.len() as isize, antigas.len() as isize);
    let max = n_novo + n_antigo;
    let mut busca = Busca { antigas, novas, nos: Vec::new() };
    // `bestPath[k]` com k de -max a max.
    let mut melhor: Vec<Option<Caminho>> = vec![None; 2 * max as usize + 3];
    let ix = |k: isize| (k + max + 1) as usize;
    let mut inicio = Caminho { antigo: -1, ultimo: None };
    let novo = busca.extrair(&mut inicio, 0);
    if inicio.antigo + 1 >= n_antigo && novo + 1 >= n_novo {
        return busca.construir(inicio.ultimo);
    }
    melhor[ix(0)] = Some(inicio);
    let (mut min_d, mut max_d) = (isize::MIN, isize::MAX);
    for edicao in 1..=max {
        let mut d = min_d.max(-edicao);
        while d <= max_d.min(edicao) {
            let (de_baixo, de_cima) = (melhor[ix(d - 1)].take(), melhor[ix(d + 1)]);
            melhor[ix(d)] = busca.avancar(de_baixo, de_cima, d);
            if let Some(caminho) = &mut melhor[ix(d)] {
                let novo = busca.extrair(caminho, d);
                let (fim_antigo, fim_novo) = (caminho.antigo + 1 >= n_antigo, novo + 1 >= n_novo);
                if fim_antigo && fim_novo {
                    return busca.construir(caminho.ultimo);
                }
                if fim_antigo {
                    max_d = max_d.min(d - 1);
                }
                if fim_novo {
                    min_d = min_d.max(d + 1);
                }
            }
            d += 2;
        }
    }
    Vec::new()
}

/// Um pedaço do `lineDiff`: o texto e se é igual, incluído ou removido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parte<'a> {
    pub valor: &'a str,
    pub incluida: bool,
    pub removida: bool,
}

/// `diffWordsWithSpace(antiga, nova)`: as partes com o texto, como o `buildValues` do jsdiff.
pub fn diferenca<'a>(antiga: &'a str, nova: &'a str) -> Vec<Parte<'a>> {
    let (fa, fn_) = (fichas(antiga), fichas(nova));
    let mut v = Vec::new();
    // Por lado, a próxima ficha e o byte onde ela começa: as fichas são fatias contíguas da linha, desde o início.
    let (mut pa, mut pn) = (0usize, 0usize);
    let (mut ba, mut bn) = (0usize, 0usize);
    let bytes = |f: &[&str]| f.iter().map(|x| x.len()).sum::<usize>();
    for c in componentes(&fa, &fn_) {
        if c.removida {
            let t = bytes(&fa[pa..pa + c.n]);
            v.push(Parte { valor: &antiga[ba..ba + t], incluida: false, removida: true });
            pa += c.n;
            ba += t;
        } else {
            let t = bytes(&fn_[pn..pn + c.n]);
            v.push(Parte { valor: &nova[bn..bn + t], incluida: c.incluida, removida: false });
            pn += c.n;
            bn += t;
            if !c.incluida {
                ba += bytes(&fa[pa..pa + c.n]);
                pa += c.n;
            }
        }
    }
    v
}

/// `pushOrJoinSpan` com `enableJoin`: (realçado, comprimento em bytes).
fn juntar(v: &mut Vec<(bool, usize)>, valor: &str, neutro: bool, ultimo: bool) {
    match v.last_mut() {
        // Igual depois de igual, mudança depois de mudança, ou um caractere igual entre mudanças: cola no anterior.
        Some(u) if !ultimo && (neutro != u.0 || (neutro && valor.encode_utf16().count() == 1 && u.0)) => u.1 += valor.len(),
        _ => v.push((!neutro, valor.len())),
    }
}

/// Faixas realçadas da linha removida e da incluída, pareadas (o `computeLineDiffDecorations` com `word-alt`).
pub fn realces(antiga: &str, nova: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if antiga.encode_utf16().count() > MAX_LINHA || nova.encode_utf16().count() > MAX_LINHA {
        return (Vec::new(), Vec::new());
    }
    let partes = diferenca(antiga, nova);
    let (mut d, mut a) = (Vec::new(), Vec::new());
    let n = partes.len();
    for (i, p) in partes.iter().enumerate() {
        let ultimo = i + 1 == n;
        if !p.incluida && !p.removida {
            juntar(&mut d, p.valor, true, ultimo);
            juntar(&mut a, p.valor, true, ultimo);
        } else if p.removida {
            juntar(&mut d, p.valor, false, ultimo);
        } else {
            juntar(&mut a, p.valor, false, ultimo);
        }
    }
    let faixas = |v: Vec<(bool, usize)>| {
        let mut pos = 0;
        let mut out = Vec::new();
        for (realce, n) in v {
            if realce {
                out.push(pos..pos + n);
            }
            pos += n;
        }
        out
    };
    (faixas(d), faixas(a))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn fichas_como_o_jsdiff() {
        assert_eq!(fichas("let  x=élan_1;"), ["let", "  ", "x", "=", "élan_1", ";"]);
        assert_eq!(fichas("a\r\nb"), ["a", "\r\n", "b"]);
    }

    // Esperados gerados com `diffWordsWithSpace` do jsdiff 9 e `pushOrJoinSpan` do `@pierre/diffs` 1.2.12.
    #[test]
    fn partes_do_diff_words_with_space() {
        let p = diferenca("import { a, b } from 'x';", "import { a, c, b } from 'x';");
        let t: Vec<_> = p.iter().map(|p| (p.valor, p.incluida, p.removida)).collect();
        assert_eq!(t, [("import { a, ", false, false), ("c, ", true, false), ("b } from 'x';", false, false)]);
        let p = diferenca("foo.bar", "baz.qux");
        let t: Vec<_> = p.iter().map(|p| (p.valor, p.incluida, p.removida)).collect();
        assert_eq!(t, [("foo", false, true), ("baz", true, false), (".", false, false), ("bar", false, true), ("qux", true, false)]);
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init, clippy::type_complexity)]
    fn word_alt_como_o_pierre() {
        let casos: [(&str, &str, &[Range<usize>], &[Range<usize>]); 6] = [
            ("foo.bar", "baz.qux", &[0..7], &[0..4, 4..7]),
            ("  antes", "  depois", &[2..7], &[2..8]),
            ("a = 1; b = 2;", "a = 3; b = 4;", &[4..5, 11..12], &[4..5, 11..12]),
            ("useLayoutEffect, useRef,", "useLayoutEffect, useMemo, useRef,", &[], &[17..26]),
            ("import { Columns2, Ellipsis, Pin, X } from 'lucide-react';", "import { ChevronDown, Columns2, Ellipsis, Pin, X } from 'lucide-react';", &[], &[9..22]),
            ("const total = soma(a, b) * 2;", "let total = soma(a, c) / 2; // x", &[0..5, 22..23, 25..26], &[0..3, 20..21, 23..24, 27..32]),
        ];
        for (antiga, nova, d, a) in casos {
            assert_eq!(realces(antiga, nova), (d.to_vec(), a.to_vec()), "{antiga} → {nova}");
        }
    }

    #[test]
    fn linha_longa_sem_realce() {
        let longa = "x".repeat(MAX_LINHA + 1);
        assert_eq!(realces(&longa, "y"), (Vec::new(), Vec::new()));
    }
}
