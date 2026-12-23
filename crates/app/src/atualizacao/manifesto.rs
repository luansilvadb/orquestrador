//! O `latest.json`: plataforma `windows-x86_64-nsis` ou `windows-x86_64`, e versão só maior. O instalador não é conferido
//! por assinatura: vale o que está na release do GitHub, por HTTPS. O campo `signature`, se vier, é ignorado.
use semver::Version;
use serde::Deserialize;
use std::collections::HashMap;

/// Chaves de plataforma na ordem em que o Tauri procura.
pub const ALVOS: [&str; 2] = ["windows-x86_64-nsis", "windows-x86_64"];

#[derive(Debug, Clone, PartialEq)]
pub struct Lancamento {
    pub versao: Version,
    pub url: String,
}

#[derive(Debug, PartialEq)]
pub enum Erro {
    /// JSON fora do formato.
    Formato(String),
    /// Versão superior sem entrada para o Windows.
    SemPlataforma,
}

#[derive(Deserialize)]
struct Entrada {
    url: String,
}

#[derive(Deserialize)]
struct Bruto {
    #[serde(alias = "name")]
    version: String,
    platforms: Option<HashMap<String, Entrada>>,
    url: Option<String>,
}

fn versao(s: &str) -> Result<Version, Erro> {
    Version::parse(s.trim().trim_start_matches('v')).map_err(|e| Erro::Formato(format!("versão {s:?}: {e}")))
}

/// `None` quando não há versão maior que `atual` (sem downgrade, como `allowDowngrades: false`).
pub fn ler(json: &str, atual: &str) -> Result<Option<Lancamento>, Erro> {
    let b: Bruto = serde_json::from_str(json).map_err(|e| Erro::Formato(e.to_string()))?;
    let v = versao(&b.version)?;
    if v <= versao(atual)? {
        return Ok(None);
    }
    let url = match b.platforms {
        Some(mut p) => ALVOS.iter().find_map(|a| p.remove(*a)).ok_or(Erro::SemPlataforma)?.url,
        None => b.url.ok_or_else(|| Erro::Formato("sem `platforms` nem `url`".into()))?,
    };
    Ok(Some(Lancamento { versao: v, url }))
}

#[cfg(test)]
mod testes {
    use super::*;

    fn manifesto(versao: &str, plataforma: &str) -> String {
        serde_json::json!({
            "version": versao, "notes": "n", "pub_date": "2026-11-15T00:00:00Z",
            "platforms": { plataforma: { "url": "https://x/Orquestrador_0.2.0_x64-setup.exe" } }
        })
        .to_string()
    }

    #[test]
    fn so_versao_maior_e_atualizacao() {
        assert!(ler(&manifesto("0.2.0", "windows-x86_64"), "0.1.48").unwrap().is_some());
        assert_eq!(ler(&manifesto("0.1.48", "windows-x86_64"), "0.1.48"), Ok(None));
        assert_eq!(ler(&manifesto("0.1.9", "windows-x86_64"), "0.1.48"), Ok(None), "sem downgrade");
        assert!(ler(&manifesto("v0.2.0", "windows-x86_64"), "0.2.0-teste.2").unwrap().is_some());
        assert!(ler(&manifesto("0.2.0-teste.2", "windows-x86_64"), "0.2.0-teste.1").unwrap().is_some());
    }

    #[test]
    fn escolhe_a_plataforma_do_windows() {
        assert_eq!(ler(&manifesto("0.2.0", "linux-x86_64"), "0.1.48"), Err(Erro::SemPlataforma));
        let l = ler(&manifesto("0.2.0", "windows-x86_64-nsis"), "0.1.48").unwrap().unwrap();
        assert!(l.url.ends_with("setup.exe"));
        assert!(matches!(ler("{\"versao\":1}", "0.1.48"), Err(Erro::Formato(_))));
    }

    #[test]
    fn manifesto_dinamico_tambem_vale() {
        let j = serde_json::json!({ "version": "0.2.0", "url": "https://x/a.exe" }).to_string();
        assert_eq!(ler(&j, "0.1.48").unwrap().unwrap().url, "https://x/a.exe");
    }

    #[test]
    fn com_assinatura_ou_sem_e_o_mesmo_lancamento() {
        let com = serde_json::json!({
            "version": "0.2.0",
            "platforms": { "windows-x86_64": { "url": "https://x/Orquestrador_0.2.0_x64-setup.exe", "signature": "qualquer" } }
        });
        assert_eq!(ler(&com.to_string(), "0.1.48"), ler(&manifesto("0.2.0", "windows-x86_64"), "0.1.48"));
    }
}
