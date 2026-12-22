//! `cargo xtask release publicar X.Y.Z`: publica uma versão a partir deste PC. Ordem: conferências, testes, instalador
//! assinado e conferido aqui, tag e release em rascunho, conferência do rascunho baixado e publicação. Nada muda no GitHub
//! antes de tudo o que dá para conferir no PC, e a publicação é a última alteração.
//!
//! Todo processo e toda pausa passam por `Mundo`; os testes o trocam por um falso, que registra a sequência sem rede.
use crate::chave::{self, Chave, CHAVE, SENHA, SENHA_NOVA};
use crate::release::{self, R, REPO};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const USO: &str = "uso: cargo xtask release publicar X.Y.Z [--sem-testes] [--ensaio]";
const EMPACOTAMENTO: [&str; 3] = ["crates", "app", "empacotamento"];
/// Depois de publicar, o `releases/latest` pode levar alguns segundos para responder a tag nova: até 6 × 5 s de espera.
const REPETICOES: u32 = 6;
const PAUSA: Duration = Duration::from_secs(5);

pub struct Comando {
    pub programa: String,
    pub args: Vec<String>,
    /// Variáveis a mais para este processo, além do ambiente limpo.
    pub env: Vec<(&'static str, String)>,
    /// A saída vai para a tela enquanto roda, em vez de ser capturada.
    pub ao_vivo: bool,
}

impl Comando {
    pub fn novo(programa: impl Into<String>, args: &[&str]) -> Self {
        Comando { programa: programa.into(), args: args.iter().map(|a| a.to_string()).collect(), env: Vec::new(), ao_vivo: false }
    }

    fn ao_vivo(mut self) -> Self {
        self.ao_vivo = true;
        self
    }

    /// Como aparece nas mensagens. A chave e a senha dela nunca estão nos argumentos.
    fn linha(&self) -> String {
        let programa = Path::new(&self.programa).file_name().map_or(self.programa.clone(), |n| n.to_string_lossy().into_owned());
        format!("{programa} {}", self.args.join(" "))
    }
}

pub struct Saida {
    pub codigo: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub trait Mundo {
    /// `Err` quando o processo nem começa.
    fn executar(&mut self, comando: &Comando) -> R<Saida>;
    fn dizer(&mut self, texto: &str);
    /// Uma linha do teclado, que não aparece na tela. `Err` sem terminal.
    fn perguntar(&mut self, pedido: &str) -> R<String>;
    fn esperar(&mut self, pausa: Duration);
}

pub struct Pc {
    pub raiz: PathBuf,
    /// `target` do workspace, onde o instalador é montado.
    pub alvo: PathBuf,
    /// `ORQ_CHAVE_ASSINATURA`: caminho ou conteúdo.
    pub chave: Option<String>,
    /// `ORQ_CHAVE_SENHA`: sem ela, a senha se pede.
    pub senha: Option<String>,
    pub perfil: Option<PathBuf>,
    /// Onde nasce a pasta do download do rascunho.
    pub temporarios: PathBuf,
}

#[derive(Debug)]
pub struct Opcoes {
    pub versao: String,
    pub sem_testes: bool,
    pub ensaio: bool,
}

pub fn opcoes(args: &[String]) -> R<Opcoes> {
    let (mut versao, mut sem_testes, mut ensaio) = (None, false, false);
    for a in args {
        match a.as_str() {
            "--sem-testes" => sem_testes = true,
            "--ensaio" => ensaio = true,
            v if !v.starts_with('-') && versao.is_none() => versao = Some(v.to_string()),
            outro => return Err(format!("Argumento desconhecido: {outro}\n{USO}")),
        }
    }
    let versao = versao.ok_or_else(|| format!("Falta a versão.\n{USO}"))?;
    Ok(Opcoes { versao, sem_testes, ensaio })
}

// ---------------------------------------------------------------- processos

pub fn falha(c: &Comando, s: &Saida) -> String {
    let codigo = s.codigo.map_or("nenhum".into(), |n| n.to_string());
    let detalhe = if c.ao_vivo { "a saída está acima" } else { s.stderr.trim() };
    format!("`{}` falhou (código {codigo}): {detalhe}", c.linha())
}

/// Roda o comando; código diferente de zero é erro.
fn rodar(m: &mut dyn Mundo, c: &Comando) -> R<String> {
    let s = m.executar(c)?;
    if s.codigo == Some(0) {
        Ok(s.stdout.trim_end().to_string())
    } else {
        Err(falha(c, &s))
    }
}

fn ler(m: &mut dyn Mundo, programa: &str, args: &[&str]) -> R<String> {
    rodar(m, &Comando::novo(programa, args))
}

fn json(texto: &str) -> R<Value> {
    serde_json::from_str(texto).map_err(|e| format!("Resposta inesperada do `gh` ({e}): {texto}"))
}

fn arquivo(caminho: &Path) -> R<String> {
    std::fs::read_to_string(caminho).map_err(|e| format!("{}: {e}", caminho.display()))
}

pub fn texto(caminho: &Path) -> String {
    caminho.display().to_string()
}

// ---------------------------------------------------------------- consultas

/// Tag que o `releases/latest` responde. Só um 404 quer dizer que não há nenhuma.
fn tag_latest(m: &mut dyn Mundo) -> R<Option<String>> {
    let c = Comando::novo("gh", &["api", &format!("repos/{REPO}/releases/latest"), "--jq", ".tag_name"]);
    let s = m.executar(&c)?;
    if s.codigo == Some(0) {
        Ok(Some(s.stdout.trim().to_string()))
    } else if s.stderr.contains("HTTP 404") {
        Ok(None)
    } else {
        Err(falha(&c, &s))
    }
}

/// Versão da última release publicada. Só para as conferências: o erro manda rodar de novo.
fn ultima_publicada(m: &mut dyn Mundo) -> R<Option<String>> {
    let tag = tag_latest(m)
        .map_err(|e| format!("{e}\nSem saber a última publicada não dá para seguir: confira a rede e o `gh` e rode de novo."))?;
    let Some(tag) = tag else { return Ok(None) };
    let versao = tag.strip_prefix('v').unwrap_or(&tag);
    release::check_semver(versao).map_err(|_| format!("A última release publicada tem a tag \"{tag}\", que não é vX.Y.Z: confira no GitHub."))?;
    Ok(Some(versao.to_string()))
}

fn numeros(versao: &str) -> Vec<u64> {
    versao.split('.').map(|n| n.parse().unwrap_or(u64::MAX)).collect()
}

enum Release {
    Ausente,
    Rascunho,
    Publicada,
}

fn estado_release(m: &mut dyn Mundo, tag: &str) -> R<Release> {
    let c = Comando::novo("gh", &["release", "view", tag, "-R", REPO, "--json", "isDraft"]);
    let s = m.executar(&c)?;
    if s.codigo == Some(0) {
        match json(&s.stdout)?["isDraft"].as_bool() {
            Some(true) => Ok(Release::Rascunho),
            Some(false) => Ok(Release::Publicada),
            None => Err(format!("`{}` não disse se é rascunho: {}", c.linha(), s.stdout)),
        }
    } else if s.stderr.contains("release not found") {
        Ok(Release::Ausente)
    } else {
        Err(falha(&c, &s))
    }
}

fn publicada(tag: &str) -> String {
    format!("A release {tag} já está publicada. Ela não é alterada: suba a versão.")
}

/// Commit da tag local; `None` se ela não existe.
fn tag_local(m: &mut dyn Mundo, tag: &str) -> R<Option<String>> {
    let c = Comando::novo("git", &["rev-parse", "-q", "--verify", &format!("refs/tags/{tag}^{{commit}}")]);
    let s = m.executar(&c)?;
    match s.codigo {
        Some(0) => Ok(Some(s.stdout.trim().to_string())),
        Some(1) if s.stderr.trim().is_empty() => Ok(None),
        _ => Err(falha(&c, &s)),
    }
}

/// Commit da tag no `origin`; a anotada responde com o `^{}`.
fn tag_remota(m: &mut dyn Mundo, tag: &str) -> R<Option<String>> {
    let nome = format!("refs/tags/{tag}");
    let descascada = format!("{nome}^{{}}");
    let saida = ler(m, "git", &["ls-remote", "--tags", "origin", &nome, &descascada])?;
    let achar = |alvo: &str| saida.lines().filter_map(|l| l.split_once('\t')).find(|(_, n)| *n == alvo).map(|(c, _)| c.to_string());
    Ok(achar(&descascada).or_else(|| achar(&nome)))
}

fn outro_commit(onde: &str, tag: &str, commit: &str) -> String {
    format!("A tag {tag} {onde} aponta para {commit}, não para o HEAD. Suba a versão ou, sem release publicada, apague a tag.")
}

/// Sem a credencial que um URL `https://usuario:token@…` carrega, para ela não ir à tela.
fn sem_credencial(url: &str) -> String {
    match url.split_once("://") {
        Some((esquema, resto)) => match resto.split_once('@') {
            Some((usuario, destino)) if !usuario.contains('/') => format!("{esquema}://{destino}"),
            _ => url.to_string(),
        },
        None => url.to_string(),
    }
}

fn e_do_repo(url: &str) -> bool {
    let url = sem_credencial(url).to_ascii_lowercase();
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    ["https://github.com/", "git@github.com:", "ssh://github.com/"].iter().any(|p| url == format!("{p}{REPO}"))
}

// ---------------------------------------------------------------- 1. conferências

struct Conferido {
    head: String,
    notas: String,
    chave: Chave,
    impedimentos: usize,
}

fn ferramentas(m: &mut dyn Mundo) -> R<()> {
    let logar = format!("Rode `gh auth login` com uma conta que escreva em {REPO}.");
    let escreve = ler(m, "gh", &["api", &format!("repos/{REPO}"), "--jq", ".permissions.push"])
        .map_err(|e| format!("O `gh` não está pronto: {e}\n{logar}"))?;
    if escreve != "true" {
        return Err(format!("A conta logada no `gh` não escreve em {REPO}. {logar}"));
    }
    let instalar = "Instale: cargo install cargo-packager --version 0.11.8 --locked";
    let packager = ler(m, "cargo-packager", &["--version"]).map_err(|e| format!("{e}\n{instalar}"))?;
    if !packager.split_whitespace().any(|p| p == "0.11.8") {
        return Err(format!("cargo-packager 0.11.8 exigido; encontrado: {packager}\n{instalar}"));
    }
    ler(m, "pwsh", &["--version"]).map_err(|e| format!("{e}\nInstale o PowerShell 7 (`pwsh`)."))?;
    Ok(())
}

/// Condição que só importa para publicar: o ensaio avisa e segue.
fn impede(m: &mut dyn Mundo, op: &Opcoes, impedimentos: &mut usize, motivo: String) -> R<()> {
    if !op.ensaio {
        return Err(motivo);
    }
    *impedimentos += 1;
    m.dizer(&format!("AVISO, impediria a publicação: {motivo}"));
    Ok(())
}

fn conferir(m: &mut dyn Mundo, pc: &Pc, op: &Opcoes) -> R<Conferido> {
    let versao = &op.versao;
    let tag = format!("v{versao}");
    let mut impedimentos = 0;

    release::check_versions(&release::manifest_versions(&pc.raiz)?, versao)
        .map_err(|e| format!("{e}\nSuba a versão no Cargo.toml e no Cargo.lock e faça commit e push antes."))?;
    ferramentas(m)?;
    let chave = chave::achar(pc)?;

    // Busca e envio da tag usam URLs que podem diferir.
    for envio in [&[][..], &["--push"][..]] {
        let url = ler(m, "git", &[&["remote", "get-url"][..], envio, &["origin"][..]].concat())
            .map_err(|e| format!("{e}\nConfira o remoto `origin` com `git remote -v` e rode de novo."))?;
        if !e_do_repo(&url) {
            return Err(format!("O `origin` é {}, não {REPO}. Acerte com `git remote set-url`.", sem_credencial(&url)));
        }
    }
    let branch = ler(m, "git", &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch != "main" {
        impede(m, op, &mut impedimentos, format!("o branch é `{branch}`, não `main`. Publique a partir da `main`."))?;
    }
    let sobras = ler(m, "git", &["status", "--porcelain", "--untracked-files=all"])?;
    if !sobras.is_empty() {
        impede(m, op, &mut impedimentos, format!("a árvore não está limpa. Faça commit e push, ou remova o que sobra:\n{sobras}"))?;
    }
    let sem_origin = |e: String| format!("{e}\nConfira a rede e o acesso do git ao `origin` e rode de novo.");
    ler(m, "git", &["fetch", "--no-tags", "origin", "+refs/heads/main:refs/remotes/origin/main"]).map_err(sem_origin)?;
    let head = ler(m, "git", &["rev-parse", "HEAD"])?;
    if head != ler(m, "git", &["rev-parse", "refs/remotes/origin/main"])? {
        impede(m, op, &mut impedimentos, "o HEAD não é o `origin/main`. Faça push ou pull antes.".into())?;
    }

    let anterior = ultima_publicada(m)?;
    let maior = anterior.as_deref().is_none_or(|a| numeros(versao) > numeros(a));
    if !maior {
        let a = anterior.as_deref().unwrap_or_default();
        impede(m, op, &mut impedimentos, format!("{versao} não é maior que a última release publicada ({a}). Suba a versão."))?;
    }
    let estado = estado_release(m, &tag).map_err(|e| format!("{e}\nConfira a rede e o `gh` (`gh auth status`) e rode de novo."))?;
    match estado {
        Release::Publicada => impede(m, op, &mut impedimentos, publicada(&tag))?,
        Release::Rascunho => m.dizer(&format!("Há um rascunho de {tag} de uma tentativa anterior: a publicação o refaz.")),
        Release::Ausente => {}
    }
    if let Some(c) = tag_local(m, &tag)?.filter(|c| *c != head) {
        impede(m, op, &mut impedimentos, outro_commit("local", &tag, &c))?;
    }
    if let Some(c) = tag_remota(m, &tag).map_err(sem_origin)?.filter(|c| *c != head) {
        impede(m, op, &mut impedimentos, outro_commit("no remoto", &tag, &c))?;
    }

    let caminho = pc.raiz.join("releases").join(format!("{tag}.md"));
    let notas = arquivo(&caminho).map_err(|e| format!("Notas ausentes ({e}). Escreva-as pelo modelo de releases/README.md."))?;
    // No ensaio de uma versão que não é maior que a última, não há anterior a citar.
    release::check_notes(&notas, versao, anterior.as_deref().filter(|_| maior))?;

    // Por último, para só perguntar com o resto certo, e antes dos testes, que demoram.
    let chave = chave::abrir_para_publicar(m, pc, chave)?;
    Ok(Conferido { head, notas, chave, impedimentos })
}

// ---------------------------------------------------------------- 2. testes

fn testes(m: &mut dyn Mundo, op: &Opcoes) -> R<()> {
    if op.sem_testes {
        m.dizer("AVISO: --sem-testes: `cargo test` e `cargo clippy` NÃO rodaram.");
        return Ok(());
    }
    for args in [&["test", "--workspace"][..], &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"][..]] {
        rodar(m, &Comando::novo("cargo", args).ao_vivo()).map_err(|e| format!("{e}\nCorrija, faça commit e push e rode de novo."))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 3. instalador

struct Pacote {
    instalador: PathBuf,
    sig: PathBuf,
    manifesto: PathBuf,
}

impl Pacote {
    fn em(pasta: &Path, versao: &str) -> Self {
        let nome = release::installer_name(versao);
        Pacote { instalador: pasta.join(&nome), sig: pasta.join(format!("{nome}.sig")), manifesto: pasta.join("latest.json") }
    }
}

fn pasta_empacotamento(pc: &Pc) -> PathBuf {
    EMPACOTAMENTO.iter().fold(pc.raiz.clone(), |p, parte| p.join(parte))
}

/// O executável de uma das ferramentas do empacotamento.
pub fn ferramenta(pc: &Pc, pasta: &str) -> String {
    texto(&pasta_empacotamento(pc).join(pasta).join("target").join("release").join(format!("orquestrador-{pasta}.exe")))
}

pub fn compilar(m: &mut dyn Mundo, pasta: &str) -> R<()> {
    let base = format!("{}/{pasta}", EMPACOTAMENTO.join("/"));
    let (manifesto, alvo) = (format!("{base}/Cargo.toml"), format!("{base}/target"));
    let args = ["build", "--release", "--locked", "--manifest-path", &manifesto, "--target-dir", &alvo];
    rodar(m, &Comando::novo("cargo", &args).ao_vivo()).map(|_| ())
}

/// Manifesto e assinatura, esta pelo assinador e pelo updater do 0.1.48, com a chave pública dele (a mesma do app).
fn conferir_pacote(m: &mut dyn Mundo, pc: &Pc, versao: &str, pacote: &Pacote, notas: &str) -> R<()> {
    let manifesto = arquivo(&pacote.manifesto)?;
    let conferido = release::verify_manifest(&manifesto, versao, &arquivo(&pacote.sig)?, Some(notas), REPO)?;
    m.dizer(&conferido);

    let base = pasta_empacotamento(pc);
    let pubkey = json(&arquivo(&base.join("compat-tauri").join("updater-0.1.48.json"))?)?;
    let pubkey = pubkey["updater"]["pubkey"].as_str().filter(|p| !p.is_empty()).ok_or("pubkey não encontrada em updater-0.1.48.json.")?;
    let (manifesto, instalador) = (texto(&pacote.manifesto), texto(&pacote.instalador));
    let assinador = Comando::novo(ferramenta(pc, "assinador"), &["verificar", pubkey, versao, &manifesto, &instalador]);
    let compat = Comando::novo(ferramenta(pc, "compat-tauri"), &["verificar", pubkey, &manifesto, &instalador]);
    for c in [assinador, compat] {
        rodar(m, &c.ao_vivo()).map_err(|e| {
            format!("{e}\nOs apps instalados recusariam este instalador. Confira se a chave é a de releases/README.md, \"Chave de assinatura\".")
        })?;
    }
    Ok(())
}

fn instalador(m: &mut dyn Mundo, pc: &Pc, op: &Opcoes, c: &Conferido) -> R<Pacote> {
    let versao = &op.versao;
    // O assinador já foi compilado, para conferir a senha.
    compilar(m, "compat-tauri")?;
    let saida = pc.alvo.join("pacote");
    let script = texto(&pasta_empacotamento(pc).join("empacotar.ps1"));
    let notas = texto(&pc.raiz.join("releases").join(format!("v{versao}.md")));
    let args = ["-NoProfile", "-File", &script, "-Versao", versao, "-Notas", &notas, "-Saida", &texto(&saida)];
    let mut empacotar = Comando::novo("pwsh", &args).ao_vivo();
    // Por variável, e não por argumento: a chave e a senha nunca vão para uma linha de comando.
    empacotar.env.extend(c.chave.ambiente());
    rodar(m, &empacotar)?;
    let pacote = Pacote::em(&saida, versao);
    conferir_pacote(m, pc, versao, &pacote, &c.notas)?;
    Ok(pacote)
}

// ---------------------------------------------------------------- 4. tag e rascunho

fn rascunho(m: &mut dyn Mundo, pc: &Pc, op: &Opcoes, c: &Conferido, pacote: &Pacote) -> R<()> {
    let tag = format!("v{}", op.versao);
    // Os testes e o build demoram: o que vai para o GitHub tem de ser o que foi conferido.
    let head = ler(m, "git", &["rev-parse", "HEAD"])?;
    if head != c.head {
        return Err(format!("O HEAD mudou de {} para {head} durante a execução. Rode de novo.", c.head));
    }
    let sobras = ler(m, "git", &["status", "--porcelain", "--untracked-files=all"])?;
    if !sobras.is_empty() {
        return Err(format!("A árvore deixou de estar limpa durante a execução. Resolva e rode de novo:\n{sobras}"));
    }

    match tag_local(m, &tag)? {
        None => {
            ler(m, "git", &["tag", &tag, &c.head])?;
        }
        Some(commit) if commit != c.head => return Err(outro_commit("local", &tag, &commit)),
        Some(_) => {}
    }
    let referencia = format!("refs/tags/{tag}");
    rodar(m, &Comando::novo("git", &["push", "--no-follow-tags", "origin", &referencia]).ao_vivo())?;

    let corpo = pc.alvo.join("pacote").join("body.md");
    std::fs::write(&corpo, release::release_body(&c.notas)).map_err(|e| format!("{}: {e}", corpo.display()))?;
    let corpo = texto(&corpo);
    let titulo = format!("Orquestrador {tag}");
    let arquivos = [texto(&pacote.instalador), texto(&pacote.sig), texto(&pacote.manifesto)];
    let arquivos: Vec<&str> = arquivos.iter().map(String::as_str).collect();
    let meta = ["--title", &titulo, "--notes-file", &corpo];
    let release = |args: &[&[&str]]| Comando::novo("gh", &args.concat()).ao_vivo();
    let destino: &[&str] = &[&tag, "-R", REPO];
    // O estado é consultado de novo: pode ter mudado desde as conferências.
    match estado_release(m, &tag)? {
        Release::Publicada => return Err(publicada(&tag)),
        Release::Ausente => {
            rodar(m, &release(&[&["release", "create"], destino, &arquivos, &["--draft"], &meta, &["--verify-tag"]]))?;
        }
        Release::Rascunho => {
            rodar(m, &release(&[&["release", "edit"], destino, &meta]))?;
            rodar(m, &release(&[&["release", "upload"], destino, &arquivos, &["--clobber"]]))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 5. conferência do rascunho e publicação

fn conferir_rascunho(m: &mut dyn Mundo, pc: &Pc, op: &Opcoes, c: &Conferido) -> R<PathBuf> {
    let versao = &op.versao;
    let tag = format!("v{versao}");
    let release = json(&ler(m, "gh", &["release", "view", &tag, "-R", REPO, "--json", "isDraft,body"])?)?;
    if release["isDraft"].as_bool() != Some(true) {
        return Err(format!("A release {tag} já não é rascunho; não será publicada por este comando. Confira no GitHub."));
    }

    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let pasta = pc.temporarios.join(format!("orq-publicar-{}-{agora}", std::process::id()));
    std::fs::create_dir(&pasta).map_err(|e| format!("{}: {e}", pasta.display()))?;
    let pacote = Pacote::em(&pasta, versao);
    let nome = release::installer_name(versao);
    let sig = format!("{nome}.sig");
    let destino = texto(&pasta);
    let args = ["release", "download", &tag, "-R", REPO, "--pattern", "latest.json", "--pattern", &sig, "--pattern", &nome, "--dir", &destino];
    rodar(m, &Comando::novo("gh", &args).ao_vivo())?;

    conferir_pacote(m, pc, versao, &pacote, &c.notas)?;
    let conferido = release::verify_body(release["body"].as_str().unwrap_or(""), &c.notas)?;
    m.dizer(&conferido);
    Ok(pasta)
}

fn publicar_como_ultima(m: &mut dyn Mundo, versao: &str) -> R<()> {
    let tag = format!("v{versao}");
    rodar(m, &Comando::novo("gh", &["release", "edit", &tag, "-R", REPO, "--draft=false", "--latest"]).ao_vivo())?;
    let estado = ler(m, "gh", &["release", "view", &tag, "-R", REPO, "--json", "isDraft,isPrerelease"])?;
    let release = json(&estado)?;
    if release["isDraft"].as_bool() != Some(false) || release["isPrerelease"].as_bool() != Some(false) {
        return Err(format!("Estado inesperado depois de publicar: {estado}"));
    }
    // Já publicada: nenhum erro daqui em diante pode mandar rodar de novo.
    let mut resposta = tag_latest(m);
    for _ in 0..REPETICOES {
        if matches!(&resposta, Ok(Some(t)) if *t == tag) {
            break;
        }
        m.esperar(PAUSA);
        resposta = tag_latest(m);
    }
    match resposta? {
        Some(t) if t == tag => Ok(()),
        outra => Err(format!("`releases/latest` responde {}, não {tag}.", outra.as_deref().unwrap_or("nada"))),
    }
}

// ---------------------------------------------------------------- o comando

pub fn publicar(m: &mut dyn Mundo, pc: &Pc, op: &Opcoes) -> R<String> {
    let versao = &op.versao;
    release::check_semver(versao).map_err(|e| format!("{e} Passe só os números, como 0.6.0."))?;
    let total = if op.ensaio { 3 } else { 5 };
    let etapa = |m: &mut dyn Mundo, n: u8, nome: &str| m.dizer(&format!("\n[{n}/{total}] {nome}"));

    let nada_publicado = |e: String| format!("{e}\nNada foi publicado por este comando. Corrija a causa e rode de novo.");
    etapa(m, 1, "Conferências");
    let c = conferir(m, pc, op)?;
    etapa(m, 2, "Testes");
    testes(m, op)?;
    etapa(m, 3, "Instalador assinado, conferido neste PC");
    let pacote = instalador(m, pc, op, &c).map_err(nada_publicado)?;
    if op.ensaio {
        let avisos = match c.impedimentos {
            0 => String::new(),
            n => format!(" Impediriam a publicação: {n} (ver os avisos acima)."),
        };
        return Ok(format!(
            "\nEnsaio da v{versao} concluído: instalador em {}. Nada foi criado nem alterado no GitHub.{avisos}",
            pacote.instalador.display()
        ));
    }

    etapa(m, 4, "Tag e release em rascunho");
    rascunho(m, pc, op, &c, &pacote).map_err(nada_publicado)?;
    etapa(m, 5, "Conferência do rascunho e publicação");
    let baixado = conferir_rascunho(m, pc, op, &c).map_err(nada_publicado)?;
    publicar_como_ultima(m, versao).map_err(|e| {
        format!(
            "{e}\n\nA v{versao} PODE JÁ ESTAR PUBLICADA. Não rode o comando de novo nem mova a tag: confira \
             `gh api repos/{REPO}/releases/latest --jq .tag_name` e o latest.json público (releases/README.md, \"Se algo der errado\")."
        )
    })?;
    // Só a pasta do download, criada por esta execução.
    let _ = std::fs::remove_dir_all(baixado);
    Ok(format!("\nRelease v{versao} publicada como a última release estável."))
}

// ---------------------------------------------------------------- o PC de verdade

/// Variáveis que não passam aos processos: as que o `cargo run` do alias dá ao xtask (o `ring` recompila quando as vê
/// mudar), a chave e a senha dela (só quem assina as recebe) e as trocas do e2e.ps1, que o exe publicado levaria dentro.
fn nao_passa(nome: &str) -> bool {
    let nome = nome.to_ascii_uppercase();
    ["CARGO_MANIFEST_", "CARGO_PKG_", "CARGO_BIN_EXE_"].iter().any(|p| nome.starts_with(p))
        || [
            "CARGO_CRATE_NAME",
            "CARGO_BIN_NAME",
            "CARGO_PRIMARY_PACKAGE",
            "CARGO_TARGET_TMPDIR",
            "OUT_DIR",
            CHAVE,
            SENHA,
            SENHA_NOVA,
            "ORQ_VERSAO",
            "ORQ_ATUALIZACAO_URL",
            "ORQ_ATUALIZACAO_CHAVE",
            "ORQ_INSTANCIA",
        ]
        .contains(&nome.as_str())
}

/// O `PATH` sem o que o `cargo run` acrescentou: pastas do `target` e a `lib` do rustc.
fn path_limpo(path: &str, alvo: &Path) -> String {
    let normal = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let alvo = normal(&texto(alvo));
    let do_cargo = |p: &str| p == alvo || p.starts_with(&format!("{alvo}\\")) || (p.contains("\\lib\\rustlib\\") && p.ends_with("\\lib"));
    path.split(';').filter(|p| !do_cargo(&normal(p))).collect::<Vec<_>>().join(";")
}

/// Lê uma linha do teclado sem a mostrar. O `cargo xtask` herda o console de quem o chamou.
fn ler_sem_eco(pedido: &str) -> R<String> {
    use std::io::Write;
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE};
    // SAFETY: a alça é a da entrada padrão, que o processo não fecha, e o modo é uma variável local.
    let entrada = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut modo = 0;
    if unsafe { GetConsoleMode(entrada, &mut modo) } == 0 {
        return Err("Não há terminal para digitar a senha: rode o comando numa janela do PowerShell.".into());
    }
    print!("{pedido}");
    let _ = std::io::stdout().flush();
    // Se o eco não desliga, não se lê: a senha apareceria.
    if unsafe { SetConsoleMode(entrada, modo & !ENABLE_ECHO_INPUT) } == 0 {
        return Err(format!("Não foi possível esconder a senha: {}", std::io::Error::last_os_error()));
    }
    let mut linha = String::new();
    let lida = std::io::stdin().read_line(&mut linha);
    unsafe { SetConsoleMode(entrada, modo) };
    println!();
    lida.map_err(|e| format!("Não foi possível ler a senha: {e}"))?;
    Ok(linha.trim_end_matches(['\r', '\n']).to_string())
}

struct Real {
    raiz: PathBuf,
    alvo: PathBuf,
}

impl Mundo for Real {
    fn executar(&mut self, c: &Comando) -> R<Saida> {
        let mut processo = std::process::Command::new(&c.programa);
        processo.args(&c.args).current_dir(&self.raiz);
        for (nome, _) in std::env::vars_os() {
            if nome.to_str().is_some_and(nao_passa) {
                processo.env_remove(nome);
            }
        }
        if let Ok(path) = std::env::var("PATH") {
            processo.env("PATH", path_limpo(&path, &self.alvo));
        }
        processo.envs(c.env.iter().map(|(k, v)| (k, v)));
        let nao_rodou = |e: std::io::Error| format!("não foi possível rodar `{}`: {e}", c.linha());
        if c.ao_vivo {
            let status = processo.status().map_err(nao_rodou)?;
            Ok(Saida { codigo: status.code(), stdout: String::new(), stderr: String::new() })
        } else {
            let o = processo.output().map_err(nao_rodou)?;
            let lido = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            Ok(Saida { codigo: o.status.code(), stdout: lido(&o.stdout), stderr: lido(&o.stderr) })
        }
    }

    fn dizer(&mut self, texto: &str) {
        println!("{texto}");
    }

    fn perguntar(&mut self, pedido: &str) -> R<String> {
        ler_sem_eco(pedido)
    }

    fn esperar(&mut self, pausa: Duration) {
        std::thread::sleep(pausa);
    }
}

/// O Windows não deixa apagar o último nome de um executável em uso, e o `cargo` de dentro falharia ao recompilar o xtask
/// ("failed to remove file `xtask.exe`"). Com um nome a mais, que o Cargo não conhece, os dele deixam de ser o último. O
/// arquivo continua onde está, então nada recompila à toa.
fn soltar_executavel(exe: &Path) -> std::io::Result<()> {
    let (Some(pasta), Some(nome)) = (exe.parent(), exe.file_name().and_then(|n| n.to_str())) else { return Ok(()) };
    let em_uso = format!("{nome}.em-uso-");
    // Sobras de execuções anteriores; o último nome de uma que ainda roda não se apaga.
    for sobra in std::fs::read_dir(pasta)?.flatten() {
        if sobra.file_name().to_string_lossy().starts_with(&em_uso) {
            let _ = std::fs::remove_file(sobra.path());
        }
    }
    std::fs::hard_link(exe, pasta.join(format!("{em_uso}{}", std::process::id())))
}

/// Este PC e o mundo de verdade, para o comando que começa.
fn daqui(root: &Path) -> (Real, Pc) {
    if let Err(e) = std::env::current_exe().and_then(|exe| soltar_executavel(&exe)) {
        println!("AVISO: o xtask.exe segue em uso ({e}); se o Cargo não conseguir substituí-lo, rode de novo.");
    }
    let alvo = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()).map_or_else(|| root.join("target"), |v| root.join(v));
    let pc = Pc {
        raiz: root.to_path_buf(),
        alvo: alvo.clone(),
        chave: std::env::var(CHAVE).ok(),
        senha: std::env::var(SENHA).ok(),
        perfil: std::env::var_os("USERPROFILE").map(PathBuf::from),
        temporarios: std::env::temp_dir(),
    };
    (Real { raiz: root.to_path_buf(), alvo }, pc)
}

pub fn run(root: &Path, args: &[String]) -> R<String> {
    let op = opcoes(args)?;
    let (mut real, pc) = daqui(root);
    publicar(&mut real, &pc, &op)
}

/// `cargo xtask release senha-da-chave`.
pub fn senha_da_chave(root: &Path) -> R<String> {
    let (mut real, pc) = daqui(root);
    chave::trocar_senha(&mut real, &pc)
}

#[cfg(test)]
#[path = "publicar_testes.rs"]
pub mod testes;
