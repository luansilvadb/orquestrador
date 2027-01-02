//! Processos: comandos sem janela, Git, o job que mata a árvore inteira e a prova de vida do dono
//! de uma sessão.
use crate::platform::{self, Job, Situacao};
use std::collections::HashSet;
use std::path::Path;
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Um comando que não abre janela de console (o app é de janela; cada filho abriria a sua).
pub fn quiet(program: &str) -> Command {
    let mut cmd = Command::new(program);
    platform::sem_janela(&mut cmd);
    cmd
}

/// A saída de um comando rodado com prazo.
pub struct Saida {
    pub status: std::process::ExitStatus,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
    /// O prazo estourou e a árvore foi encerrada: `out` e `err` trazem o que saiu até ali.
    pub estourou: bool,
}

impl Saida {
    /// `out` seguido de `err`, em UTF-8 com troca de byte inválido.
    pub fn texto(&self) -> String {
        texto_junto(&self.out, &self.err)
    }
}

/// `out` seguido de `err`, em UTF-8 com troca de byte inválido.
fn texto_junto(out: &[u8], err: &[u8]) -> String {
    String::from_utf8_lossy(out).into_owned() + &String::from_utf8_lossy(err)
}

/// O texto de uma saída que não será mais usada: em UTF-8 válido, sem cópia; senão, com troca de byte inválido.
fn texto_de(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Por que o comando com prazo não deixou saída: ele não iniciou, não pôde ser aguardado (ou encerrado), ou a saída
/// não pôde ser lida. Quem chama põe o nome do programa na mensagem.
#[derive(Debug)]
pub enum FalhaPrazo {
    Iniciar(io::Error),
    Aguardar(io::Error),
    Ler(io::Error),
}

/// Roda `cmd` com `entrada` na entrada padrão e um prazo para execução, escrita e drenagem dos pipes. Leitores e
/// escritor correm em paralelo; no estouro, a árvore é encerrada e os bytes capturados voltam com `estourou`.
pub fn saida_com_prazo(cmd: Command, entrada: &[u8], prazo: Duration) -> Result<Saida, FalhaPrazo> {
    saida_ate(cmd, entrada, prazo, &std::sync::atomic::AtomicBool::new(false))
}

/// [`saida_com_prazo`] que também acaba, como no estouro do prazo, quando `parar` fica ligado.
pub fn saida_ate(mut cmd: Command, entrada: &[u8], prazo: Duration, parar: &std::sync::atomic::AtomicBool) -> Result<Saida, FalhaPrazo> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let started = Instant::now();
    let (mut child, job) = platform::spawn_com_prazo(&mut cmd).map_err(FalhaPrazo::Iniciar)?;
    // Os três pipes foram pedidos `piped`: as tomadas existem.
    let mut stdin = child.stdin.take().expect("stdin pedido com pipe");
    let stdout = child.stdout.take().expect("stdout pedido com pipe");
    let stderr = child.stderr.take().expect("stderr pedido com pipe");
    let out_reader = thread::spawn(move || ler_pipe(stdout));
    let err_reader = thread::spawn(move || ler_pipe(stderr));
    thread::scope(|s| {
        let writer = s.spawn(move || {
            let _ = stdin.write_all(entrada);
        });
        // A espera começa curta, para o comando rápido voltar logo, e dobra até 10 ms.
        let mut espera = Duration::from_millis(1);
        let (status, estourou) = loop {
            if started.elapsed() >= prazo || parar.load(std::sync::atomic::Ordering::Relaxed) {
                break (encerrar(&job, &mut child), true);
            }
            match child.try_wait() {
                Ok(Some(exit)) if writer.is_finished() && out_reader.is_finished() && err_reader.is_finished() => {
                    break (Ok(exit), false);
                }
                Ok(_) => {}
                Err(error) => {
                    let _ = encerrar(&job, &mut child);
                    break (Err(error), false);
                }
            }
            thread::sleep(espera);
            espera = (espera * 2).min(Duration::from_millis(10));
        };
        let saidas = juntar_saidas(writer, out_reader, err_reader);
        let status = status.map_err(FalhaPrazo::Aguardar)?;
        let (out, err) = saidas?;
        Ok(Saida { status, out, err, estourou })
    })
}

/// Encerra a árvore do comando e o aguarda; devolve como ele terminou.
pub(crate) fn encerrar(job: &Job, child: &mut Child) -> io::Result<ExitStatus> {
    job.kill();
    let _ = child.kill();
    child.wait()
}

fn juntar_saidas(
    writer: thread::ScopedJoinHandle<'_, ()>,
    out_reader: thread::JoinHandle<io::Result<Vec<u8>>>,
    err_reader: thread::JoinHandle<io::Result<Vec<u8>>>,
) -> Result<(Vec<u8>, Vec<u8>), FalhaPrazo> {
    fn juntar(leitor: thread::JoinHandle<io::Result<Vec<u8>>>) -> Result<Vec<u8>, FalhaPrazo> {
        leitor.join().map_err(leitura_caiu)?.map_err(FalhaPrazo::Ler)
    }
    let _ = writer.join();
    let (out, err) = (juntar(out_reader), juntar(err_reader));
    Ok((out?, err?))
}

/// A thread de leitura caiu (pânico): não há saída para devolver.
fn leitura_caiu(_: Box<dyn std::any::Any + Send>) -> FalhaPrazo {
    FalhaPrazo::Ler(io::Error::other("a leitura da saída do comando foi interrompida"))
}

fn ler_pipe(mut pipe: impl Read) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    pipe.read_to_end(&mut data)?;
    Ok(data)
}

/// Por que o Git não deu saída: ele nem começou (não está instalado ou não está no PATH), ou respondeu com erro.
#[derive(Debug)]
pub enum Falha {
    Ausente(String),
    Erro(String),
}

impl From<Falha> for String {
    fn from(falha: Falha) -> String {
        match falha {
            Falha::Ausente(texto) | Falha::Erro(texto) => texto,
        }
    }
}

/// O comando do Git em `dir` com as opções globais `globais`, o nome em UTF-8 sem aspas e o ambiente sem espera de
/// digitação. A entrada e a saída ficam com quem chama.
fn comando(dir: &Path, globais: &[&str], args: &[&str]) -> Command {
    let mut cmd = quiet("git");
    cmd.arg("-C")
        .arg(dir)
        .args(globais)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        // O status periódico não regrava o índice: sem isso, ele segura o `index.lock` e o `git commit` de um agente falha.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_EDITOR", ":")
        .env("GIT_MERGE_AUTOEDIT", "no");
    cmd
}

/// Roda o Git sem nada que espere digitação: sem pedido de credencial, sem editor. `entrada` vai pela entrada
/// padrão; sem ela, a entrada é nula. Sucesso devolve os bytes de (stdout, stderr); falha devolve o que o Git
/// escreveu (stderr e stdout, aparados e em UTF-8 com troca de byte inválido), ou o código de saída quando ele não
/// escreveu nada. Os caminhos são pathspec literal e o nome sai em UTF-8 sem aspas.
fn run(dir: &Path, args: &[&str], entrada: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>), Falha> {
    run_as(dir, &["--literal-pathspecs"], args, entrada)
}

/// O `run` com as opções globais `globais`.
fn run_as(dir: &Path, globais: &[&str], args: &[&str], entrada: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>), Falha> {
    let out = executar(dir, globais, args, entrada)?;
    if out.status.success() {
        return Ok((out.stdout, out.stderr));
    }
    Err(Falha::Erro(motivo(out.status, &out.stderr, &out.stdout)))
}

/// Roda o Git até o fim sem julgar o status: só falha, com `Ausente`, quando ele não pôde ser executado. `entrada` vai
/// pela entrada padrão; sem ela, a entrada é nula.
fn executar(dir: &Path, globais: &[&str], args: &[&str], entrada: Option<&[u8]>) -> Result<std::process::Output, Falha> {
    ate_o_fim(comando(dir, globais, args), entrada)
}

/// O `executar` de um comando já montado.
fn ate_o_fim(mut cmd: Command, entrada: Option<&[u8]>) -> Result<std::process::Output, Falha> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    match entrada {
        None => cmd.stdin(Stdio::null()).output(),
        Some(bytes) => cmd.stdin(Stdio::piped()).spawn().and_then(|mut child| {
            // A escrita corre em outra thread enquanto a saída é lida: escrever tudo antes trava quando a saída enche o
            // pipe. Se o Git sair antes de ler tudo, o erro dele é o que importa: por isso a falha de escrita não é reportada.
            let stdin = child.stdin.take();
            thread::scope(|s| {
                if let Some(mut stdin) = stdin {
                    s.spawn(move || {
                        let _ = stdin.write_all(bytes);
                    });
                }
                child.wait_with_output()
            })
        }),
    }
    .map_err(|e| Falha::Ausente(ausente(e)))
}

/// O texto de quando o Git não pôde ser executado.
fn ausente(e: io::Error) -> String {
    format!("git não pôde ser executado: {e}")
}

/// O código de saída para uma mensagem; sem ele, "desconhecido".
pub(crate) fn codigo_ou_desconhecido(c: Option<impl std::fmt::Display>) -> String {
    c.map_or_else(|| "desconhecido".into(), |c| c.to_string())
}

/// O que o Git escreveu (stderr e stdout, aparados e em UTF-8 com troca de byte inválido), ou o código de saída.
fn motivo(status: std::process::ExitStatus, err: &[u8], out: &[u8]) -> String {
    let why: Vec<String> = [err, out].into_iter().map(|bytes| String::from_utf8_lossy(bytes).trim().to_string()).filter(|s| !s.is_empty()).collect();
    if why.is_empty() { format!("código {}", status.code().unwrap_or(-1)) } else { why.join("\n") }
}

/// A saída (stdout) do Git sem espera de digitação. Na falha, o erro traz o texto do Git.
pub fn git_saida(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_falha(dir, args).map_err(String::from)
}

/// As opções dos comandos que montam, juntam e entregam as cópias dos lotes (`core/copia.rs`): sem os hooks do projeto (o
/// `worktree add` rodaria o `post-checkout`), com caminho longo e sem recusar fim de linha misturado.
const DA_COPIA: [&str; 6] = ["-c", "core.hooksPath=/dev/null", "-c", "core.longpaths=true", "-c", "core.safecrlf=false"];

/// O Git das cópias dos lotes. Com `indice`, ele usa esse arquivo no lugar do índice da pasta, que fica como o usuário
/// deixou. Os commits que ele cria são do app, não do usuário.
pub fn git_da_copia(dir: &Path, indice: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = comando(dir, &DA_COPIA, args);
    if let Some(indice) = indice {
        cmd.env("GIT_INDEX_FILE", indice);
    }
    for papel in ["AUTHOR", "COMMITTER"] {
        cmd.env(format!("GIT_{papel}_NAME"), "orquestrador").env(format!("GIT_{papel}_EMAIL"), "orquestrador@localhost");
    }
    let out = ate_o_fim(cmd, None)?;
    if out.status.success() { Ok(texto_de(out.stdout)) } else { Err(motivo(out.status, &out.stderr, &[])) }
}

/// Junta `nosso` e `deles`, que partiram de `base`, sem tocar em pasta nenhuma: a árvore junta e os arquivos em conflito, que
/// saem nela com as marcas.
pub fn git_juntar(dir: &Path, base: &str, nosso: &str, deles: &str) -> Result<(String, Vec<String>), String> {
    let args = ["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", &format!("--merge-base={base}"), nosso, deles];
    let out = ate_o_fim(comando(dir, &DA_COPIA, &args), None)?;
    // 1 é conflito; o resto acima de 0 é falha.
    if !matches!(out.status.code(), Some(0 | 1)) {
        return Err(motivo(out.status, &out.stderr, &out.stdout));
    }
    let texto = texto_de(out.stdout);
    let mut partes = texto.split('\0').map(str::to_string).filter(|p| !p.is_empty());
    let arvore = partes.next().ok_or("o Git não devolveu a árvore junta")?;
    Ok((arvore, partes.collect()))
}

/// Igual a `git_saida`, mas a falha diz se o Git nem começou (`Ausente`) ou se ele recusou (`Erro`).
pub fn git_falha(dir: &Path, args: &[&str]) -> Result<String, Falha> {
    run(dir, args, None).map(|(out, _)| texto_de(out))
}

/// A saída completa do Git (stdout e stderr juntos), para mostrar na tela. Na falha, o erro traz o texto do Git.
pub fn git_completa(dir: &Path, args: &[&str]) -> Result<String, String> {
    run(dir, args, None).map(|(out, err)| texto_junto(&out, &err)).map_err(String::from)
}

/// A saída (stdout) do Git em bytes crus, sem trocar byte inválido: para saber se um conteúdo é UTF-8. Na falha, o erro é o de `run`.
pub fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    run(dir, args, None).map(|(out, _)| out).map_err(String::from)
}

/// O `git_bytes` que lê no máximo `limite` bytes da saída: com `limite` bytes lidos, o Git é encerrado e volta só esse
/// começo. Mede uma saída grande sem guardá-la inteira. O comando é o de `run`.
pub fn git_bytes_ate(dir: &Path, args: &[&str], limite: usize) -> Result<Vec<u8>, String> {
    let mut cmd = comando(dir, &["--literal-pathspecs"], args);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(ausente)?;
    // O stderr é lido em outra thread: cheio, ele pararia o Git antes de a saída chegar ao limite.
    let erro = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            bytes
        })
    });
    let mut out = Vec::new();
    let lido = child.stdout.take().map_or(Ok(0), |stdout| stdout.take(limite as u64).read_to_end(&mut out));
    let cortado = out.len() >= limite;
    if cortado {
        let _ = child.kill();
    }
    let status = child.wait().map_err(ausente)?;
    let err = erro.and_then(|t| t.join().ok()).unwrap_or_default();
    lido.map_err(|e| format!("Não foi possível ler a saída do git: {e}"))?;
    if cortado || status.success() {
        return Ok(out);
    }
    Err(motivo(status, &err, &out))
}

/// O Git de `git_falha` com `entrada` pela entrada padrão (como o `hash-object --stdin-paths` das fotos do lote) e com
/// `prazo`: no estouro, a árvore é encerrada e volta `None`.
pub fn git_com_prazo_entrada(dir: &Path, args: &[&str], entrada: &[u8], prazo: Duration) -> Option<Result<String, Falha>> {
    let saida = match saida_com_prazo(comando(dir, &["--literal-pathspecs"], args), entrada, prazo) {
        Ok(saida) if saida.estourou => return None,
        Ok(saida) => saida,
        Err(FalhaPrazo::Iniciar(e)) => return Some(Err(Falha::Ausente(ausente(e)))),
        Err(FalhaPrazo::Aguardar(e) | FalhaPrazo::Ler(e)) => return Some(Err(Falha::Erro(format!("git não pôde ser acompanhado: {e}")))),
    };
    if !saida.status.success() {
        return Some(Err(Falha::Erro(motivo(saida.status, &saida.err, &saida.out))));
    }
    Some(Ok(texto_de(saida.out)))
}

/// O Git com `entrada` pela entrada padrão, como o `git apply` que recebe o patch. Na falha, o erro é o de `run`.
pub fn git_entrada(dir: &Path, args: &[&str], entrada: &[u8]) -> Result<(), String> {
    run(dir, args, Some(entrada)).map(drop).map_err(String::from)
}

/// O `git_entrada` que devolve a saída (stdout), como o hash do `git hash-object --stdin`. Na falha, o erro é o de `run`.
pub fn git_entrada_saida(dir: &Path, args: &[&str], entrada: &[u8]) -> Result<String, String> {
    run(dir, args, Some(entrada)).map(|(out, _)| texto_de(out)).map_err(String::from)
}

/// O conteúdo de cada objeto do repositório, na ordem de `ids`; `None` é o que ele não tem. O que falta num clone parcial não
/// é buscado: isso iria à rede, objeto por objeto.
pub fn git_objetos(dir: &Path, ids: &[&str]) -> Result<Vec<Option<Vec<u8>>>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut cmd = comando(dir, &[], &["cat-file", "--batch"]);
    cmd.env("GIT_NO_LAZY_FETCH", "1");
    let entrada: String = ids.iter().flat_map(|id| [id, "\n"]).collect();
    let out = ate_o_fim(cmd, Some(entrada.as_bytes()))?;
    if !out.status.success() {
        return Err(motivo(out.status, &out.stderr, &[]));
    }
    // De cada um, `<id> <tipo> <tamanho>\n<conteúdo>\n`, ou só `<id> missing\n`.
    let cortada = || "o Git entregou menos do que se pediu".to_string();
    let mut resto = &out.stdout[..];
    ids.iter()
        .map(|_| {
            let fim = resto.iter().position(|&b| b == b'\n').ok_or_else(cortada)?;
            let cabecalho = String::from_utf8_lossy(&resto[..fim]).into_owned();
            resto = &resto[fim + 1..];
            let Some(tamanho) = cabecalho.split(' ').nth(2).and_then(|n| n.parse::<usize>().ok()) else { return Ok(None) };
            let conteudo = resto.get(..tamanho).ok_or_else(cortada)?.to_vec();
            resto = resto.get(tamanho + 1..).ok_or_else(cortada)?;
            Ok(Some(conteudo))
        })
        .collect()
}

/// Os caminhos, cada um terminado por NUL, como a entrada padrão que o Git lê com `-z`.
pub fn nul_separados(paths: &[String]) -> Vec<u8> {
    paths.iter().flat_map(|p| p.bytes().chain([0])).collect()
}

/// Dos caminhos dados (relativos a `dir`, com "/"), os que o `.gitignore` ignora, num `git check-ignore` só. O Git sai
/// com 1 quando nenhum é ignorado: isso não é falha. Fora de um repositório, o erro é o do Git.
pub fn git_ignorados(dir: &Path, paths: &[String]) -> Result<HashSet<String>, String> {
    let entrada = nul_separados(paths);
    // Sem o `--literal-pathspecs`, que o `check-ignore` recusa.
    let out = executar(dir, &[], &["check-ignore", "-z", "--stdin"], Some(&entrada))?;
    if out.status.success() {
        return Ok(out.stdout.split(|&b| b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect());
    }
    let calado = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().is_empty();
    if out.status.code() == Some(1) && calado(&out.stdout) && calado(&out.stderr) {
        return Ok(HashSet::new());
    }
    Err(motivo(out.status, &out.stderr, &out.stdout))
}

/// Pasta -> raiz do repositório Git (com barras invertidas), ou `None` fora de um work tree.
pub fn git_root(folder: &Path) -> Option<String> {
    if !folder.is_dir() {
        return None;
    }
    let top = git_saida(folder, &["rev-parse", "--show-toplevel"]).ok()?;
    let top = top.trim();
    (!top.is_empty()).then(|| top.replace('/', "\\"))
}

/// Se os dois caminhos são a mesma pasta. Compara o caminho real sem diferença de maiúsculas, porque o Git e o
/// diálogo escrevem a mesma pasta de jeitos diferentes no Windows. Pasta que não existe não é a mesma.
pub fn mesma_pasta(a: &Path, b: &Path) -> bool {
    a.canonicalize().is_ok_and(|a| mesma_pasta_canonica(&a, b))
}

/// O `mesma_pasta` de uma pasta `a` já canonizada: só `b` passa pelo sistema de arquivos.
pub fn mesma_pasta_canonica(a: &Path, b: &Path) -> bool {
    b.canonicalize().is_ok_and(|b| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
}

/// Nome da branch atual; em HEAD destacado, o hash curto do commit. Erro se nem isso der para ler.
pub fn branch(dir: &Path) -> Result<String, String> {
    // `symbolic-ref` também acha a branch de um repositório sem commit; `-q` deixa o HEAD destacado sair com erro.
    if let Ok(name) = git_saida(dir, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        return Ok(name.trim().to_string());
    }
    let hash = git_saida(dir, &["rev-parse", "--short", "HEAD"]).map_err(|why| format!("Não foi possível ler a branch: {why}"))?;
    Ok(hash.trim().to_string())
}

/// O CLI interativo (`claude` ou `codex`) que roda agora no job, pelo executável de cada processo vivo dele. Com
/// os dois (um chamou o outro), vale o que começou primeiro: é o de fora, dono do terminal. `None` sem nenhum.
pub fn cli_do_job(job: &Job) -> Option<&'static str> {
    job.pids()?.into_iter().filter_map(platform::cli_do_processo).min_by_key(|&(_, criada)| criada).map(|(cli, _)| cli)
}

#[derive(Debug, PartialEq)]
pub enum Owner {
    Alive,
    Dead,
    Unknown,
}

/// Um PID sozinho não prova nada, o Windows reaproveita: só é o mesmo dono se a hora de início
/// também bater. Processo que não pode ser lido é `Unknown`.
pub fn owner_state(pid: u32, started: u64) -> Owner {
    match platform::situacao_do_processo(pid) {
        Situacao::Inexistente => Owner::Dead,
        Situacao::Ilegivel => Owner::Unknown,
        Situacao::Lido { criada, rodando } if rodando && criada == started => Owner::Alive,
        Situacao::Lido { .. } => Owner::Dead,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::start_time;
    use crate::testutil::{git, write, Tmp};

    #[test]
    fn saida_com_prazo_devolve_o_que_o_comando_escreveu() {
        let mut cmd = quiet("git");
        cmd.args(["--version"]);
        let saida = saida_com_prazo(cmd, b"", Duration::from_secs(10)).unwrap();
        assert!(saida.status.success() && !saida.estourou, "estourou: {}", saida.estourou);
        assert!(String::from_utf8_lossy(&saida.out).contains("git version"));
    }

    /// Um comando que passa do prazo é morto na hora: `saida_com_prazo` não espera o filho terminar.
    #[test]
    fn comando_que_passa_do_prazo_e_morto_e_volta_sem_esperar() {
        let cmd = {
            let mut cmd = quiet("ping");
            cmd.args(["-n", "30", "127.0.0.1"]);
            cmd
        };
        let started = Instant::now();
        let saida = saida_com_prazo(cmd, b"", Duration::from_millis(300)).unwrap();
        assert!(saida.estourou, "o prazo tinha de estourar");
        assert!(!saida.status.success(), "o processo foi morto");
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }

    #[test]
    fn dono_vivo_morto_e_pid_reaproveitado() {
        let me = std::process::id();
        let started = start_time(me).unwrap();
        assert_eq!(owner_state(me, started), Owner::Alive);
        assert_eq!(owner_state(me, started + 1), Owner::Dead);
        let mut child = quiet("cmd").args(["/c", "exit"]).spawn().unwrap();
        let (pid, t) = (child.id(), start_time(child.id()).unwrap());
        child.wait().unwrap();
        drop(child);
        assert_eq!(owner_state(pid, t), Owner::Dead);
    }

    #[test]
    fn job_mata_a_arvore() {
        // cmd -> ping: matar o job leva os dois.
        let mut child = quiet("cmd").args(["/c", "ping -n 30 127.0.0.1 > nul"]).spawn().unwrap();
        let job = Job::adopt(child.id()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        job.kill();
        assert!(!child.wait().unwrap().success());
    }

    /// Quem trabalha gasta CPU, mesmo num processo filho que já saiu; quem espera, quase nada.
    #[test]
    fn job_soma_a_cpu_da_arvore() {
        let cpu = |comando: &str| {
            let mut child = quiet("cmd").args(["/c", comando]).spawn().unwrap();
            let job = Job::adopt(child.id()).unwrap();
            child.wait().unwrap();
            job.cpu().unwrap()
        };
        let (parado, trabalhando) = (cpu("ping -n 3 127.0.0.1 > nul"), cpu("for /l %i in (1,1,400000) do @rem"));
        assert!(trabalhando > parado, "{trabalhando:?} e {parado:?}");
    }

    #[test]
    fn branch_le_o_nome_e_em_head_destacado_o_hash() {
        let dir = &Tmp::new("orq-proc", "branch").0;
        git_saida(dir, &["init", "-q"]).unwrap();
        // Sem commit ainda: a branch já tem nome, mesmo sem nascer.
        git_saida(dir, &["symbolic-ref", "HEAD", "refs/heads/trabalho"]).unwrap();
        assert_eq!(branch(dir).unwrap(), "trabalho");
        git_saida(dir, &["-c", "user.name=teste", "-c", "user.email=teste@teste", "commit", "--allow-empty", "-q", "-m", "x"]).unwrap();
        assert_eq!(branch(dir).unwrap(), "trabalho");
        git_saida(dir, &["checkout", "--detach", "-q"]).unwrap();
        let hash = git_saida(dir, &["rev-parse", "--short", "HEAD"]).unwrap();
        assert_eq!(branch(dir).unwrap(), hash.trim());
    }

    #[test]
    fn ignorados_com_entrada_grande_termina() {
        let dir = &Tmp::new("orq-proc", "ignorados").0;
        git(dir, &["init", "-q"]);
        write(dir, ".gitignore", "ignorada/\n");
        // Saída maior que o buffer do pipe: travava quando a entrada era escrita inteira antes da leitura.
        let paths: Vec<String> = (0..5000).map(|i| format!("ignorada/arquivo-{i}.txt")).collect();
        let ignorados = git_ignorados(dir, &paths).unwrap();
        assert_eq!(ignorados.len(), 5000);
        assert!(paths.iter().all(|p| ignorados.contains(p)));
    }

    #[test]
    fn leitura_limitada_corta_a_saida_e_traz_o_erro_do_git() {
        let dir = &Tmp::new("orq-proc", "limitada").0;
        git(dir, &["init", "-q"]);
        write(dir, "a.txt", "x".repeat(10_000));
        let objeto = git(dir, &["hash-object", "-w", "a.txt"]);
        let objeto = objeto.trim();
        assert_eq!(git_bytes_ate(dir, &["cat-file", "blob", objeto], 100).unwrap(), vec![b'x'; 100]);
        assert_eq!(git_bytes_ate(dir, &["cat-file", "blob", objeto], 20_000).unwrap().len(), 10_000);
        assert!(git_bytes_ate(dir, &["cat-file", "blob", "nao-existe"], 100).unwrap_err().contains("nao-existe"));
    }

    #[test]
    fn os_objetos_vem_na_ordem_pedida_e_o_que_falta_e_none() {
        let dir = &Tmp::new("orq-proc", "objetos").0;
        git(dir, &["init", "-q"]);
        // Um conteúdo que parece cabeçalho, um vazio e um que não é texto.
        let conteudos: [&[u8]; 3] = [b"abc blob 3\nxyz\n", b"", b"\x00\xff\n\n"];
        let ids: Vec<String> = conteudos
            .iter()
            .map(|c| {
                std::fs::write(dir.join("x"), c).unwrap();
                git(dir, &["hash-object", "-w", "--no-filters", "x"]).trim().to_string()
            })
            .collect();
        let falta = "1".repeat(40);
        let pedidos = [ids[2].as_str(), &falta, &ids[0], &ids[1], &ids[0]];
        let [a, b, c] = conteudos.map(|c| Some(c.to_vec()));
        assert_eq!(git_objetos(dir, &pedidos).unwrap(), [c, None, a.clone(), b, a]);
        assert_eq!(git_objetos(dir, &[]), Ok(Vec::new()));
        assert!(git_objetos(&dir.join("nao-existe"), &pedidos).is_err());
    }

    #[test]
    fn mesma_pasta_ignora_maiusculas_e_pasta_inexistente_nao_e() {
        let dir = &Tmp::new("orq-proc", "mesma").0;
        assert!(mesma_pasta(dir, Path::new(&dir.to_string_lossy().to_uppercase())));
        assert!(!mesma_pasta(dir, &dir.join("nao-existe")));
    }
}
