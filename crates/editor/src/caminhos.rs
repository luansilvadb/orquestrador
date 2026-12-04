//! Regras de caminho próprias do editor (porte de `src/shared/file-tab-actions.ts` e `src/shared/paths.ts`): cursor,
//! segmentos, pasta que contém e o absoluto do arquivo aberto. As comuns (relativo, nome, texto copiado) ficam em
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

/// `caminho` é `base` ou está dentro dele (relativos, com `/`), sem diferença de caixa.
pub fn dentro_de(caminho: &str, base: &str) -> bool {
    let p = caminho.to_lowercase();
    let b = base.to_lowercase();
    p == b || p.starts_with(&format!("{b}/"))
}

/// Caminho absoluto com `\` do arquivo aberto (relativo ao projeto ou já absoluto).
pub fn absoluto_no_projeto(projeto: &str, caminho: &str) -> String {
    if caminho.is_empty() {
        return String::new();
    }
    if eh_absoluto(caminho) {
        return caminho.replace('/', "\\");
    }
    format!("{}\\{}", projeto.trim_end_matches(['\\', '/']), caminho.replace('/', "\\"))
}

#[cfg(test)]
mod testes {
    //! Porte de `tests/check-file-tabs.mjs` (o resto está em `orquestrador_ui::caminhos`).
    use super::*;

    #[test]
    fn dentro_de_pasta() {
        assert!(dentro_de("src", "src"));
        assert!(dentro_de("src/App.tsx", "src"));
        assert!(!dentro_de("srcx/App.tsx", "src"));
        assert!(!dentro_de("src2/a.ts", "src"));
        assert!(!dentro_de("src2", "src"));
        assert!(dentro_de("readme.md", "README.md"));
        assert!(dentro_de("Pasta/Sub/a.ts", "pasta"));
        assert!(!dentro_de("Pasta2/a.ts", "pasta"));
        assert!(!dentro_de("SRC2/a.ts", "src"));
        assert!(dentro_de("Src/App.tsx", "SRC"));
    }

    #[test]
    fn segmentos() {
        assert_eq!(normalizar_segmentos(["a", "", ".", "b", "..", "c"]), Some(vec!["a", "c"]));
        assert_eq!(normalizar_segmentos([".."]), None);
    }
}
