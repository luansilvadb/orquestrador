//! Regras de release sem rede (porte do antigo `check-release.mjs`).
use super::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::json;

const WORDS: &str = "Texto concreto sobre a mudança, com o comportamento real do app e o que muda para quem usa. A descrição diz o que o usuário vê, o que mudou por baixo e qualquer limite que continua valendo depois da atualização.";

fn section(title: &str, words: &str) -> String {
    format!("## {title}\n\n{words}\n")
}

fn valid_notes(version: &str, previous: &str) -> String {
    let cmp = format!("Comparado com v{previous}, o app agora faz isso e aquilo, com a mesma base de dados e a mesma configuração do usuário.");
    [
        format!("# Orquestrador v{version}"),
        section("Resumo", WORDS),
        section("Novidades", WORDS),
        section("Melhorias e correções", WORDS),
        section("Impacto da atualização", WORDS),
        section("Requisitos e limitações", WORDS),
        section("Instalação", WORDS),
        section("Comparação com a versão anterior", &cmp),
    ]
    .join("\n")
}

fn notes() -> String {
    valid_notes("0.1.7", "0.1.6")
}

fn erro<T: std::fmt::Debug>(r: R<T>) -> String {
    r.expect_err("devia falhar")
}

fn contem(s: &str, re: &str) -> bool {
    regex::Regex::new(re).unwrap().is_match(s)
}

// ---------------------------------------------------------------- workflow

#[test]
fn workflow_so_pede_contents_write_e_so_publica_no_ultimo_passo_depois_de_conferir_o_rascunho() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let texto = std::fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    let wf: serde_yaml::Value = serde_yaml::from_str(&texto).unwrap();
    let permissoes = wf["permissions"].as_mapping().unwrap();
    assert_eq!(permissoes.len(), 1);
    assert_eq!(wf["permissions"]["contents"].as_str(), Some("write"));
    assert!(!texto.contains("wait-ci"));

    let steps = wf["jobs"]["release"]["steps"].as_sequence().unwrap();
    let runs: Vec<&str> = steps.iter().map(|s| s["run"].as_str().unwrap_or("")).collect();
    let ultimo = runs.len() - 1;
    let publica = regex::Regex::new(r"--draft=false|--latest").unwrap();
    let publicacoes: Vec<usize> = (0..runs.len()).filter(|&i| publica.is_match(runs[i])).collect();
    assert_eq!(publicacoes, [ultimo]);
    let cmd = runs[ultimo].find("gh release edit").unwrap();
    assert!(runs[ultimo][cmd..].contains("--draft=false --latest"));

    let conferencia = [
        "verify-manifest",
        "orquestrador-assinador.exe verificar",
        "orquestrador-compat-tauri.exe verificar",
        "verify-body",
    ];
    let conferencias: Vec<usize> = (0..runs.len()).filter(|&i| conferencia.iter().all(|c| runs[i].contains(c))).collect();
    assert_eq!(conferencias.len(), 1);
    assert!(conferencias[0] < ultimo);
}

// ---------------------------------------------------------------- notas, versões e manifesto

/// Assinatura no formato do Tauri: base64 do .sig do minisign, com o comentário confiável em tabs.
fn sig_for(version: &str, extra: &str) -> String {
    STANDARD.encode(format!(
        "untrusted comment: signature from tauri secret key\nRUSIG\ntrusted comment: timestamp:1700000000\tfile:Orquestrador_{version}_x64-setup.exe{extra}\tversion:{version}\nGLOBALSIG\n"
    ))
}

fn manifest(version: &str, sig: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "version": version, "notes": "antigas", "pub_date": "2026-10-14T00:00:00Z",
        "platforms": { "windows-x86_64": { "signature": sig, "url": "https://api.github.com/repos/x/assets/1" } },
    }))
    .unwrap()
}

/// latest.json já com a URL pública e as notas, como o fluxo de release publica.
fn manifest_pronto(version: &str, sig: &str, notes: &str) -> String {
    let mut m: Value = serde_json::from_str(&manifest(version, sig)).unwrap();
    m["platforms"]["windows-x86_64"]["url"] = installer_url(version, REPO).into();
    m["notes"] = canonical_text(notes.trim()).into();
    serde_json::to_string_pretty(&m).unwrap()
}

#[test]
fn notas_completas_passam_com_a_comparacao_citando_a_anterior() {
    assert!(note_problems(&notes(), "0.1.7", Some("0.1.6")).is_empty());
    assert!(check_notes(&notes(), "0.1.7", Some("0.1.6")).unwrap().starts_with("# Orquestrador v0.1.7"));
}

#[test]
fn notas_ausentes_vazias_ou_so_com_titulo_sao_recusadas() {
    for t in ["", "   \n", "# Orquestrador v0.1.7\n"] {
        assert!(erro(check_notes(t, "0.1.7", None)).contains("Notas da 0.1.7 recusadas"));
    }
}

#[test]
fn titulo_com_outra_versao_e_recusado() {
    assert!(note_problems(&valid_notes("0.1.6", "0.1.6"), "0.1.7", None).join("\n").contains("primeira linha"));
}

#[test]
fn texto_generico_e_de_modelo_e_recusado() {
    let generic = notes().replacen("## Resumo", "## Resumo\n\nTODO escrever depois", 1);
    assert!(note_problems(&generic, "0.1.7", Some("0.1.6")).join("\n").contains("genérico: \"TODO\""));
    let auto = notes().replacen("Texto concreto", "Instalador para Windows, por usuário. O app se atualiza sozinho ao abrir.", 1);
    assert!(note_problems(&auto, "0.1.7", Some("0.1.6")).join("\n").contains("genérico"));
}

#[test]
fn secao_obrigatoria_faltando_ou_vazia_e_recusada() {
    let n = notes();
    let (a, b) = (n.find("## Requisitos e limitações").unwrap(), n.find("## Instalação").unwrap());
    let missing = format!("{}{}", &n[..a], &n[b..]);
    assert!(note_problems(&missing, "0.1.7", Some("0.1.6")).join("\n").contains("falta a seção \"## Requisitos e limitações\""));
    let empty = n.replacen(&section("Resumo", WORDS), "## Resumo\n\n", 1);
    assert!(note_problems(&empty, "0.1.7", Some("0.1.6")).join("\n").contains("\"## Resumo\" está vazia ou curta demais"));
}

#[test]
fn notas_curtas_demais_sao_recusadas_mesmo_com_todas_as_secoes() {
    let short = ["# Orquestrador v0.1.7", "## Resumo\n\nCurto.", "## Novidades\n\nCurto."].join("\n");
    assert!(note_problems(&short, "0.1.7", None).join("\n").contains("curtas demais"));
}

#[test]
fn comparacao_que_nao_cita_a_anterior_e_recusada() {
    assert!(note_problems(&valid_notes("0.1.7", "0.1.5"), "0.1.7", Some("0.1.6")).join("\n").contains("não cita v0.1.6"));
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
fn manifesto_url_de_rascunho_assinatura_trocada_ou_notes_antigas_sao_recusados() {
    let sig = sig_for("0.1.7", "");
    let n = notes();
    let fixed = manifest_pronto("0.1.7", &sig, &n);
    verify_manifest(&fixed, "0.1.7", &sig, Some(&n), REPO).unwrap();
    assert!(erro(verify_manifest(&manifest("0.1.7", &sig), "0.1.7", &sig, Some(&n), REPO)).contains("URL https://api.github"));
    assert!(erro(verify_manifest(&fixed, "0.1.7", &sig_for("0.1.7", "\tother"), Some(&n), REPO)).contains("não é a do .sig"));
    assert!(erro(verify_manifest(&fixed, "0.1.7", &sig, Some("outra coisa"), REPO)).contains("notes do latest.json"));
    assert!(erro(verify_manifest(&fixed, "0.1.8", &sig, None, REPO)).contains("anuncia 0.1.7, não 0.1.8"));
}

#[test]
fn notes_do_latest_crlf_e_espaco_final_sao_o_mesmo_texto() {
    let sig = sig_for("0.1.7", "");
    let lf = notes();
    let crlf = lf.replace('\n', "\r\n");
    let mut m: Value = serde_json::from_str(&manifest_pronto("0.1.7", &sig, &lf)).unwrap();
    m["notes"] = crlf.clone().into();
    let crlf_manifest = serde_json::to_string_pretty(&m).unwrap();
    verify_manifest(&crlf_manifest, "0.1.7", &sig, Some(&lf), REPO).unwrap();
    verify_manifest(&manifest_pronto("0.1.7", &sig, &crlf), "0.1.7", &sig, Some(&crlf), REPO).unwrap();
    verify_manifest(&crlf_manifest, "0.1.7", &sig, Some(&format!("{crlf}\r\n")), REPO).unwrap();
    assert!(erro(verify_manifest(&crlf_manifest, "0.1.7", &sig, Some(&lf.replacen("Resumo", "Resumo alterado", 1)), REPO)).contains("notes do latest.json"));
    assert!(erro(verify_manifest(&crlf_manifest, "0.1.7", &sig, Some(&format!("{lf}x")), REPO)).contains("notes do latest.json"));
    let out: Value = serde_json::from_str(&manifest_pronto("0.1.7", &sig, &crlf)).unwrap();
    assert_eq!(out["notes"], lf.trim());
}

// ---------------------------------------------------------------- corpo

#[test]
fn corpo_da_release_sem_titulo_com_todas_as_secoes_na_ordem() {
    let body = release_body(&notes());
    assert!(body.starts_with("## Resumo\n"));
    assert!(!contem(&body, r"(?m)^# "));
    let titulos: Vec<&str> = secoes(&body).iter().map(|(t, _)| *t).collect();
    assert_eq!(titulos, REQUIRED_SECTIONS);
    assert_eq!(release_body(&format!("\r\n\r\n{}\r\n", notes().replace('\n', "\r\n"))), body);
}

#[test]
fn corpo_da_release_igual_as_notas_e_alteracoes_recusadas() {
    let n = notes();
    let body = release_body(&n);
    let ok = "corpo da release igual às notas, sem o título.";
    assert_eq!(verify_body(&format!("{body}\n\n"), &n).unwrap(), ok);
    assert_eq!(verify_body(&body.replace('\n', "\r\n"), &n).unwrap(), ok);
    let (a, b) = (body.find("## Instalação").unwrap(), body.find("## Comparação").unwrap());
    for ruim in [
        n.clone(),
        format!("# Orquestrador v0.1.7\r\n\r\n{body}"),
        format!("{}{}", &body[..a], &body[b..]),
        format!("{body}x"),
        body.replacen("Resumo", "Resumo alterado", 1),
        String::new(),
    ] {
        assert!(erro(verify_body(&ruim, &n)).contains("sem o título"));
    }
}
