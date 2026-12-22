//! Regras do fluxo de release: versões iguais nos manifestos, notas completas, o `latest.json` que o app lê e a
//! conferência do instalador. Uso: `cargo xtask release <comando> ...` (detalhes em releases/README.md).
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

pub const REPO: &str = "luansilvadb/orquestrador";
pub const REQUIRED_SECTIONS: [&str; 7] = [
    "Resumo",
    "Novidades",
    "Melhorias e correções",
    "Impacto da atualização",
    "Requisitos e limitações",
    "Instalação",
    "Comparação com a versão anterior",
];
// Texto de modelo ou de release automática: não pode chegar à release.
static PLACEHOLDER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?-u:\b)(TODO|TBD|XXX)(?-u:\b)|\{\{|<!--|Instalador para Windows, por usuário\. O app se atualiza sozinho ao abrir\.").unwrap()
});
static SEMVER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$").unwrap());
const MIN_NOTES_CHARS: usize = 1500;
const MIN_SECTION_CHARS: usize = 60;

pub type R<T> = Result<T, String>;

/// Tamanho como o `length` do JavaScript (unidades UTF-16), para os mínimos valerem igual.
fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

// ---------------------------------------------------------------- versões

pub fn check_semver(version: &str) -> R<&str> {
    if SEMVER.is_match(version) {
        Ok(version)
    } else {
        Err(format!("\"{version}\" não é uma versão X.Y.Z."))
    }
}

/// `version` da seção pedida do Cargo.toml (padrão `[package]`), não a de dependências.
pub fn cargo_package_version(text: &str, section: &str) -> Option<String> {
    let mut linhas = text.lines();
    linhas.by_ref().find(|l| *l == section)?;
    static V: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"^version\s*=\s*"([^"]+)""#).unwrap());
    for line in linhas {
        if line.starts_with('[') {
            break;
        }
        if let Some(m) = V.captures(line) {
            return Some(m[1].to_string());
        }
    }
    None
}

/// Todas as versões do pacote `name` no Cargo.lock (deve haver uma só).
pub fn cargo_lock_versions(text: &str, name: &str) -> Vec<String> {
    static P: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new("^\\s*name = \"([^\"]+)\"\r?\nversion = \"([^\"]+)\"").unwrap());
    text.split("[[package]]")
        .filter_map(|b| P.captures(b))
        .filter(|m| &m[1] == name)
        .map(|m| m[2].to_string())
        .collect()
}

/// Versões por arquivo: o `[workspace.package]` e os pacotes do app no Cargo.lock.
pub fn manifest_versions(root: &Path) -> R<BTreeMap<String, Option<String>>> {
    let read = |p: &str| std::fs::read_to_string(root.join(p)).map_err(|e| format!("{p}: {e}"));
    let mut out = BTreeMap::new();
    out.insert("Cargo.toml ([workspace.package])".into(), cargo_package_version(&read("Cargo.toml")?, "[workspace.package]"));
    let lock = read("Cargo.lock")?;
    let one = |e: Vec<String>| if e.len() == 1 { e[0].clone() } else { format!("{} entradas", e.len()) };
    for p in ["orquestrador-core", "orquestrador-app"] {
        out.insert(format!("Cargo.lock ({p})"), Some(one(cargo_lock_versions(&lock, p))));
    }
    Ok(out)
}

pub fn check_versions<'a>(versions: &BTreeMap<String, Option<String>>, expected: &'a str) -> R<&'a str> {
    check_semver(expected)?;
    let wrong: Vec<String> = versions
        .iter()
        .filter(|(_, f)| f.as_deref() != Some(expected))
        .map(|(file, f)| format!("  {file}: {}", f.as_deref().unwrap_or("ausente")))
        .collect();
    if wrong.is_empty() {
        Ok(expected)
    } else {
        Err(format!("A versão {expected} não bate com:\n{}", wrong.join("\n")))
    }
}

// ---------------------------------------------------------------- notas

/// Partes depois de cada `## ` no começo de linha, como `split(/^## /m).slice(1)`.
fn secoes(body: &str) -> Vec<(&str, &str)> {
    let mut inicios: Vec<usize> = Vec::new();
    if body.starts_with("## ") {
        inicios.push(0);
    }
    inicios.extend(body.match_indices("\n## ").map(|(i, _)| i + 1));
    inicios
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            let fim = inicios.get(k + 1).map_or(body.len(), |&f| f);
            let part = &body[i + 3..fim];
            match part.find('\n') {
                Some(e) => (part[..e].trim(), part[e + 1..].trim()),
                None => ("", part.trim()),
            }
        })
        .collect()
}

/// Lista de problemas; vazia quer dizer que as notas servem.
pub fn note_problems(text: &str, version: &str, previous: Option<&str>) -> Vec<String> {
    let body = text.trim();
    let mut problems = Vec::new();
    if body.split('\n').next().unwrap_or("").trim() != format!("# Orquestrador v{version}") {
        problems.push(format!("a primeira linha deve ser \"# Orquestrador v{version}\""));
    }
    if len16(body) < MIN_NOTES_CHARS {
        problems.push(format!("notas curtas demais ({} caracteres; mínimo {MIN_NOTES_CHARS})", len16(body)));
    }
    if let Some(m) = PLACEHOLDER.find(body) {
        problems.push(format!("texto de modelo ou genérico: \"{}\"", m.as_str()));
    }
    let sections = secoes(body);
    for required in REQUIRED_SECTIONS {
        match sections.iter().find(|(t, _)| t.starts_with(required)) {
            None => problems.push(format!("falta a seção \"## {required}\"")),
            Some((_, t)) if len16(t) < MIN_SECTION_CHARS => {
                problems.push(format!("a seção \"## {required}\" está vazia ou curta demais"))
            }
            Some((_, t)) => {
                if let Some(p) = previous.filter(|p| !p.is_empty() && required.starts_with("Comparação")) {
                    if !t.contains(&format!("v{p}")) {
                        problems.push(format!("a comparação não cita v{p}"));
                    }
                }
            }
        }
    }
    problems
}

pub fn check_notes(text: &str, version: &str, previous: Option<&str>) -> R<String> {
    let p = note_problems(text, version, previous);
    if p.is_empty() {
        Ok(text.trim().to_string())
    } else {
        Err(format!("Notas da {version} recusadas:\n  - {}", p.join("\n  - ")))
    }
}

// ---------------------------------------------------------------- manifesto

pub fn installer_name(version: &str) -> String {
    format!("Orquestrador_{version}_x64-setup.exe")
}

pub fn installer_url(version: &str, repo: &str) -> String {
    format!("https://github.com/{repo}/releases/download/v{version}/{}", installer_name(version))
}

fn json_texto(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), String::from)
}

pub fn verify_manifest(text: &str, version: &str, sig_text: &str, notes: Option<&str>, repo: &str) -> R<String> {
    let m: Value = serde_json::from_str(text).map_err(|e| format!("latest.json inválido: {e}"))?;
    let mut problems = Vec::new();
    if m["version"] != version {
        problems.push(format!("anuncia {}, não {version}", json_texto(&m["version"])));
    }
    let p = &m["platforms"]["windows-x86_64"];
    if p.is_null() {
        problems.push("sem windows-x86_64".into());
    } else {
        let url = installer_url(version, repo);
        if p["url"] != url.as_str() {
            problems.push(format!("URL {}, esperada {url}", json_texto(&p["url"])));
        }
        if p["signature"] != sig_text.trim() {
            problems.push("a assinatura não é a do .sig enviado".into());
        }
    }
    if let Some(n) = notes {
        if canonical_text(m["notes"].as_str().unwrap_or("")) != canonical_text(n) {
            problems.push("notes do latest.json não são o texto completo de releases".into());
        }
    }
    if problems.is_empty() {
        Ok(format!("latest.json de {version}: URL, assinatura e notes conferidos."))
    } else {
        Err(format!("latest.json recusado:\n  - {}", problems.join("\n  - ")))
    }
}

// ---------------------------------------------------------------- corpo

/// Só diferença de representação é ignorada: CRLF x LF e espaço final.
pub fn canonical_text(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end().to_string()
}

/// Corpo da release: o GitHub já mostra o nome, então o H1 da fonte não entra. Começa em `## Resumo`.
pub fn release_body(notes: &str) -> String {
    let c = canonical_text(notes);
    let t = c.trim_start();
    let sem_h1 = match (t.starts_with("# "), t.find('\n')) {
        (true, Some(i)) => &t[i + 1..],
        _ => t,
    };
    sem_h1.trim_start().to_string()
}

pub fn verify_body(body: &str, notes: &str) -> R<String> {
    if canonical_text(body) != release_body(notes) {
        return Err("o corpo da release não é o texto completo de releases, sem o título.".into());
    }
    Ok("corpo da release igual às notas, sem o título.".into())
}

// ---------------------------------------------------------------- comandos

const USO: &str = "comandos: publicar X.Y.Z [--sem-testes] [--ensaio], senha-da-chave, check-versions [X.Y.Z], check-notes X.Y.Z [anterior], verify-manifest X.Y.Z latest.json arquivo.sig [notas.md], release-body X.Y.Z corpo.md, verify-body corpo.md notas.md";

pub fn run(root: &Path, args: &[String]) -> R<String> {
    let read = |p: &str| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"));
    let arg = |i: usize| args.get(i).map(String::as_str);
    let precisa = |n: usize| if args.len() > n { Ok(()) } else { Err(USO.to_string()) };
    match arg(0) {
        Some("publicar") => crate::publicar::run(root, &args[1..]),
        Some("senha-da-chave") if args.len() == 1 => crate::publicar::senha_da_chave(root),
        Some("check-versions") => {
            let v = manifest_versions(root)?;
            let expected = match arg(1) {
                Some(e) => e.to_string(),
                None => v
                    .get("Cargo.toml ([workspace.package])")
                    .cloned()
                    .flatten()
                    .unwrap_or_default(),
            };
            check_versions(&v, &expected)?;
            Ok(format!("Versões {expected} sincronizadas em todos os manifests."))
        }
        Some("check-notes") => {
            precisa(1)?;
            let version = &args[1];
            let path = root.join(format!("releases/v{version}.md"));
            let text = std::fs::read_to_string(&path)
                .map_err(|_| format!("Notas ausentes: {} não existe. A release não sai sem elas.", path.display()))?;
            check_notes(&text, version, arg(2))?;
            Ok(format!("Notas da v{version} completas."))
        }
        Some("verify-manifest") => {
            precisa(3)?;
            let notes = args.get(4).map(|p| read(p)).transpose()?;
            verify_manifest(&read(&args[2])?, &args[1], &read(&args[3])?, notes.as_deref(), REPO)
        }
        Some("release-body") => {
            precisa(2)?;
            check_semver(&args[1])?;
            let notas = std::fs::read_to_string(root.join(format!("releases/v{}.md", args[1]))).map_err(|e| e.to_string())?;
            std::fs::write(&args[2], release_body(&notas)).map_err(|e| e.to_string())?;
            Ok(format!("Corpo da release {} gravado em {}, sem o título.", args[1], args[2]))
        }
        Some("verify-body") => {
            precisa(2)?;
            verify_body(&read(&args[1])?, &read(&args[2])?)
        }
        _ => Err(USO.into()),
    }
}

#[cfg(test)]
#[path = "release_testes.rs"]
pub(crate) mod testes;
