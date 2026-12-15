//! O `commitar` do lado do servidor MCP (`mcp.rs`): publica `commits\<pedido>.json` com a mensagem e espera
//! `commits\<pedido>.resposta.json`, que só o app grava (`core/mod.rs`). Quem decide o que entra no commit é o app,
//! pela foto da abertura da sessão (`core/commit.rs`).
use crate::agents::hook;
use crate::agents::session::owner_gone;
use crate::publicar::publicar;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);

/// O pedido: a mensagem do commit.
#[derive(Debug, Deserialize, Serialize)]
pub struct Pedido {
    pub mensagem: String,
}

/// A resposta do app: se o commit saiu e o texto que volta ao orquestrador.
#[derive(Debug, Deserialize, Serialize)]
pub struct Resposta {
    pub ok: bool,
    pub texto: String,
}

pub fn pasta(session: &Path) -> PathBuf {
    session.join("commits")
}

pub fn pedido_file(session: &Path, id: &str) -> PathBuf {
    pasta(session).join(format!("{id}.json"))
}

pub fn resposta_file(session: &Path, id: &str) -> PathBuf {
    pasta(session).join(format!("{id}.resposta.json"))
}

/// Os pedidos publicados na sessão, em ordem. O temporário de uma publicação e as respostas não contam.
pub fn pedidos(session: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(pasta(session))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let nome = e.file_name().to_string_lossy().into_owned();
            nome.strip_suffix(".json").filter(|id| !id.is_empty() && !id.ends_with(".resposta")).map(String::from)
        })
        .collect();
    ids.sort();
    ids
}

/// Publica o pedido de commit com `mensagem` e espera a resposta por até `window`, ou até `stop`. `Ok` é o texto do
/// commit feito; `Err`, o motivo de não ter saído.
pub fn commitar(session: &Path, mensagem: &str, window: Duration, stop: &dyn Fn() -> bool) -> Result<String, String> {
    if mensagem.trim().is_empty() {
        return Err("Falta a `mensagem` do commit.".into());
    }
    let id = hook::unique();
    let file = pedido_file(session, &id);
    let bytes = serde_json::to_vec(&Pedido { mensagem: mensagem.to_string() }).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(pasta(session)).map_err(|e| format!("Não foi possível pedir o commit: {e}"))?;
    publicar(&file, &bytes).map_err(|e| format!("Não foi possível pedir o commit em {}: {e}", file.display()))?;
    let resposta = resposta_file(session, &id);
    let started = Instant::now();
    loop {
        // Gravada com renomeação (`publicar`): quando existe, está inteira.
        if let Ok(bytes) = std::fs::read(&resposta) {
            let r: Resposta = serde_json::from_slice(&bytes).map_err(|e| format!("A resposta do commit é ilegível: {e}"))?;
            return if r.ok { Ok(r.texto) } else { Err(r.texto) };
        }
        if owner_gone(session) {
            return Err("A sessão do orquestrador terminou antes do commit.".into());
        }
        if started.elapsed() >= window || stop() {
            return Err("O commit pedido ainda não terminou; confira com git log antes de pedir de novo.".into());
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::session;

    #[test]
    fn pedido_espera_a_resposta_do_app() {
        let s = &session("orq-commit", "resposta", true).0;
        let s2 = s.to_path_buf();
        let app = std::thread::spawn(move || {
            let id = loop {
                if let Some(id) = pedidos(&s2).pop() {
                    break id;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            let pedido: Pedido = serde_json::from_slice(&std::fs::read(pedido_file(&s2, &id)).unwrap()).unwrap();
            assert_eq!(pedido.mensagem, "Corrige X\n\ndetalhe");
            let r = serde_json::to_vec(&Resposta { ok: true, texto: "Commit abc".into() }).unwrap();
            publicar(&resposta_file(&s2, &id), &r).unwrap();
        });
        assert_eq!(commitar(s, "Corrige X\n\ndetalhe", Duration::from_secs(10), &|| false), Ok("Commit abc".into()));
        app.join().unwrap();
        assert!(pedidos(s).len() == 1, "a resposta não conta como pedido");
    }

    #[test]
    fn mensagem_vazia_nao_publica() {
        let s = &session("orq-commit", "vazia", true).0;
        assert!(commitar(s, "  \n", Duration::from_secs(1), &|| false).is_err());
        assert!(pedidos(s).is_empty());
    }

    #[test]
    fn sessao_morta_ou_prazo_encerram_a_espera() {
        let s = &session("orq-commit", "morta", false).0;
        assert_eq!(commitar(s, "x", Duration::from_secs(10), &|| false).unwrap_err(), "A sessão do orquestrador terminou antes do commit.");
        let s = &session("orq-commit", "prazo", true).0;
        assert!(commitar(s, "x", Duration::from_millis(300), &|| false).unwrap_err().contains("ainda não terminou"));
    }
}
