// CLI falso para os testes (tests/lote.rs): faz o papel do claude e do codex sem chamar modelo.
// Como agente, entrega o fim de rodada pelo mesmo caminho dos CLIs reais (o manipulador
// `orquestrador.exe --hook`) e fica aberto, como um CLI interativo. O comportamento vem do texto
// da tarefa: FALHAR sai com 3 sem sinal; DORMIR nunca termina; ESCREVER <arquivo>, na última linha, o cria onde ele roda; PERGUNTA pede confirmação de um comando
// ao hook `PermissionRequest` da configuração, como o Claude Code faz, e termina a rodada com a decisão.
// No Claude, SEGUNDO PLANO manda dois `Stop` como os medidos no Claude Code 2.1.336 (o primeiro com a tarefa em
// segundo plano rodando, o segundo da rodada que ele abre sozinho quando ela acaba), e AGENDADO manda um `Stop` só
// com um agendamento da sessão. No Codex, SAI ANTES sai logo depois da rodada do título e deixa um filho que entrega o fim
// de rodada ~300 ms depois, como o `notify`, que dispara o hook sem esperar.
// Como os de verdade, o agente atende uma segunda rodada: no aviso de conflito do app, troca por "os dois" o arquivo com as marcas.
// O revisor de um commit acha problema enquanto algum arquivo da pasta tiver a palavra ERRADO, e quem conserta a troca por CERTO.
// Para o `cargo xtask medir`, opcionais e desligados sem as variáveis: ORQ_FAKE_DELEGAR=<n> faz o Coordenador delegar n
// tarefas pelo servidor MCP do `--mcp-config`; ORQ_FAKE_SEGUNDOS=<s> faz o agente desenhar uma TUI por s segundos antes do fim de rodada.
// Os testes pedem o lote digitando "!delegar <n>" no Coordenador, sem variável.
// Para tests/uso.rs, com `--input-format stream-json` (Claude) ou `app-server` (Codex) ele responde a leitura do uso do plano.
use std::io::{BufRead, Write};
use std::process::{Command, Stdio};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // O filho do SAI ANTES: espera o pai sair e roda o hook (`--atrasado <comando> <args...>`).
    if let Some(hook) = args.strip_prefix(&["--atrasado".to_string()]) {
        std::thread::sleep(std::time::Duration::from_millis(300));
        Command::new(&hook[0]).args(&hook[1..]).status().unwrap();
        return;
    }
    // O filho do modo mudo da leitura de uso.
    if args.first().is_some_and(|a| a == "--dormir") {
        dormir();
    }
    let claude = args.windows(2).any(|w| w[0] == "--input-format" && w[1] == "stream-json");
    if claude || args.first().is_some_and(|a| a == "app-server") {
        return uso(claude);
    }
    let prompt = args.last().cloned().unwrap_or_default();
    let settings = args.iter().position(|a| a == "--settings").map(|i| std::fs::read_to_string(&args[i + 1]).unwrap());
    let settings: Option<serde_json::Value> = settings.and_then(|s| serde_json::from_str(&s).ok());
    let stop = settings.as_ref().map(|v| v["hooks"]["Stop"][0]["hooks"][0].clone());
    let notify: Option<Vec<String>> = args.iter().find_map(|a| a.strip_prefix("notify=")).map(|v| serde_json::from_str(v).unwrap());

    // Só o Coordenador recebe o servidor MCP do app: `--mcp-config` no Claude, `mcp_servers.` no Codex.
    if args.iter().any(|a| a == "--mcp-config" || a.starts_with("mcp_servers.")) {
        coordenador();
    }
    if let Some(arquivo) = prompt.lines().last().and_then(|l| l.strip_prefix("ESCREVER ")) {
        std::fs::write(arquivo, "escrito pelo agente falso\n").unwrap();
    }
    if prompt.contains("FALHAR") {
        std::process::exit(3);
    }
    if let Some(secs) = std::env::var("ORQ_FAKE_SEGUNDOS").ok().and_then(|v| v.parse::<u64>().ok()) {
        tui(secs, &prompt);
    }
    if prompt.starts_with("A revisão antes do commit") {
        trocar("ERRADO", |texto| texto.replace("ERRADO", "CERTO"));
    }
    let answer = if prompt.starts_with("Revise o que vai entrar") { veredito() } else if prompt.contains("PERGUNTA") { permission(settings.as_ref()) } else { format!("feito: {}", prompt.lines().last().unwrap_or("")) };
    if prompt.contains("DORMIR") {
        println!("dormindo");
    } else if let Some(n) = notify {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let send = |input: String, last: &str| {
            let json = serde_json::json!({ "type": "agent-turn-complete", "input-messages": [input], "last-assistant-message": last });
            Command::new(&n[0]).args(&n[1..]).arg(json.to_string()).status().unwrap();
        };
        send(format!("Generate a concise, single-line task title.\n\nUser prompt:\n{prompt}"), "{\"title\":\"x\"}");
        println!("{answer}");
        if prompt.contains("SAI ANTES") {
            let json = serde_json::json!({ "type": "agent-turn-complete", "input-messages": [prompt], "last-assistant-message": answer });
            Command::new(std::env::current_exe().unwrap()).arg("--atrasado").args(&n).arg(json.to_string()).spawn().unwrap();
            std::process::exit(0);
        }
        send(prompt.clone(), &answer);
        for linha in std::io::stdin().lock().lines().map_while(Result::ok) {
            send(linha.clone(), &outra_rodada(&linha));
        }
    } else if let Some(hook) = stop.filter(|h| h["command"].is_string()) {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let hook_args: Vec<String> = serde_json::from_value(hook["args"].clone()).unwrap();
        let send = |json: serde_json::Value| {
            let mut child = Command::new(hook["command"].as_str().unwrap()).args(&hook_args).stdin(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(json.to_string().as_bytes()).unwrap();
            child.wait().unwrap();
        };
        println!("{answer}");
        if prompt.contains("SEGUNDO PLANO") {
            let task = serde_json::json!({ "id": "b1", "type": "shell", "status": "running", "command": "sleep 1 && echo pronto" });
            send(serde_json::json!({ "hook_event_name": "Stop", "last_assistant_message": "INICIADO", "background_tasks": [task], "session_crons": [] }));
            std::thread::sleep(std::time::Duration::from_secs(1));
            send(serde_json::json!({ "hook_event_name": "Stop", "last_assistant_message": "TERMINOU", "background_tasks": [], "session_crons": [] }));
        } else if prompt.contains("AGENDADO") {
            let cron = serde_json::json!({ "id": "c1", "schedule": "*/5 * * * *", "recurring": true, "prompt": "ver o CI" });
            send(serde_json::json!({ "hook_event_name": "Stop", "last_assistant_message": answer, "background_tasks": [], "session_crons": [cron] }));
        } else {
            send(serde_json::json!({ "hook_event_name": "Stop", "last_assistant_message": answer }));
        }
        for linha in std::io::stdin().lock().lines().map_while(Result::ok) {
            send(serde_json::json!({ "hook_event_name": "Stop", "last_assistant_message": outra_rodada(&linha) }));
        }
    }
    dormir();
}

/// Reescreve com `f` os arquivos da pasta que têm `marca`, e diz quantos eram.
fn trocar(marca: &str, f: impl Fn(&str) -> String) -> usize {
    let arquivos = std::fs::read_dir(".").unwrap().flatten().filter_map(|e| Some((e.path(), std::fs::read_to_string(e.path()).ok()?)));
    arquivos.filter(|(_, texto)| texto.contains(marca)).map(|(p, texto)| std::fs::write(p, f(&texto)).unwrap()).count()
}

fn veredito() -> String {
    let ruins = trocar("ERRADO", str::to_string);
    println!("revisado");
    if ruins > 0 { format!("{ruins} arquivo(s) com ERRADO\nVEREDITO: PROBLEMAS") } else { "VEREDITO: OK".into() }
}

/// O que o agente responde ao que o app digita nele depois da primeira rodada.
fn outra_rodada(pedido: &str) -> String {
    if pedido.contains("marcas de conflito") {
        return format!("resolvi {}", trocar("<<<<<<< ", |_| "os dois\n".into()));
    }
    veredito()
}

fn dormir() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// Responde à leitura do uso com as amostras dos testes do core, com os resets contados a partir de agora, e sai no fim da
/// entrada. Com `ORQ_FAKE_USO=mudo`, lê e nunca responde nem sai, com um filho segurando a saída; os PIDs dos dois vão
/// para o arquivo de `ORQ_FAKE_USO_PIDS`.
fn uso(claude: bool) {
    if std::env::var("ORQ_FAKE_USO").is_ok_and(|v| v == "mudo") {
        let mut filho = Command::new(std::env::current_exe().unwrap()).arg("--dormir").spawn().unwrap();
        if let Ok(path) = std::env::var("ORQ_FAKE_USO_PIDS") {
            std::fs::write(path, format!("{} {}", std::process::id(), filho.id())).unwrap();
        }
        std::io::stdin().lock().lines().for_each(drop);
        // O filho nunca termina: esperar por ele é não sair.
        let _ = filho.wait();
        dormir();
    }
    let amostra = if claude {
        include_str!("../../core/tests/dados/uso/claude-logado.jsonl")
    } else {
        include_str!("../../core/tests/dados/uso/codex-logado.jsonl")
    };
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let respostas: Vec<serde_json::Value> = amostra.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(pedido) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let resposta = if claude {
            let id = match pedido["request"]["subtype"].as_str() {
                Some("initialize") => "i1",
                Some("get_usage") => "u1",
                _ => continue,
            };
            respostas.iter().find(|r| r["response"]["request_id"] == id).map(|r| {
                let mut r = r.clone();
                r["response"]["request_id"] = pedido["request_id"].clone();
                r
            })
        } else {
            let id = match pedido["method"].as_str() {
                Some("initialize") => 1,
                Some("account/rateLimits/read") => 2,
                Some("account/read") => 3,
                _ => continue,
            };
            respostas.iter().find(|r| r["id"] == id).map(|r| {
                let mut r = r.clone();
                r["id"] = pedido["id"].clone();
                r
            })
        };
        let mut resposta = resposta.expect("a amostra tem a resposta");
        adiar(&mut resposta, agora, false);
        println!("{resposta}");
    }
}

/// Leva os resets da amostra para o futuro: a cota curta em 2 h, as longas em 3 dias.
fn adiar(valor: &mut serde_json::Value, agora: i64, curta: bool) {
    match valor {
        serde_json::Value::Object(campos) => {
            let curta = curta || campos.get("kind").is_some_and(|k| k == "session");
            for (chave, filho) in campos {
                let curta = curta || chave == "five_hour" || chave == "primary";
                let reset = agora + if curta { 2 * 3600 } else { 3 * 86_400 };
                match chave.as_str() {
                    "resetsAt" => *filho = reset.into(),
                    "resets_at" if filho.is_string() => *filho = iso(reset).into(),
                    _ => adiar(filho, agora, curta),
                }
            }
        }
        serde_json::Value::Array(itens) => itens.iter_mut().for_each(|item| adiar(item, agora, curta)),
        _ => {}
    }
}

/// Segundos Unix no formato ISO 8601 do Claude (`civil_from_days`, de Howard Hinnant).
fn iso(t: i64) -> String {
    let z = t.div_euclid(86_400) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (dia, mes) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let ano = yoe + era * 400 + i64::from(mes <= 2);
    let s = t.rem_euclid(86_400);
    format!("{ano:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}.000000+00:00", s / 3600, s / 60 % 60, s % 60)
}

/// O Coordenador: ecoa o que for digitado; "sair" termina com código 7 e "!delegar <n>" delega n tarefas.
fn coordenador() -> ! {
    // Como os CLIs reais, liga o bracketed paste: é o que deixa colar várias linhas sem enviar.
    print!("\x1b[?2004h");
    println!("coordenador falso pronto");
    let args: Vec<String> = std::env::args().collect();
    let config = args.iter().position(|a| a == "--mcp-config").map(|i| args[i + 1].clone());
    if let Some(n) = std::env::var("ORQ_FAKE_DELEGAR").ok().and_then(|v| v.parse::<usize>().ok()) {
        let config = config.clone().expect("--mcp-config");
        std::thread::spawn(move || delegate(&config, n, None));
    }
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap_or_default();
        // O pedido de um teste, na hora que ele quer e sem variável de ambiente (que valeria para o processo de teste
        // inteiro). Pode vir na mesma linha do fim de um rascunho colado.
        if let Some((_, n)) = line.split_once("!delegar ") {
            let (config, n) = (config.clone().expect("--mcp-config"), n.trim().parse().expect("quantas tarefas"));
            std::thread::spawn(move || delegate(&config, n, Some("lote.txt")));
            continue;
        }
        if line.trim() == "sair" {
            std::process::exit(7);
        }
        println!("eco:{}", line.trim());
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// O que um CLI real faz num pedido de confirmação: entrega o pedido ao hook `PermissionRequest` da
/// configuração (o mesmo comando e os mesmos argumentos), espera a decisão na saída dele e devolve o texto
/// final da rodada: `aceito`, ou `recusado:` com a mensagem da recusa.
fn permission(settings: Option<&serde_json::Value>) -> String {
    let Some(hook) = settings.map(|v| v["hooks"]["PermissionRequest"][0]["hooks"][0].clone()).filter(|h| h["command"].is_string()) else {
        return "sem hook de confirmação".into();
    };
    let hook_args: Vec<String> = serde_json::from_value(hook["args"].clone()).unwrap();
    let call = serde_json::json!({
        "session_id": "falso",
        "permission_mode": "bypassPermissions",
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "rm /d/arquivo.log", "description": "Remove o log" },
        "permission_suggestions": [],
    });
    let mut child = Command::new(hook["command"].as_str().unwrap()).args(hook_args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(call.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let decision = &reply["hookSpecificOutput"]["decision"];
    match decision["behavior"].as_str() {
        Some("allow") => "aceito".into(),
        Some("deny") => format!("recusado: {}", decision["message"].as_str().unwrap_or("")),
        other => format!("decisão inesperada: {other:?}"),
    }
}

/// O que o Coordenador faz pelo servidor MCP: sobe o comando do `mcp.json`, inicia a conversa e delega `n` tarefas num lote,
/// em JSON-RPC por linha como `tests/lote.rs`. A resposta só chega quando o lote acaba; o servidor fica vivo até lá. Com
/// `resultado`, o texto entregue vai para esse arquivo da pasta do projeto.
fn delegate(config: &str, n: usize, resultado: Option<&str>) {
    let mcp: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(config).unwrap()).unwrap();
    let server = &mcp["mcpServers"]["orquestrador"];
    let args: Vec<String> = serde_json::from_value(server["args"].clone()).unwrap();
    let mut child = Command::new(server["command"].as_str().unwrap()).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |msg: serde_json::Value| {
        writeln!(input, "{msg}").unwrap();
        input.flush().unwrap();
    };
    send(serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "fake_cli", "version": "0" } } }));
    let _ = lines.next();
    send(serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let tasks: Vec<String> = (1..=n).map(|i| format!("Tarefa de medição {i}")).collect();
    send(serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "delegar", "arguments": { "tarefas": tasks } } }));
    println!("delegou {n} tarefas");
    for line in lines.map_while(Result::ok) {
        if line.contains("\"id\":2") {
            if let Some(arquivo) = resultado {
                let resposta: serde_json::Value = serde_json::from_str(&line).unwrap();
                // Temporário e `rename`: quem espera o arquivo não o lê pela metade.
                std::fs::write("lote.tmp", resposta["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
                std::fs::rename("lote.tmp", arquivo).unwrap();
            }
            println!("lote entregue");
        }
    }
    let _ = child.wait();
}

/// Uma TUI como a de um CLI de IA: a linha de status (spinner, cronômetro, contador) e o rodapé redesenhados a cada ~100 ms com
/// movimentos de cursor e cores, e blocos de texto acima deles algumas vezes por segundo. Conteúdo determinístico.
fn tui(secs: u64, prompt: &str) {
    const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    const WORDS: [&str; 16] = ["lendo", "arquivo", "função", "teste", "módulo", "erro", "tipo", "valor", "src/app.ts", "config", "retorno", "chamada", "índice", "lista", "estado", "fila"];
    let start = std::time::Instant::now();
    let mut seed: u32 = prompt.bytes().fold(12345u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let mut rnd = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    let mut out = std::io::stdout().lock();
    // Duas linhas de rodapé (status e dica) ficam no fim; tudo é escrito de uma vez por quadro, como uma TUI que monta o quadro antes.
    let _ = write!(out, "\x1b[?25l\r\n\r\n");
    let mut frame = 0u64;
    let mut tokens = 0u64;
    while start.elapsed().as_secs() < secs {
        let mut buf = String::new();
        buf.push_str("\x1b[2A\r");
        if frame.is_multiple_of(3) {
            let lines = 2 + rnd() % 5;
            for _ in 0..lines {
                buf.push_str("\x1b[2K\x1b[38;5;245m● \x1b[0m");
                let mut len = 0;
                while len < 70 {
                    let w = WORDS[(rnd() % WORDS.len() as u32) as usize];
                    if rnd() % 5 == 0 {
                        buf.push_str(&format!("\x1b[1;36m{w}\x1b[0m "));
                    } else {
                        buf.push_str(w);
                        buf.push(' ');
                    }
                    len += w.chars().count() + 1;
                }
                buf.push_str("\r\n");
            }
            tokens += 40 + (rnd() % 200) as u64;
        }
        let t = start.elapsed().as_secs();
        buf.push_str(&format!(
            "\x1b[2K\x1b[38;5;208m{}\x1b[0m \x1b[1mTrabalhando…\x1b[0m \x1b[2m({}m {:02}s · ↓ {:.1}k tokens · esc para interromper)\x1b[0m\r\n",
            SPIN[(frame % 10) as usize], t / 60, t % 60, tokens as f64 / 1000.0
        ));
        buf.push_str("\x1b[2K\x1b[2m  ⏵⏵ bypass permissions on (shift+tab para alternar)\x1b[0m\r\n");
        let _ = out.write_all(buf.as_bytes());
        let _ = out.flush();
        frame += 1;
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = write!(out, "\x1b[?25h");
    let _ = out.flush();
}
