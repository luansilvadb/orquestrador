//! O servidor MCP do Coordenador: `orquestrador.exe --mcp <pasta da sessão>`. O CLI do Coordenador o abre como
//! servidor stdio e fala com ele em JSON-RPC 2.0, uma mensagem por linha, pela entrada e pela saída padrão. As
//! ferramentas são `delegar`, `entregar`, `commitar` e `aguardar`, que agem sobre os lotes e o commit da sessão (`delegate.rs`), e
//! `esteira`, `parar` e `agente`, que pedem ao app a gestão deles (`pedido.rs`).
use crate::agents::delegate::{self, Claims, Commit, Manifesto, Waited};
use crate::agents::pedido::{self, Pedido};
use crate::agents::roles::Tipo;
use crate::core::RELATO_MAX;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// A versão do protocolo que o servidor responde quando o cliente não pede uma.
const PROTOCOL: &str = "2025-06-18";
/// O prazo acabou sem resultado.
const RUNNING: &str = "O que foi pedido está na esteira e roda sem esta chamada. Siga a conversa, sem esperar nem consultar em laço: o app avisa aqui quando houver resultado, e então chame aguardar.\n--- EM ANDAMENTO ---\n";
/// Os lotes esperados saíram na resposta de outra chamada simultânea. Não é erro.
const TAKEN: &str = "O resultado esperado já foi entregue em outra chamada.";

/// Ponto de entrada: `args` são os argumentos depois de `--mcp`: a pasta da sessão e a janela da espera, em segundos. Responde até a
/// entrada padrão fechar, e sai com 0. Uma chamada que ainda espera o lote morre junto com o processo, sem marca de
/// entregue: `aguardar` a pega quando o CLI reabre o servidor (reconexão do MCP). Se o próprio CLI sai, o app apaga
/// a sessão (`teardown`) e o lote vai junto.
pub fn serve(args: &[String]) -> i32 {
    let session = PathBuf::from(args.first().map(String::as_str).unwrap_or_default());
    let janela = args.get(1).and_then(|s| s.parse().ok()).map_or(delegate::WINDOW, Duration::from_secs);
    serve_io(std::io::stdin().lock(), std::io::stdout(), session, janela);
    0
}

/// O que o laço de leitura e as threads das chamadas compartilham.
struct Server<W> {
    out: Mutex<W>,
    session: PathBuf,
    window: Duration,
    /// As chamadas em curso, pelo `id` (em JSON), e se foram canceladas.
    in_flight: Mutex<HashMap<String, bool>>,
    claims: Claims,
}

impl<W: Write> Server<W> {
    /// Uma `tools/call`, que já está em `in_flight`: roda a ferramenta, responde e diz o destino do lote que ela reservou.
    fn call(&self, id: Value, params: &Value) {
        let key = id.to_string();
        let name = params["name"].as_str().unwrap_or_default();
        let cancelled = || self.in_flight.lock().unwrap().get(&key).copied().unwrap_or(false);
        // Erro vira resposta com `isError`; só o resultado traz um lote reservado.
        let (text, is_error, batch) = match dispatch(&self.session, name, &params["arguments"], self.window, &cancelled, &self.claims) {
            Ok(Waited::Result { id, text }) => (text, false, Some(id)),
            Ok(Waited::Running) => (RUNNING.into(), false, None),
            Ok(Waited::Taken) => (TAKEN.into(), false, None),
            Ok(Waited::Texto(text)) => (text, false, None),
            Err(why) => (why, true, None),
        };
        let reply = result(id, json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }));
        // O cancelamento e a resposta decidem sob o mesmo lock: cancelada antes, a chamada não responde; fora do mapa,
        // o cancelamento que chegar depois não a encontra. A escrita fica fora do lock, que o laço de leitura usa.
        let responde = self.in_flight.lock().unwrap().remove(&key) != Some(true);
        let written = responde && write(&self.out, &reply);
        // A marca só entra depois que a resposta saiu inteira; sem resposta, o lote volta para a próxima espera.
        match batch {
            Some(batch) if written => self.claims.deliver(&self.session, &batch),
            Some(batch) => self.claims.release(&batch),
            None => {}
        }
    }
}

/// O laço de leitura: cada linha é uma mensagem. `tools/call` roda numa thread própria, para a leitura não parar
/// enquanto uma chamada espera o lote; devolve essas threads, que só os testes esperam. A chamada cancelada
/// (`notifications/cancelled`) não responde e devolve o lote à próxima espera.
pub fn serve_io<W: Write + Send + 'static>(input: impl BufRead, output: W, session: PathBuf, window: Duration) -> Vec<JoinHandle<()>> {
    let server = Arc::new(Server { out: Mutex::new(output), session, window, in_flight: Mutex::default(), claims: Claims::default() });
    let mut calls = Vec::new();
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            write(&server.out, &error(loose_id(&line), -32700, "JSON ilegível."));
            continue;
        };
        if !msg.is_object() {
            write(&server.out, &error(Value::Null, -32600, "A mensagem não é um objeto JSON-RPC."));
            continue;
        }
        // Sem `id` é notificação, e notificação não tem resposta.
        let Some(id) = msg.get("id").cloned() else {
            if msg["method"] == "notifications/cancelled" {
                if let Some(cancelled) = server.in_flight.lock().unwrap().get_mut(&msg["params"]["requestId"].to_string()) {
                    *cancelled = true;
                }
            }
            continue;
        };
        if msg["method"] != "tools/call" {
            write(&server.out, &handle(id, &msg));
            continue;
        }
        // Já aqui, e não na thread: o cancelamento da linha seguinte tem de a encontrar.
        server.in_flight.lock().unwrap().insert(id.to_string(), false);
        let server = Arc::clone(&server);
        calls.push(std::thread::spawn(move || server.call(id, &msg["params"])));
    }
    calls
}

/// A resposta de um método que não é `tools/call`. Método desconhecido com `id` é erro -32601.
fn handle(id: Value, msg: &Value) -> Value {
    let body = match msg["method"].as_str() {
        Some("initialize") => json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "orquestrador", "version": env!("CARGO_PKG_VERSION") },
        }),
        Some("ping") => json!({}),
        Some("tools/list") => json!({ "tools": tools() }),
        _ => return error(id, -32601, "Método desconhecido."),
    };
    result(id, body)
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// As ferramentas do Coordenador, com o que cada uma recebe.
fn tools() -> Value {
    let delegar = format!(
        "Abre um lote: um agente novo para cada tarefa, sem o contexto desta conversa, que recebe só o texto dela. Cada lote trabalha na própria cópia do projeto, já com o que lá ainda não tem commit, e os lotes rodam ao mesmo tempo, conforme a memória da máquina; as tarefas de um mesmo lote dividem a cópia. Com `lote`, as tarefas entram num que ainda roda ou continuam de onde parou um que ficou guardado.\n\n\
         Quando os agentes terminam, o app leva o que mudou para a pasta do projeto, sem commit. Se a pasta mudou nos mesmos pontos, o próprio agente resolve antes. O lote com tarefa que não terminou fica guardado na cópia, com o motivo na seção ENTREGA. A suíte e a revisão são do `commitar`.\n\n\
         O resultado traz o relato de cada agente (até {}.{:03} caracteres; acima disso, o começo e o caminho do completo) e o que mudou. Ele chega sozinho: siga a conversa com o usuário. Cancelar a chamada não interrompe o lote; quem interrompe é `parar`. Numa pasta sem Git não há cópia, e os lotes rodam um de cada vez.",
        RELATO_MAX / 1000, RELATO_MAX % 1000
    );
    json!([
        {
            "name": "delegar",
            "description": delegar,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "titulo": { "type": "string", "description": "O assunto do lote em poucas palavras, como o usuário o reconheceria, sem o nome do projeto: é por ele que o usuário acha o lote no app. Com `lote`, o que já está na esteira mantém o dele." },
                    "tarefas": {
                        "type": "array",
                        "items": { "type": "string" },
                        "maxItems": delegate::MAX_TASKS_PER_BATCH,
                        "description": "Uma tarefa por item, com o texto completo dela. A primeira linha diz o assunto dela: é o nome do agente na tela. Só pode faltar com o `lote` de um que ficou guardado: refaz as que não terminaram e tenta a entrega de novo.",
                    },
                    "tipo": { "type": "string", "enum": ["implementador", "depurador"], "description": "O tipo dos agentes. `depurador` é para um defeito de causa desconhecida: ele reproduz, acha a causa e conserta. Sem isto, `implementador`." },
                    "lote": { "type": "string", "description": "O lote em que as tarefas entram ou que elas continuam, como `L3` (veja `esteira`). Sem ele, abre um lote novo." },
                },
                "required": ["titulo"],
            },
        },
        {
            "name": "esteira",
            "description": "Mostra a esteira agora: o commit em revisão e os lotes em andamento, com cada agente, há quanto tempo está sem escrever nada na tela e se parece travado; os que esperam vaga; os guardados, que não entraram na pasta do projeto ou vieram de uma sessão anterior; e os últimos que terminaram.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "entregar",
            "description": "Leva para a pasta do projeto, como está, o que ficou na cópia de um lote guardado, mesmo com tarefa que não terminou. Conflito não resolvido continua barrando.",
            "inputSchema": {
                "type": "object",
                "properties": { "lote": { "type": "string", "description": "O lote guardado, como `L3`." } },
                "required": ["lote"],
            },
        },
        {
            "name": "parar",
            "description": "Para na hora um lote, um agente ou o commit em revisão, ou tira da fila um lote que ainda espera. O trabalho de um lote parado não vai para a pasta do projeto: fica guardado na cópia, e `delegar` com `lote` continua dali. Com um agente só, os outros do lote seguem até o fim, e o lote fica guardado em vez de entrar.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "alvo": { "type": "string", "description": "O lote (`L3`), o agente (`agente-7`) ou `commit`, como aparecem em `esteira`." },
                    "descartar": { "type": "boolean", "description": "Apaga de vez a cópia do lote, com o trabalho que não entrou. Vale também para um lote já guardado." },
                },
                "required": ["alvo"],
            },
        },
        {
            "name": "agente",
            "description": "Mostra a tela de um agente, como o terminal dele está agora. Com `teclas`, digita antes: para responder ao que o prendeu ou mandar um ajuste a quem está trabalhando.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "O agente, como `agente-7` (veja `esteira`)." },
                    "teclas": { "type": "array", "items": { "type": "string" }, "description": "Na ordem. `enter`, `esc`, `tab`, `espaco`, `cima`, `baixo`, `esquerda`, `direita` e `ctrl+c` são teclas; qualquer outro item é digitado como texto. Para mandar uma mensagem: o texto e depois `enter`." },
                },
                "required": ["id"],
            },
        },
        {
            "name": "commitar",
            "description": "Faz o commit das mudanças desta sessão com a mensagem dada. Antes, o app roda a suíte do projeto uma vez e abre um revisor para tudo o que vai entrar; se há erro, um agente conserta e o revisor relê só o que mudou. Se continuar errado, o commit não sai, e o resultado diz por quê. Mudança só de documentação sai direto. O resultado chega sozinho, como o de um lote, e até lá os outros lotes trabalham, mas não entram na pasta. Entram os arquivos da pasta do projeto que estavam sem alteração quando a sessão abriu e mudaram; os que já estavam alterados ficam fora e são listados. Não faz push.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mensagem": { "type": "string", "description": "A mensagem do commit." },
                    "sem_revisao": { "type": "boolean", "description": "Direto, sem a suíte e sem o revisor. Só quando o usuário pedir." },
                },
                "required": ["mensagem"],
            },
        },
        {
            "name": "aguardar",
            "description": "Devolve o resultado de um lote ou commit ainda não entregue: o mais antigo já pronto ou, sem nenhum pronto, o primeiro que ficar pronto. Não publica nada. Use quando o app avisar que há resultado, ou depois de cancelar um `delegar`; chame de novo para os demais.",
            "inputSchema": { "type": "object", "properties": {} },
        },
    ])
}

/// Roda a ferramenta `name` e espera até `stop`: `delegar` e `commitar` esperam por até `window` o que publicaram, `aguardar`, os
/// ainda não entregues, e as outras, a resposta do app.
fn dispatch(session: &Path, name: &str, args: &Value, window: Duration, stop: &dyn Fn() -> bool, claims: &Claims) -> Result<Waited, String> {
    // O texto do argumento `chave`, aparado; em branco é como se faltasse.
    let texto = |chave: &str| args[chave].as_str().map(str::trim).filter(|t| !t.is_empty());
    let pedir = |pedido: Pedido| {
        delegate::check_session(session)?;
        pedido::pedir(session, &pedido, pedido::PRAZO, stop).map(Waited::Texto)
    };
    let ids = match name {
        "delegar" => {
            delegate::check_session(session)?;
            let tipo = match texto("tipo") {
                None => None,
                Some("implementador") => Some(Tipo::Implementador),
                Some("depurador") => Some(Tipo::Depurador),
                Some(outro) => return Err(format!("Não há agente do tipo {outro}: use `implementador` ou `depurador`.")),
            };
            let (titulo, lote) = (texto("titulo").map(String::from), texto("lote").map(String::from));
            vec![delegate::publish(session, &Manifesto { titulo, tarefas: textos(args, "tarefas")?, lote, tipo, ..Manifesto::default() })?]
        }
        "commitar" => {
            delegate::check_session(session)?;
            let commit = Commit { mensagem: texto("mensagem").ok_or("Falta a `mensagem` do commit.")?.into(), sem_revisao: args["sem_revisao"] == true };
            vec![delegate::publish(session, &Manifesto { commit: Some(commit), ..Manifesto::default() })?]
        }
        "entregar" => {
            delegate::check_session(session)?;
            let lote = texto("lote").ok_or("Falta o `lote`.")?;
            vec![delegate::publish(session, &Manifesto { lote: Some(lote.into()), entregar: true, ..Manifesto::default() })?]
        }
        "aguardar" => {
            delegate::check_session(session)?;
            delegate::pending(session, claims)?
        }
        "esteira" => return pedir(Pedido::Esteira),
        "parar" => return pedir(Pedido::Parar { alvo: texto("alvo").ok_or("Falta o `alvo`: um lote ou um agente.")?.into(), descartar: args["descartar"] == true }),
        "agente" => return pedir(Pedido::Agente { id: texto("id").ok_or("Falta o `id` do agente.")?.into(), teclas: textos(args, "teclas")? }),
        _ => return Err(format!("Ferramenta desconhecida: {name}.")),
    };
    delegate::wait(session, &ids, window, stop, claims)
}

/// A lista de textos do argumento `chave`; vazia sem ele.
fn textos(args: &Value, chave: &str) -> Result<Vec<String>, String> {
    let fora = || format!("`{chave}` tem de ser uma lista de textos.");
    match &args[chave] {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => items.iter().map(|item| item.as_str().map(String::from).ok_or_else(fora)).collect(),
        _ => Err(fora()),
    }
}

/// O `id` de uma mensagem que o serde recusou pelo conteúdo (escape `\ud800` sem par, aninhamento além de 128): sem
/// ele, o erro sai com `id` nulo e o CLI espera a resposta da chamada até o prazo da ferramenta. A varredura só respeita
/// strings e profundidade, pega a chave `id` do objeto de fora (número ou texto) e só vale se a linha fecha o objeto:
/// numa mensagem cortada, o `id` não é confiável e fica nulo.
fn loose_id(line: &str) -> Value {
    let (bytes, mut depth, mut found) = (line.as_bytes(), 0usize, Value::Null);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return if line[i + 1..].trim().is_empty() { found } else { Value::Null };
                }
            }
            b'"' => {
                let end = string_end(bytes, i);
                if depth == 1 && &line[i..=end] == "\"id\"" {
                    if let Some(value) = line[end + 1..].trim_start().strip_prefix(':') {
                        found = scalar(value.trim_start());
                    }
                }
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    Value::Null
}

/// O índice da aspa que fecha a string aberta em `start`, pulando os escapes; o último byte se ela não fecha.
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i,
            _ => i += 1,
        }
    }
    bytes.len() - 1
}

/// O número ou texto no começo de `rest`; outra coisa (ou texto com escape inválido) é nulo.
fn scalar(rest: &str) -> Value {
    let end = if rest.starts_with('"') {
        string_end(rest.as_bytes(), 0) + 1
    } else {
        rest.find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c))).unwrap_or(rest.len())
    };
    serde_json::from_str::<Value>(&rest[..end]).ok().filter(|v| v.is_number() || v.is_string()).unwrap_or(Value::Null)
}

/// Escreve uma mensagem numa linha e a descarrega. Devolve se saiu inteira.
fn write<W: Write>(out: &Mutex<W>, msg: &Value) -> bool {
    let mut out = out.lock().unwrap();
    writeln!(out, "{msg}").and_then(|()| out.flush()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::session;
    use std::io::Cursor;

    /// A janela dos testes: curta, para a espera acabar logo.
    const SHORT: Duration = Duration::from_millis(300);

    /// Uma saída que o teste lê depois: o servidor escreve nela e o teste vê as linhas.
    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl Write for Output {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Output {
        fn lines(&self) -> Vec<Value> {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
        }
    }

    /// Manda `input` ao servidor, uma linha por mensagem, e espera as chamadas que ficaram em curso.
    fn talk(input: &str, session: &Path) -> Vec<Value> {
        let out = Output::default();
        for handle in serve_io(Cursor::new(input.to_string()), out.clone(), session.to_path_buf(), SHORT) {
            handle.join().unwrap();
        }
        out.lines()
    }

    /// Uma chamada de ferramenta, como uma linha JSON-RPC.
    fn call(id: u32, name: &str, arguments: Value) -> String {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }).to_string()
    }

    /// Texto e erro da resposta a uma chamada.
    fn text_of(reply: &Value) -> (String, bool) {
        (reply["result"]["content"][0]["text"].as_str().unwrap().to_string(), reply["result"]["isError"].as_bool().unwrap())
    }

    #[test]
    fn initialize_devolve_a_versao_pedida_ou_a_padrao() {
        let s = &session("orq-mcp", "init", true).0;
        let got = talk(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\"}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"initialize\",\"params\":{}}\n",
            s,
        );
        assert_eq!(got[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(got[1]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(got[0]["result"]["capabilities"], json!({ "tools": {} }));
        assert_eq!(got[0]["result"]["serverInfo"], json!({ "name": "orquestrador", "version": env!("CARGO_PKG_VERSION") }));
        assert_eq!(got[0]["id"], 1);
    }

    #[test]
    fn ping_devolve_resultado_vazio() {
        let s = &session("orq-mcp", "ping", true).0;
        let got = talk("{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n", s);
        assert_eq!(got, [json!({ "jsonrpc": "2.0", "id": 3, "result": {} })]);
    }

    #[test]
    fn tools_list_traz_as_ferramentas_com_esquema() {
        let s = &session("orq-mcp", "list", true).0;
        let got = talk("{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\"}\n", s);
        let tools = got[0]["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["delegar", "esteira", "entregar", "parar", "agente", "commitar", "aguardar"]);
        assert!(tools.iter().all(|t| t["description"].is_string() && t["inputSchema"]["type"] == "object"));
        assert_eq!(tools[0]["inputSchema"]["properties"]["tarefas"]["maxItems"], 1_000);
    }

    #[test]
    fn notificacao_nao_tem_resposta() {
        let s = &session("orq-mcp", "notif", true).0;
        let got = talk(
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":7}}\n",
            s,
        );
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn metodo_desconhecido_com_id_e_erro_32601() {
        // O Claude manda `server/discover` antes do `initialize`: o erro é a resposta certa.
        let s = &session("orq-mcp", "metodo", true).0;
        let got = talk("{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"server/discover\"}\n", s);
        assert_eq!(got[0]["id"], 5);
        assert_eq!(got[0]["error"]["code"], -32601);
    }

    #[test]
    fn json_ilegivel_e_erro_32700_com_id_nulo() {
        let s = &session("orq-mcp", "ilegivel", true).0;
        let got = talk("{\"jsonrpc\":\"2.0\",\"id\":6,\n", s);
        assert_eq!(got[0]["id"], Value::Null);
        assert_eq!(got[0]["error"]["code"], -32700);
    }

    /// Mensagem inteira que o serde recusa pelo conteúdo: o erro volta ao `id` dela, senão o CLI espera a resposta
    /// da chamada até o prazo da ferramenta (900 s). Nada é executado.
    #[test]
    fn json_inteiro_que_o_serde_recusa_devolve_o_erro_ao_id_da_mensagem() {
        let s = &session("orq-mcp", "recusado", true).0;
        // Ordem do SDK do Node (`id` no fim), escape `\ud800` sem par (o `JSON.stringify` gera isso de uma string JS
        // quebrada) e um `"id":` dentro do texto da tarefa, que não é a chave da mensagem.
        let node = r#"{"method":"tools/call","params":{"name":"delegar","arguments":{"tarefas":["a\ud800 \"id\": 9"]}},"jsonrpc":"2.0","id":42}"#;
        let texto = r#"{"jsonrpc":"2.0","id":"abc","method":"tools/call","params":{"name":"delegar","arguments":{"tarefas":["\udc00"]}}}"#;
        // `id` só aninhado (em `params`) não é o da mensagem.
        let aninhado = r#"{"jsonrpc":"2.0","method":"x","params":{"id":5,"t":"\ud800"}}"#;
        let got = talk(&[node, texto, aninhado].join("\n"), s);
        let ids: Vec<&Value> = got.iter().map(|r| &r["id"]).collect();
        assert_eq!(ids, [&json!(42), &json!("abc"), &Value::Null]);
        assert!(got.iter().all(|r| r["error"]["code"] == -32700));
        assert_eq!(std::fs::read_dir(s.join("requests")).unwrap().count(), 0, "nada foi publicado");
        // Cortada (inclusive no meio de um caractere de vários bytes), com sobra depois do objeto, ou `id` que não é
        // número nem texto: nulo, sem pânico.
        for line in [r#"{"id":1,"t":"é"#, r#"{"id":1,"t":"\"#, r#"{"id":1}{"#, r#"{"id":{"a":1},"t":"\ud800"}"#, "", "}"] {
            assert_eq!(loose_id(line), Value::Null, "{line}");
        }
        assert_eq!(loose_id(r#"  {"t":"\ud800","id" : 7 }  "#), json!(7));
    }

    #[test]
    fn delegar_com_lista_vazia_ou_tarefa_em_branco_nao_publica_nada() {
        let s = &session("orq-mcp", "invalido", true).0;
        let input = [call(7, "delegar", json!({ "tarefas": [] })), call(8, "delegar", json!({ "tarefas": ["ok", "  "] })), call(9, "delegar", json!({}))].join("\n");
        let got = talk(&input, s);
        let by_id = |id: u64| got.iter().find(|r| r["id"] == id).unwrap();
        let (text, is_error) = text_of(by_id(7));
        assert!(is_error && text.contains("Nenhuma tarefa"), "{text}");
        let (text, is_error) = text_of(by_id(8));
        assert!(is_error && text.contains("Tarefa vazia"), "{text}");
        assert!(text_of(by_id(9)).1, "sem `tarefas` é erro");
        assert_eq!(std::fs::read_dir(s.join("requests")).unwrap().count(), 0, "nenhum lote publicado");
    }

    #[test]
    fn delegar_aceita_o_teto_e_recusa_lote_maior() {
        let s = &session("orq-mcp", "teto", true).0;
        let mut tasks: Vec<_> = (1..=delegate::MAX_TASKS_PER_BATCH).map(|n| format!("Tarefa {n}")).collect();
        let got = talk(&call(30, "delegar", json!({ "tarefas": tasks })), s);
        assert_eq!(text_of(&got[0]), (RUNNING.into(), false));
        let requests = s.join("requests");
        let batch = std::fs::read_dir(&requests).unwrap().next().unwrap().unwrap().path();
        assert_eq!(delegate::read_manifest(&batch).unwrap(), Manifesto::novo(&tasks));

        tasks.push("Tarefa extra".into());
        let got = talk(&call(31, "delegar", json!({ "tarefas": tasks })), s);
        assert_eq!(text_of(&got[0]), ("O lote tem 1001 tarefas. O máximo por lote é 1000.".into(), true));
        assert_eq!(std::fs::read_dir(requests).unwrap().count(), 1);
    }

    #[test]
    fn aguardar_sem_lote_e_erro_sem_prefixo_nem_fim() {
        let s = &session("orq-mcp", "sem-lote", true).0;
        let got = talk(&call(10, "aguardar", json!({})), s);
        let (text, is_error) = text_of(&got[0]);
        assert!(is_error);
        assert_eq!(text, "Nenhum lote aguardando entrega.");
        assert!(!text.contains("wrapper_error") && !text.contains("--- FIM ---"));
    }

    #[test]
    fn janela_curta_devolve_em_andamento_sem_marca_e_aguardar_pega_o_resultado() {
        let s = &session("orq-mcp", "janela", true).0;
        let got = talk(&call(16, "delegar", json!({ "tarefas": ["Tarefa A"] })), s);
        let (text, is_error) = text_of(&got[0]);
        assert!(!is_error);
        assert_eq!(text, RUNNING);
        assert!(text.ends_with("--- EM ANDAMENTO ---\n") && text.contains("o app avisa aqui quando houver resultado, e então chame aguardar"));
        let id = delegate::requests(s).pop().unwrap();
        assert!(!delegate::marker(s, &id).exists(), "em andamento não entrega nada");
        // O app grava o resultado; `aguardar` o pega, e só então o lote fica entregue.
        std::fs::write(delegate::result_file(s, &id), "--- AGENTE 1/1 ---\nTarefa A\nfeito\nagente_exit: 0\n--- FIM ---\n").unwrap();
        let got = talk(&call(17, "aguardar", json!({})), s);
        let (text, is_error) = text_of(&got[0]);
        assert!(!is_error);
        assert_eq!(text, "--- AGENTE 1/1 ---\nTarefa A\nfeito\nagente_exit: 0\n--- FIM ---\n");
        assert!(delegate::marker(s, &id).exists(), "a resposta saiu, então a marca entra");
    }

    #[test]
    fn marca_de_entregue_so_entra_depois_que_a_resposta_sai() {
        let s = &session("orq-mcp", "marca", true).0;
        std::fs::write(delegate::request_file(s, "B1"), "[\"x\"]").unwrap();
        std::fs::write(delegate::result_file(s, "B1"), "--- AGENTE 1/1 ---\nok\n--- FIM ---\n").unwrap();
        // Devolver o resultado não grava a marca: quem grava é o laço, depois da resposta.
        let claims = Claims::default();
        let Ok(Waited::Result { id, .. }) = dispatch(s, "aguardar", &json!({}), SHORT, &|| false, &claims) else { panic!("o resultado devia sair") };
        let marker = delegate::marker(s, "B1");
        assert!(!marker.exists(), "devolver o resultado não grava a marca");
        claims.release(&id);
        // Pelo laço, a marca entra depois da resposta escrita.
        let _ = talk(&call(18, "aguardar", json!({})), s);
        assert!(marker.exists());
    }

    /// Um aviso do lote sai no `aguardar` sem dar o lote por entregue; o resultado sai no seguinte.
    #[test]
    fn aviso_do_lote_sai_antes_do_resultado_dele() {
        let s = &session("orq-mcp", "aviso", true).0;
        std::fs::write(delegate::request_file(s, "B1"), "{}").unwrap();
        std::fs::write(delegate::result_file(s, &delegate::aviso("B1", 3)), "parece travado\n").unwrap();
        assert_eq!(delegate::esquecidos(s, Duration::ZERO), ["B1.aviso3"]);
        let aguardar = |id| text_of(&talk(&call(id, "aguardar", json!({})), s)[0]);
        assert_eq!(aguardar(20), ("parece travado\n".into(), false));
        assert_eq!(aguardar(21), (RUNNING.into(), false), "o aviso sai uma vez, e o lote segue esperado");
        std::fs::write(delegate::result_file(s, "B1"), "fim\n").unwrap();
        assert_eq!(aguardar(22), ("fim\n".into(), false));
        assert!(delegate::esquecidos(s, Duration::ZERO).is_empty());
    }

    /// O cliente cancela o `delegar` (a chamada interrompida ou cortada por tempo): a chamada não responde nem grava a
    /// marca de entregue, e o `aguardar` seguinte recebe o lote.
    #[test]
    fn delegar_cancelado_nao_grava_marca_e_o_aguardar_seguinte_recebe_o_lote() {
        let s = &session("orq-mcp", "cancelado", true).0;
        let cancel = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 40, "reason": "timeout" } });
        let got = talk(&[call(40, "delegar", json!({ "tarefas": ["Tarefa A"] })), cancel.to_string()].join("\n"), s);
        assert!(got.iter().all(|r| r["id"] != 40), "a chamada cancelada não responde: {got:?}");
        let id = delegate::requests(s).pop().expect("o lote foi publicado");
        let marker = delegate::marker(s, &id);
        assert!(!marker.exists(), "cancelada, a chamada não entrega o lote");
        std::fs::write(delegate::result_file(s, &id), "--- AGENTE 1/1 ---\nTarefa A\nfeito\n--- FIM ---\n").unwrap();
        let got = talk(&call(41, "aguardar", json!({})), s);
        assert_eq!(text_of(&got[0]), ("--- AGENTE 1/1 ---\nTarefa A\nfeito\n--- FIM ---\n".into(), false));
        assert!(marker.exists(), "o aguardar entregou, então a marca entra");
        // Cancelar uma chamada que não está em curso não faz nada.
        let got = talk(&[cancel.to_string(), call(40, "aguardar", json!({}))].join("\n"), s);
        assert_eq!(text_of(&got[0]), ("Nenhum lote aguardando entrega.".into(), true));
    }

    /// Duas esperas simultâneas com um lote pronto (e outro rodando): só uma recebe o pronto; a outra o pula e
    /// segue esperando o seguinte até o prazo. O `delegar` cujo lote saiu em outra chamada diz isso, sem erro.
    #[test]
    fn duas_esperas_simultaneas_nao_entregam_o_mesmo_lote() {
        let s = &session("orq-mcp", "simultaneas", true).0;
        for id in ["L1", "L2"] {
            std::fs::write(delegate::request_file(s, id), "[\"x\"]").unwrap();
        }
        std::fs::write(delegate::result_file(s, "L1"), "--- AGENTE 1/1 ---\nok\n--- FIM ---\n").unwrap();
        let got = talk(&[call(50, "aguardar", json!({})), call(51, "aguardar", json!({}))].join("\n"), s);
        let mut texts: Vec<(String, bool)> = got.iter().map(text_of).collect();
        texts.sort();
        assert_eq!(texts, [("--- AGENTE 1/1 ---\nok\n--- FIM ---\n".into(), false), (RUNNING.into(), false)], "{got:?}");
        assert!(delegate::marker(s, "L1").exists());

        // `delegar` e `aguardar` juntos: o `aguardar` leva o lote, e o `delegar` não o devolve de novo.
        let out = Output::default();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let input = std::io::BufReader::new(Pipe(rx));
        let server = {
            let (out, s) = (out.clone(), s.to_path_buf());
            std::thread::spawn(move || serve_io(input, out, s, Duration::from_secs(2)))
        };
        tx.send(call(52, "delegar", json!({ "tarefas": ["Tarefa D"] }))).unwrap();
        let id = loop {
            if let Some(id) = delegate::requests(s).into_iter().find(|id| !id.starts_with('L')) {
                break id;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        tx.send(call(53, "aguardar", json!({}))).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(delegate::result_file(s, &id), "D\n--- FIM ---\n").unwrap();
        drop(tx);
        for handle in server.join().unwrap() {
            handle.join().unwrap();
        }
        let got = out.lines();
        let by_id = |n: u64| text_of(got.iter().find(|r| r["id"] == n).unwrap());
        let replies = [by_id(52), by_id(53)];
        let delivered = replies.iter().filter(|r| r.0 == "D\n--- FIM ---\n").count();
        assert_eq!(delivered, 1, "{replies:?}");
        assert!(replies.contains(&(TAKEN.into(), false)) || replies.contains(&(RUNNING.into(), false)), "{replies:?}");
    }

    /// Uma entrada que o teste alimenta aos poucos: cada texto é uma linha.
    struct Pipe(std::sync::mpsc::Receiver<String>);

    impl std::io::Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.recv() {
                Ok(line) => {
                    let line = format!("{line}\n");
                    assert!(line.len() <= buf.len());
                    buf[..line.len()].copy_from_slice(line.as_bytes());
                    Ok(line.len())
                }
                Err(_) => Ok(0),
            }
        }
    }

    #[test]
    fn sessao_sem_dono_e_erro_em_toda_chamada() {
        let s = &session("orq-mcp", "sem-dono", false).0;
        std::fs::remove_file(s.join("owner")).unwrap();
        let input = [
            call(20, "delegar", json!({ "tarefas": ["x"] })),
            call(21, "aguardar", json!({})),
        ]
        .join("\n");
        let got = talk(&input, s);
        for reply in &got {
            let (text, is_error) = text_of(reply);
            assert!(is_error && text == "A pasta não é uma sessão ativa do Coordenador.", "{text}");
        }
        assert_eq!(std::fs::read_dir(s.join("requests")).unwrap().count(), 0, "nada publicado");
    }

    #[test]
    fn ferramenta_desconhecida_e_erro() {
        let s = &session("orq-mcp", "desconhecida", true).0;
        let got = talk(&call(23, "apagar", json!({})), s);
        let (text, is_error) = text_of(&got[0]);
        assert!(is_error && text.contains("Ferramenta desconhecida"), "{text}");
    }
}
