//! Contas sobre caminhos relativos ao projeto, com "/". A pasta "" é a raiz.
use std::cmp::Ordering;

/// A pasta de um arquivo ou de uma pasta; "" é a raiz.
pub(crate) fn pasta_de(caminho: &str) -> &str {
    caminho.rfind('/').map_or("", |i| &caminho[..i])
}

/// O nome do arquivo ou da pasta, sem o que vem antes.
pub(crate) fn nome_de(caminho: &str) -> &str {
    caminho.rsplit('/').next().unwrap_or(caminho)
}

/// `nome` dentro de `pasta`.
pub(crate) fn juntar(pasta: &str, nome: &str) -> String {
    if pasta.is_empty() {
        nome.to_string()
    } else {
        format!("{pasta}/{nome}")
    }
}

/// Um caminho relativo escrito num arquivo, visto a partir de `pasta`: sem `.` nem `..`, com "/". `None` quando sai do
/// projeto ou é absoluto.
pub(crate) fn resolver_relativo(pasta: &str, relativo: &str) -> Option<String> {
    let relativo = relativo.replace('\\', "/");
    if relativo.starts_with('/') || relativo.contains(':') {
        return None;
    }
    let mut partes: Vec<&str> = pasta.split('/').filter(|p| !p.is_empty()).collect();
    for parte in relativo.split('/') {
        match parte {
            "" | "." => {}
            ".." => {
                partes.pop()?;
            }
            nome => partes.push(nome),
        }
    }
    Some(partes.join("/"))
}

/// Diz se `caminho` está dentro de `pasta`, em qualquer profundidade. Na raiz, tudo está.
pub(crate) fn sob(caminho: &str, pasta: &str) -> bool {
    pasta.is_empty() || caminho.strip_prefix(pasta).is_some_and(|resto| resto.starts_with('/'))
}

/// O próprio caminho e tudo acima dele, até a raiz.
pub(crate) fn ate_a_raiz(caminho: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(caminho), |c| (!c.is_empty()).then(|| pasta_de(c)))
}

/// O filho direto de `pasta` no caminho de `caminho`, que está dentro dela.
pub(crate) fn filho<'a>(caminho: &'a str, pasta: &str) -> &'a str {
    let inicio = if pasta.is_empty() { 0 } else { pasta.len() + 1 };
    caminho[inicio..].find('/').map_or(caminho, |i| &caminho[..inicio + i])
}

/// Ordem alfabética sem diferenciar maiúsculas; empate pela ordem exata, para o resultado não variar.
pub(crate) fn alfabetica(a: &str, b: &str) -> Ordering {
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase)).then_with(|| a.cmp(b))
}

/// Se `caminho` está numa das pastas `excluidas`, dadas como prefixos terminados em "/".
pub(super) fn excluido(excluidas: &[String], caminho: &str) -> bool {
    excluidas.iter().any(|pasta| caminho.starts_with(pasta.as_str()))
}
