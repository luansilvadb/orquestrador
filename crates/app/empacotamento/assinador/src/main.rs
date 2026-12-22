//! Assinatura e manifesto da atualização, no formato do `tauri-plugin-updater` 2 (o 0.1.48 instalado o exige):
//! `.sig` em base64 de uma caixa minisign com `version:` no comentário confiável e `latest.json` com `windows-x86_64`.
//! Uso:
//!   assinador chaves <arquivo>                              par sem senha (<arquivo> e <arquivo>.pub), só para testes
//!   assinador assinar <chave> <instalador> <versão>         grava <instalador>.sig; <chave> é caminho ou conteúdo
//!   assinador abre                                          confere se a senha abre a chave de ORQ_CHAVE_ASSINATURA
//!   assinador senha <arquivo>                               troca a senha da chave pela de ORQ_CHAVE_SENHA_NOVA
//!   assinador manifesto <versão> <url> <sig> <notas|-> <saída>
//!   assinador verificar <pubkey> <versão> <latest.json> <instalador>
//! A senha da chave vem sempre de ORQ_CHAVE_SENHA (sem ela, é a vazia), nunca de um argumento. Quando ela não abre a chave,
//! a saída é 3.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use minisign::{KeyPair, SecretKey, SecretKeyBox};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PLATAFORMAS: [&str; 2] = ["windows-x86_64", "windows-x86_64-nsis"];
const CHAVE: &str = "ORQ_CHAVE_ASSINATURA";
const SENHA: &str = "ORQ_CHAVE_SENHA";
const SENHA_NOVA: &str = "ORQ_CHAVE_SENHA_NOVA";
const SENHA_ERRADA: &str = "a senha não abre a chave privada";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match a.as_slice() {
        ["chaves", arquivo] => chaves(Path::new(arquivo)),
        ["assinar", chave, instalador, versao] => assinar(chave, Path::new(instalador), versao),
        ["abre"] => abrir(&ambiente(CHAVE), &ambiente(SENHA)).map(|_| ()),
        ["senha", arquivo] => trocar_senha(Path::new(arquivo), &ambiente(SENHA), &ambiente(SENHA_NOVA)),
        ["manifesto", versao, url, sig, notas, saida] => manifesto(versao, url, Path::new(sig), notas, Path::new(saida)),
        ["verificar", pubkey, versao, manifesto, instalador] => verificar(pubkey, versao, Path::new(manifesto), Path::new(instalador)),
        _ => Err("uso: assinador chaves|assinar|abre|senha|manifesto|verificar … (ver src/main.rs)".into()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("assinador: {e}");
            ExitCode::from(if e == SENHA_ERRADA { 3 } else { 1 })
        }
    }
}

type R<T = ()> = Result<T, String>;

fn ambiente(nome: &str) -> String {
    std::env::var(nome).unwrap_or_default()
}

fn ler(p: &Path) -> R<String> {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).map_err(|e| format!("{}: {e}", p.display()))
}

fn b64_texto(s: &str) -> R<String> {
    let bytes = STANDARD.decode(s.trim()).map_err(|e| format!("base64 inválido: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "base64 não é texto".into())
}

fn chaves(arquivo: &Path) -> R {
    let par = KeyPair::generate_encrypted_keypair(Some(String::new())).map_err(|e| e.to_string())?;
    let sk = STANDARD.encode(par.sk.to_box(None).map_err(|e| e.to_string())?.to_string());
    let pk = STANDARD.encode(par.pk.to_box().map_err(|e| e.to_string())?.to_string());
    std::fs::write(arquivo, sk).map_err(|e| e.to_string())?;
    std::fs::write(arquivo.with_extension("pub"), &pk).map_err(|e| e.to_string())?;
    println!("{pk}");
    Ok(())
}

/// A chave privada, de um caminho ou do próprio conteúdo.
fn abrir(chave: &str, senha: &str) -> R<SecretKey> {
    let conteudo = if Path::new(chave).is_file() { ler(Path::new(chave))? } else { chave.trim().to_string() };
    let aberta = SecretKeyBox::from_string(&b64_texto(&conteudo)?).and_then(|b| b.into_secret_key(Some(senha.to_string())));
    aberta.map_err(|e| match e.to_string() {
        // O texto é o da versão fixada no Cargo.toml.
        e if e == "Wrong password for that key" => SENHA_ERRADA.to_string(),
        e => format!("chave privada: {e}"),
    })
}

/// `chave` cifrada com `senha`, como `chaves` a grava. O minisign só cifra a chave que ele mesmo gera, então gera um par
/// descartável com essa senha: a diferença entre ele aberto e cifrado é a sequência que a senha e o sal dele produzem, e é
/// ela que cifra a chave. O par não sai daqui, então a sequência só se usa esta vez.
fn cifrar(chave: &SecretKey, senha: &str) -> R<String> {
    // Os algoritmos (2 + 2 + 2), o sal (32) e os parâmetros do scrypt (8 + 8); daí em diante, tudo é cifrado.
    const CABECALHO: usize = 54;
    let par = KeyPair::generate_encrypted_keypair(Some(senha.to_string())).map_err(|e| e.to_string())?;
    let caixa = par.sk.to_box(None).map_err(|e| e.to_string())?;
    let aberto = caixa.into_secret_key(Some(senha.to_string())).map_err(|e| e.to_string())?.to_bytes();
    let mut bytes = par.sk.to_bytes();
    for ((byte, aberto), chave) in bytes.iter_mut().zip(aberto).zip(chave.to_bytes()).skip(CABECALHO) {
        *byte ^= aberto ^ chave;
    }
    let caixa = SecretKey::from_bytes(&bytes).and_then(|sk| sk.to_box(None)).map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(caixa.to_string()))
}

/// Troca a senha da chave de `arquivo`. A chave é a mesma, então a pública e os apps instalados não mudam. O arquivo só é
/// trocado, de uma vez, depois de a cópia nova abrir com a senha nova e dar a mesma chave.
fn trocar_senha(arquivo: &Path, atual: &str, nova: &str) -> R {
    if nova.is_empty() {
        return Err("a senha nova está vazia".into());
    }
    let chave = abrir(&ler(arquivo)?, atual)?;
    let ao_lado = PathBuf::from(format!("{}.nova-{}", arquivo.display(), std::process::id()));
    let gravar = |conteudo: String| std::fs::File::create_new(&ao_lado).and_then(|mut f| f.write_all(conteudo.as_bytes()).and(f.sync_all()));
    gravar(cifrar(&chave, nova)?).map_err(|e| format!("{}: {e}", ao_lado.display()))?;
    let conferida = ler(&ao_lado).and_then(|c| abrir(&c, nova)).is_ok_and(|c| c == chave && c.keynum() == chave.keynum());
    if !conferida {
        let _ = std::fs::remove_file(&ao_lado);
        return Err(format!("a chave cifrada de novo não conferiu; {} ficou como estava", arquivo.display()));
    }
    substituir(arquivo, &ao_lado)
}

/// Põe `novo` no lugar de `arquivo`, que mantém as permissões: a chave só o dono lê.
fn substituir(arquivo: &Path, novo: &Path) -> R {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(arquivo: *const u16, novo: *const u16, copia: *const u16, opcoes: u32, _: *const u16, _: *const u16) -> i32;
    }
    let texto = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (de, para) = (texto(novo), texto(arquivo));
    let nulo = std::ptr::null;
    // SAFETY: os dois caminhos terminam em zero e vivem até a volta; os outros ponteiros podem ser nulos.
    if unsafe { ReplaceFileW(para.as_ptr(), de.as_ptr(), nulo(), 0, nulo(), nulo()) } != 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    // Numa das falhas possíveis o Windows já tirou o arquivo antigo do lugar: a cópia nova é então a única.
    if !arquivo.exists() {
        return Err(format!("{e}. A chave, já com a senha nova, está em {}: renomeie para {}", novo.display(), arquivo.display()));
    }
    let _ = std::fs::remove_file(novo);
    Err(format!("{} ficou como estava: {e}", arquivo.display()))
}

fn assinar(chave: &str, instalador: &Path, versao: &str) -> R {
    let sk = abrir(chave, &ambiente(SENHA))?;
    let nome = instalador.file_name().ok_or("instalador sem nome")?.to_string_lossy();
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    // Mesmo comentário confiável do Tauri CLI: o updater confere `version:` contra a versão anunciada.
    let confiavel = format!("timestamp:{agora}\tfile:{nome}\tversion:{versao}");
    let dados = std::fs::File::open(instalador).map_err(|e| format!("{}: {e}", instalador.display()))?;
    let caixa = minisign::sign(None, &sk, std::io::BufReader::new(dados), Some(&confiavel), Some("signature from tauri secret key"))
        .map_err(|e| e.to_string())?;
    let mut sig = instalador.as_os_str().to_owned();
    sig.push(".sig");
    std::fs::write(&sig, STANDARD.encode(caixa.to_string())).map_err(|e| e.to_string())
}

fn manifesto(versao: &str, url: &str, sig: &Path, notas: &str, saida: &Path) -> R {
    let assinatura = ler(sig)?;
    let notas = if notas == "-" { String::new() } else { ler(Path::new(notas))?.replace("\r\n", "\n") };
    let data = time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| e.to_string())?;
    let entrada = json!({ "signature": assinatura, "url": url });
    let platforms: serde_json::Map<String, Value> = PLATAFORMAS.iter().map(|p| (p.to_string(), entrada.clone())).collect();
    let m = json!({ "version": versao, "notes": notas, "pub_date": data, "platforms": platforms });
    std::fs::write(saida, serde_json::to_string_pretty(&m).unwrap() + "\n").map_err(|e| e.to_string())
}

/// As mesmas conferências do `tauri-plugin-updater` 2.14 com `requireSignedVersion`, mais URL e versão esperadas.
fn verificar(pubkey: &str, versao: &str, manifesto: &Path, instalador: &Path) -> R {
    let m: Value = serde_json::from_str(&ler(manifesto)?).map_err(|e| format!("latest.json: {e}"))?;
    if m["version"].as_str() != Some(versao) {
        return Err(format!("latest.json anuncia {}, não {versao}", m["version"]));
    }
    let nome = instalador.file_name().ok_or("instalador sem nome")?.to_string_lossy().to_string();
    let dados = std::fs::read(instalador).map_err(|e| e.to_string())?;
    let pk = minisign_verify::PublicKey::decode(&b64_texto(pubkey)?).map_err(|e| format!("pubkey: {e}"))?;
    for p in PLATAFORMAS {
        let e = &m["platforms"][p];
        let url = e["url"].as_str().ok_or(format!("{p} sem url"))?;
        if !url.ends_with(&format!("/{nome}")) {
            return Err(format!("{p}: a url {url} não aponta para {nome}"));
        }
        let sig = minisign_verify::Signature::decode(&b64_texto(e["signature"].as_str().ok_or(format!("{p} sem signature"))?)?)
            .map_err(|e| format!("{p}: assinatura: {e}"))?;
        pk.verify(&dados, &sig, true).map_err(|e| format!("{p}: a assinatura não confere: {e}"))?;
        let assinada = sig.trusted_comment().split('\t').find_map(|c| c.strip_prefix("version:"));
        if assinada != Some(versao) {
            return Err(format!("{p}: versão assinada {assinada:?}, anunciada {versao}"));
        }
    }
    println!("ok: {nome} {versao}");
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::{abrir, trocar_senha, SENHA_ERRADA};

    // Par descartável com senha vazia gerado por `chaves` (scrypt com senha vazia) (mesmo formato do Tauri CLI).
    const SK: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHJzaWduIGVuY3J5cHRlZCBzZWNyZXQga2V5ClJXUlRZMEl5T0V4NUw1MWljaDZDOEkwU1RocnI3NkYzdEtKQmpDS3RURC9JcndJNTEzc0FBQkFBQUFBQUFBQUFBQUlBQUFBQU1GWEp0ZlNRaW5YUFdMRFErUUI5QnJEYXM3bmlsSXVjMUNrdTl1NVpDRVlZMDlNcWZZTElTbi95ZlFZQWlWYU45TEg5dnhRVHpubEI1VUdvS0I1VzI0SWFqR0FBVlVmZjl3dUREMCsrMTA5WWtjVVR0aVhpMGRKNlVrbDc4UndySDQwNFNrME9xa0E9Cg==";
    const PK: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDM3NzQ1RTBEQjY2QTc2MkQKUldRdGRtcTJEVjUwTjh0RGpGSmc5ZHZmYzFzc290bitlbml5cEdYa0Z0aUVlL0NCNXJHajRDbDEK";

    #[test]
    fn abre_chave_sem_senha_do_tauri() {
        let dir = std::env::temp_dir().join(format!("assinador-teste-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let arq = dir.join("instalador.exe");
        std::fs::write(&arq, b"conteudo").unwrap();
        let r = super::assinar(SK, &arq, "0.0.0");
        let sig = std::fs::read_to_string(dir.join("instalador.exe.sig"));
        std::fs::remove_dir_all(&dir).unwrap();
        r.unwrap();
        let pk = minisign_verify::PublicKey::decode(&super::b64_texto(PK).unwrap()).unwrap();
        let sig = minisign_verify::Signature::decode(&super::b64_texto(&sig.unwrap()).unwrap()).unwrap();
        pk.verify(b"conteudo", &sig, true).unwrap();
    }

    /// Uma pasta com a chave descartável; some no fim.
    struct Pasta(std::path::PathBuf);

    impl Pasta {
        fn com_a_chave(nome: &str) -> (Pasta, std::path::PathBuf) {
            let dir = std::env::temp_dir().join(format!("assinador-{nome}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let arquivo = dir.join("teste.key");
            std::fs::write(&arquivo, SK).unwrap();
            (Pasta(dir), arquivo)
        }

        fn nomes(&self) -> Vec<String> {
            std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
        }
    }

    impl Drop for Pasta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Se o que `chave` assina confere com a pública de sempre, a que está nos apps instalados.
    fn assina_como_antes(chave: &minisign::SecretKey) {
        let caixa = minisign::sign(None, chave, &b"conteudo"[..], None, None).unwrap();
        let pk = minisign_verify::PublicKey::decode(&super::b64_texto(PK).unwrap()).unwrap();
        pk.verify(b"conteudo", &minisign_verify::Signature::decode(&caixa.to_string()).unwrap(), false).unwrap();
    }

    #[test]
    fn a_senha_nova_abre_a_mesma_chave_e_a_antiga_deixa_de_abrir() {
        let (pasta, arquivo) = Pasta::com_a_chave("troca");
        let abre = |senha: &str| abrir(arquivo.to_str().unwrap(), senha);
        // Sem senha → com senha, com acento e espaço → outra senha.
        for (antes, depois) in [("", " maçã com espaço "), (" maçã com espaço ", "outra")] {
            trocar_senha(&arquivo, antes, depois).unwrap();
            assert_eq!(abre(antes).unwrap_err(), SENHA_ERRADA);
            assina_como_antes(&abre(depois).unwrap());
        }
        assert_eq!(abre("").unwrap_err(), SENHA_ERRADA);
        assert_eq!(pasta.nomes(), ["teste.key"], "não sobra cópia");
        // O formato é o de `chaves`: base64 de uma caixa minisign.
        let caixa = super::b64_texto(&std::fs::read_to_string(&arquivo).unwrap()).unwrap();
        assert!(caixa.starts_with("untrusted comment: rsign encrypted secret key\n"), "sem mostrar o resto");
    }

    /// Duas cifras da mesma chave com a mesma senha não se parecem: cada uma tem o seu sal.
    #[test]
    fn cada_cifra_tem_o_seu_sal() {
        let chave = abrir(SK, "").unwrap();
        assert_ne!(super::cifrar(&chave, "a").unwrap(), super::cifrar(&chave, "a").unwrap());
    }

    #[test]
    fn o_que_da_errado_na_troca_deixa_o_arquivo_como_estava() {
        let (pasta, arquivo) = Pasta::com_a_chave("falha");
        let igual = || assert_eq!((std::fs::read_to_string(&arquivo).unwrap().as_str(), pasta.nomes().len()), (SK, 1));
        assert_eq!(trocar_senha(&arquivo, "errada", "nova").unwrap_err(), SENHA_ERRADA);
        igual();
        assert!(trocar_senha(&arquivo, "", "").unwrap_err().contains("vazia"));
        igual();
        // Aberto por outro programa, que não deixa trocar.
        let aberto = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().read(true).share_mode(1).open(&arquivo).unwrap()
        };
        assert!(trocar_senha(&arquivo, "", "nova").unwrap_err().contains("ficou como estava"));
        igual();
        drop(aberto);
        trocar_senha(&arquivo, "", "nova").unwrap();
    }

    #[test]
    fn o_que_nao_e_chave_nao_se_confunde_com_senha_errada() {
        for ruim in ["", "nada", "bmFkYQ=="] {
            let e = abrir(ruim, "").unwrap_err();
            assert_ne!(e, SENHA_ERRADA, "{ruim}");
        }
    }
}
