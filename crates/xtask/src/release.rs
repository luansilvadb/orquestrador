//! Regras do fluxo de release: versões iguais nos manifestos, as notas e o `latest.json` que o app lê.
//! Uso: `cargo xtask release <comando> ...` (detalhes em releases/README.md).
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

pub const REPO: &str = "luansilvadb/orquestrador";
static SEMVER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$").unwrap());
pub type R<T> = Result<T, String>;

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

/// O formato é livre: basta haver texto além do título, que é opcional.
pub fn check_notes(text: &str, version: &str) -> R<()> {
    if release_body(text).is_empty() {
        return Err(format!("As notas da {version} estão vazias. Escreva em poucas linhas o que mudou."));
    }
    Ok(())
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

pub fn verify_manifest(text: &str, version: &str, notes: &str, repo: &str) -> R<String> {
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
    }
    if canonical_text(m["notes"].as_str().unwrap_or("")) != canonical_text(notes) {
        problems.push("notes do latest.json não são o texto completo de releases".into());
    }
    if problems.is_empty() {
        Ok(format!("latest.json de {version}: URL e notes conferidos."))
    } else {
        Err(format!("latest.json recusado:\n  - {}", problems.join("\n  - ")))
    }
}

// ---------------------------------------------------------------- corpo

/// Só diferença de representação é ignorada: CRLF x LF e espaço final.
pub fn canonical_text(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end().to_string()
}

/// Corpo da release: o GitHub já mostra o nome, então o H1 da fonte, se houver, não entra.
pub fn release_body(notes: &str) -> String {
    let c = canonical_text(notes);
    let t = c.trim_start();
    let sem_h1 = match (t.starts_with("# "), t.find('\n')) {
        (true, Some(i)) => &t[i + 1..],
        (true, None) => "",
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

const USO: &str = "comandos: publicar X.Y.Z [--sem-testes] [--ensaio], check-versions [X.Y.Z], verify-manifest X.Y.Z latest.json notas.md, release-body X.Y.Z corpo.md, verify-body corpo.md notas.md";

pub fn run(root: &Path, args: &[String]) -> R<String> {
    let read = |p: &str| std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"));
    let arg = |i: usize| args.get(i).map(String::as_str);
    let precisa = |n: usize| if args.len() > n { Ok(()) } else { Err(USO.to_string()) };
    match arg(0) {
        Some("publicar") => crate::publicar::run(root, &args[1..]),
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
        Some("verify-manifest") => {
            precisa(3)?;
            verify_manifest(&read(&args[2])?, &args[1], &read(&args[3])?, REPO)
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
mod testes;
