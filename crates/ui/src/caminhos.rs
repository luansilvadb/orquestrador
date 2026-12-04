//! Regras puras de caminho (porte de `src/shared/paths.ts` e `src/shared/file-tab-actions.ts`): caminhos relativos ao
//! projeto com `/` (a raiz é `""`), absolutos do Windows e o texto que as ações de copiar produzem.

/// Separa `pasta/nome` no último `/`: `("pasta", "nome")`, ou `("", caminho)` sem `/`.
pub fn dividir(caminho: &str) -> (&str, &str) {
    match caminho.rfind('/') {
        Some(i) => (&caminho[..i], &caminho[i + 1..]),
        None => ("", caminho),
    }
}

/// Nome do arquivo (depois da última `/`).
pub fn nome_arquivo(caminho: &str) -> &str {
    dividir(caminho).1
}

/// Junta pasta e nome num caminho relativo ao projeto (pasta vazia é a raiz).
pub fn juntar(pasta: &str, nome: &str) -> String {
    if pasta.is_empty() {
        nome.to_string()
    } else {
        format!("{pasta}/{nome}")
    }
}

/// Caminho absoluto: unidade (`C:\` ou `C:/`), UNC (`\\`) ou raiz (`/`).
pub fn eh_absoluto(caminho: &str) -> bool {
    let b = caminho.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || caminho.starts_with("\\\\")
        || caminho.starts_with('/')
}

fn sem_barras_finais(s: &str) -> &str {
    s.trim_end_matches(['\\', '/'])
}

fn eh_barra(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Mesmo caractere sem diferença de barra nem de caixa, como o NTFS: a mesma minúscula e a mesma maiúscula (`Ç` e `ç`,
/// `Σ` e `σ`). Só a minúscula juntaria o que o NTFS separa: os sinais Kelvin (U+212A), Ångström (U+212B) e Ohm (U+2126)
/// com `k`, `å` e `ω`, e `ẞ` com `ß`.
fn mesmo_char(a: char, b: char) -> bool {
    a == b || (eh_barra(a) && eh_barra(b)) || (a.to_lowercase().eq(b.to_lowercase()) && a.to_uppercase().eq(b.to_uppercase()))
}

/// A regra de caixa dos caminhos: `caminho` é `base` (resto vazio) ou está dentro dele (resto a partir da barra), sem
/// diferença de caixa (Unicode, como o NTFS) nem de barra; `None` fora dele. A comparação é caractere a caractere e o
/// resto sai do `caminho` original, então a caixa que muda o tamanho em bytes (`Ɫ` e `ɫ`) não desloca o corte.
pub fn resto_sob<'a>(base: &str, caminho: &'a str) -> Option<&'a str> {
    let mut chars = caminho.chars();
    for b in base.chars() {
        if !mesmo_char(b, chars.next()?) {
            return None;
        }
    }
    let resto = chars.as_str();
    (resto.is_empty() || resto.starts_with(eh_barra)).then_some(resto)
}

/// O mesmo caminho pela regra de [`resto_sob`].
pub fn mesmo_caminho(a: &str, b: &str) -> bool {
    resto_sob(a, b) == Some("")
}

/// Onde `caminho` foi parar quando `de` virou `para`: ele mesmo ou algo dentro dele, pela regra de [`resto_sob`];
/// `None` fora de `de`.
pub fn trocar_base(de: &str, para: &str, caminho: &str) -> Option<String> {
    resto_sob(de, caminho).map(|resto| format!("{para}{resto}"))
}

/// Caminho relativo (`/`) de `abs` dentro de `projeto` pela regra de [`resto_sob`] (barras nas pontas do resto saem);
/// `None` fora dele, no próprio projeto ou sem projeto.
pub fn relativo_a(projeto: &str, abs: &str) -> Option<String> {
    if projeto.is_empty() {
        return None;
    }
    let resto = resto_sob(sem_barras_finais(projeto), abs)?.replace('\\', "/");
    let resto = resto.trim_matches('/');
    (!resto.is_empty()).then(|| resto.to_string())
}

/// Qual texto a ação de copiar produz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipoCopia {
    Relativo,
    Absoluto,
    Navegacao,
}

/// Texto copiado por cada ação, com o separador do projeto. Navegação traz `(linha, coluna)`; sem elas, `None`.
pub fn texto_caminho(tipo: TipoCopia, caminho: &str, projeto: &str, cursor: Option<(u64, u64)>) -> Option<String> {
    let absoluto = eh_absoluto(caminho);
    let sep = if projeto.contains('\\') || (absoluto && caminho.contains('\\')) { '\\' } else { '/' };
    let trocar = |s: &str| s.chars().map(|c| if eh_barra(c) { sep } else { c }).collect::<String>();
    if absoluto {
        let abs = trocar(caminho);
        return match tipo {
            TipoCopia::Relativo => relativo_a(projeto, &abs).map(|r| trocar(&r)),
            TipoCopia::Absoluto => Some(abs),
            TipoCopia::Navegacao => cursor.map(|(l, c)| format!("{abs}:{l}:{c}")),
        };
    }
    if caminho.is_empty() {
        return match tipo {
            TipoCopia::Relativo => Some(".".into()),
            TipoCopia::Absoluto => {
                let b = projeto.as_bytes();
                // Raiz de unidade (`D:\`) mantém a barra: sem ela, `D:` vira o diretório atual da unidade.
                let raiz_unidade = b.len() >= 3
                    && b[0].is_ascii_alphabetic()
                    && b[1] == b':'
                    && projeto[2..].chars().all(eh_barra);
                if raiz_unidade {
                    Some(projeto.to_string())
                } else {
                    let s = sem_barras_finais(projeto);
                    Some(if s.is_empty() { projeto.to_string() } else { s.to_string() })
                }
            }
            TipoCopia::Navegacao => None,
        };
    }
    let relativo = caminho.replace('/', &sep.to_string());
    if tipo == TipoCopia::Relativo {
        return Some(relativo);
    }
    let abs = format!("{}{sep}{relativo}", sem_barras_finais(projeto));
    match tipo {
        TipoCopia::Absoluto => Some(abs),
        _ => cursor.map(|(l, c)| format!("{abs}:{l}:{c}")),
    }
}

#[cfg(test)]
mod testes {
    //! Porte de `tests/check-file-tabs.mjs` (parte de caminhos).
    use super::*;
    use TipoCopia::*;

    #[test]
    fn divide_no_ultimo_separador() {
        assert_eq!(dividir("src/lib/a.rs"), ("src/lib", "a.rs"));
        assert_eq!(dividir("a.rs"), ("", "a.rs"));
        assert_eq!(nome_arquivo("src/lib/a.rs"), "a.rs");
        assert_eq!(nome_arquivo("a.rs"), "a.rs");
    }

    #[test]
    fn junta_pasta_e_nome() {
        assert_eq!(juntar("", "a.rs"), "a.rs");
        assert_eq!(juntar("src/lib", "a.rs"), "src/lib/a.rs");
    }

    #[test]
    fn caminho_absoluto() {
        for p in ["C:\\x", "c:/x", "\\\\srv\\x", "/x"] {
            assert!(eh_absoluto(p), "{p}");
        }
        for p in ["", "x/y.ts", "C:x", "C:"] {
            assert!(!eh_absoluto(p), "{p}");
        }
    }

    #[test]
    fn relativo_a_partir_do_absoluto() {
        assert_eq!(relativo_a("D:\\orquestrador", "D:\\orquestrador\\src\\App.tsx").as_deref(), Some("src/App.tsx"));
        assert_eq!(relativo_a("D:\\orquestrador", "D:\\orquestrador-antigo\\x.ts"), None);
        assert_eq!(relativo_a("D:\\proj", "D:/projeto/a.ts"), None);
        assert_eq!(relativo_a("D:\\orquestrador", "C:\\outra\\x.ts"), None);
        assert_eq!(relativo_a("D:\\orquestrador", "D:\\orquestrador"), None);
        assert_eq!(relativo_a("D:\\orquestrador", "D:\\orquestrador\\"), None);
        assert_eq!(relativo_a("D:\\orquestrador", "D:\\orquestrador\\src\\"), Some("src".into()));
        assert_eq!(relativo_a("D:\\", "D:\\a\\b.ts").as_deref(), Some("a/b.ts"));
        assert_eq!(relativo_a("", "/x/y.ts"), None);
        assert_eq!(relativo_a("", "D:/a"), None);
    }

    #[test]
    fn relativo_a_sem_diferenca_de_caixa() {
        assert_eq!(relativo_a("D:\\Orquestrador\\", "d:/orquestrador/src/App.tsx").as_deref(), Some("src/App.tsx"));
        assert_eq!(relativo_a("C:\\p\\exemplo", "c:\\P\\exemplo\\src\\a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(relativo_a("C:\\P", "c:\\p\\docs\\a.md").as_deref(), Some("docs/a.md"));
        // A caixa do resto é a do caminho recebido.
        assert_eq!(relativo_a("c:\\p", "C:\\P\\Src\\A.rs").as_deref(), Some("Src/A.rs"));
    }

    #[test]
    fn relativo_a_nao_corta_dentro_de_um_caractere() {
        // O fim da raiz cai no meio do `é` (2 bytes): fora, sem panic.
        assert_eq!(relativo_a("C:\\ab", "C:\\aé\\x"), None);
        assert_eq!(relativo_a("C:\\a", "C:\\é\\x"), None);
        // `İ` vira `i̇` (3 bytes) em minúsculas: o corte não usa o tamanho do texto convertido.
        assert_eq!(relativo_a("C:\\İ", "C:\\İ\\x.rs").as_deref(), Some("x.rs"));
        assert_eq!(relativo_a("C:\\İ", "C:\\İ\\é.rs").as_deref(), Some("é.rs"));
        assert_eq!(relativo_a("C:\\İx", "C:\\İ\\x.rs"), None);
        assert_eq!(relativo_a("C:\\ab", "C:\\İ\\x.rs"), None);
        assert_eq!(relativo_a("C:\\Ação", "C:\\Ação\\x.rs").as_deref(), Some("x.rs"));
        // `İ` não é igual a `i̇` (dois chars) nem a `i`: fora, sem panic.
        assert_eq!(relativo_a("C:\\İ", "C:\\i\u{307}\\x.rs"), None);
        assert_eq!(relativo_a("C:\\i", "C:\\İ\\x.rs"), None);
        assert_eq!(relativo_a("C:\\aİ", "C:\\aİ"), None);
        // `Ɫ` (3 bytes) e `ɫ` (2 bytes) são o mesmo no NTFS; o resto sai do caminho original.
        assert_eq!(relativo_a("C:\\Ɫ", "C:\\ɫ\\é.rs").as_deref(), Some("é.rs"));
        assert_eq!(relativo_a("C:\\ɫ", "C:\\Ɫ\\é.rs").as_deref(), Some("é.rs"));
        assert_eq!(relativo_a("C:\\Ɫx", "C:\\ɫ\\x.rs"), None);
        assert_eq!(relativo_a("C:\\ɫ", "C:\\Ɫ"), None);
    }

    #[test]
    fn relativo_a_sem_caixa_fora_do_ascii() {
        assert_eq!(relativo_a("C:\\Ação", "C:\\AÇÃO\\x").as_deref(), Some("x"));
        assert_eq!(relativo_a("C:\\AÇÃO\\", "c:/ação/Src\\Ç.rs").as_deref(), Some("Src/Ç.rs"));
        assert_eq!(relativo_a("C:\\Ação", "C:\\AÇÃOs\\x"), None);
    }

    #[test]
    fn resto_sob_sem_diferenca_de_caixa_e_do_caminho_original() {
        assert_eq!(resto_sob("src", "src"), Some(""));
        assert_eq!(resto_sob("src", "src/App.tsx"), Some("/App.tsx"));
        assert_eq!(resto_sob("SRC", "Src/App.tsx"), Some("/App.tsx"));
        assert_eq!(resto_sob("pasta", "Pasta/Sub/a.ts"), Some("/Sub/a.ts"));
        assert_eq!(resto_sob("README.md", "readme.md"), Some(""));
        for fora in ["srcx/App.tsx", "src2/a.ts", "src2", "SRC2/a.ts", "sr", ""] {
            assert_eq!(resto_sob("src", fora), None, "{fora}");
        }
        // A raiz relativa ("") só contém ela mesma.
        assert_eq!(resto_sob("", ""), Some(""));
        assert_eq!(resto_sob("", "src"), None);
        // `Ɫ` (3 bytes) e `ɫ` (2 bytes) são o mesmo no NTFS: o resto sai inteiro do caminho, sem corte deslocado.
        assert_eq!(resto_sob("Ɫ", "ɫ/Ação.ts"), Some("/Ação.ts"));
        assert_eq!(resto_sob("ɫ", "Ɫ/é.ts"), Some("/é.ts"));
        assert_eq!(resto_sob("İ", "İ/é.rs"), Some("/é.rs"));
        assert_eq!(resto_sob("İ", "i\u{307}/é.rs"), None);
        assert!(mesmo_caminho("Src/Ação.rs", "src/AÇÃO.rs") && mesmo_caminho("a\\b", "A/B"));
        assert!(!mesmo_caminho("src/a.rs", "src/a.rs2") && !mesmo_caminho("src", "src/a.rs"));
    }

    #[test]
    fn trocar_base_leva_o_item_e_o_que_esta_dentro_dele() {
        assert_eq!(trocar_base("src/A.ts", "lib/b.ts", "SRC/a.ts").as_deref(), Some("lib/b.ts"));
        assert_eq!(trocar_base("src", "lib", "Src/Sub/a.ts").as_deref(), Some("lib/Sub/a.ts"));
        assert_eq!(trocar_base("src", "lib", "srcx/a.ts"), None);
    }

    /// O NTFS separa o que só a minúscula juntaria: os sinais Kelvin, Ångström e Ohm não são `k`, `å` e `ω`, nem `ẞ` é
    /// `ß`. `Σ` e `σ`, `Ç` e `ç` seguem o mesmo, e `İ` não é `i` nem `I`, sem panic.
    #[test]
    fn kelvin_e_k_sao_caminhos_diferentes() {
        for (a, b) in [("\u{212A}", "k"), ("\u{212A}", "K"), ("\u{212B}", "å"), ("\u{2126}", "ω"), ("\u{1E9E}", "ß")] {
            assert!(!mesmo_caminho(a, b) && !mesmo_caminho(b, a), "{a} x {b}");
            assert_eq!(resto_sob(a, &format!("{b}/x.rs")), None, "{a} x {b}");
        }
        assert_eq!(relativo_a("C:\\\u{212A}", "C:\\k\\x.rs"), None);
        assert_eq!(texto_caminho(Relativo, "C:\\k\\x.rs", "C:\\\u{212A}", None), None);
        for (a, b) in [("Σ", "σ"), ("ΟΔΟΣ", "οδοσ"), ("Ç", "ç"), ("Ɫ", "ɫ")] {
            assert!(mesmo_caminho(a, b) && mesmo_caminho(b, a), "{a} x {b}");
        }
        assert!(!mesmo_caminho("İ", "i") && !mesmo_caminho("i", "İ") && !mesmo_caminho("İ", "I"));
    }

    #[test]
    fn texto_relativo_do_absoluto_sem_panic_e_com_o_resto_do_original() {
        // Raiz com `i` + ponto combinante (3 bytes) e arquivo com `İ` (2 bytes): outro caminho, sem panic.
        assert_eq!(texto_caminho(Relativo, "C:\\İ\\é.rs", "C:\\i\u{307}", None), None);
        assert_eq!(texto_caminho(Relativo, "C:\\i\u{307}\\x\\a.rs", "C:\\İ", None), None);
        // `Ɫ` (3 bytes) e `ɫ` (2 bytes) são o mesmo no NTFS: o resto vem inteiro, sem panic no meio do `é`.
        assert_eq!(texto_caminho(Relativo, "C:\\ɫ\\é.rs", "C:\\Ɫ", None).as_deref(), Some("é.rs"));
        assert_eq!(texto_caminho(Relativo, "c:/AÇÃO/Src/a.rs", "C:\\Ação\\", None).as_deref(), Some("Src\\a.rs"));
        assert_eq!(texto_caminho(Relativo, "C:\\İ\\é.rs", "C:\\İ", None).as_deref(), Some("é.rs"));
    }

    #[test]
    fn relativo_usa_separador_do_windows() {
        assert_eq!(texto_caminho(Relativo, "src/App.tsx", "D:\\orquestrador", None).as_deref(), Some("src\\App.tsx"));
        assert_eq!(texto_caminho(Relativo, "a/b.md", "/home/u/p", None).as_deref(), Some("a/b.md"));
    }

    #[test]
    fn absoluto_junta_sem_barra_duplicada() {
        assert_eq!(
            texto_caminho(Absoluto, "src/App.tsx", "D:\\orquestrador\\", None).as_deref(),
            Some("D:\\orquestrador\\src\\App.tsx")
        );
        assert_eq!(texto_caminho(Absoluto, "src/App.tsx", "/home/u/proj", None).as_deref(), Some("/home/u/proj/src/App.tsx"));
    }

    #[test]
    fn arquivo_solto_mantem_absoluto() {
        assert_eq!(texto_caminho(Absoluto, "C:\\arquivos\\solto.ts", "", None).as_deref(), Some("C:\\arquivos\\solto.ts"));
        assert_eq!(texto_caminho(Navegacao, "C:\\arquivos\\solto.ts", "", Some((3, 2))).as_deref(), Some("C:\\arquivos\\solto.ts:3:2"));
        assert_eq!(texto_caminho(Relativo, "C:\\arquivos\\solto.ts", "", None), None);
        assert_eq!(texto_caminho(Relativo, "D:/proj/src/a.ts", "D:\\proj", None).as_deref(), Some("src\\a.ts"));
    }

    #[test]
    fn navegacao_com_e_sem_cursor() {
        assert_eq!(
            texto_caminho(Navegacao, "src/App.tsx", "D:\\orquestrador", Some((12, 3))).as_deref(),
            Some("D:\\orquestrador\\src\\App.tsx:12:3")
        );
        assert_eq!(texto_caminho(Navegacao, "src/App.tsx", "D:\\orquestrador", None), None);
    }

    #[test]
    fn raiz_do_projeto() {
        assert_eq!(texto_caminho(Relativo, "", "D:\\orquestrador", None).as_deref(), Some("."));
        assert_eq!(texto_caminho(Absoluto, "", "D:\\orquestrador\\", None).as_deref(), Some("D:\\orquestrador"));
        assert_eq!(texto_caminho(Absoluto, "", "/home/u/proj", None).as_deref(), Some("/home/u/proj"));
        assert_eq!(texto_caminho(Navegacao, "", "D:\\orquestrador", None), None);
        assert_eq!(texto_caminho(Absoluto, "", "D:\\", None).as_deref(), Some("D:\\"));
        assert_eq!(texto_caminho(Absoluto, "", "D:/", None).as_deref(), Some("D:/"));
        assert_eq!(texto_caminho(Relativo, "", "D:\\", None).as_deref(), Some("."));
        assert_eq!(texto_caminho(Absoluto, "", "/", None).as_deref(), Some("/"));
    }
}
