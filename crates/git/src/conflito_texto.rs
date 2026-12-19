//! Marcadores de conflito (normais e diff3). Trabalha com
//! linhas `\n`, como o texto que o backend devolve.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlocoConflito<'a> {
    pub nossas: Vec<&'a str>,
    pub deles: Vec<&'a str>,
    /// As linhas do bloco como estavam, com os marcadores, para devolver um bloco pendente sem perder o texto.
    pub original: Vec<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Peca<'a> {
    Linha(&'a str),
    Bloco(BlocoConflito<'a>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escolha {
    Atual,
    Recebida,
    Ambas,
    Pendente,
}

impl Escolha {
    pub fn rotulo(self) -> &'static str {
        match self {
            Escolha::Atual => "Atual",
            Escolha::Recebida => "Recebida",
            Escolha::Ambas => "Ambas",
            Escolha::Pendente => "Pendente",
        }
    }
}

/// Linha de marcador: exatamente sete caracteres iguais (`<`, `|`, `=` ou `>`) seguidos de espaço ou fim. `=========` é texto.
fn marcador(linha: &str) -> Option<char> {
    let c = linha.chars().next()?;
    if !matches!(c, '<' | '|' | '=' | '>') {
        return None;
    }
    let b = linha.as_bytes();
    if b.len() < 7 || b[..7].iter().any(|&x| x != c as u8) {
        return None;
    }
    linha[7..].chars().next().is_none_or(char::is_whitespace).then_some(c)
}

fn e(linha: &str, c: char) -> bool {
    marcador(linha) == Some(c)
}

/// As linhas a partir de `j` até a primeira em que `parar` vale; `j` fica nela (ou no fim).
fn coletar<'a>(linhas: &[&'a str], j: &mut usize, parar: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let inicio = *j;
    while *j < linhas.len() && !parar(linhas[*j]) {
        *j += 1;
    }
    linhas[inicio..*j].to_vec()
}

/// Quebra o texto em linhas e blocos; `malformado` quando um bloco não fecha (sem ação por trecho).
pub(crate) fn ler_conflito<'a>(texto: &'a str) -> (Vec<Peca<'a>>, bool) {
    let linhas: Vec<&str> = texto.split('\n').collect();
    let mut pecas = Vec::new();
    let mut i = 0;
    while i < linhas.len() {
        let linha = linhas[i];
        if !e(linha, '<') {
            pecas.push(Peca::Linha(linha));
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let nossas = coletar(&linhas, &mut j, |l| e(l, '=') || e(l, '|'));
        if j < linhas.len() && e(linhas[j], '|') {
            j += 1;
            // A base (diff3) só é pulada: ela volta junto com o `original`.
            coletar(&linhas, &mut j, |l| e(l, '='));
        }
        if j >= linhas.len() {
            return (pecas, true);
        }
        j += 1;
        let deles = coletar(&linhas, &mut j, |l| e(l, '>'));
        if j >= linhas.len() {
            return (pecas, true);
        }
        pecas.push(Peca::Bloco(BlocoConflito { nossas, deles, original: linhas[i..=j].to_vec() }));
        i = j + 1;
    }
    (pecas, false)
}

/// Texto final: cada bloco vira o lado escolhido; `Pendente` devolve o bloco com os marcadores originais.
pub(crate) fn montar_conflito(pecas: &[Peca], escolhas: &[Escolha]) -> String {
    let mut saida: Vec<&str> = Vec::new();
    let mut n = 0;
    for p in pecas {
        match p {
            Peca::Linha(l) => saida.push(l),
            Peca::Bloco(b) => {
                let escolha = escolhas.get(n).copied().unwrap_or(Escolha::Pendente);
                n += 1;
                match escolha {
                    Escolha::Atual => saida.extend_from_slice(&b.nossas),
                    Escolha::Recebida => saida.extend_from_slice(&b.deles),
                    Escolha::Ambas => saida.extend(b.nossas.iter().chain(&b.deles)),
                    Escolha::Pendente => saida.extend_from_slice(&b.original),
                }
            }
        }
    }
    saida.join("\n")
}

pub(crate) fn contar_blocos(pecas: &[Peca]) -> usize {
    pecas.iter().filter(|p| matches!(p, Peca::Bloco(_))).count()
}

/// Ainda há linha de marcador no texto.
pub(crate) fn tem_marcadores(texto: &str) -> bool {
    texto.split('\n').any(|l| marcador(l).is_some())
}

#[cfg(test)]
mod testes {
    use super::*;

    const DOIS: &str = "topo\n<<<<<<< ours\natual-1\n=======\nrecebida-1\n>>>>>>> theirs\nmeio\n<<<<<<< ours\natual-2\n=======\nrecebida-2\n>>>>>>> theirs\nfim\n";

    #[test]
    fn escolhe_por_trecho_e_preserva_o_resto() {
        let (p, mal) = ler_conflito(DOIS);
        assert!(!mal);
        assert_eq!(contar_blocos(&p), 2);
        let t = montar_conflito(&p, &[Escolha::Atual, Escolha::Pendente]);
        assert_eq!(t, "topo\natual-1\nmeio\n<<<<<<< ours\natual-2\n=======\nrecebida-2\n>>>>>>> theirs\nfim\n");
        let (p2, _) = ler_conflito(&t);
        assert_eq!(contar_blocos(&p2), 1);
        let t2 = montar_conflito(&p2, &[Escolha::Recebida]);
        assert_eq!(t2, "topo\natual-1\nmeio\nrecebida-2\nfim\n");
        assert!(!tem_marcadores(&t2));
        assert_eq!(montar_conflito(&p, &[Escolha::Ambas, Escolha::Ambas]), "topo\natual-1\nrecebida-1\nmeio\natual-2\nrecebida-2\nfim\n");
    }

    #[test]
    fn diff3_e_malformado() {
        let t = "<<<<<<< a\nx\n||||||| base\nb\n=======\ny\n>>>>>>> c";
        let (p, mal) = ler_conflito(t);
        assert!(!mal);
        assert_eq!(montar_conflito(&p, &[Escolha::Pendente]), t);
        assert!(ler_conflito("<<<<<<< a\nx\n=======\ny").1);
        // Oito sinais é texto (sublinhado de Markdown).
        assert!(!tem_marcadores("titulo\n========"));
        assert!(tem_marcadores("=======\r"));
    }
}
