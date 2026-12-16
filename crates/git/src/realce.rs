//! Realce de sintaxe do comparador: o mesmo do editor (`orquestrador_editor::realce`), para o arquivo ter as mesmas
//! cores nas duas telas. Roda no executor de fundo do `DiffState`, uma vez por lado do diff.
use orquestrador_editor::realce::{colorir_caminho, Trechos};

/// Carrega as gramáticas e o tema num thread à parte, para o primeiro diff não esperar por eles. O TOML não entra em
/// bloco cercado do Markdown, então carregá-lo aqui não muda o que o editor colore.
pub fn aquecer() {
    std::thread::spawn(|| {
        colorir_caminho("aquecimento.toml", "a = 1\n");
    });
}

/// Faixas de bytes de `texto` com o estilo, em ordem e sem sobreposição. `caminho` escolhe a linguagem. Acima de
/// `LIMITE_COR` do editor (200 mil caracteres), sem cor.
pub fn realcar(caminho: &str, texto: &str) -> Trechos {
    // O editor abre o arquivo sem o BOM; no patch ele vem na primeira linha e muda as cores do TOML e do Markdown.
    let sem_bom = texto.strip_prefix('\u{feff}').unwrap_or(texto);
    let bom = texto.len() - sem_bom.len();
    let mut trechos = colorir_caminho(caminho, sem_bom);
    for (r, _) in &mut trechos {
        *r = r.start + bom..r.end + bom;
    }
    trechos
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::comparador::Comparador;
    use gpui_kit::{rgb, Hsla};
    use orquestrador_editor::realce::LIMITE_COR;

    const CARGO: &str = "[workspace]\nmembers = [\"a\", \"b\"]\nversion = \"0.4.0\"\ndebug = false\na = { path = \"p\" }\n";

    fn cor_no_byte(trechos: &Trechos, i: usize) -> Option<Hsla> {
        trechos.iter().find(|(r, _)| r.contains(&i)).and_then(|(_, s)| s.color)
    }

    fn exigir(trechos: &Trechos, texto: &str, cor: u32, trecho: &str) {
        let i = texto.find(trecho).unwrap_or_else(|| panic!("{trecho:?} fora da amostra"));
        for j in i..i + trecho.len() {
            assert_eq!(cor_no_byte(trechos, j), Some(rgb(cor).into()), "{trecho:?} no byte {j}");
        }
    }

    #[test]
    fn cargo_toml_com_as_cores_do_editor() {
        let r = realcar("Cargo.toml", CARGO);
        assert_eq!(r, colorir_caminho("Cargo.toml", CARGO));
        for chave in ["members", "version", "debug", "path"] {
            exigir(&r, CARGO, 0x9cdcfe, chave);
        }
        let a = CARGO.find("a = {").unwrap();
        assert_eq!(cor_no_byte(&r, a), Some(rgb(0x9cdcfe).into()), "chave `a`");
        for string in ["\"a\"", "\"b\"", "\"0.4.0\"", "\"p\""] {
            exigir(&r, CARGO, 0xce9178, string);
        }
        assert!(r.iter().all(|(_, s)| s.color != Some(rgb(0xf44747).into())));
    }

    /// O caminho da tela: as linhas do patch viram os textos dos dois lados e as faixas voltam para cada linha.
    #[test]
    fn linhas_do_comparador_com_as_cores_do_editor() {
        let corpo: String = CARGO.lines().map(|l| format!("+{l}\n")).collect();
        let patch = format!("--- /dev/null\n+++ b/Cargo.toml\n@@ -0,0 +1,{} @@\n{corpo}", CARGO.lines().count());
        let linhas = crate::comparar::ler(&patch, None).linhas;
        let (_, novo) = Comparador::realcar("Cargo.toml", &linhas);
        let editor = colorir_caminho("Cargo.toml", CARGO);
        let mut base = 0;
        for (linha, faixas) in CARGO.lines().zip(&novo) {
            for i in 0..linha.len() {
                assert_eq!(cor_no_byte(faixas, i), cor_no_byte(&editor, base + i), "byte {i} de {linha:?}");
            }
            base += linha.len() + 1;
        }
        assert_eq!(novo.len(), CARGO.lines().count());
    }

    #[test]
    fn bom_nao_muda_as_cores() {
        let com = format!("\u{feff}{CARGO}");
        let deslocado: Trechos = realcar("Cargo.toml", CARGO).into_iter().map(|(r, s)| (r.start + 3..r.end + 3, s)).collect();
        assert_eq!(realcar("Cargo.toml", &com), deslocado);
    }

    #[test]
    fn typescript_import_e_modificador_type() {
        let t = "import {\n  a, type B, type C as D,\n} from 'x';\nimport { type E } from 'y';\nconst type = 1;\n";
        let chave: Option<Hsla> = Some(rgb(0xc586c0).into());
        for caminho in ["a.ts", "a.tsx"] {
            let r = realcar(caminho, t);
            exigir(&r, t, 0xc586c0, "import");
            let tipos: Vec<usize> = t.match_indices("type").map(|(i, _)| i).collect();
            for &i in &tipos[..3] {
                assert_eq!(cor_no_byte(&r, i), chave, "{caminho}: `type` em {i}");
            }
            assert_ne!(cor_no_byte(&r, tipos[3]), chave, "{caminho}: `type` como nome");
        }
    }

    #[test]
    fn sem_gramatica_ou_acima_do_limite_fica_sem_cor_de_sintaxe() {
        let t = "import x = \"y\"; // [1]\n";
        let r = realcar("sem-gramatica.xyzdesconhecida", t);
        // Só os pares de colchetes ganham cor, como no editor.
        let coloridos: Vec<&str> = r.iter().filter(|(_, s)| s.color.is_some()).map(|(f, _)| &t[f.clone()]).collect();
        assert_eq!(coloridos, ["[", "]"]);
        let grande = "a = 1\n".repeat(LIMITE_COR / 6 + 1);
        assert!(realcar("a.toml", &grande).is_empty());
    }
}
