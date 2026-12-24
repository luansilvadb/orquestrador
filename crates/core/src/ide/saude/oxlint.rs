//! O que o oxlint sabe trocar em TypeScript e JavaScript.
use super::baixado::{self, Pacote};
use super::ferramenta::{executar, Ferramenta};
use super::{polir, Item};
use crate::proc;
use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

const OXLINT: Pacote = Pacote {
    nome: "oxlint",
    versao: "1.99.0",
    // O do npm só roda dentro do Node.
    endereco: "https://github.com/oxc-project/oxc/releases/download/oxlint_v1.99.0/oxlint-x86_64-pc-windows-msvc.zip",
    sha512: "e795bb72ee250077b853689e069dc51af353cd230e6d1806e30c6c737b9a3f427a6e9a1aba438280e21908900b5f63561e1333c32c590146ceee908eaf1f7538",
    programa: "oxlint-x86_64-pc-windows-msvc.exe",
};

const PRAZO: Duration = Duration::from_secs(5 * 60);

/// Cada regra e a troca que ela pede. Das de desempenho dele, ficam de fora as que mudam o que o programa faz e as que não poupam
/// nada em listas pequenas.
const REGRAS: [(&str, &str, &str); 3] = [
    ("oxc", "no-accumulating-spread", "[...tudo, novo] a cada volta do reduce → acrescentar ao que já existe"),
    ("unicorn", "prefer-array-find", "filter que só usa um → find ou findLast"),
    ("unicorn", "prefer-array-flat-map", "map(…).flat() → flatMap(…)"),
];

#[derive(Deserialize)]
struct Relatorio {
    diagnostics: Vec<Achado>,
}

#[derive(Deserialize)]
struct Achado {
    /// `unicorn(prefer-array-find)`.
    #[serde(default)]
    code: String,
    filename: String,
    #[serde(default)]
    labels: Vec<Marcado>,
}

#[derive(Deserialize)]
struct Marcado {
    span: Trecho,
}

#[derive(Deserialize)]
struct Trecho {
    line: u32,
}

/// O que ele acha no projeto em `dir`.
pub(super) fn rodar(dir: &Path, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let regras: Vec<String> = REGRAS.iter().map(|(grupo, regra, _)| format!("\"{grupo}/{regra}\": \"warn\"")).collect();
    // Com esta, a configuração do projeto não vale: ela diz como ele quer o código, e não é isso que se pergunta.
    let configuracao = format!("{{\"plugins\": [\"oxc\", \"unicorn\"], \"categories\": {{\"correctness\": \"off\"}}, \"rules\": {{{}}}}}", regras.join(", "));
    let mut cmd = proc::quiet(&OXLINT.programa()?.to_string_lossy());
    cmd.arg("--config").arg(baixado::gravar("oxlint.json", &configuracao)?).args(["--disable-nested-config", "--format", "json"]).current_dir(dir);
    let saida = executar(cmd, "oxlint", PRAZO)?;
    let relatorio: Relatorio = serde_json::from_slice(&saida.out).map_err(|_| "o oxlint falhou".to_string())?;
    Ok(ler(relatorio, arquivos))
}

fn ler(relatorio: Relatorio, arquivos: &[String]) -> Vec<Item> {
    let trocas = relatorio.diagnostics.into_iter().filter_map(|achado| {
        let (_, _, troca) = REGRAS.iter().find(|(grupo, regra, _)| achado.code == format!("{grupo}({regra})"))?;
        let arquivo = achado.filename.replace('\\', "/");
        let linha = achado.labels.first()?.span.line;
        arquivos.binary_search(&arquivo).is_ok().then_some((*troca, arquivo, linha))
    });
    polir::itens(trocas, Ferramenta::Oxlint)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_o_que_e_do_projeto_e_tem_troca_certa() {
        let relatorio = r#"{"diagnostics": [
            {"code": "unicorn(prefer-array-find)", "filename": "src\\b.ts", "labels": [{"span": {"offset": 1, "line": 4}}]},
            {"code": "oxc(no-accumulating-spread)", "filename": "src/a.ts", "labels": [{"span": {"line": 9}}, {"span": {"line": 2}}]},
            {"code": "unicorn(prefer-array-find)", "filename": "src/a.test.ts", "labels": [{"span": {"line": 1}}]},
            {"code": "unicorn(prefer-array-find)", "filename": "gerado/c.ts", "labels": [{"span": {"line": 1}}]},
            {"filename": "src/quebrado.ts"}]}"#;
        let arquivos: Vec<String> = ["src/a.test.ts", "src/a.ts", "src/b.ts", "src/quebrado.ts"].map(String::from).into();
        let linhas: Vec<String> = ler(serde_json::from_str(relatorio).unwrap(), &arquivos).iter().map(Item::linha).collect();
        assert_eq!(linhas, [
            "POLIR        [...tudo, novo] a cada volta do reduce → acrescentar ao que já existe · src/a.ts:9",
            "POLIR        filter que só usa um → find ou findLast · src/b.ts:4",
        ]);
    }
}
