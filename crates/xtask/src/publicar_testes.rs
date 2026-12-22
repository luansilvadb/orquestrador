//! O `release publicar` sem rede: um `Mundo` falso responde pelo git, pelo GitHub e pelas ferramentas e registra a ordem.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use crate::release::testes::valid_notes;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const HEAD: &str = "1111111111111111111111111111111111111111";
const OUTRO: &str = "2222222222222222222222222222222222222222";
const PUBKEY: &str = "PUBKEY-DE-TESTE";

/// Falha do comando: a `vez`-ésima linha que contém `trecho` sai com este `stderr`.
struct Falha {
    trecho: &'static str,
    vez: usize,
    stderr: &'static str,
}

/// Mudança no estado simulado.
pub type Mudanca = fn(&mut Falso);

/// Projeto e PC temporários mais o estado simulado do git e do GitHub.
pub struct Falso {
    dir: PathBuf,
    versao: String,
    pub chave_env: Option<String>,
    pub senha_env: Option<String>,
    /// A senha da chave; vazia, ela não tem.
    pub senha: String,
    /// O que será digitado, e o que se perguntou.
    pub digitadas: Vec<String>,
    pub perguntas: Vec<String>,
    pub linhas: Vec<String>,
    pub falas: Vec<String>,
    /// Pausas pedidas; o falso não espera.
    pausas: Vec<Duration>,
    /// Variáveis passadas a algum processo: (linha do comando, nome, valor).
    pub envs: Vec<(String, &'static str, String)>,
    origin: String,
    branch: String,
    sujeira: String,
    head: String,
    origin_main: String,
    latest: Option<String>,
    /// `None`: não há release da tag; `Some(true)`: rascunho.
    release: Option<bool>,
    prerelease: bool,
    tag_local: Option<String>,
    tag_remota: Option<String>,
    corpo: String,
    escreve: &'static str,
    packager: &'static str,
    falhas: Vec<Falha>,
    /// Muda o estado quando chega a `vez`-ésima linha com o trecho.
    ao_chegar: Vec<(&'static str, usize, Mudanca)>,
    /// Altera o que o empacotamento gera ou o que o download entrega.
    estragar_pacote: Option<fn(&Path)>,
    estragar_download: Option<fn(&Path)>,
}

impl Drop for Falso {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn escrever(caminho: PathBuf, conteudo: &str) {
    std::fs::create_dir_all(caminho.parent().unwrap()).unwrap();
    std::fs::write(caminho, conteudo).unwrap();
}

pub fn falso() -> Falso {
    falso_da("0.6.0", "0.5.0")
}

fn falso_da(versao: &str, anterior: &str) -> Falso {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("xtask-publicar-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let raiz = dir.join("raiz");
    escrever(raiz.join("Cargo.toml"), &format!("[workspace.package]\nversion = \"{versao}\"\n"));
    let pacote = |n: &str| format!("[[package]]\nname = \"{n}\"\nversion = \"{versao}\"\n");
    escrever(raiz.join("Cargo.lock"), &format!("{}{}", pacote("orquestrador-core"), pacote("orquestrador-app")));
    escrever(raiz.join(format!("releases/v{versao}.md")), &valid_notes(versao, anterior));
    let updater = json!({ "updater": { "pubkey": PUBKEY } }).to_string();
    escrever(raiz.join("crates/app/empacotamento/compat-tauri/updater-0.1.48.json"), &updater);
    escrever(dir.join("perfil/.tauri/orquestrador-updater.key"), "conteúdo que o comando não lê");
    std::fs::create_dir_all(dir.join("tmp")).unwrap();
    std::fs::create_dir_all(dir.join("nuvem")).unwrap();
    Falso {
        dir,
        versao: versao.into(),
        chave_env: None,
        senha_env: None,
        senha: String::new(),
        digitadas: Vec::new(),
        perguntas: Vec::new(),
        linhas: Vec::new(),
        falas: Vec::new(),
        pausas: Vec::new(),
        envs: Vec::new(),
        origin: format!("https://github.com/{REPO}.git"),
        branch: "main".into(),
        sujeira: String::new(),
        head: HEAD.into(),
        origin_main: HEAD.into(),
        latest: Some(format!("v{anterior}")),
        release: None,
        prerelease: false,
        tag_local: None,
        tag_remota: None,
        corpo: String::new(),
        escreve: "true",
        packager: "cargo-packager 0.11.8",
        falhas: Vec::new(),
        ao_chegar: Vec::new(),
        estragar_pacote: None,
        estragar_download: None,
    }
}

fn ok(stdout: impl Into<String>) -> Saida {
    Saida { codigo: Some(0), stdout: stdout.into(), stderr: String::new() }
}

fn erro(stderr: impl Into<String>) -> Saida {
    Saida { codigo: Some(1), stdout: String::new(), stderr: stderr.into() }
}

/// O que um instalador conferível contém: os três arquivos, coerentes entre si.
fn gerar_pacote(pasta: &Path, versao: &str, notas: &str) {
    let nome = release::installer_name(versao);
    let entrada = json!({ "signature": "ASSINATURA", "url": release::installer_url(versao, REPO) });
    let manifesto = json!({ "version": versao, "notes": notas.trim(), "platforms": { "windows-x86_64": entrada } });
    escrever(pasta.join(&nome), "instalador");
    escrever(pasta.join(format!("{nome}.sig")), "ASSINATURA");
    escrever(pasta.join("latest.json"), &manifesto.to_string());
}

fn depois_de<'a>(args: &'a [String], nome: &str) -> &'a str {
    &args[args.iter().position(|a| a == nome).unwrap_or_else(|| panic!("falta {nome} em {args:?}")) + 1]
}

impl Falso {
    fn raiz(&self) -> PathBuf {
        self.dir.join("raiz")
    }

    pub fn pc(&self) -> Pc {
        Pc {
            raiz: self.raiz(),
            alvo: self.raiz().join("target"),
            chave: self.chave_env.clone(),
            senha: self.senha_env.clone(),
            perfil: Some(self.dir.join("perfil")),
            temporarios: self.dir.join("tmp"),
        }
    }

    pub fn rodar(&mut self, extra: &[&str]) -> R<String> {
        let args: Vec<String> = [self.versao.as_str()].iter().chain(extra).map(|a| a.to_string()).collect();
        let (pc, op) = (self.pc(), opcoes(&args)?);
        publicar(self, &pc, &op)
    }

    fn enviar(&self, arquivos: &[String]) {
        for a in arquivos {
            std::fs::copy(a, self.dir.join("nuvem").join(Path::new(a).file_name().unwrap())).unwrap();
        }
    }

    fn responder(&mut self, c: &Comando, linha: &str) -> Saida {
        let a: Vec<&str> = c.args.iter().map(String::as_str).collect();
        let tag = format!("v{}", self.versao);
        let programa = linha.split(' ').next().unwrap_or("");
        match (programa, a.as_slice()) {
            ("gh", ["api", rota, "--jq", ".permissions.push"]) if *rota == format!("repos/{REPO}") => ok(self.escreve),
            ("gh", ["api", rota, "--jq", ".tag_name"]) if *rota == format!("repos/{REPO}/releases/latest") => {
                self.latest.as_ref().map_or_else(|| erro("gh: Not Found (HTTP 404)"), |t| ok(format!("{t}\n")))
            }
            ("cargo-packager", ["--version"]) => ok(self.packager),
            ("pwsh", ["--version"]) => ok("PowerShell 7.4.0"),
            ("git", ["remote", "get-url", ..]) => ok(self.origin.clone()),
            ("git", ["rev-parse", "--abbrev-ref", "HEAD"]) => ok(self.branch.clone()),
            ("git", ["status", "--porcelain", "--untracked-files=all"]) => ok(self.sujeira.clone()),
            ("git", ["fetch", "--no-tags", "origin", _]) => ok(""),
            ("git", ["rev-parse", "HEAD"]) => ok(self.head.clone()),
            ("git", ["rev-parse", "refs/remotes/origin/main"]) => ok(self.origin_main.clone()),
            ("git", ["rev-parse", "-q", "--verify", _]) => self.tag_local.clone().map_or_else(|| erro(""), ok),
            ("git", ["ls-remote", "--tags", "origin", nome, _]) => {
                ok(self.tag_remota.as_ref().map(|c| format!("{c}\t{nome}\n")).unwrap_or_default())
            }
            ("git", ["tag", _, commit]) => {
                self.tag_local = Some(commit.to_string());
                ok("")
            }
            ("git", ["push", "--no-follow-tags", "origin", _]) => {
                self.tag_remota = self.tag_local.clone();
                ok("")
            }
            ("gh", ["release", "view", _, "-R", REPO, "--json", campos]) => match self.release {
                None => erro("release not found"),
                Some(rascunho) => ok(match *campos {
                    "isDraft" => json!({ "isDraft": rascunho }),
                    "isDraft,body" => json!({ "isDraft": rascunho, "body": self.corpo }),
                    _ => json!({ "isDraft": rascunho, "isPrerelease": self.prerelease }),
                }
                .to_string()),
            },
            ("gh", ["release", "create", _, "-R", REPO, ..]) => {
                self.release = Some(c.args.iter().any(|a| a == "--draft"));
                self.corpo = std::fs::read_to_string(depois_de(&c.args, "--notes-file")).unwrap();
                self.enviar(&c.args[5..8]);
                ok("")
            }
            ("gh", ["release", "edit", _, "-R", REPO, "--draft=false", "--latest"]) => {
                self.release = Some(false);
                self.latest = Some(tag);
                ok("")
            }
            ("gh", ["release", "edit", _, "-R", REPO, ..]) => {
                self.corpo = std::fs::read_to_string(depois_de(&c.args, "--notes-file")).unwrap();
                ok("")
            }
            ("gh", ["release", "upload", _, "-R", REPO, .., "--clobber"]) => {
                self.enviar(&c.args[5..8]);
                ok("")
            }
            ("gh", ["release", "download", _, "-R", REPO, ..]) => {
                let destino = PathBuf::from(depois_de(&c.args, "--dir"));
                for e in std::fs::read_dir(self.dir.join("nuvem")).unwrap().flatten() {
                    std::fs::copy(e.path(), destino.join(e.file_name())).unwrap();
                }
                if let Some(estragar) = self.estragar_download {
                    estragar(&destino);
                }
                ok("")
            }
            ("pwsh", ["-NoProfile", "-File", ..]) => {
                let pasta = PathBuf::from(depois_de(&c.args, "-Saida"));
                let notas = std::fs::read_to_string(depois_de(&c.args, "-Notas")).unwrap();
                gerar_pacote(&pasta, depois_de(&c.args, "-Versao"), &notas);
                if let Some(estragar) = self.estragar_pacote {
                    estragar(&pasta);
                }
                ok("")
            }
            ("cargo", ["test" | "clippy" | "build", ..]) => ok(""),
            ("orquestrador-assinador.exe" | "orquestrador-compat-tauri.exe", ["verificar", PUBKEY, ..]) => ok(""),
            ("orquestrador-assinador.exe", ["abre"] | ["senha", _]) => {
                let env = |nome: &str| c.env.iter().find(|e| e.0 == nome).map(|e| e.1.clone());
                if env(SENHA).as_ref() != Some(&self.senha) {
                    return Saida { codigo: Some(3), ..erro("a senha não abre a chave privada") };
                }
                self.senha = env(SENHA_NOVA).unwrap_or(self.senha.clone());
                ok("")
            }
            _ => panic!("comando que o falso não conhece: {linha}"),
        }
    }

    pub fn contando(&self, trecho: &str) -> usize {
        self.linhas.iter().filter(|l| l.contains(trecho)).count()
    }

    pub fn posicao(&self, trecho: &str) -> usize {
        self.linhas.iter().position(|l| l.contains(trecho)).unwrap_or_else(|| panic!("não rodou: {trecho}"))
    }

    pub fn ultima_posicao(&self, trecho: &str) -> usize {
        self.linhas.iter().rposition(|l| l.contains(trecho)).unwrap_or_else(|| panic!("não rodou: {trecho}"))
    }

    /// Comandos que criam tag ou mudam algo no GitHub.
    pub fn alteracoes(&self) -> Vec<&str> {
        self.linhas.iter().map(String::as_str).filter(|l| !e_leitura(l)).filter(|l| l.starts_with("git ") || l.starts_with("gh ")).collect()
    }

    pub fn disse(&self, trecho: &str) -> bool {
        self.falas.iter().any(|f| f.contains(trecho))
    }
}

/// Lista do que só lê: qualquer `git` ou `gh` fora dela conta como alteração.
fn e_leitura(linha: &str) -> bool {
    ["git remote get-url ", "git rev-parse ", "git status ", "git fetch --no-tags ", "git ls-remote ", "gh api ", "gh release view ", "gh release download "]
        .iter()
        .any(|p| linha.starts_with(p))
}

impl Mundo for Falso {
    fn executar(&mut self, c: &Comando) -> R<Saida> {
        let linha = c.linha();
        for (nome, valor) in &c.env {
            self.envs.push((linha.clone(), nome, valor.clone()));
        }
        self.linhas.push(linha.clone());
        for (trecho, vez, mudar) in self.ao_chegar.clone() {
            if linha.contains(trecho) && self.contando(trecho) == vez {
                mudar(self);
            }
        }
        let falha = self.falhas.iter().find(|f| linha.contains(f.trecho) && self.contando(f.trecho) == f.vez);
        if let Some(f) = falha {
            return Ok(erro(f.stderr));
        }
        Ok(self.responder(c, &linha))
    }

    fn dizer(&mut self, texto: &str) {
        self.falas.push(texto.to_string());
    }

    fn perguntar(&mut self, pedido: &str) -> R<String> {
        self.perguntas.push(pedido.to_string());
        if self.digitadas.is_empty() {
            return Err("sem terminal".into());
        }
        Ok(self.digitadas.remove(0))
    }

    fn esperar(&mut self, pausa: Duration) {
        self.pausas.push(pausa);
    }
}

impl Falso {
    pub fn falhar(&mut self, trecho: &'static str, vez: usize) {
        self.falhas.push(Falha { trecho, vez, stderr: "falha simulada" });
    }
}

fn falhar(f: &mut Falso, trecho: &'static str, vez: usize) {
    f.falhar(trecho, vez);
}

// ---------------------------------------------------------------- a sequência

/// A sequência inteira, como o comando a executa. `.` é a raiz do projeto e `<tmp>` a pasta do download.
const SEQUENCIA: &str = "\
gh api repos/luansilvadb/orquestrador --jq .permissions.push
cargo-packager --version
pwsh --version
git remote get-url origin
git remote get-url --push origin
git rev-parse --abbrev-ref HEAD
git status --porcelain --untracked-files=all
git fetch --no-tags origin +refs/heads/main:refs/remotes/origin/main
git rev-parse HEAD
git rev-parse refs/remotes/origin/main
gh api repos/luansilvadb/orquestrador/releases/latest --jq .tag_name
gh release view v0.6.0 -R luansilvadb/orquestrador --json isDraft
git rev-parse -q --verify refs/tags/v0.6.0^{commit}
git ls-remote --tags origin refs/tags/v0.6.0 refs/tags/v0.6.0^{}
cargo build --release --locked --manifest-path crates/app/empacotamento/assinador/Cargo.toml --target-dir crates/app/empacotamento/assinador/target
orquestrador-assinador.exe abre
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --locked --manifest-path crates/app/empacotamento/compat-tauri/Cargo.toml --target-dir crates/app/empacotamento/compat-tauri/target
pwsh -NoProfile -File ./crates/app/empacotamento/empacotar.ps1 -Versao 0.6.0 -Notas ./releases/v0.6.0.md -Saida ./target/pacote
orquestrador-assinador.exe verificar PUBKEY-DE-TESTE 0.6.0 ./target/pacote/latest.json ./target/pacote/Orquestrador_0.6.0_x64-setup.exe
orquestrador-compat-tauri.exe verificar PUBKEY-DE-TESTE ./target/pacote/latest.json ./target/pacote/Orquestrador_0.6.0_x64-setup.exe
git rev-parse HEAD
git status --porcelain --untracked-files=all
git rev-parse -q --verify refs/tags/v0.6.0^{commit}
git tag v0.6.0 1111111111111111111111111111111111111111
git push --no-follow-tags origin refs/tags/v0.6.0
gh release view v0.6.0 -R luansilvadb/orquestrador --json isDraft
gh release create v0.6.0 -R luansilvadb/orquestrador ./target/pacote/Orquestrador_0.6.0_x64-setup.exe ./target/pacote/Orquestrador_0.6.0_x64-setup.exe.sig ./target/pacote/latest.json --draft --title Orquestrador v0.6.0 --notes-file ./target/pacote/body.md --verify-tag
gh release view v0.6.0 -R luansilvadb/orquestrador --json isDraft,body
gh release download v0.6.0 -R luansilvadb/orquestrador --pattern latest.json --pattern Orquestrador_0.6.0_x64-setup.exe.sig --pattern Orquestrador_0.6.0_x64-setup.exe --dir <tmp>
orquestrador-assinador.exe verificar PUBKEY-DE-TESTE 0.6.0 <tmp>/latest.json <tmp>/Orquestrador_0.6.0_x64-setup.exe
orquestrador-compat-tauri.exe verificar PUBKEY-DE-TESTE <tmp>/latest.json <tmp>/Orquestrador_0.6.0_x64-setup.exe
gh release edit v0.6.0 -R luansilvadb/orquestrador --draft=false --latest
gh release view v0.6.0 -R luansilvadb/orquestrador --json isDraft,isPrerelease
gh api repos/luansilvadb/orquestrador/releases/latest --jq .tag_name";

fn legivel(f: &Falso) -> String {
    let raiz = texto(&f.raiz());
    let tmp = regex::Regex::new(&format!(r"{}/orq-publicar-[0-9-]+", regex::escape(&texto(&f.dir.join("tmp")).replace('\\', "/")))).unwrap();
    let tudo = f.linhas.join("\n").replace(&raiz, ".").replace('\\', "/");
    tmp.replace_all(&tudo, "<tmp>").into_owned()
}

#[test]
fn publica_na_ordem_certa_e_so_altera_depois_de_tudo_conferido() {
    let mut f = falso();
    assert!(f.rodar(&[]).unwrap().contains("publicada como a última release estável"));
    assert_eq!(legivel(&f), SEQUENCIA);

    let primeira = f.posicao("git tag ");
    for antes in ["cargo test", "cargo clippy", "empacotar.ps1", "git status", "git fetch", "releases/latest", "ls-remote"] {
        assert!(f.posicao(antes) < primeira, "{antes} depois da tag");
    }
    for conferencia in ["orquestrador-assinador.exe", "orquestrador-compat-tauri.exe"] {
        assert!(f.posicao(conferencia) < primeira, "{conferencia} do PC depois da tag");
    }
    assert_eq!(f.contando("--draft=false"), 1);
    assert_eq!(f.contando("--latest"), 1);
    assert_eq!(f.alteracoes().last().copied(), Some("gh release edit v0.6.0 -R luansilvadb/orquestrador --draft=false --latest"));
    assert!(f.ultima_posicao("orquestrador-compat-tauri.exe") < f.posicao("--draft=false"));
    // A release nasce como rascunho, e nenhum `gh` fica sem dizer o repositório.
    assert!(f.linhas[f.posicao("gh release create")].contains(" --draft "));
    assert!(f.linhas.iter().filter(|l| l.starts_with("gh ")).all(|l| l.contains(REPO)));
}

#[test]
fn sem_release_nenhuma_o_404_segue_sem_anterior() {
    let mut f = falso();
    f.latest = None;
    f.rodar(&[]).unwrap();
    assert_eq!(f.release, Some(false));
}

// ---------------------------------------------------------------- 1. conferências

/// Recusado na conferência: sem teste, sem build e sem alteração.
fn barrado(mut f: Falso, motivo: &str) -> Falso {
    let e = f.rodar(&[]).expect_err(motivo);
    assert!(e.contains(motivo), "esperava \"{motivo}\", veio: {e}");
    assert_eq!(f.alteracoes(), Vec::<&str>::new(), "{motivo}");
    assert_eq!((f.contando("cargo test"), f.contando("cargo build"), f.contando("empacotar")), (0, 0, 0), "{motivo}");
    f
}

pub fn com(mudar: impl FnOnce(&mut Falso)) -> Falso {
    let mut f = falso();
    mudar(&mut f);
    f
}

#[test]
fn cada_condicao_das_conferencias_barra_a_publicacao() {
    let mut invalida = falso();
    invalida.versao = "v0.6.0".into();
    barrado(invalida, "não é uma versão X.Y.Z");
    let mut divergente = falso();
    divergente.versao = "0.6.1".into();
    barrado(divergente, "não bate com");

    let mut sem_login = falso();
    sem_login.falhas.push(Falha { trecho: ".permissions.push", vez: 1, stderr: "To get started with GitHub CLI, run: gh auth login" });
    barrado(sem_login, "O `gh` não está pronto");
    barrado(com(|f| f.escreve = "false"), "não escreve em");
    barrado(com(|f| falhar(f, "cargo-packager", 1)), "cargo install cargo-packager");
    barrado(com(|f| f.packager = "cargo-packager 0.11.7"), "0.11.8 exigido");
    barrado(com(|f| falhar(f, "pwsh --version", 1)), "PowerShell 7");

    barrado(com(|f| std::fs::remove_file(f.dir.join("perfil/.tauri/orquestrador-updater.key")).unwrap()), "releases/README.md");
    barrado(com(|f| f.chave_env = Some("C:/nao/existe.key".into())), "não é um arquivo nem o conteúdo");

    barrado(com(|f| f.origin = "https://github.com/outro/orquestrador.git".into()), "O `origin` é");
    barrado(com(|f| f.branch = "tarefa".into()), "não `main`");
    barrado(com(|f| f.sujeira = "?? sobra.txt".into()), "não está limpa");
    barrado(com(|f| falhar(f, "git fetch", 1)), "git fetch");
    barrado(com(|f| f.origin_main = OUTRO.into()), "não é o `origin/main`");

    barrado(com(|f| f.latest = Some("v0.6.0".into())), "não é maior que a última");
    barrado(com(|f| f.latest = Some("v0.10.0".into())), "não é maior que a última");
    barrado(com(|f| f.latest = Some("nightly".into())), "não é vX.Y.Z");
    barrado(com(|f| falhar(f, "releases/latest", 1)), "Sem saber a última publicada");
    barrado(com(|f| f.release = Some(false)), "já está publicada");
    barrado(com(|f| falhar(f, "release view", 1)), "falha simulada");
    barrado(com(|f| f.tag_local = Some(OUTRO.into())), "A tag v0.6.0 local aponta para");
    barrado(com(|f| f.tag_remota = Some(OUTRO.into())), "A tag v0.6.0 no remoto aponta para");
    barrado(com(|f| falhar(f, "ls-remote", 1)), "ls-remote");

    let notas = |f: &Falso| f.raiz().join("releases/v0.6.0.md");
    barrado(com(|f| std::fs::remove_file(notas(f)).unwrap()), "Notas ausentes");
    barrado(com(|f| escrever(notas(f), "# Orquestrador v0.6.0\n")), "Notas da 0.6.0 recusadas");
    barrado(com(|f| escrever(notas(f), &valid_notes("0.6.0", "0.4.0"))), "não cita v0.5.0");
}

#[test]
fn a_0_5_0_ja_publicada_e_recusada() {
    // Como o GitHub está hoje: a 0.5.0 é a latest, a release está publicada e a tag aponta para outro commit.
    let mut f = falso_da("0.5.0", "0.4.4");
    (f.latest, f.release) = (Some("v0.5.0".into()), Some(false));
    f.tag_remota = Some(OUTRO.into());
    barrado(f, "0.5.0 não é maior que a última release publicada (0.5.0)");

    let mut f = falso_da("0.5.0", "0.4.4");
    f.release = Some(false);
    barrado(f, "A release v0.5.0 já está publicada");
}

#[test]
fn tag_que_ja_aponta_para_o_head_nao_e_recriada() {
    let mut f = com(|f| (f.tag_local, f.tag_remota) = (Some(HEAD.into()), Some(HEAD.into())));
    f.rodar(&[]).unwrap();
    assert_eq!(f.contando("git tag "), 0);
}

#[test]
fn origin_aceita_as_formas_do_github_e_nao_mostra_credencial() {
    for url in ["https://github.com/luansilvadb/orquestrador", "git@github.com:luansilvadb/orquestrador.git", "ssh://git@github.com/LuanSilvaDB/Orquestrador.git/", "https://u:segredo@github.com/luansilvadb/orquestrador.git"] {
        assert!(e_do_repo(url), "{url}");
    }
    for url in ["https://github.com/luansilvadb/orquestrador-fork.git", "https://exemplo.com/luansilvadb/orquestrador.git"] {
        assert!(!e_do_repo(url), "{url}");
    }
    let mut f = com(|f| f.origin = "https://u:segredo@exemplo.com/x.git".into());
    let e = f.rodar(&[]).unwrap_err();
    assert!(e.contains("https://exemplo.com/x.git") && !e.contains("segredo"), "{e}");
}

#[test]
fn consulta_que_falha_nas_conferencias_diz_o_que_fazer() {
    for (trecho, acao) in [
        ("remote get-url", "git remote -v"),
        ("git fetch", "o acesso do git ao `origin`"),
        ("ls-remote", "o acesso do git ao `origin`"),
        ("release view", "gh auth status"),
    ] {
        let e = com(|f| falhar(f, trecho, 1)).rodar(&[]).unwrap_err();
        assert!(e.contains("falha simulada") && e.contains(acao) && e.ends_with("e rode de novo."), "{trecho}: {e}");
    }
}

// ---------------------------------------------------------------- 2. testes

#[test]
fn falha_de_teste_ou_clippy_barra() {
    for trecho in ["cargo test", "cargo clippy"] {
        let mut f = com(|f| falhar(f, trecho, 1));
        assert!(f.rodar(&[]).unwrap_err().contains("Corrija"));
        assert_eq!(f.alteracoes(), Vec::<&str>::new());
        assert_eq!((f.contando("compat-tauri"), f.contando("empacotar.ps1")), (0, 0));
    }
}

#[test]
fn sem_testes_pula_so_o_test_e_o_clippy() {
    let (mut completo, mut curto) = (falso(), falso());
    completo.rodar(&[]).unwrap();
    curto.rodar(&["--sem-testes"]).unwrap();
    let sem = |f: &Falso| legivel(f).lines().filter(|l| !l.starts_with("cargo test") && !l.starts_with("cargo clippy")).collect::<Vec<_>>().join("\n");
    assert_eq!(legivel(&curto), sem(&completo));
    assert_eq!(completo.linhas.len() - curto.linhas.len(), 2);
    assert!(curto.disse("NÃO rodaram"));
}

// ---------------------------------------------------------------- 3. instalador

#[test]
fn conferencia_no_pc_barra_antes_da_tag() {
    let sem_sig: fn(&Path) = |p| escrever(p.join("Orquestrador_0.6.0_x64-setup.exe.sig"), "OUTRA");
    for mudar in [
        (|f: &mut Falso| falhar(f, "cargo build", 1)) as Mudanca,
        |f| falhar(f, "cargo build", 2),
        |f| falhar(f, "empacotar.ps1", 1),
        |f| falhar(f, "orquestrador-assinador.exe verificar", 1),
        |f| falhar(f, "orquestrador-compat-tauri.exe verificar", 1),
    ] {
        let mut f = com(mudar);
        f.rodar(&[]).unwrap_err();
        assert_eq!(f.alteracoes(), Vec::<&str>::new());
    }
    let mut f = com(|f| f.estragar_pacote = Some(sem_sig));
    assert!(f.rodar(&[]).unwrap_err().contains("não é a do .sig"));
    assert_eq!(f.alteracoes(), Vec::<&str>::new());
}

#[test]
fn chave_vai_so_pela_variavel_de_quem_a_usa() {
    let conteudo = STANDARD.encode("untrusted comment: rsign encrypted secret key\nCONTEUDO-SECRETO\n");
    for (env, esperado) in [(Some(conteudo.clone()), Some(conteudo.clone())), (None, None)] {
        let mut f = com(|f| f.chave_env = env);
        let padrao = texto(&f.dir.join("perfil").join(".tauri").join("orquestrador-updater.key"));
        f.rodar(&[]).unwrap();
        // Sem a variável, segue só o caminho.
        let esperado = esperado.unwrap_or(padrao);
        let (quem, valores): (Vec<&str>, Vec<&String>) = f.envs.iter().filter(|e| e.1 == CHAVE).map(|e| (e.0.as_str(), &e.2)).unzip();
        assert!(matches!(quem[..], ["orquestrador-assinador.exe abre", empacotar] if empacotar.contains("empacotar.ps1")), "{quem:?}");
        assert_eq!(valores, [&esperado, &esperado]);
        assert!(!f.linhas.iter().chain(&f.falas).any(|t| t.contains(&conteudo) || t.contains("-Chave")));
    }
}

// ---------------------------------------------------------------- 4 e 5. rascunho e publicação

#[test]
fn rascunho_existente_e_refeito_e_publicada_nao_e_tocada() {
    let mut f = com(|f| f.release = Some(true));
    f.rodar(&[]).unwrap();
    assert_eq!(f.contando("gh release create"), 0);
    assert!(f.posicao("gh release edit v0.6.0 -R luansilvadb/orquestrador --title") < f.posicao("gh release upload"));
    assert!(f.linhas[f.posicao("gh release upload")].ends_with("--clobber"));
    assert!(f.disse("a publicação o refaz"));

    // Publicada por outra via enquanto os testes rodavam.
    let mut f = com(|f| f.ao_chegar.push(("cargo test", 1, |f| f.release = Some(false))));
    assert!(f.rodar(&[]).unwrap_err().contains("já está publicada"));
    assert_eq!((f.contando("gh release create"), f.contando("gh release edit"), f.contando("gh release upload")), (0, 0, 0));
}

#[test]
fn head_ou_arvore_que_mudam_na_execucao_param_antes_da_tag() {
    for (mudar, motivo) in [((|f: &mut Falso| f.head = OUTRO.into()) as Mudanca, "O HEAD mudou"), (|f| f.sujeira = " M Cargo.lock".into(), "deixou de estar limpa")] {
        let mut f = com(|f| f.ao_chegar.push(("cargo test", 1, mudar)));
        assert!(f.rodar(&[]).unwrap_err().contains(motivo));
        assert_eq!(f.alteracoes(), Vec::<&str>::new());
    }
}

#[test]
fn qualquer_conferencia_do_rascunho_que_falhe_impede_a_publicacao() {
    let manifesto: fn(&Path) = |p| escrever(p.join("latest.json"), r#"{"version":"0.6.0","platforms":{}}"#);
    let assinatura: fn(&Path) = |p| escrever(p.join("Orquestrador_0.6.0_x64-setup.exe.sig"), "OUTRA");
    let sem_arquivo: fn(&Path) = |p| std::fs::remove_file(p.join("latest.json")).unwrap();
    let falhas: [Mudanca; 8] = [
        |f| falhar(f, "isDraft,body", 1),
        |f| f.ao_chegar.push(("isDraft,body", 1, |f| f.release = Some(false))),
        |f| falhar(f, "gh release download", 1),
        |f| falhar(f, "orquestrador-assinador.exe verificar", 2),
        |f| falhar(f, "orquestrador-compat-tauri.exe verificar", 2),
        |f| f.ao_chegar.push(("isDraft,body", 1, |f| f.corpo.push_str("alterado"))),
        |f| falhar(f, "gh release create", 1),
        |f| falhar(f, "git push", 1),
    ];
    let mut casos: Vec<Falso> = falhas.into_iter().map(com).collect();
    casos.extend([manifesto, assinatura, sem_arquivo].into_iter().map(|estragar| com(|f| f.estragar_download = Some(estragar))));
    for (i, mut f) in casos.into_iter().enumerate() {
        let e = f.rodar(&[]).unwrap_err();
        assert!(e.contains("Nada foi publicado"), "caso {i}: {e}");
        assert_eq!(f.contando("--draft=false"), 0, "caso {i}");
    }
}

#[test]
fn falha_a_partir_do_edit_avisa_que_pode_estar_publicada() {
    let falhas: [Mudanca; 4] = [
        |f| falhar(f, "--draft=false", 1),
        |f| falhar(f, "isDraft,isPrerelease", 1),
        |f| f.prerelease = true,
        |f| f.ao_chegar.push(("releases/latest", 2, |f| f.latest = Some("v0.5.0".into()))),
    ];
    for mudar in falhas {
        let mut f = com(mudar);
        let e = f.rodar(&[]).unwrap_err();
        assert!(e.contains("PODE JÁ ESTAR PUBLICADA") && e.contains("Não rode o comando de novo nem mova a tag"), "{e}");
        assert!(!e.contains("rode de novo"), "{e}");
        assert_eq!(f.contando("--draft=false"), 1);
    }
}

#[test]
fn latest_sem_resposta_depois_de_publicar_nao_manda_rodar_de_novo() {
    // A primeira consulta, das conferências, responde; todas as de depois de publicar caem na rede.
    let mut f = com(|f| {
        f.falhas.extend((2..=8).map(|vez| Falha { trecho: "releases/latest", vez, stderr: "error connecting to api.github.com" }))
    });
    let e = f.rodar(&[]).unwrap_err();
    assert!(e.contains("error connecting to api.github.com") && e.contains("PODE JÁ ESTAR PUBLICADA"), "{e}");
    assert!(!e.contains("rode de novo"), "{e}");
    assert_eq!((f.contando("releases/latest"), f.contando("--draft=false")), (8, 1));
}

#[test]
fn latest_atrasado_e_consultado_de_novo() {
    // Depois de publicar: uma falha de rede, duas respostas com a anterior e então a tag nova.
    let mut f = com(|f| {
        f.falhas.push(Falha { trecho: "releases/latest", vez: 2, stderr: "falha simulada" });
        f.ao_chegar.push(("releases/latest", 3, |f| f.latest = Some("v0.5.0".into())));
        f.ao_chegar.push(("releases/latest", 5, |f| f.latest = Some("v0.6.0".into())));
    });
    assert!(f.rodar(&[]).unwrap().contains("publicada como a última release estável"));
    assert_eq!(f.pausas, [PAUSA; 3]);
    assert_eq!((f.contando("releases/latest"), f.contando("--draft=false")), (5, 1));
}

#[test]
fn latest_que_nunca_responde_a_tag_so_e_acusado_depois_das_pausas() {
    let mut f = com(|f| f.ao_chegar.push(("releases/latest", 2, |f| f.latest = Some("v0.5.0".into()))));
    let e = f.rodar(&[]).unwrap_err();
    assert!(e.contains("`releases/latest` responde v0.5.0, não v0.6.0") && e.contains("PODE JÁ ESTAR PUBLICADA"), "{e}");
    assert_eq!(f.pausas.iter().sum::<Duration>(), Duration::from_secs(30));
    assert_eq!((f.contando("releases/latest"), f.contando("--draft=false")), (8, 1));
}

// ---------------------------------------------------------------- ensaio

#[test]
fn ensaio_nunca_altera_tag_nem_github() {
    let mut limpo = falso();
    assert!(limpo.rodar(&["--ensaio"]).unwrap().contains("Nada foi criado nem alterado"));
    assert_eq!(limpo.alteracoes(), Vec::<&str>::new());
    assert!(!limpo.disse("impediria"));

    // Tudo o que impediria a publicação vira aviso, e o ensaio vai até o instalador.
    let mut f = falso_da("0.5.0", "0.4.4");
    (f.branch, f.sujeira, f.origin_main) = ("tarefa".into(), "?? x".into(), OUTRO.into());
    (f.latest, f.release) = (Some("v0.5.0".into()), Some(false));
    (f.tag_local, f.tag_remota) = (Some(OUTRO.into()), Some(OUTRO.into()));
    // As notas não citam a anterior: com a versão já publicada, não há anterior a conferir.
    escrever(f.raiz().join("releases/v0.5.0.md"), &valid_notes("0.5.0", "0.0.1"));
    let fim = f.rodar(&["--ensaio"]).unwrap();
    assert!(fim.contains("Impediriam a publicação: 7"), "{fim}");
    for motivo in ["não `main`", "não está limpa", "origin/main", "não é maior", "já está publicada", "tag v0.5.0 local", "tag v0.5.0 no remoto"] {
        assert!(f.falas.iter().any(|t| t.starts_with("AVISO, impediria a publicação") && t.contains(motivo)), "{motivo}");
    }
    assert_eq!(f.contando("cargo test"), 1);
    assert_eq!(f.alteracoes(), Vec::<&str>::new());

    for mudar in [(|f: &mut Falso| f.release = Some(true)) as Mudanca, |f| falhar(f, "cargo test", 1), |f| {
        falhar(f, "orquestrador-assinador.exe verificar", 1)
    }] {
        let mut f = com(mudar);
        let _ = f.rodar(&["--ensaio"]);
        assert_eq!(f.alteracoes(), Vec::<&str>::new());
    }
}

#[test]
fn ensaio_continua_parando_no_que_nao_e_so_da_publicacao() {
    for (mudar, motivo) in [
        ((|f: &mut Falso| f.origin = "https://github.com/x/y".into()) as Mudanca, "O `origin` é"),
        (|f| f.escreve = "false", "não escreve em"),
        (|f| falhar(f, "releases/latest", 1), "Sem saber"),
        (|f| falhar(f, "release view", 1), "falha simulada"),
        (|f| falhar(f, "orquestrador-assinador.exe verificar", 1), "recusariam"),
    ] {
        let mut f = com(mudar);
        let e = f.rodar(&["--ensaio"]).unwrap_err();
        assert!(e.contains(motivo), "{motivo}: {e}");
    }
}

// ---------------------------------------------------------------- argumentos e ambiente

#[test]
fn argumento_desconhecido_e_erro() {
    let ler = |a: &[&str]| opcoes(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    for ruim in [&["0.6.0", "--forcar"][..], &["0.6.0", "0.6.1"], &["--ensaio", "-x", "0.6.0"]] {
        assert!(ler(ruim).unwrap_err().contains("Argumento desconhecido"), "{ruim:?}");
    }
    assert!(ler(&["--ensaio"]).unwrap_err().contains("Falta a versão"));
    let op = ler(&["--sem-testes", "0.6.0", "--ensaio"]).unwrap();
    assert_eq!((op.versao.as_str(), op.sem_testes, op.ensaio), ("0.6.0", true, true));
}

#[test]
fn processos_nao_herdam_o_que_o_cargo_run_acrescenta() {
    for nome in ["CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH", "CARGO_PKG_NAME", "CARGO_PKG_VERSION_MAJOR", "ORQ_CHAVE_ASSINATURA", "ORQ_CHAVE_SENHA", "orq_chave_senha_nova", "ORQ_ATUALIZACAO_URL"] {
        assert!(nao_passa(nome), "{nome}");
    }
    // Configuração do usuário segue.
    for nome in ["CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_BUILD_JOBS", "RUSTFLAGS", "RUSTUP_TOOLCHAIN", "Path"] {
        assert!(!nao_passa(nome), "{nome}");
    }
    let path = r"D:\p\target\debug\deps;D:\P\Target\debug;C:\r\toolchains\s\lib\rustlib\x86_64-pc-windows-msvc\lib;C:\Windows;D:\p\targets;C:\r\bin";
    assert_eq!(path_limpo(path, Path::new("D:/p/target")), r"C:\Windows;D:\p\targets;C:\r\bin");
}

#[test]
#[ignore = "processo auxiliar de executavel_em_uso_pode_ser_substituido"]
fn dorme() {
    std::thread::sleep(std::time::Duration::from_secs(60));
}

/// Põe uma cópia em uso, com os dois nomes que o Cargo deixa, e diz se ele conseguiria apagar cada um ao recompilar.
fn apagar_em_uso(soltar: bool) -> (bool, bool) {
    let dir = std::env::temp_dir().join(format!("xtask-soltar-{}-{soltar}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("build")).unwrap();
    let (exe, em_build) = (dir.join("xtask.exe"), dir.join("build").join("xtask.exe"));
    std::fs::copy(std::env::current_exe().unwrap(), &em_build).unwrap();
    std::fs::hard_link(&em_build, &exe).unwrap();
    let mut filho = std::process::Command::new(&exe)
        .args(["--exact", "publicar::testes::dorme", "--ignored"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let soltou = if soltar { soltar_executavel(&exe) } else { Ok(()) };
    // A ordem do Cargo: primeiro o nome em build/, depois o de fora.
    let apagou = (std::fs::remove_file(&em_build).is_ok(), std::fs::remove_file(&exe).is_ok());
    let vivo = filho.try_wait().unwrap().is_none();
    let _ = filho.kill();
    let _ = filho.wait();
    let _ = std::fs::remove_dir_all(&dir);
    soltou.unwrap();
    assert!(vivo, "o processo auxiliar terminou antes da conferência");
    apagou
}

#[test]
fn executavel_em_uso_pode_ser_substituido() {
    // Sem o nome a mais, o último não sai: é o "failed to remove file" que o Cargo daria.
    assert_eq!(apagar_em_uso(false), (true, false));
    assert_eq!(apagar_em_uso(true), (true, true));
}
