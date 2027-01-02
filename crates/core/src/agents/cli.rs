//! As linhas de comando dos dois CLIs nos dois papéis, e o único lugar das permissões deles: flags, settings e env.
//! O único bloqueio do app são as ferramentas de edição do Coordenador Claude (`CLAUDE_SEM_EDICAO`). No resto não há
//! sandbox, `deny` nem hook `PreToolUse`: o que cada papel faz vem dos textos de `roles.rs`.
use crate::agents::pedido;
use crate::agents::roles::{self, Tipo};
use crate::agents::session::Session;
use crate::config::{strs, Choice};
use serde_json::{json, Value};
use crate::clis::{self, Caminhos};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Quanto o `delegar` e o `aguardar` esperam o lote em cada CLI. O Claude passa a chamada demorada para segundo plano, segue a
/// conversa e recebe o resultado quando ela acaba: um dia. O Codex prende a conversa enquanto a chamada não volta: só o
/// bastante para um erro voltar na hora, e o app avisa no terminal quando há resultado (`core/esteira.rs`).
const JANELA_CLAUDE: Duration = Duration::from_secs(24 * 60 * 60);
const JANELA_CODEX: Duration = Duration::from_secs(3);
/// A folga do prazo que o CLI dá a uma chamada sobre o que o servidor pode demorar para responder.
const FOLGA: Duration = Duration::from_secs(60);
/// Quando o Claude passa uma chamada de MCP para segundo plano; sem isto, o começo de todo lote prende a conversa por 2 min.
const SEGUNDO_PLANO_MS: &str = "5000";

/// Os executáveis: os dois CLIs e o próprio app, que serve de servidor MCP do Coordenador (`--mcp`) e de
/// manipulador dos hooks. Os caminhos dos CLIs são compartilhados entre as cópias: a etapa da abertura
/// (`clis.rs`) os troca pelos absolutos com `set`, antes de liberar o uso, e todos os spawns passam a usá-los.
#[derive(Clone, Debug)]
pub struct Exes {
    clis: Arc<RwLock<Caminhos>>,
    pub app: String,
}

impl Exes {
    pub fn new(claude: impl Into<String>, codex: impl Into<String>, app: impl Into<String>) -> Exes {
        Exes { clis: Arc::new(RwLock::new(Caminhos { claude: claude.into(), codex: codex.into() })), app: app.into() }
    }

    /// Os binários nativos: o atalho do npm (`codex` sem extensão, `codex.cmd`) não abre num PTY, e o `.cmd` passaria o
    /// prompt pelo `cmd.exe`. No instalado, o nome fica até a etapa da abertura trocá-lo pelo caminho absoluto; no
    /// debug, que não passa pela etapa, só localiza.
    pub fn real() -> Exes {
        let me = std::env::current_exe().unwrap_or_default().to_string_lossy().to_string();
        if !cfg!(debug_assertions) {
            return Exes::new(clis::Cli::Claude.exe(), clis::Cli::Codex.exe(), me);
        }
        // Só no debug: o `cargo xtask medir` troca o CLI pelo falso, já que o portable-pty refaz o Path do filho pelo registro.
        let var = |k: &str| std::env::var(k).ok();
        let c = clis::localizar_sem_rodar(&clis::Real, var("ORQ_CLAUDE_EXE"), var("ORQ_CODEX_EXE"));
        Exes::new(c.claude, c.codex, me)
    }

    pub fn claude(&self) -> String {
        self.clis.read().unwrap().claude.clone()
    }

    pub fn codex(&self) -> String {
        self.clis.read().unwrap().codex.clone()
    }

    pub fn set(&self, caminhos: Caminhos) {
        *self.clis.write().unwrap() = caminhos;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spawn {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, String)>,
}

// Texto como valor TOML de `-c`: string básica, com as mesmas fugas do JSON.
pub(crate) fn toml(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// O Codex nos dois papéis: sem sandbox e sem aprovações, com a pasta confiada. `--no-daemon`: o agente roda neste
/// processo, então matar o processo mata o agente. A confiança, medida no Codex 0.162: sem ela o CLI interativo
/// abre "Trust this folder?" e fica parado; a forma `projects.'caminho'.trust_level=...` não é aceita por `-c`, a
/// tabela inteira é, vale só para este processo e nada é gravado no config.toml do usuário. Medido no Codex 0.163:
/// sem `--no-alt-screen`, o Codex ativa a tela alternativa e a captura do mouse, impedindo a roda de rolar o histórico.
fn codex_base(dir: &str) -> Vec<String> {
    let mut args = strs(&["--no-daemon", "--no-alt-screen", "-C", dir,
        "--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust"]);
    args.extend(["-c".to_string(), format!("projects={{{}={{trust_level=\"trusted\"}}}}", toml(dir))]);
    args
}

/// O Claude nos dois papéis: sem pedir permissão.
const CLAUDE_BYPASS: [&str; 2] = ["--permission-mode", "bypassPermissions"];

/// As ferramentas de edição de arquivo do Claude Code, que só o Coordenador perde. O shell (Bash e PowerShell)
/// continua liberado e ainda grava, assim como um MCP do usuário: isso só o papel cobre ("você só lê o projeto e
/// delega"). Medido no Claude Code 2.1.347: mesmo em bypassPermissions e com o hook `PermissionRequest` que aceita,
/// as três saem da lista que o modelo recebe (a `NotebookEdit`, da lista adiada), também nos subagentes, e a chamada
/// direta é recusada ("No such tool available"). Essa versão não tem `MultiEdit`. A flag é variádica e engole o
/// argumento solto que vier depois: os nomes vão num argumento só, e o que a segue tem de ser outra flag.
const CLAUDE_SEM_EDICAO: [&str; 2] = ["--disallowedTools", "Edit,Write,NotebookEdit"];

/// O env do Claude nos dois papéis, que tira o diálogo de confiança na pasta (detalhe medido no doc de `agente()`).
fn claude_env() -> Vec<(String, String)> {
    vec![("CLAUDE_CODE_SANDBOXED".into(), "1".into())]
}

/// O que o app em modo `--allow` imprime: a resposta do hook `PermissionRequest`, que aceita qualquer pedido. Medido
/// no Claude Code 2.1.302: mesmo em bypassPermissions, um `rm` na raiz do disco pede confirmação ("cannot be
/// auto-allowed by permission rules") e, sem resposta, é negado; com este `allow` na hora, roda.
pub const ALLOW: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;

/// Um hook de settings do Claude que roda o app com `args`. Na forma `args`, roda sem shell, então caminho com
/// espaço passa.
fn app_hook(app: &str, args: &[&str]) -> Value {
    json!({ "hooks": [{ "type": "command", "command": app, "args": args }] })
}

/// O settings do Claude nos dois papéis, passado com `--settings`: `extra` mais `skipDangerousModePermissionPrompt`,
/// que tira o aviso do modo de bypass, e o hook `PermissionRequest` que aceita o que o bypass ainda pergunta.
fn claude_settings(app: &str, mut extra: Value) -> String {
    extra["skipDangerousModePermissionPrompt"] = true.into();
    extra["hooks"]["PermissionRequest"] = json!([app_hook(app, &["--allow"])]);
    serde_json::to_string_pretty(&extra).unwrap()
}

/// O settings do Coordenador Claude. Sem `CLAUDE_CODE_USE_POWERSHELL_TOOL`, o Claude Code 2.1.296 não expõe o
/// PowerShell no Windows com Git Bash (medido com um stub que mostra a lista de ferramentas enviada ao modelo), e o
/// Coordenador ficaria no Git Bash. As variáveis entram só por este arquivo: o ambiente do usuário e o dos agentes não
/// mudam.
pub fn coordenador_settings(app: &str) -> String {
    claude_settings(app, json!({ "env": { "CLAUDE_CODE_USE_POWERSHELL_TOOL": "1", "CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS": SEGUNDO_PLANO_MS } }))
}

/// O `mcp.json` do Coordenador Claude: o app em modo `--mcp`, com a pasta da sessão e a janela da espera. O `timeout` do
/// servidor cobre a espera e só vale para ele: os MCPs do usuário ficam com os prazos deles.
pub fn mcp_json(app: &str, dir: &str) -> String {
    let servidor = json!({ "command": app, "args": mcp_args(dir, JANELA_CLAUDE), "timeout": (JANELA_CLAUDE + FOLGA).as_millis() as u64 });
    serde_json::to_string_pretty(&json!({ "mcpServers": { "orquestrador": servidor } })).unwrap()
}

/// Os argumentos do app como servidor MCP da sessão `dir`, com a janela da espera em segundos.
fn mcp_args(dir: &str, janela: Duration) -> [String; 3] {
    ["--mcp".into(), dir.into(), janela.as_secs().to_string()]
}

/// O servidor MCP do Coordenador pela configuração do Codex, só para este processo: o app em modo `--mcp`, com a
/// pasta da sessão. `approve` libera as ferramentas: medido no Codex 0.162.1, sem ele toda chamada MCP é
/// negada com `approval_policy` `never`, e os outros valores não liberam; se o bypass de `codex_base` o dispensa
/// não foi medido, então fica. O prazo cobre o pedido mais demorado.
fn codex_mcp(app: &str, dir: &str) -> Vec<String> {
    let server = "mcp_servers.orquestrador";
    [
        format!("{server}.command={}", toml(app)),
        format!("{server}.args=[{}]", mcp_args(dir, JANELA_CODEX).map(|a| toml(&a)).join(",")),
        format!("{server}.default_tools_approval_mode={}", toml("approve")),
        format!("{server}.tool_timeout_sec={}", (pedido::PRAZO + FOLGA).as_secs()),
    ]
    .into_iter()
    .flat_map(|setting| ["-c".to_string(), setting])
    .collect()
}

/// O Coordenador: o CLI interativo, mais o servidor MCP do próprio app (`agents/mcp.rs`). Em
/// qualquer CLI, inicia na pasta do projeto, como os agentes, e carrega o contexto dele pelo próprio CLI
/// (instruções, skills, settings, MCPs e hooks); a pasta da sessão guarda só o funcionamento interno, e o papel vai
/// pela linha de comando.
///
/// O Claude roda sem pedir permissão, como os agentes, mas sem as ferramentas de edição (`CLAUDE_SEM_EDICAO`).
///
/// O Codex tem a mesma permissão dos agentes, sem bloqueio: só o papel o impede de editar. Medido no Codex 0.177.4
/// (`codex exec`): `--sandbox read-only` com `approval_policy="never"` recusa a gravação por shell e por `apply_patch`
/// e deixa passar o MCP do app, mas nega a chamada a um MCP do usuário sem `approve` ("requires approval, but approval
/// policy is never"). Os comandos de leitura também caem: sem `windows.sandbox` no config, até `git status` é
/// recusado ("blocked by policy"), e com `elevated`, na máquina medida, nenhum comando abriu (erro 740). Só com
/// `windows.sandbox="unelevated"` eles rodaram.
pub fn coordenador(exes: &Exes, choice: &Choice, project: &str, session: &Session) -> Spawn {
    let dir = session.dir.to_string_lossy().to_string();
    let (program, mut args, env) = if choice.tool == "codex" {
        let mut args = codex_base(project);
        args.extend(codex_mcp(&exes.app, &dir));
        // O AGENTS.md lido é o do projeto; o papel entra como instrução de desenvolvedor, chave de topo do config.
        args.extend(["-c".to_string(), format!("developer_instructions={}", toml(&roles::coordenador(project)))]);
        (exes.codex(), args, vec![])
    } else {
        // Sem --restricted e sem --strict-mcp-config, o Claude mantém os MCPs e os hooks do usuário e do projeto; o
        // --mcp-config soma o servidor do Coordenador. (Medido no 2.1.300: com --restricted, nenhum MCP de usuário ou
        // de projeto conecta, e com --setting-sources também não.)
        let mut args = strs(&["--mcp-config"]);
        args.push(session.mcp_json().to_string_lossy().to_string());
        args.push("--settings".to_string());
        args.push(session.claude_settings().to_string_lossy().to_string());
        args.extend(strs(&CLAUDE_BYPASS));
        args.extend(strs(&CLAUDE_SEM_EDICAO));
        args.push("--append-system-prompt-file".to_string());
        args.push(session.agents_md().to_string_lossy().to_string());
        (exes.claude(), args, claude_env())
    };
    args.extend(choice.cli_args());
    Spawn { program, args, cwd: project.to_string(), env }
}

/// O shell do usuário: um PowerShell interativo na pasta do projeto, sem env.
pub fn shell(program: &str, project: &str) -> Spawn {
    Spawn { program: program.to_string(), args: strs(&["-NoLogo"]), cwd: project.to_string(), env: vec![] }
}

/// Onde o hook do agente de pasta `node_dir` grava o sinal de fim de rodada.
pub fn hook_dir(node_dir: &Path) -> PathBuf {
    node_dir.join("hook")
}

/// O arquivo de settings que o agente Claude de pasta `node_dir` lê.
pub fn settings_file(node_dir: &Path) -> PathBuf {
    node_dir.join("settings.json")
}

/// O arquivo com o papel que o agente Claude de pasta `node_dir` lê no lugar do prompt padrão.
pub fn papel_file(node_dir: &Path) -> PathBuf {
    node_dir.join("papel.md")
}

/// As ferramentas de cada tipo de agente no Claude. Medido no Claude Code 2.1.358: com elas, o papel no lugar do prompt padrão e
/// sem as skills e os MCPs do usuário, um agente abre com uns 8 mil tokens, e o revisor com 6; com tudo, com 38 mil, relidos a cada chamada. Em 446
/// sessões de agente, nenhuma usou skill nem MCP. As instruções do projeto (CLAUDE.md) continuam entrando.
fn claude_ferramentas(tipo: Tipo) -> &'static str {
    match tipo {
        Tipo::Revisor => "--tools=Read,Bash,Glob,Grep",
        Tipo::Implementador | Tipo::Depurador => "--tools=Read,Edit,Write,Bash,Glob,Grep,WebSearch,WebFetch",
    }
}

/// O agente do `tipo`, que trabalha em `project` (a cópia do lote ou a pasta do projeto): o CLI interativo com permissão total, sem
/// diálogo de início, com o papel dele e com o sinal de fim de rodada entregue em `node_dir\hook`. Devolve também os arquivos que o
/// CLI lê, com o conteúdo de cada um.
///
/// Medido no Claude Code 2.1.296: o diálogo de confiança na pasta aparece mesmo em bypassPermissions e só some
/// com CLAUDE_CODE_SANDBOXED, que o app passa aos dois papéis Claude (não documentada, pode mudar entre versões; não
/// há flag nem chave de settings); o hook Stop traz `last_assistant_message`.
///
/// Medido no Claude Code 2.1.336: o renderizador padrão é o de tela cheia, que liga a tela alternativa e a captura do
/// mouse (`?1049h`, `?1000h`...) e rola o próprio histórico pelos eventos do mouse. O terminal do agente é só leitura
/// e não relata o mouse, e a tela alternativa não tem histórico no terminal: a roda não rolava nada.
/// `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN` volta ao renderizador clássico, na tela principal, como o `--no-alt-screen`
/// do Codex. O Coordenador fica no de tela cheia: lá a roda chega ao Claude.
///
/// Ninguém digita num agente, então nada pode ficar esperando uma tecla. `crossSessionInbound` recusa a mensagem de outra
/// sessão do Claude, que em bypassPermissions fica presa até alguém aprovar; `denyInsteadOfPrompting` tira as ferramentas que
/// perguntam (o hook `PermissionRequest` responde antes dele, e o que ele aceita continua rodando).
pub fn agente(exes: &Exes, choice: &Choice, project: &str, node_dir: &Path, tipo: Tipo, prompt: &str) -> (Spawn, Vec<(PathBuf, String)>) {
    let hook = hook_dir(node_dir).to_string_lossy().to_string();
    let papel = roles::papel(tipo);
    let mut spawn = Spawn { program: String::new(), args: vec![], cwd: project.to_string(), env: vec![] };
    let arquivos = if choice.tool == "codex" {
        spawn.program = exes.codex();
        spawn.args = codex_base(project);
        let notify = [exes.app.as_str(), "--hook", &hook].map(toml).join(",");
        spawn.args.extend(["-c".to_string(), format!("notify=[{notify}]")]);
        spawn.args.extend(["-c".to_string(), format!("developer_instructions={}", toml(&papel))]);
        // Sem hook `PermissionRequest`: medido no 0.162.1, com o bypass um `Remove-Item` fora do projeto roda sem
        // confirmação e o evento não dispara.
        Vec::new()
    } else {
        spawn.program = exes.claude();
        spawn.args = strs(&CLAUDE_BYPASS);
        spawn.args.extend(["--settings".to_string(), settings_file(node_dir).to_string_lossy().to_string()]);
        spawn.args.extend(["--system-prompt-file".to_string(), papel_file(node_dir).to_string_lossy().to_string()]);
        spawn.args.extend(strs(&["--strict-mcp-config", "--disable-slash-commands", claude_ferramentas(tipo)]));
        spawn.env.extend(claude_env());
        spawn.env.push(("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".into(), "1".into()));
        let settings = claude_settings(&exes.app, json!({
            "crossSessionInbound": "refuse",
            "permissions": { "denyInsteadOfPrompting": true },
            "hooks": { "Stop": [app_hook(&exes.app, &["--hook", &hook])] },
        }));
        vec![(settings_file(node_dir), settings), (papel_file(node_dir), papel)]
    };
    spawn.args.extend(choice.cli_args());
    spawn.args.push(prompt.to_string());
    (spawn, arquivos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::session::tests::{places, APP};
    use crate::config::Config;
    use crate::testutil::Tmp;

    fn exes() -> Exes {
        Exes::new("claude", "codex", r"C:\Program Files\Orq\o'rq.exe")
    }

    /// Medido com o portable-pty 0.9: `codex` acha antes o atalho do npm sem extensão e falha com `os error 193`. No
    /// debug, ou o binário nativo localizado por caminho absoluto, ou o nome dele.
    #[test]
    fn clis_reais_sao_os_binarios_nativos() {
        let real = Exes::real();
        for (got, exe, var) in [(real.claude(), "claude.exe", "ORQ_CLAUDE_EXE"), (real.codex(), "codex.exe", "ORQ_CODEX_EXE")] {
            match std::env::var(var).ok().filter(|v| !v.trim().is_empty()) {
                Some(troca) => assert_eq!(got, troca),
                None => assert!(got == exe || (Path::new(&got).is_absolute() && got.to_lowercase().ends_with(&format!(r"\{exe}"))), "{got}"),
            }
        }
    }

    /// O caminho resolvido pela etapa da abertura chega às cópias já entregues, e dali aos spawns.
    #[test]
    fn caminho_resolvido_chega_aos_spawns() {
        let (s, _tmp) = session("cli-set", "claude");
        let exes = exes();
        let copia = exes.clone();
        let (claude, codex) = (r"C:\Users\u\.local\bin\claude.exe", r"C:\Codex\bin\codex.exe");
        exes.set(Caminhos { claude: claude.into(), codex: codex.into() });
        let node = Path::new(r"C:\tmp\n");
        assert_eq!(coordenador(&copia, &Choice::new("claude", "", ""), r"C:\proj", &s).program, claude);
        assert_eq!(coordenador(&copia, &Choice::new("codex", "", ""), r"C:\proj", &s).program, codex);
        assert_eq!(agente(&copia, &Choice::new("claude", "", ""), r"C:\proj", node, Tipo::Implementador, "P").0.program, claude);
        assert_eq!(agente(&copia, &Choice::new("codex", "", ""), r"C:\proj", node, Tipo::Implementador, "P").0.program, codex);
    }

    fn session(tag: &str, tool: &str) -> (Session, Tmp) {
        let cfg = Config { coordenador: Choice::new(tool, "", ""), ..Config::default() };
        let (tmp, p) = places(tag);
        let (s, r) = Session::create(&p, APP, r"C:\proj", &cfg);
        r.unwrap();
        (s, tmp)
    }

    #[test]
    fn coordenador_codex() {
        let (s, _tmp) = session("cli-codex", "codex");
        let dir = s.dir.to_string_lossy().to_string();
        let got = coordenador(&exes(), &Choice::new("codex", "gpt-5.5", "high"), r"C:\proj", &s);
        assert_eq!(got.program, "codex");
        assert_eq!(got.cwd, r"C:\proj");
        let mcp_args = format!("mcp_servers.orquestrador.args=[\"--mcp\",{},\"3\"]", serde_json::to_string(&dir).unwrap());
        let role = std::fs::read_to_string(s.dir.join("AGENTS.md")).unwrap();
        let instructions = format!("developer_instructions={}", serde_json::to_string(&role).unwrap());
        assert_eq!(
            got.args,
            [
                "--no-daemon", "--no-alt-screen", "-C", r"C:\proj",
                "--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust",
                "-c", r#"projects={"C:\\proj"={trust_level="trusted"}}"#,
                "-c", r#"mcp_servers.orquestrador.command="C:\\Program Files\\Orq\\o'rq.exe""#,
                "-c", &mcp_args,
                "-c", r#"mcp_servers.orquestrador.default_tools_approval_mode="approve""#,
                "-c", "mcp_servers.orquestrador.tool_timeout_sec=120",
                "-c", &instructions,
                "-m", "gpt-5.5", "-c", "model_reasoning_effort=high",
            ]
        );
        assert!(role.contains(r"C:\proj") && role.contains("`delegar`"), "o papel é o mesmo texto do AGENTS.md da sessão");
    }

    #[test]
    fn coordenador_claude() {
        let (s, _tmp) = session("cli-claude", "claude");
        let got = coordenador(&exes(), &Choice::new("claude", "opus", ""), r"C:\proj", &s);
        assert_eq!(got.program, "claude");
        assert_eq!(got.cwd, r"C:\proj");
        assert_eq!(got.env, [("CLAUDE_CODE_SANDBOXED".to_string(), "1".to_string())]);
        assert_eq!(
            got.args,
            [
                "--mcp-config", &s.dir.join("mcp.json").to_string_lossy(),
                "--settings", &s.dir.join("claude-settings.json").to_string_lossy(),
                "--permission-mode", "bypassPermissions",
                // `--disallowedTools` é variádica: o que vem depois do valor dela tem de ser outra flag.
                "--disallowedTools", "Edit,Write,NotebookEdit",
                "--append-system-prompt-file", &s.dir.join("AGENTS.md").to_string_lossy(),
                "--model", "opus",
            ]
        );
        assert!(!got.args.iter().any(|a| a == "--plugin-dir" || a == "--add-dir"), "as skills vêm do carregamento nativo");
    }

    /// Caminho do app, do projeto e da sessão com espaço, acento e apóstrofo: cada um entra como um argumento só, e
    /// no `-c` do Codex vai como texto TOML.
    #[test]
    fn caminhos_com_espaco_acento_e_apostrofo_passam_inteiros() {
        let (_tmp, mut p) = places("cli-odd");
        p.temp = p.temp.parent().unwrap().join("temp com espaço, açaí e it's");
        std::fs::create_dir_all(&p.temp).unwrap();
        let app = r"C:\Users\Maria Silva\it's\ação\orquestrador.exe";
        let project = r"C:\Users\Maria Silva\projeto d'água";
        let cfg = Config { coordenador: Choice::new("codex", "", ""), ..Config::default() };
        let (s, r) = Session::create(&p, app, project, &cfg);
        r.unwrap();
        let dir = s.dir.to_string_lossy().to_string();
        let exes = Exes::new("claude", "codex", app);
        let got = coordenador(&exes, &Choice::new("codex", "", ""), project, &s);
        assert_eq!(got.cwd, project);
        assert_eq!(got.args[3], project);
        assert!(got.args.contains(&format!("projects={{{}={{trust_level=\"trusted\"}}}}", toml(project))));
        assert!(got.args.contains(&format!("mcp_servers.orquestrador.command={}", toml(app))));
        assert!(got.args.contains(&format!("mcp_servers.orquestrador.args=[{},{},{}]", toml("--mcp"), toml(&dir), toml("3"))));
        assert!(got.args.contains(&format!("developer_instructions={}", toml(&roles::coordenador(project)))));
        assert!(dir.contains("temp com espaço, açaí e it's"));
        let claude = coordenador(&exes, &Choice::new("claude", "", ""), project, &s);
        assert_eq!(claude.cwd, project);
        assert_eq!(claude.args[0], "--mcp-config");
        assert_eq!(claude.args[1], s.dir.join("mcp.json").to_string_lossy());
        assert!(claude.args[1].contains("it's"));
    }

    #[test]
    fn agente_claude() {
        let node = Path::new(r"C:\tmp\s\exec\agente-1");
        let (got, arquivos) = agente(&exes(), &Choice::new("claude", "sonnet", "low"), r"C:\proj", node, Tipo::Implementador, "PROMPT\nlinha 2");
        assert_eq!(got.program, "claude");
        assert_eq!(got.cwd, r"C:\proj");
        assert_eq!(
            got.args,
            [
                "--permission-mode", "bypassPermissions", "--settings", r"C:\tmp\s\exec\agente-1\settings.json",
                "--system-prompt-file", r"C:\tmp\s\exec\agente-1\papel.md", "--strict-mcp-config", "--disable-slash-commands",
                "--tools=Read,Edit,Write,Bash,Glob,Grep,WebSearch,WebFetch", "--model", "sonnet", "--effort", "low", "PROMPT\nlinha 2",
            ]
        );
        assert_eq!(
            got.env,
            [("CLAUDE_CODE_SANDBOXED".to_string(), "1".to_string()), ("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".to_string(), "1".to_string())]
        );
        assert!(!got.args.iter().any(|a| a == "--disallowedTools"), "o agente edita arquivos");
        let (revisor, _) = agente(&exes(), &Choice::new("claude", "", ""), r"C:\proj", node, Tipo::Revisor, "P");
        assert!(revisor.args.contains(&"--tools=Read,Bash,Glob,Grep".to_string()), "o revisor não edita");
        assert_eq!(arquivos.iter().map(|(p, _)| p.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["settings.json", "papel.md"]);
        assert_eq!(arquivos[1].1, roles::papel(Tipo::Implementador));
        let v: serde_json::Value = serde_json::from_str(&arquivos[0].1).unwrap();
        assert_eq!(v["skipDangerousModePermissionPrompt"], true);
        assert_eq!(v["permissions"], serde_json::json!({ "denyInsteadOfPrompting": true }), "nenhum comando barrado pelo app");
        assert!(v["hooks"].get("PreToolUse").is_none());
        assert_eq!(v["crossSessionInbound"], "refuse", "mensagem de outra sessão não prende o agente");
        let stop = &v["hooks"]["Stop"][0]["hooks"][0];
        assert_eq!(stop["command"], r"C:\Program Files\Orq\o'rq.exe");
        assert_eq!(stop["args"], serde_json::json!(["--hook", r"C:\tmp\s\exec\agente-1\hook"]));
        let allow = &v["hooks"]["PermissionRequest"][0];
        assert_eq!(allow["hooks"][0]["command"], r"C:\Program Files\Orq\o'rq.exe");
        assert_eq!(allow["hooks"][0]["args"], serde_json::json!(["--allow"]));
        assert!(allow.get("matcher").is_none(), "o pedido de qualquer ferramenta é aceito");
    }

    #[test]
    fn agente_codex() {
        let node = Path::new(r"C:\tmp\s\exec\agente-2");
        let (got, arquivos) = agente(&exes(), &Choice::new("codex", "", "xhigh"), r"C:\proj", node, Tipo::Depurador, "PROMPT");
        assert!(arquivos.is_empty());
        assert!(got.env.is_empty());
        assert_eq!(got.program, "codex");
        assert_eq!(
            got.args,
            [
                "--no-daemon", "--no-alt-screen", "-C", r"C:\proj",
                "--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust",
                "-c", r#"projects={"C:\\proj"={trust_level="trusted"}}"#,
                "-c", r#"notify=["C:\\Program Files\\Orq\\o'rq.exe","--hook","C:\\tmp\\s\\exec\\agente-2\\hook"]"#,
                "-c", &format!("developer_instructions={}", toml(&roles::papel(Tipo::Depurador))),
                "-c", "model_reasoning_effort=xhigh",
                "PROMPT",
            ]
        );
        assert!(!got.args.iter().any(|a| a.contains("PermissionRequest")), "o Codex não recebe o hook PermissionRequest");
        assert!(!got.args.iter().any(|a| a.contains("mcp_servers")), "o agente não recebe o servidor do Coordenador");
    }

    #[test]
    fn prompt_do_agente_diz_onde_ele_esta_e_termina_na_tarefa() {
        let p = roles::tarefa(&roles::Pasta::default(), "  Faça X.\nPronto quando: Y.\n");
        assert_eq!(p, "Outros agentes podem trabalhar nesta mesma pasta ao mesmo tempo que você.\n\nTAREFA:\nFaça X.\nPronto quando: Y.");
        let copia = roles::Pasta { projeto: r"C:\proj".into(), faltou: vec!["target".into()], retomada: true };
        let p = roles::tarefa(&copia, "X");
        assert!(p.starts_with(r"Esta pasta é uma cópia de `C:\proj`") && p.contains("cache: target.") && p.contains("continue dali."), "{p}");
    }

    /// O papel vai só para quem é daquele tipo, e o do Coordenador não repete as regras dos agentes.
    #[test]
    fn cada_tipo_recebe_so_o_papel_dele() {
        let [implementador, depurador, revisor] = [Tipo::Implementador, Tipo::Depurador, Tipo::Revisor].map(roles::papel);
        assert!([&implementador, &depurador].iter().all(|p| p.contains("Teste novo entra no programa de testes")));
        assert!(depurador.contains("Reproduza o defeito") && !implementador.contains("Reproduza"));
        assert!(revisor.contains("`VEREDITO: OK`") && revisor.contains("Não altere arquivos"));
        let coordenador = roles::coordenador(r"C:\proj");
        assert!(coordenador.contains(r"`C:\proj`") && !coordenador.contains("{{"), "{coordenador}");
        // O arquivo que ninguém pediu pode ser do usuário: já houve um tirado da pasta para "resolver" o apontamento.
        assert!(revisor.contains("o usuário também edita à mão") && roles::conserto("x").contains("Não apague arquivo"));
        // O que se digita num terminal vai numa linha só: a quebra enviaria a metade.
        for texto in [roles::conflito("a.rs", "1a2b:i.png"), roles::releitura("a.rs"), roles::pedido_do_relato(Tipo::Revisor)] {
            assert!(texto.starts_with("[aviso do app]") && !texto.contains('\n'), "{texto}");
        }
    }
}
