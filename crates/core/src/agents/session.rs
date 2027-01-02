//! A pasta temporária de uma sessão do Coordenador (`strategist-<guid>`): o `mcp.json` que aponta o servidor MCP
//! de delegação e o settings do Claude, a limpeza e a recuperação das sobras de sessões mortas, inclusive das
//! regras do Codex que versões antigas deixavam em CODEX_HOME.
use crate::agents::cli::{self, toml};
use crate::agents::{delegate, pedido, roles};
use crate::config::Config;
use crate::platform::start_time;
use crate::proc::{owner_state, Owner};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A justificativa da regra do comando de delegação da forma antiga (`orq-<id>.ps1`, até a v0.1.9). Só
/// `recover_orphans` a usa, para limpar a sessão de quem atualizou com um Codex aberto. O texto é o que aquela versão gravou.
const JUSTIFICATION: &str = "Delegacao autorizada ao executor";

/// Onde a sessão vive e o que ela consulta fora de si. Os testes trocam tudo por pastas próprias.
#[derive(Clone, Debug)]
pub struct Places {
    pub temp: PathBuf,
    /// Onde versões antigas punham a regra do Codex da sessão. A sessão não escreve mais nada aqui; só
    /// `recover_orphans` olha, para tirar o que sobrou.
    pub codex_rules: PathBuf,
    /// Onde ficam a esteira guardada e as cópias dos lotes de cada projeto (`core/esteira.rs`). Fora da sessão: elas
    /// sobrevivem a ela.
    pub copias: PathBuf,
}

impl Places {
    pub fn real() -> Places {
        let home = crate::platform::pasta_pessoal();
        let codex_home = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
        Places {
            temp: std::env::temp_dir(),
            copias: crate::platform::pasta_local_do_usuario().unwrap_or_else(std::env::temp_dir).join("orquestrador").join("copias"),
            codex_rules: codex_home.unwrap_or_else(|| home.join(".codex")).join("rules"),
        }
    }
}

pub struct Session {
    pub dir: PathBuf,
}

/// Uma regra `prefix_rule` do Codex para um único token, como a forma antiga a escrevia. Só `is_legacy_rule` a
/// usa, para reconhecer o órfão pelo texto exato.
fn rule(token: &str, justification: &str) -> String {
    format!("prefix_rule(pattern=[{}], decision=\"allow\", justification=\"{justification}\")\n", toml(token))
}

/// O nome do comando de delegação da forma antiga: `orq-<id>.ps1`, com o id que dá nome à pasta `strategist-<id>`.
fn command_for(name: &str) -> String {
    format!("orq-{}.ps1", name.strip_prefix("strategist-").unwrap_or(name))
}

/// A primeira linha que versões antigas punham na regra do Codex de uma sessão: é por ela que `recover_orphans`
/// reconhece o órfão.
fn marker(name: &str) -> String {
    format!("# orquestrador {name}")
}

impl Session {
    /// O `--mcp-config` do Coordenador Claude.
    pub fn mcp_json(&self) -> PathBuf {
        self.dir.join("mcp.json")
    }

    /// O `--settings` do Coordenador Claude.
    pub fn claude_settings(&self) -> PathBuf {
        self.dir.join("claude-settings.json")
    }

    /// O papel do Coordenador.
    pub fn agents_md(&self) -> PathBuf {
        self.dir.join("AGENTS.md")
    }

    /// A pasta com uma subpasta por agente.
    pub fn exec(&self) -> PathBuf {
        self.dir.join("exec")
    }

    /// Cria a pasta e tudo o que a sessão usa. `app` é o caminho do próprio app, que a sessão põe como servidor
    /// MCP do Coordenador. O que falhar no meio é desfeito por quem chamou, com `remove_dir`: por isso `dir` é
    /// devolvido mesmo no erro.
    pub fn create(places: &Places, app: &str, project: &str, cfg: &Config) -> (Session, Result<(), String>) {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let name = format!("strategist-{nanos:032x}");
        let session = Session { dir: places.temp.join(&name) };
        let result = session
            .fill(&name, app, project, cfg)
            .map_err(|e| format!("Não foi possível criar a sessão em {}: {e}", session.dir.display()));
        (session, result)
    }

    fn fill(&self, name: &str, app: &str, project: &str, cfg: &Config) -> std::io::Result<()> {
        let d = &self.dir;
        std::fs::create_dir(d)?;
        for sub in [delegate::pasta_requests(d), delegate::pasta_results(d), self.exec(), pedido::pasta(d)] {
            std::fs::create_dir(sub)?;
        }
        let pid = std::process::id();
        std::fs::write(d.join("owner"), format!("{pid} {} {name}", start_time(pid).unwrap_or(0)))?;
        std::fs::write(self.agents_md(), roles::coordenador(project))?;
        // O Codex não leva nada além disso: o servidor dele vai na linha de comando, em `cli.rs`, e sem sandbox não
        // há regra de comando a escrever (a regra é global em CODEX_HOME e liberaria o mesmo a qualquer codex).
        if cfg.coordenador.tool != "codex" {
            std::fs::write(self.mcp_json(), cli::mcp_json(app, &d.to_string_lossy()))?;
            std::fs::write(self.claude_settings(), cli::coordenador_settings(app))?;
        }
        Ok(())
    }
}

/// Apaga uma pasta de sessão. Nunca falha: o que não saiu fica e é dito no texto devolvido. Link e junção são desfeitos sem tocar o alvo, inclusive quando a própria pasta
/// é um. Tenta de novo por um instante, porque um processo recém-morto ainda pode segurar um arquivo.
pub fn remove_dir(dir: &Path) -> Option<String> {
    let mut last = None;
    for tentativa in 0..10 {
        if tentativa > 0 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => last = Some(e),
        }
    }
    Some(format!("Aviso: a pasta de sessão {} não foi removida por inteiro e ficou no lugar: {}", dir.display(), last.unwrap()))
}

fn is_session_name(name: &str) -> bool {
    name.strip_prefix("strategist-").is_some_and(|id| id.len() == 32 && id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')))
}

/// O que a pasta declara em `owner`.
#[derive(Debug, PartialEq)]
pub enum Declared {
    /// A pasta ou o `owner` dela não existe: a sessão sumiu.
    Missing,
    /// O `owner` existe mas não pôde ser lido agora (arquivo preso, erro de E/S, conteúdo fora do formato): isso não
    /// prova nada sobre a sessão.
    Unreadable,
    /// O dono: pid, hora de início e o nome da sessão.
    Owner(u32, u64, String),
}

/// O dono que a pasta declara em `owner`. Só `NotFound` é a sessão sumida; outro erro de leitura é `Unreadable`.
pub fn owner_of(dir: &Path) -> Declared {
    let owner = match std::fs::read_to_string(dir.join("owner")) {
        Ok(owner) => owner,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Declared::Missing,
        Err(_) => return Declared::Unreadable,
    };
    let parts: Vec<&str> = owner.trim().split(' ').collect();
    let [pid, started, session] = parts[..] else { return Declared::Unreadable };
    match (pid.parse(), started.parse()) {
        (Ok(pid), Ok(started)) => Declared::Owner(pid, started, session.to_string()),
        _ => Declared::Unreadable,
    }
}

/// A sessão desta pasta acabou: a pasta (ou o `owner` dela) sumiu, ou o dono está comprovadamente morto. O que não
/// pôde ser lido agora (o `owner` ilegível, uma consulta ao processo que falhou) não encerra a sessão, como em
/// `recover_orphans`: a espera de um lote consulta o dono quatro vezes por segundo, e uma falha passageira não pode virar "a
/// sessão terminou" com o app vivo.
pub fn owner_gone(dir: &Path) -> bool {
    match owner_of(dir) {
        Declared::Missing => true,
        Declared::Unreadable => false,
        Declared::Owner(pid, started, _) => owner_state(pid, started) == Owner::Dead,
    }
}

/// A pasta se declara aquela sessão e o dono está comprovadamente morto.
fn owner_dead(dir: &Path, name: &str) -> bool {
    matches!(owner_of(dir), Declared::Owner(pid, started, session) if session == name && owner_state(pid, started) == Owner::Dead)
}

/// A primeira linha é o marcador que versões antigas deste app escreviam para a pasta `dir`, exato: outro nome ou
/// espaço a mais não é nosso.
///
/// Sai a partir de 2027-02-01, junto com `is_legacy_rule`: a sessão não escreve mais regra do Codex, e isto só
/// existe para limpar os órfãos que versões antigas deixaram. Depois do marcador eles liberam o git (e programas de
/// skill), fora do sandbox, para qualquer codex.
fn is_marker(line: &str, dir: &Path) -> bool {
    dir.file_name().and_then(|n| n.to_str()).is_some_and(|name| marker(name) == line)
}

/// A primeira linha é a regra do comando de delegação da forma antiga, a da v0.1.9, para a pasta `dir`. Compara com
/// o texto exato que `rule` escreve, sem interpretar o TOML: uma linha parecida, com outro token ou com mais tokens,
/// não é nossa e fica.
///
/// Sai a partir de 2027-02-01. Ela existe só para limpar arquivos órfãos de quem atualizou com um Coordenador Codex
/// aberto: esses arquivos liberam o git, fora do sandbox, para qualquer codex.
fn is_legacy_rule(line: &str, dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { return false };
    rule(&command_for(name), JUSTIFICATION).trim_end() == line
}

/// Uma sessão morta à força deixa a pasta para trás; nas versões antigas, que escreviam a regra do Codex em
/// CODEX_HOME, deixava também a regra, valendo para qualquer codex. As duas saem aqui, mas só com prova: a regra é
/// a que este app escreveu para aquela pasta (`is_marker`, ou `is_legacy_rule` na forma antiga), a pasta se declara
/// aquela sessão (`pid início sessão` em `owner`) e o dono está comprovadamente morto. Menos que isso fica
/// intocado. A parte das regras sai a partir de 2027-02-01 (ver `is_marker`); a das pastas fica.
pub fn recover_orphans(places: &Places) {
    let temp = &places.temp;
    for entry in std::fs::read_dir(&places.codex_rules).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".rules")) else { continue };
        if !is_session_name(name) || !path.is_file() {
            continue;
        }
        let old = temp.join(name);
        let first = std::fs::read_to_string(&path).ok().and_then(|t| t.lines().next().map(String::from));
        if !first.is_some_and(|line| is_marker(&line, &old) || is_legacy_rule(&line, &old)) {
            continue;
        }
        if !old.exists() {
            let _ = std::fs::remove_file(&path);
        } else if owner_dead(&old, name) {
            let _ = std::fs::remove_file(&path);
            remove_dir(&old);
        }
    }
    // Sessões sem regra (todas as atuais, e as do Coordenador Claude de antes) só deixam a pasta: mesma prova
    // pelo dono.
    for entry in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if is_session_name(&name) && owner_dead(&entry.path(), &name) {
            remove_dir(&entry.path());
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;
    use crate::config::Choice;
    use crate::testutil::Tmp;

    #[test]
    fn so_dono_morto_ou_sumido_encerra_a_sessao() {
        let tmp = Tmp::new("orq-ses", "dono");
        let dir = &tmp.0;
        assert!(owner_gone(dir), "sem owner, a pasta foi apagada");
        let me = std::process::id();
        std::fs::write(dir.join("owner"), format!("{me} {} strategist-x", start_time(me).unwrap())).unwrap();
        assert!(!owner_gone(dir), "dono vivo");
        std::fs::write(dir.join("owner"), format!("{me} {} strategist-x", start_time(me).unwrap() + 1)).unwrap();
        assert!(owner_gone(dir), "outro processo com o mesmo pid: o dono morreu");
    }

    /// Só o `owner` que não existe é a sessão sumida: preso, ilegível ou fora do formato é `Unreadable`, e não
    /// encerra a espera.
    #[test]
    fn owner_ilegivel_nao_e_sessao_sumida() {
        let tmp = Tmp::new("orq-ses", "owner-ilegivel");
        let dir = &tmp.0;
        assert_eq!(owner_of(dir), Declared::Missing);
        assert_eq!(owner_of(&dir.join("sumida")), Declared::Missing);
        assert!(owner_gone(dir));
        // Uma pasta no lugar do arquivo: a leitura falha com outro erro que não `NotFound`.
        std::fs::create_dir(dir.join("owner")).unwrap();
        assert_eq!(owner_of(dir), Declared::Unreadable);
        assert!(!owner_gone(dir), "leitura que falhou não prova que a sessão acabou");
        std::fs::remove_dir(dir.join("owner")).unwrap();
        std::fs::write(dir.join("owner"), "cortado").unwrap();
        assert_eq!(owner_of(dir), Declared::Unreadable);
        assert!(!owner_gone(dir));
        std::fs::write(dir.join("owner"), "1 2 strategist-x").unwrap();
        assert_eq!(owner_of(dir), Declared::Owner(1, 2, "strategist-x".into()));
    }

    /// O caminho do app que as sessões de teste põem no servidor MCP.
    pub const APP: &str = r"C:\Program Files\Orq\orquestrador.exe";

    /// Os lugares de uma sessão de teste, dentro de uma pasta que some com o `Tmp` devolvido.
    pub fn places(tag: &str) -> (Tmp, Places) {
        let tmp = Tmp::new("orq-ses", tag);
        let root = &tmp.0;
        std::fs::create_dir_all(root.join("temp")).unwrap();
        let p = Places { temp: root.join("temp"), codex_rules: root.join("codex").join("rules"), copias: root.join("copias") };
        (tmp, p)
    }

    fn cfg(coordenador: &str) -> Config {
        Config { coordenador: Choice::new(coordenador, "", ""), ..Config::default() }
    }

    #[test]
    fn sessao_codex_escreve_agents_e_owner_nenhuma_regra_e_limpa_tudo() {
        let (_tmp, p) = places("codex");
        let (s, r) = Session::create(&p, APP, r"C:\proj", &cfg("codex"));
        r.unwrap();
        let name = s.dir.file_name().unwrap().to_string_lossy().to_string();
        assert!(is_session_name(&name));
        let agents = std::fs::read_to_string(s.dir.join("AGENTS.md")).unwrap();
        assert!(agents.contains(r"C:\proj") && !agents.contains("{{"));
        // O papel só delimita; o que cada ferramenta faz vem da descrição dela no servidor MCP.
        assert!(agents.contains("`delegar`") && agents.contains("Consulte o usuário antes de push"), "{agents}");
        assert!(agents.contains("Você só lê o projeto"), "{agents}");
        assert!(!agents.contains("cada apóstrofo é dobrado") && !agents.contains("Não use here-string"));
        let owner = std::fs::read_to_string(s.dir.join("owner")).unwrap();
        assert_eq!(owner, format!("{} {} {name}", std::process::id(), start_time(std::process::id()).unwrap()));
        // Nenhuma regra do Codex: nem a pasta de regras é criada.
        assert!(!p.codex_rules.exists(), "a sessão não escreve regra do Codex");
        assert!(!s.dir.join("claude-settings.json").exists() && !s.dir.join("mcp.json").exists());

        // O que o app deixa na pasta durante o uso também sai.
        std::fs::write(s.dir.join("requests").join("x.json"), "[]").unwrap();
        std::fs::write(s.dir.join("results").join("x.txt"), "--- FIM ---
").unwrap();
        assert_eq!(remove_dir(&s.dir), None);
        assert!(!s.dir.exists());
    }

    #[test]
    fn sessao_claude_escreve_mcp_settings_e_nenhuma_regra() {
        let (_tmp, p) = places("claude");
        let (s, r) = Session::create(&p, APP, r"C:\proj", &cfg("claude"));
        r.unwrap();
        let agents = std::fs::read_to_string(s.dir.join("AGENTS.md")).unwrap();
        assert!(!agents.contains("{{") && agents.contains("`delegar`"), "{agents}");
        let mcp: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(s.dir.join("mcp.json")).unwrap()).unwrap();
        assert_eq!(mcp["mcpServers"]["orquestrador"]["command"], APP);
        assert_eq!(mcp["mcpServers"]["orquestrador"]["args"], json!(["--mcp", s.dir.to_string_lossy(), "86400"]));
        assert_eq!(mcp["mcpServers"].as_object().unwrap().len(), 1, "só o Coordenador");
        let settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(s.dir.join("claude-settings.json")).unwrap()).unwrap();
        assert_eq!(
            settings,
            json!({
                "skipDangerousModePermissionPrompt": true,
                "env": { "CLAUDE_CODE_USE_POWERSHELL_TOOL": "1", "CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS": "5000" },
                "hooks": { "PermissionRequest": [{ "hooks": [{ "type": "command", "command": APP, "args": ["--allow"] }] }] },
            }),
            "sem lista de permissões: o aviso do bypass desligado, o PowerShell, o lote em segundo plano e o aceite do que o bypass pergunta"
        );
        assert!(!p.codex_rules.exists());
        assert_eq!(remove_dir(&s.dir), None);
    }

    /// Pasta e app com espaço, acento e apóstrofo: o `mcp.json` leva o caminho inteiro, sem nome curto.
    #[test]
    fn caminho_com_espaco_acento_e_apostrofo_vai_inteiro_ao_mcp_json() {
        let (_tmp, mut p) = places("caminho");
        p.temp = p.temp.parent().unwrap().join("temp com espaço e açaí it's");
        std::fs::create_dir_all(&p.temp).unwrap();
        let app = r"C:\Users\Maria Silva\it's\ação\orquestrador.exe";
        let (s, r) = Session::create(&p, app, r"C:\proj", &cfg("claude"));
        r.unwrap();
        let mcp: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(s.dir.join("mcp.json")).unwrap()).unwrap();
        assert_eq!(mcp["mcpServers"]["orquestrador"]["command"], app);
        assert_eq!(mcp["mcpServers"]["orquestrador"]["args"][1], *s.dir.to_string_lossy());
        assert_eq!(remove_dir(&s.dir), None);
    }

    #[test]
    fn regra_orfa_so_sai_com_prova() {
        let (_tmp, p) = places("orphans");
        std::fs::create_dir_all(&p.codex_rules).unwrap();
        let temp = p.temp.clone();
        // `first` escolhe a primeira linha da regra: o marcador atual, a forma antiga ou uma estrangeira.
        let make = |id: char, owner: Option<String>, first: &dyn Fn(&str) -> String| {
            let name = format!("strategist-{}", id.to_string().repeat(32));
            let dir = temp.join(&name);
            if let Some(owner) = owner {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("owner"), owner.replace("{name}", &name)).unwrap();
            }
            let rule_file = p.codex_rules.join(format!("{name}.rules"));
            std::fs::write(&rule_file, format!("{}\n", first(&name))).unwrap();
            (dir, rule_file)
        };
        let me = std::process::id();
        let dead_owner = format!("{me} {} {{name}}", start_time(me).unwrap() + 1);
        let live_owner = format!("{me} {} {{name}}", start_time(me).unwrap());
        let marker_line = |name: &str| marker(name);
        let legacy = |name: &str| rule(&command_for(name), JUSTIFICATION).trim_end().to_string();
        let foreign = |_: &str| "prefix_rule(pattern=[\"outra\"])".to_string();
        // Quase iguais ao marcador: dois espaços, um token a mais, e um nome de sessão a mais.
        let double_space = |name: &str| format!("# orquestrador  {name}");
        let extra_word = |name: &str| format!("{} extra", marker(name));
        // Quase iguais à forma antiga: um token a mais, e um token com espaço no fim.
        let two_tokens = |name: &str| format!("prefix_rule(pattern=[{}, \"x\"], decision=\"allow\", justification=\"{JUSTIFICATION}\")", toml(&command_for(name)));
        let wrong_token = |name: &str| rule(&format!("{} ", command_for(name)), JUSTIFICATION).trim_end().to_string();
        // Ids só com hexadecimal, como o nome de sessão exige.
        let alive = make('a', Some(live_owner.clone()), &marker_line);
        let dead = make('b', Some(dead_owner.clone()), &marker_line);
        let gone = make('c', None, &marker_line);
        let legacy_dead = make('f', Some(dead_owner.clone()), &legacy);
        let foreign_dead = make('d', Some(dead_owner.clone()), &foreign);
        let misnamed = make('e', Some(format!("{me} 1 strategist-outra")), &marker_line);
        let spaced = make('4', Some(dead_owner.clone()), &double_space);
        let extra = make('5', Some(dead_owner.clone()), &extra_word);
        let two_dead = make('2', Some(dead_owner.clone()), &two_tokens);
        let token_dead = make('3', Some(dead_owner.clone()), &wrong_token);
        std::fs::write(p.codex_rules.join("default.rules"), "x").unwrap();

        recover_orphans(&p);

        assert!(alive.0.exists() && alive.1.exists(), "dono vivo fica");
        assert!(!dead.0.exists() && !dead.1.exists(), "marcador com dono morto: regra e pasta saem");
        assert!(!gone.1.exists(), "pasta sumida: a regra sai");
        assert!(!legacy_dead.0.exists() && !legacy_dead.1.exists(), "forma antiga com dono morto: regra e pasta saem");
        assert!(foreign_dead.1.exists() && !foreign_dead.0.exists(), "regra de primeira linha diferente fica; a pasta de dono morto sai");
        assert!(misnamed.0.exists() && misnamed.1.exists(), "owner de outra sessão fica");
        assert!(spaced.1.exists() && !spaced.0.exists(), "marcador com espaço a mais não é nosso: a regra fica");
        assert!(extra.1.exists() && !extra.0.exists(), "marcador com palavra a mais não é nosso: a regra fica");
        assert!(two_dead.1.exists() && !two_dead.0.exists(), "regra antiga com dois tokens não é nossa: fica");
        assert!(token_dead.1.exists() && !token_dead.0.exists(), "token com espaço a mais não é nosso: fica");
        assert!(p.codex_rules.join("default.rules").exists());
    }

    #[test]
    fn regra_com_git_e_skills_sai_como_orfa_pela_primeira_linha() {
        // A regra que versões antigas escreviam: o marcador e, depois dele, o Git e as skills. Feita à mão, porque a
        // sessão não a escreve mais; a sessão morta sai inteira.
        let (_tmp, p) = places("orfa-git");
        let me = std::process::id();
        let name = format!("strategist-{}", "9".repeat(32));
        let dir = p.temp.join(&name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("owner"), format!("{me} {} {name}", start_time(me).unwrap() + 1)).unwrap();
        std::fs::create_dir_all(&p.codex_rules).unwrap();
        let rule_file = p.codex_rules.join(format!("{name}.rules"));
        let git = "Git do Coordenador, autorizado pelo usuario";
        std::fs::write(
            &rule_file,
            format!(
                "{}\n{}{}prefix_rule(pattern=[\"node\", [\"C:/x/canvas.mjs\"]], decision=\"allow\", justification=\"Programa de skill global do usuario\")\n",
                marker(&name),
                rule("git", git),
                rule("git.exe", git)
            ),
        )
        .unwrap();
        recover_orphans(&p);
        assert!(!rule_file.exists() && !dir.exists());
    }

    /// Lembrete com data: a limpeza das regras órfãs do Codex é transição e sai a partir de 2027-02-01.
    #[test]
    fn transicao_das_regras_orfas_do_codex_ainda_no_prazo() {
        // 2027-02-01T00:00:00Z em segundos UNIX.
        const PRAZO: u64 = 1_801_440_000;
        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        assert!(
            agora < PRAZO,
            "Chegou 2027-02-01: remova a limpeza das regras órfãs do Codex. Em session.rs: `is_marker`, `marker`, \
             `is_legacy_rule`, `command_for`, `JUSTIFICATION`, `rule`, o campo `Places.codex_rules` e o laço de regras \
             em `recover_orphans`, mais os testes deles (`regra_orfa_so_sai_com_prova`, \
             `regra_com_git_e_skills_sai_como_orfa_pela_primeira_linha`) e este teste."
        );
    }

    #[test]
    fn pasta_de_sessao_claude_morta_sai_pelo_dono() {
        let (_tmp, p) = places("claude-orphan");
        let name = format!("strategist-{}", "f".repeat(32));
        let dir = p.temp.join(&name);
        std::fs::create_dir_all(dir.join("exec")).unwrap();
        std::fs::write(dir.join("owner"), format!("{} 1 {name}", std::process::id())).unwrap();
        recover_orphans(&p);
        assert!(!dir.exists());
    }
}
