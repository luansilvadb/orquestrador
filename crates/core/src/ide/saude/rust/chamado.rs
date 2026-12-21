//! A chamada escrita em fichas soltas: o que uma macro recebe e o arquivo que a gramática não entende por inteiro. Lê-se
//! de trás para a frente, a partir dos parênteses: `a::b`, `a::<T>::b::<U>`, `$crate::a`, `<T as X>::b`.
use super::fonte::Caminho;
use super::sintaxe;
use tree_sitter::Node;

/// Uma ficha, no que importa para achar o caminho de uma chamada.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Peca<'a> {
    /// Um segmento de caminho.
    Nome(&'a str),
    /// `$x` inteiro (no corpo de um `macro_rules!`).
    Metavariavel(&'a str),
    DoisPontos,
    /// `<` e `<<`: quantos abre.
    Menor(usize),
    /// `>` e `>>`: quantos fecha.
    Maior(usize),
    Dolar,
    Ponto,
    As,
    /// `fn` e `struct`: o nome seguido de parênteses é uma declaração.
    Declara,
    Outra,
}

/// O caminho achado antes dos parênteses.
pub(super) struct Escrita {
    pub caminho: Caminho,
    /// A ficha em que ele começa.
    pub em: usize,
    /// `<T as X>::f`: o caminho não diz sozinho para onde vai.
    pub qualificada: bool,
    /// Há um `$x` no caminho: só a expansão diz o que se chama.
    pub desconhecida: bool,
}

/// A ficha do `<` que fecha com o `>` em `fim - 1`; `None` quando não há (é uma comparação).
fn abre_de<'a>(peca: &impl Fn(usize) -> Peca<'a>, fim: usize) -> Option<usize> {
    let mut fundo = 0;
    for k in (0..fim).rev() {
        match peca(k) {
            Peca::Maior(n) => fundo += n,
            Peca::Menor(n) => fundo = fundo.checked_sub(n)?,
            _ => {}
        }
        if fundo == 0 {
            return Some(k);
        }
    }
    None
}

/// O caminho dentro de um `<T>` ou `<T as X>`, de que vale o `X`: os nomes até o primeiro genérico.
fn qualificado<'a>(peca: &impl Fn(usize) -> Peca<'a>, abre: usize, fecha: usize) -> Vec<String> {
    let como = (abre + 1..fecha).rev().find(|&k| peca(k) == Peca::As);
    let mut segmentos = Vec::new();
    for k in como.unwrap_or(abre) + 1..fecha {
        match peca(k) {
            Peca::Nome(nome) => segmentos.push(nome.to_string()),
            Peca::DoisPontos => {}
            _ => break,
        }
    }
    segmentos
}

/// O que se chama com os parênteses da ficha `fim`; `None` em método, declaração e no que não é um caminho.
pub(super) fn caminho_antes<'a>(peca: impl Fn(usize) -> Peca<'a>, fim: usize) -> Option<Escrita> {
    let (mut j, mut segmentos) = (fim, Vec::new());
    let (mut global, mut qualificada, mut desconhecida) = (false, false, false);
    // O turbofish: `f::<T>(…)`.
    if j > 0 && matches!(peca(j - 1), Peca::Maior(_)) {
        let abre = abre_de(&peca, j)?;
        j = abre.checked_sub(1).filter(|&k| peca(k) == Peca::DoisPontos)?;
    }
    loop {
        match peca(j.checked_sub(1)?) {
            // `$crate` escrito em duas fichas.
            Peca::Nome("crate") if j > 1 && peca(j - 2) == Peca::Dolar => {
                segmentos.push("$crate".to_string());
                j -= 2;
            }
            Peca::Nome(nome) => {
                segmentos.push(nome.to_string());
                j -= 1;
            }
            Peca::Metavariavel(nome) => {
                desconhecida |= nome != "$crate";
                segmentos.push(nome.to_string());
                j -= 1;
            }
            _ => return None,
        }
        if j == 0 || peca(j - 1) != Peca::DoisPontos {
            break;
        }
        j -= 1;
        match j.checked_sub(1).map(&peca) {
            Some(Peca::Nome(_) | Peca::Metavariavel(_)) => {}
            Some(Peca::Maior(_)) => {
                let abre = abre_de(&peca, j)?;
                // `a::<T>::b` continua o caminho; sem o `::`, é `<T as X>::b`.
                if abre > 0 && peca(abre - 1) == Peca::DoisPontos {
                    j = abre - 1;
                    continue;
                }
                let dentro = qualificado(&peca, abre, j - 1);
                if dentro.is_empty() {
                    return None;
                }
                segmentos.extend(dentro.into_iter().rev());
                (qualificada, j) = (true, abre);
                break;
            }
            _ => {
                global = true;
                break;
            }
        }
    }
    let antes = j.checked_sub(1).map(&peca);
    // Um ponto só é método; dois são o `..` de um intervalo.
    let metodo = antes == Some(Peca::Ponto) && !(j > 1 && peca(j - 2) == Peca::Ponto);
    if metodo || matches!(antes, Some(Peca::Declara | Peca::Dolar)) {
        return None;
    }
    segmentos.reverse();
    Some(Escrita { caminho: Caminho { global, segmentos }, em: j, qualificada, desconhecida })
}

/// Quantos argumentos há numa lista `( … )` da árvore.
pub(super) fn argumentos(lista: Node) -> usize {
    let mut cursor = lista.walk();
    lista.named_children(&mut cursor).filter(|a| !a.is_extra() && a.kind() != "attribute_item").count()
}

/// Quantos argumentos há no texto `( … )`, lido de novo como o de uma chamada: as fichas não os separam (`<a, b>`,
/// `|a, b|`). `None` quando a gramática não o entende.
pub(super) fn argumentos_de(parenteses: &str) -> Option<usize> {
    let arvore = sintaxe::analisar(&format!("fn f() {{ f{parenteses}; }}")).filter(|a| !a.root_node().has_error())?;
    let chamada = (arvore.root_node().named_child(0))
        .and_then(|f| f.child_by_field_name("body")?.named_child(0)?.named_child(0))
        .filter(|c| c.kind() == "call_expression");
    chamada.and_then(|c| c.child_by_field_name("arguments")).map(argumentos)
}
