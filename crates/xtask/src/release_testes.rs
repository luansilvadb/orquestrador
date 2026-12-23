//! Regras de release sem rede.
use super::*;
use serde_json::json;

const NOTAS: &str = "# Orquestrador v0.1.7\n\n- A tela tal faz isto.\n- O defeito tal sumiu.\n";

fn erro<T: std::fmt::Debug>(r: R<T>) -> String {
    r.expect_err("devia falhar")
}

fn contem(s: &str, re: &str) -> bool {
    regex::Regex::new(re).unwrap().is_match(s)
}

/// O `latest.json` como o empacotamento o grava.
fn manifesto(version: &str, url: &str, notes: &str) -> String {
    json!({ "version": version, "notes": notes, "pub_date": "2026-10-14T00:00:00Z", "platforms": { "windows-x86_64": { "url": url } } }).to_string()
}

// ---------------------------------------------------------------- notas, versões e manifesto

#[test]
fn notas_sao_texto_livre_e_so_nao_podem_ser_vazias() {
    for t in [NOTAS, "Uma linha basta.", "# Outro título\n\nUma linha.", "## Só uma seção\n"] {
        check_notes(t, "0.1.7").unwrap();
    }
    for t in ["", "  \r\n\n", "# Orquestrador v0.1.7", "# Orquestrador v0.1.7\r\n\r\n"] {
        assert!(erro(check_notes(t, "0.1.7")).contains("As notas da 0.1.7 estão vazias"), "{t:?}");
    }
}

#[test]
fn versoes_iguais_passam_e_divergente_e_apontado() {
    let m = |p: &[(&str, Option<&str>)]| p.iter().map(|(k, v)| (k.to_string(), v.map(String::from))).collect::<BTreeMap<_, _>>();
    let same = m(&[("a", Some("0.1.7")), ("b", Some("0.1.7"))]);
    assert_eq!(check_versions(&same, "0.1.7").unwrap(), "0.1.7");
    let e = erro(check_versions(&m(&[("a", Some("0.1.7")), ("b", Some("0.1.6")), ("c", None)]), "0.1.7"));
    assert!(contem(&e, r"b: 0\.1\.6[\s\S]*c: ausente"));
    assert!(erro(check_versions(&same, "v0.1.7")).contains("não é uma versão X.Y.Z"));
}

#[test]
fn cargo_le_a_versao_do_package_e_as_entradas_no_lock() {
    let toml = "[package]\nname = \"orquestrador\"\nversion = \"0.1.7\"\n\n[dependencies]\nserde = { version = \"1\" }\n";
    assert_eq!(cargo_package_version(toml, "[package]").as_deref(), Some("0.1.7"));
    assert_eq!(cargo_package_version("[dependencies]\nversion = \"9.9.9\"\n", "[package]"), None);
    assert_eq!(
        cargo_package_version("[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.1.8\"\n", "[workspace.package]").as_deref(),
        Some("0.1.8")
    );
    let lock = "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n\n[[package]]\nname = \"orquestrador\"\nversion = \"0.1.7\"\ndependencies = []\n";
    assert_eq!(cargo_lock_versions(lock, "orquestrador"), ["0.1.7"]);
    assert!(cargo_lock_versions("name = \"x\"\n", "orquestrador").is_empty());
}

#[test]
fn repositorio_tem_as_versoes_sincronizadas() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let v = manifest_versions(&root).unwrap();
    let ws = v["Cargo.toml ([workspace.package])"].clone().unwrap();
    check_versions(&v, &ws).unwrap();
}

#[test]
fn manifesto_com_outra_url_versao_ou_notas_e_recusado() {
    let url = installer_url("0.1.7", REPO);
    let bom = manifesto("0.1.7", &url, NOTAS);
    verify_manifest(&bom, "0.1.7", NOTAS, REPO).unwrap();
    verify_manifest(&manifesto("0.1.7", &url, &NOTAS.replace('\n', "\r\n")), "0.1.7", &format!("{NOTAS}\n"), REPO).unwrap();
    assert!(erro(verify_manifest(&manifesto("0.1.7", "https://api.github.com/x", NOTAS), "0.1.7", NOTAS, REPO)).contains("URL https://api.github"));
    assert!(erro(verify_manifest(&bom, "0.1.7", "outra coisa", REPO)).contains("notes do latest.json"));
    assert!(erro(verify_manifest(&bom, "0.1.8", NOTAS, REPO)).contains("anuncia 0.1.7, não 0.1.8"));
    assert!(erro(verify_manifest(r#"{"version":"0.1.7","platforms":{}}"#, "0.1.7", NOTAS, REPO)).contains("sem windows-x86_64"));
}

// ---------------------------------------------------------------- corpo

#[test]
fn corpo_da_release_sao_as_notas_sem_o_titulo() {
    let corpo = "- A tela tal faz isto.\n- O defeito tal sumiu.";
    assert_eq!(release_body(NOTAS), corpo);
    assert_eq!(release_body(corpo), corpo, "o título é opcional");
    assert_eq!(release_body(&format!("\r\n{}\r\n", NOTAS.replace('\n', "\r\n"))), corpo);

    verify_body(&format!("{corpo}\r\n\r\n"), NOTAS).unwrap();
    for ruim in [NOTAS, "- A tela tal faz isto.", ""] {
        assert!(erro(verify_body(ruim, NOTAS)).contains("sem o título"), "{ruim:?}");
    }
}
