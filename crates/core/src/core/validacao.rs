//! A validação que o app roda no fim de cada lote que alterou arquivos: os comandos que o manifesto da raiz do projeto
//! sugere, detectados de novo a cada lote, sem nada guardado. Rodam em sequência na pasta do projeto, cada um com prazo,
//! e o primeiro que falha não impede os outros.
use crate::proc;
use std::path::Path;
use std::time::{Duration, Instant};

/// O prazo de cada comando. Estourado, a árvore do processo é encerrada.
pub const PRAZO: Duration = Duration::from_secs(10 * 60);
/// Quantas linhas do fim da saída de um comando que falhou vão no resultado; o resto fica no log.
const ULTIMAS: usize = 60;

/// Os comandos que o manifesto da raiz do projeto sugere. Stack desconhecida não sugere nada.
pub fn detectar(dir: &Path) -> Vec<String> {
    let tem = |nome: &str| dir.join(nome).is_file();
    let mut comandos: Vec<String> = Vec::new();
    if tem("Cargo.toml") {
        comandos.extend(["cargo build --workspace --all-targets".into(), "cargo test --workspace".into()]);
    }
    if tem("package.json") {
        let pm = [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lockb", "bun"), ("bun.lock", "bun")]
            .iter()
            .find(|(lock, _)| tem(lock))
            .map_or("npm", |(_, pm)| pm);
        let manifesto: serde_json::Value =
            std::fs::read_to_string(dir.join("package.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        for script in ["lint", "build", "test"] {
            let Some(texto) = manifesto["scripts"][script].as_str() else { continue };
            // O `test` que o `npm init` gera só falha.
            if texto.contains("no test specified") {
                continue;
            }
            comandos.push(if script == "test" { format!("{pm} test") } else { format!("{pm} run {script}") });
        }
    }
    if tem("go.mod") {
        comandos.extend(["go build ./...".into(), "go test ./...".into()]);
    }
    if ["pyproject.toml", "setup.py", "pytest.ini"].iter().any(|n| tem(n)) {
        comandos.push("python -m pytest".into());
    }
    let dotnet = std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let nome = e.file_name().to_string_lossy().to_lowercase();
        nome.ends_with(".sln") || nome.ends_with(".csproj")
    });
    if dotnet {
        comandos.extend(["dotnet build".into(), "dotnet test".into()]);
    }
    comandos
}

/// O comando rodado pelo shell do sistema, com a saída de erro junto da normal, na ordem em que saem.
fn shell(comando: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = proc::quiet("cmd");
        cmd.raw_arg(format!("/d /s /c \"({comando}) 2>&1\""));
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = proc::quiet("sh");
        cmd.arg("-c").arg(format!("({comando}) 2>&1"));
        cmd
    }
}

fn duracao(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 { format!("{s} s") } else { format!("{} min {} s", s / 60, s % 60) }
}

/// O nome do log de um comando: a posição e o comando com só letras, dígitos e hífen.
fn nome_do_log(n: usize, comando: &str) -> String {
    let slug: String = comando.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let slug: String = slug.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(40).collect();
    format!("{n}-{slug}.log")
}

/// Uma rodada da validação: a seção VALIDAÇÃO do resultado e se algum comando falhou.
#[derive(Debug, PartialEq)]
pub struct Rodada {
    pub secao: String,
    pub falhou: bool,
}

/// Roda os `comandos` em `projeto`. A saída de cada comando vai inteira para `logs` (a pasta é criada aqui); na seção, o
/// que passa é uma linha, e o que falha leva as últimas linhas e o caminho do log. Sem comandos não há seção.
pub fn rodar(projeto: &Path, comandos: &[String], logs: &Path, prazo: Duration) -> Rodada {
    if comandos.is_empty() {
        return Rodada { secao: String::new(), falhou: false };
    }
    let mut out = String::from("--- VALIDAÇÃO ---\n");
    let mut falhou = false;
    let pasta = std::fs::create_dir_all(logs);
    for (i, comando) in comandos.iter().enumerate() {
        let inicio = Instant::now();
        let mut cmd = shell(comando);
        cmd.current_dir(projeto);
        let saida = match proc::saida_com_prazo(cmd, b"", prazo) {
            Ok(saida) => saida,
            Err(proc::FalhaPrazo::Iniciar(e)) => {
                falhou = true;
                out += &format!("FALHOU {comando} (não iniciou: {e})\n");
                continue;
            }
            Err(proc::FalhaPrazo::Aguardar(e) | proc::FalhaPrazo::Ler(e)) => {
                falhou = true;
                out += &format!("FALHOU {comando} (não pôde ser acompanhado: {e})\n");
                continue;
            }
        };
        let tempo = duracao(inicio.elapsed());
        if saida.status.success() && !saida.estourou {
            out += &format!("ok {comando} ({tempo})\n");
            continue;
        }
        falhou = true;
        let texto = String::from_utf8_lossy(&saida.out).into_owned() + &String::from_utf8_lossy(&saida.err);
        let motivo = if saida.estourou {
            format!("prazo de {} estourado, encerrado pelo app", duracao(prazo))
        } else {
            format!("código {}, {tempo}", saida.status.code().map_or("desconhecido".into(), |c| c.to_string()))
        };
        let linhas: Vec<&str> = texto.trim_end().lines().collect();
        let fim = &linhas[linhas.len().saturating_sub(ULTIMAS)..];
        out += &format!("FALHOU {comando} ({motivo}); últimas {} linhas:\n", fim.len());
        for l in fim {
            out += l;
            out += "\n";
        }
        let log = logs.join(nome_do_log(i + 1, comando));
        match pasta.as_ref().map_err(|e| e.to_string()).and_then(|()| std::fs::write(&log, texto.as_bytes()).map_err(|e| e.to_string())) {
            Ok(()) => out += &format!("(saída completa em {})\n", log.display()),
            Err(e) => out += &format!("(a saída completa não pôde ser gravada em {}: {e})\n", log.display()),
        }
    }
    Rodada { secao: out, falhou }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Tmp};

    #[test]
    fn detecta_pelo_manifesto() {
        let t = Tmp::new("orq-validacao", "detecta");
        assert!(detectar(&t.0).is_empty(), "stack desconhecida");
        write(&t.0, "Cargo.toml", "[workspace]");
        write(&t.0, "package.json", r#"{"scripts":{"test":"vitest","lint":"eslint .","dev":"vite"}}"#);
        write(&t.0, "pnpm-lock.yaml", "");
        assert_eq!(
            detectar(&t.0),
            ["cargo build --workspace --all-targets", "cargo test --workspace", "pnpm run lint", "pnpm test"]
        );
        write(&t.0, "package.json", r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#);
        std::fs::remove_file(t.0.join("Cargo.toml")).unwrap();
        assert!(detectar(&t.0).is_empty(), "o test do npm init não conta");
    }

    #[test]
    fn sem_comandos_nao_ha_secao() {
        let t = Tmp::new("orq-validacao", "vazia");
        assert_eq!(rodar(&t.0, &[], &t.0.join("logs"), PRAZO), Rodada { secao: String::new(), falhou: false });
        assert!(!t.0.join("logs").exists());
    }

    /// Um comando que passa é uma linha; o que falha traz o código, as últimas 60 linhas e o log; o primeiro que falha
    /// não impede o seguinte.
    #[cfg(windows)]
    #[test]
    fn roda_em_sequencia_e_a_falha_traz_o_fim_e_o_log() {
        let t = Tmp::new("orq-validacao", "rodar");
        let comandos = ["echo ok".to_string(), "(for /l %i in (1,1,70) do @echo linha %i) & exit 3".to_string(), "echo depois".into()];
        let logs = t.0.join("logs");
        let rodada = rodar(&t.0, &comandos, &logs, PRAZO);
        assert!(rodada.falhou);
        let texto = rodada.secao;
        let linhas: Vec<&str> = texto.lines().collect();
        assert_eq!(linhas[0], "--- VALIDAÇÃO ---");
        assert!(linhas[1].starts_with("ok echo ok ("), "{texto}");
        assert!(linhas[2].starts_with("FALHOU (for /l") && linhas[2].contains("(código 3, ") && linhas[2].ends_with("últimas 60 linhas:"), "{texto}");
        assert_eq!(linhas[3], "linha 11");
        assert_eq!(linhas[62], "linha 70");
        let log = logs.join("2-for-l-i-in-1-1-70-do-echo-linha-i-exit-3.log");
        assert_eq!(linhas[63], format!("(saída completa em {})", log.display()));
        assert!(linhas[64].starts_with("ok echo depois ("), "o seguinte roda: {texto}");
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 70, "o log tem a saída inteira");
    }

    #[cfg(windows)]
    #[test]
    fn prazo_estourado_encerra_e_diz() {
        let t = Tmp::new("orq-validacao", "prazo");
        let rodada = rodar(&t.0, &["echo antes & ping -n 30 127.0.0.1 >nul".to_string()], &t.0.join("logs"), Duration::from_secs(2));
        let texto = rodada.secao;
        assert!(rodada.falhou);
        assert!(texto.contains("(prazo de 2 s estourado, encerrado pelo app); últimas 1 linhas:\nantes\n"), "{texto}");
    }

    #[test]
    fn comando_que_nao_existe_falha_sem_derrubar_a_secao() {
        let t = Tmp::new("orq-validacao", "inexistente");
        let rodada = rodar(&t.0, &["comando-que-nao-existe-orq".to_string()], &t.0.join("logs"), PRAZO);
        let texto = rodada.secao;
        assert!(rodada.falhou);
        assert!(texto.starts_with("--- VALIDAÇÃO ---\nFALHOU comando-que-nao-existe-orq (código "), "{texto}");
    }
}
