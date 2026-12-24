//! O compilador como servidor de linguagem, o protocolo dos editores (LSP): a cada lugar em que um nome aparece, ele diz de quem
//! é. O protocolo é o mesmo em toda linguagem. O que se mostra a ele é o texto que se leu, na memória: nada se grava.
use crate::{platform, proc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub(super) struct Servidor {
    pub comando: Command,
    /// Como se chama, no motivo da falha.
    pub nome: &'static str,
    /// O que se pede a ele ao abrir, do jeito de cada um.
    pub opcoes: Value,
    pub prazo: Duration,
}

/// Um arquivo do projeto, como se leu.
pub(super) struct Aberto<'a> {
    pub caminho: &'a str,
    /// O nome que o protocolo dá à linguagem.
    pub idioma: &'static str,
    pub texto: &'a str,
}

/// Um lugar do texto, a partir de 0. A coluna é em bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Posicao {
    pub linha: u32,
    pub coluna: u32,
}

/// Onde está escrito o que um nome diz.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Alvo {
    /// Relativo ao projeto, com "/"; o caminho inteiro quando está fora dele.
    pub arquivo: String,
    pub em: Posicao,
}

#[derive(Deserialize)]
struct Mensagem {
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    result: Value,
}

impl Servidor {
    /// Mostra os arquivos ao servidor e chama `conversar`, que pergunta quantas vezes precisar. `raiz` é o caminho real do projeto.
    pub(super) fn abrir<R>(mut self, raiz: &Path, abertos: &[Aberto], conversar: impl FnOnce(&Conversa) -> Result<R, Falha>) -> Result<R, String> {
        self.comando.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).current_dir(raiz);
        let (mut filho, job) = platform::spawn_com_prazo(&mut self.comando).map_err(|e| format!("o {} não rodou ({e})", self.nome))?;
        // Os dois pipes foram pedidos: as tomadas existem.
        let (mut entrada, saida) = (filho.stdin.take().expect("stdin pedido com pipe"), filho.stdout.take().expect("stdout pedido com pipe"));
        let (envio, a_enviar) = channel::<Vec<u8>>();
        let (chegada, recebidas) = channel::<Mensagem>();
        let resultado = std::thread::scope(|escopo| {
            // Cada sentido na sua thread: com um pipe cheio de um lado, o outro continua andando.
            escopo.spawn(move || a_enviar.iter().all(|m| entrada.write_all(&m).is_ok()));
            escopo.spawn(move || {
                let mut saida = BufReader::new(saida);
                while ler(&mut saida).is_some_and(|m| chegada.send(m).is_ok()) {}
            });
            let raiz = endereco(raiz);
            let enderecos = abertos.iter().map(|a| format!("{raiz}/{}", escapar(a.caminho))).collect();
            let conversa = Conversa { envio, recebidas, ate: Instant::now() + self.prazo, raiz, enderecos };
            let resultado = conversa.comecar(self.opcoes, abertos).and_then(|()| conversar(&conversa));
            // Solta as duas threads, que podem estar à espera dele.
            job.kill();
            resultado
        });
        let _ = proc::encerrar(&job, &mut filho);
        resultado.map_err(|falha| match falha {
            Falha::Prazo => format!("o {} passou de {} minutos", self.nome, self.prazo.as_secs() / 60),
            Falha::Fim => format!("o {} parou no meio", self.nome),
        })
    }
}

pub(super) enum Falha {
    Prazo,
    Fim,
}

pub(super) struct Conversa {
    envio: Sender<Vec<u8>>,
    recebidas: Receiver<Mensagem>,
    ate: Instant,
    /// O endereço da pasta do projeto, sem a barra do fim.
    raiz: String,
    /// O de cada arquivo aberto.
    enderecos: Vec<String>,
}

impl Conversa {
    fn comecar(&self, opcoes: Value, abertos: &[Aberto]) -> Result<(), Falha> {
        let pastas = json!([{ "uri": self.raiz, "name": "projeto" }]);
        let capacidades = json!({ "general": { "positionEncodings": ["utf-8"] } });
        self.enviar(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": { "processId": std::process::id(), "rootUri": self.raiz, "capabilities": capacidades, "workspaceFolders": pastas,
                "initializationOptions": opcoes } }))?;
        let (_, inicio) = self.resposta()?;
        // Sem isto, as colunas não seriam as dos bytes, e cada resposta cairia no lugar errado.
        if inicio["capabilities"]["positionEncoding"] != "utf-8" {
            return Err(Falha::Fim);
        }
        self.enviar(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }))?;
        for (aberto, uri) in abertos.iter().zip(&self.enderecos) {
            let documento = json!({ "uri": uri, "languageId": aberto.idioma, "version": 1, "text": aberto.texto });
            self.enviar(&json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": { "textDocument": documento } }))?;
        }
        Ok(())
    }

    /// De quem é cada nome: uma resposta por pergunta, que é o número do arquivo entre os abertos e a posição do nome nele. Vazia
    /// é a do que o compilador não sabe.
    pub(super) fn de_quem(&self, perguntas: &[(usize, Posicao)]) -> Result<Vec<Vec<Alvo>>, Falha> {
        self.perguntar("textDocument/definition", perguntas, |resultado| self.alvos(resultado))
    }

    /// O tipo de cada nome, como se escreve na linguagem. Vazio é o do que o compilador não sabe.
    pub(super) fn tipos(&self, perguntas: &[(usize, Posicao)]) -> Result<Vec<String>, Falha> {
        self.perguntar("textDocument/hover", perguntas, |resultado| resultado["contents"]["value"].as_str().unwrap_or_default().to_string())
    }

    fn perguntar<R: Clone + Default>(&self, metodo: &str, perguntas: &[(usize, Posicao)], ler: impl Fn(&Value) -> R) -> Result<Vec<R>, Falha> {
        for (i, (arquivo, em)) in perguntas.iter().enumerate() {
            let params = json!({ "textDocument": { "uri": self.enderecos[*arquivo] }, "position": { "line": em.linha, "character": em.coluna } });
            self.enviar(&json!({ "jsonrpc": "2.0", "id": i, "method": metodo, "params": params }))?;
        }
        let mut respostas = vec![R::default(); perguntas.len()];
        for _ in perguntas {
            let (i, resultado) = self.resposta()?;
            *respostas.get_mut(i).ok_or(Falha::Fim)? = ler(&resultado);
        }
        Ok(respostas)
    }

    fn enviar(&self, mensagem: &Value) -> Result<(), Falha> {
        let texto = mensagem.to_string();
        self.envio.send(format!("Content-Length: {}\r\n\r\n{texto}", texto.len()).into_bytes()).map_err(|_| Falha::Fim)
    }

    /// A próxima resposta, com o número da pergunta. O que o servidor pergunta no caminho leva "nada" de volta: ele espera por isso.
    fn resposta(&self) -> Result<(usize, Value), Falha> {
        loop {
            let falta = self.ate.saturating_duration_since(Instant::now());
            let mensagem = self.recebidas.recv_timeout(falta).map_err(|e| if e == RecvTimeoutError::Timeout { Falha::Prazo } else { Falha::Fim })?;
            match (mensagem.id, mensagem.method) {
                (Some(id), Some(_)) => {
                    let nada = mensagem.params["items"].as_array().map_or(Value::Null, |itens| itens.iter().map(|_| Value::Null).collect());
                    self.enviar(&json!({ "jsonrpc": "2.0", "id": id, "result": nada }))?;
                }
                (Some(id), None) => return Ok((id.as_u64().and_then(|id| usize::try_from(id).ok()).unwrap_or(usize::MAX), mensagem.result)),
                _ => {}
            }
        }
    }

    /// O protocolo deixa responder um lugar, vários, ou vários com o trecho em volta.
    fn alvos(&self, resultado: &Value) -> Vec<Alvo> {
        let lista = resultado.as_array().map_or(std::slice::from_ref(resultado), Vec::as_slice);
        let alvo = |lugar: &Value| {
            let uri = lugar["uri"].as_str().or(lugar["targetUri"].as_str())?;
            let trecho = if lugar["range"].is_object() { &lugar["range"] } else { &lugar["targetSelectionRange"] };
            let numero = |nome: &str| u32::try_from(trecho["start"][nome].as_u64()?).ok();
            Some(Alvo { arquivo: self.caminho(uri), em: Posicao { linha: numero("line")?, coluna: numero("character")? } })
        };
        lista.iter().filter_map(alvo).collect()
    }

    fn caminho(&self, uri: &str) -> String {
        let (inteiro, raiz) = (desescapar(uri), desescapar(&self.raiz));
        // O disco e as pastas podem vir com outras maiúsculas.
        let dentro = inteiro.get(..raiz.len()).filter(|comeco| comeco.to_lowercase() == raiz.to_lowercase());
        let relativo = dentro.and_then(|_| inteiro[raiz.len()..].strip_prefix('/'));
        relativo.or(inteiro.strip_prefix("file:///")).unwrap_or(&inteiro).to_string()
    }
}

/// Uma mensagem inteira; `None` no fim da conversa.
fn ler(saida: &mut impl BufRead) -> Option<Mensagem> {
    let (mut tamanho, mut linha) = (0, String::new());
    loop {
        linha.clear();
        if saida.read_line(&mut linha).ok()? == 0 {
            return None;
        }
        match linha.trim_end().split_once(':') {
            Some((nome, valor)) if nome.eq_ignore_ascii_case("content-length") => tamanho = valor.trim().parse().ok()?,
            None if linha.trim_end().is_empty() => break,
            _ => {}
        }
    }
    let mut corpo = vec![0; tamanho];
    saida.read_exact(&mut corpo).ok()?;
    serde_json::from_slice(&corpo).ok()
}

/// O endereço de uma pasta, de um caminho real do Windows (`\\?\C:\…`).
fn endereco(pasta: &Path) -> String {
    let pasta = pasta.to_string_lossy().replace('\\', "/");
    match pasta.strip_prefix("//?/UNC/") {
        Some(na_rede) => format!("file://{}", escapar(na_rede)),
        None => format!("file:///{}", escapar(pasta.strip_prefix("//?/").unwrap_or(&pasta))),
    }
}

fn escapar(caminho: &str) -> String {
    let mut escapado = String::with_capacity(caminho.len());
    for byte in caminho.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => escapado.push(char::from(byte)),
            _ => escapado.push_str(&format!("%{byte:02X}")),
        }
    }
    escapado
}

fn desescapar(uri: &str) -> String {
    let mut bytes = Vec::with_capacity(uri.len());
    let mut resto = uri.as_bytes();
    while let [primeiro, depois @ ..] = resto {
        let escapado = (*primeiro == b'%').then(|| depois.get(..2)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        bytes.push(escapado.unwrap_or(*primeiro));
        resto = if escapado.is_some() { &depois[2..] } else { depois };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_endereco_vai_e_volta_com_acento_espaco_e_outra_letra_de_disco() {
        let raiz = endereco(Path::new(r"\\?\D:\Meus Projetos\ação"));
        assert_eq!(raiz, "file:///D:/Meus%20Projetos/a%C3%A7%C3%A3o");
        assert_eq!(endereco(Path::new(r"\\?\UNC\casa\projetos")), "file://casa/projetos");
        let conversa = Conversa { envio: channel().0, recebidas: channel().1, ate: Instant::now(), raiz, enderecos: Vec::new() };
        assert_eq!(conversa.caminho("file:///d%3A/Meus%20Projetos/a%C3%A7%C3%A3o/src/%5Bid%5D.tsx"), "src/[id].tsx");
        assert_eq!(conversa.caminho("file:///D:/Meus%20Projetos/a%C3%A7%C3%A3o-2/a.ts"), "D:/Meus Projetos/ação-2/a.ts");
    }

    #[test]
    fn le_uma_mensagem_por_vez_e_para_no_fim() {
        let mut fio = "Content-Length: 21\r\nX: y\r\n\r\n{\"id\":7,\"result\":[1]}content-length: 14\r\n\r\n{\"method\":\"m\"}Content-Length: 9\r\n\r\n{".as_bytes();
        assert_eq!(ler(&mut fio).map(|m| (m.id, m.result)), Some((Some(json!(7)), json!([1]))));
        assert_eq!(ler(&mut fio).and_then(|m| m.method).as_deref(), Some("m"));
        assert!(ler(&mut fio).is_none(), "a que veio pela metade não vale");
    }
}
