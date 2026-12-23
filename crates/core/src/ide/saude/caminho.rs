//! Contas sobre caminhos relativos ao projeto, com "/". A pasta "" é a raiz.
pub(super) use crate::ide::files::juntar_rel as juntar;

/// A pasta de um arquivo ou de uma pasta; "" é a raiz.
pub(super) fn pasta_de(caminho: &str) -> &str {
    caminho.rfind('/').map_or("", |i| &caminho[..i])
}

/// O nome do arquivo ou da pasta, sem o que vem antes.
pub(super) fn nome_de(caminho: &str) -> &str {
    caminho.rsplit('/').next().unwrap_or(caminho)
}

/// A extensão em minúsculas, sem o ponto; "" sem extensão (`.gitignore` não tem).
pub(super) fn extensao(caminho: &str) -> String {
    nome_de(caminho).rsplit_once('.').filter(|(antes, _)| !antes.is_empty()).map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}

/// O próprio caminho e tudo acima dele, até a raiz.
pub(super) fn ate_a_raiz(caminho: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(caminho), |c| (!c.is_empty()).then(|| pasta_de(c)))
}
