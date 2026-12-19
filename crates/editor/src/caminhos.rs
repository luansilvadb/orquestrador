//! Regras de caminho próprias do editor (porte de `src/shared/file-tab-actions.ts` e `src/shared/paths.ts`): cursor,
//! segmentos e o absoluto do arquivo aberto. As comuns (relativo, dentro de, caixa, nome, texto copiado) ficam em
//! `orquestrador_ui::caminhos`.
use orquestrador_ui::caminhos::eh_absoluto;

/// Linha e coluna (1-based) do cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Cursor {
    pub line: u64,
    pub col: u64,
}

/// Segmentos sem vazios e `.`, com `..` aplicado; `None` se `..` sair acima do primeiro.
pub fn normalizar_segmentos<'a>(segmentos: impl IntoIterator<Item = &'a str>) -> Option<Vec<&'a str>> {
    let mut out = Vec::new();
    for s in segmentos {
        if s.is_empty() || s == "." {
            continue;
        }
        if s == ".." {
            out.pop()?;
        } else {
            out.push(s);
        }
    }
    Some(out)
}

/// Caminho absoluto com `\` do arquivo aberto (relativo ao projeto ou já absoluto).
pub fn absoluto_no_projeto(projeto: &str, caminho: &str) -> String {
    if caminho.is_empty() {
        return String::new();
    }
    let com_barra = caminho.replace('/', "\\");
    if eh_absoluto(caminho) {
        return com_barra;
    }
    format!("{}\\{com_barra}", projeto.trim_end_matches(['\\', '/']))
}

#[cfg(test)]
mod testes {
    //! Porte de `tests/check-file-tabs.mjs` (o resto está em `orquestrador_ui::caminhos`).
    use super::*;

    #[test]
    fn segmentos() {
        assert_eq!(normalizar_segmentos(["a", "", ".", "b", "..", "c"]), Some(vec!["a", "c"]));
        assert_eq!(normalizar_segmentos([".."]), None);
    }
}
