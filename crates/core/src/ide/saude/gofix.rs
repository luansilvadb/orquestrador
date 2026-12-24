//! O que o `go fix` sabe trocar em Go. Vem com o Go desde o 1.26; aqui ele só diz o que trocaria.
use super::caminho::juntar;
use super::ferramenta::{executar, Ferramenta};
use super::{polir, Item};
use crate::proc;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// Cada regra e a troca que ela pede. As outras dele são de estilo.
const REGRAS: [(&str, &str); 3] = [
    ("slicessort", "sort.Slice de um tipo simples → slices.Sort"),
    ("stringsbuilder", "texto somado num laço → strings.Builder"),
    ("stringsseq", "percorrer strings.Split → strings.SplitSeq"),
];

/// A primeira vez compila as dependências do projeto.
const PRAZO: Duration = Duration::from_secs(20 * 60);

/// O que ele acha no módulo do `go.mod` de `raiz`.
pub(super) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let pasta = dir.join(raiz);
    let mut cmd = proc::quiet("go");
    cmd.args(["fix", "-json"]).args(REGRAS.map(|(regra, _)| format!("-{regra}"))).arg("./...").current_dir(&pasta);
    let saida = executar(cmd, "Go", PRAZO)?;
    let erro = String::from_utf8_lossy(&saida.err);
    if !saida.status.success() {
        let motivo = erro.lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).unwrap_or("sem explicação");
        return Err(if motivo.contains("flag provided but not defined") { "o Go instalado é anterior ao 1.26".into() } else { format!("o go fix falhou ({})", motivo.trim()) });
    }
    Ok(ler(&saida.out, |arquivo| {
        let arquivo = juntar(raiz, &Path::new(arquivo).strip_prefix(&pasta).ok()?.to_str()?.replace('\\', "/"));
        arquivos.binary_search(&arquivo).is_ok().then_some(arquivo)
    }))
}

/// As tarefas da saída dele: um objeto por pacote, com o que cada regra achou. `caminho` acerta o de cada uma, e `None` é o que
/// não é do projeto.
fn ler(saida: &[u8], caminho: impl Fn(&str) -> Option<String>) -> Vec<Item> {
    let pacotes = serde_json::Deserializer::from_slice(saida).into_iter::<HashMap<String, HashMap<String, Value>>>().map_while(Result::ok);
    let achados = pacotes.flatten().flat_map(|(_, por_regra)| por_regra);
    let trocas = achados.flat_map(|(regra, achados)| {
        let troca = REGRAS.iter().find(|(r, _)| *r == regra).map(|(_, troca)| *troca);
        let achados = achados.as_array().cloned().unwrap_or_default();
        achados.into_iter().filter_map(move |achado| Some((troca?, achado["posn"].as_str()?.to_string())))
    });
    // `C:\pasta\a.go:12:3`
    let com_lugar = trocas.filter_map(|(troca, onde)| {
        let mut partes = onde.rsplitn(3, ':');
        let (_, linha, arquivo) = (partes.next()?, partes.next()?.parse().ok()?, partes.next()?);
        Some((troca, caminho(arquivo)?, linha))
    });
    polir::itens(com_lugar, Ferramenta::GoFix)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cada_achado_vira_a_troca_a_fazer_uma_vez_so() {
        let saida = br#"{}
{"p": {"stringsbuilder": [{"posn": "C:\\p\\b.go:7:3", "message": "x"}], "rangeint": [{"posn": "C:\\p\\b.go:9:3"}]}}
{"p [p.test]": {"stringsbuilder": [{"posn": "C:\\p\\b.go:7:3"}, {"posn": "C:\\p\\b_test.go:2:1"}, {"posn": "C:\\fora\\c.go:1:1"}]},
 "q": {"stringsseq": {"error": "x"}, "slicessort": [{"posn": "C:\\p\\a.go:3:2"}]}}"#;
        let itens = ler(saida, |a| a.strip_prefix(r"C:\p\").map(String::from));
        let linhas: Vec<String> = itens.iter().map(Item::linha).collect();
        assert_eq!(linhas, ["POLIR        sort.Slice de um tipo simples → slices.Sort · a.go:3", "POLIR        texto somado num laço → strings.Builder · b.go:7"]);
    }
}
