//! O que o leitor tira de um `Cargo.toml`: os alvos do pacote, que são as raízes das árvores de módulos, e as
//! dependências por caminho, que são o que um nome de crate quer dizer. O que não tem `path` é biblioteca de fora.
use std::collections::BTreeMap;
use toml::{Table, Value};

/// As famílias de alvos além da lib e do build: a tabela, a pasta onde o Cargo os acha sozinho e a chave que desliga.
pub(super) const FAMILIAS: [(&str, &str, &str); 4] =
    [("bin", "src/bin", "autobins"), ("test", "tests", "autotests"), ("example", "examples", "autoexamples"), ("bench", "benches", "autobenches")];

#[derive(Default)]
pub(super) struct Manifesto {
    /// `[package]`; o manifesto só de workspace não tem.
    pub pacote: Option<Pacote>,
    /// As `[workspace.dependencies]`; `None` sem `[workspace]`.
    pub workspace: Option<BTreeMap<String, Dependencia>>,
}

pub(super) struct Pacote {
    pub nome: String,
    /// `[lib] name`, ou o nome do pacote com `_` no lugar de `-`.
    pub nome_da_lib: String,
    /// `[lib] path`.
    pub lib: Option<String>,
    pub autolib: bool,
    /// O script de build; `None` com `build = false`.
    pub build: Option<String>,
    /// Os `[[bin]]`, `[[test]]`, `[[example]]` e `[[bench]]`, na ordem de `FAMILIAS`.
    pub declarados: [Vec<Declarado>; 4],
    /// Se cada família é achada sozinha, na mesma ordem.
    pub automaticos: [bool; 4],
    /// As de `[dependencies]` e `[dev-dependencies]`, inclusive as de `[target.*]`, por chave.
    pub dependencias: Vec<(String, Dependencia)>,
    /// Só as de `[dependencies]`: o que a lib leva a quem depende dela, e por isso o que um `use *` dela pode trazer.
    pub dependencias_normais: Vec<(String, Dependencia)>,
    pub dependencias_de_build: Vec<(String, Dependencia)>,
}

pub(super) struct Declarado {
    pub nome: Option<String>,
    pub caminho: Option<String>,
}

#[derive(Clone, Default)]
pub(super) struct Dependencia {
    pub caminho: Option<String>,
    /// `package = "…"`: a chave é o nome que o código usa.
    pub pacote: Option<String>,
    /// `workspace = true`: o resto está na raiz do workspace.
    pub workspace: bool,
}

/// O que não for TOML volta vazio: não se sabe o que declara, e quem depender dele fica sem resposta.
pub(super) fn ler(texto: &str) -> Manifesto {
    let Ok(tabela) = toml::from_str::<Table>(texto) else { return Manifesto::default() };
    let workspace = tabela.get("workspace").and_then(Value::as_table).map(|w| dependencias(w, &["dependencies"]).into_iter().collect());
    Manifesto { pacote: pacote(&tabela), workspace }
}

fn pacote(tabela: &Table) -> Option<Pacote> {
    let pacote = tabela.get("package")?.as_table()?;
    let nome = pacote.get("name")?.as_str()?.to_string();
    let lib = tabela.get("lib").and_then(Value::as_table);
    let texto = |t: Option<&Table>, chave: &str| t?.get(chave)?.as_str().map(str::to_string);
    let ligado = |chave: &str| pacote.get(chave).and_then(Value::as_bool).unwrap_or(true);
    let build = match pacote.get("build") {
        Some(Value::Boolean(false)) => None,
        Some(Value::String(caminho)) => Some(caminho.clone()),
        _ => Some("build.rs".to_string()),
    };
    let declarados = FAMILIAS.map(|(tabela_de_alvos, _, _)| {
        let alvos = tabela.get(tabela_de_alvos).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        alvos.iter().filter_map(Value::as_table).map(|a| Declarado { nome: texto(Some(a), "name"), caminho: texto(Some(a), "path") }).collect()
    });
    // As tabelas gerais e as de cada `[target.'…']`: o alvo de compilação não muda para onde o nome aponta.
    let mut escopos = vec![tabela];
    if let Some(alvos) = tabela.get("target").and_then(Value::as_table) {
        escopos.extend(alvos.values().filter_map(Value::as_table));
    }
    let das = |chaves: &[&str]| escopos.iter().flat_map(|t| dependencias(t, chaves)).collect::<Vec<_>>();
    Some(Pacote {
        nome_da_lib: texto(lib, "name").unwrap_or_else(|| nome.replace('-', "_")),
        lib: texto(lib, "path"),
        autolib: ligado("autolib"),
        build,
        declarados,
        automaticos: FAMILIAS.map(|(_, _, chave)| ligado(chave)),
        dependencias: das(&["dependencies", "dev-dependencies", "dev_dependencies"]),
        dependencias_normais: das(&["dependencies"]),
        dependencias_de_build: das(&["build-dependencies", "build_dependencies"]),
        nome,
    })
}

fn dependencias(tabela: &Table, chaves: &[&str]) -> Vec<(String, Dependencia)> {
    chaves
        .iter()
        .filter_map(|chave| tabela.get(*chave)?.as_table())
        .flatten()
        .map(|(nome, valor)| {
            let texto = |chave: &str| valor.get(chave).and_then(Value::as_str).map(str::to_string);
            let workspace = valor.get("workspace").and_then(Value::as_bool).unwrap_or(false);
            (nome.clone(), Dependencia { caminho: texto("path"), pacote: texto("package"), workspace })
        })
        .collect()
}
