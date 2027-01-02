//! O que o Coordenador pede ao app além dos lotes e do commit: a gestão da esteira, do lado do servidor MCP (`mcp.rs`):
//! publica `pedidos\<pedido>.json` e espera `pedidos\<pedido>.resposta.json`, que só o app grava (`core/mod.rs`).
use crate::agents::delegate;
use crate::agents::hook;
use crate::publicar::publicar;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Quanto uma ferramenta espera a resposta.
pub const PRAZO: Duration = Duration::from_secs(60);

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pedido {
    /// O que está rodando, esperando, guardado e pronto.
    Esteira,
    /// Para um agente ou um lote, ou o tira da fila. Com `descartar`, a cópia com o trabalho dele é apagada.
    Parar { alvo: String, descartar: bool },
    /// Aperta as `teclas` no agente, se vierem, e devolve a tela dele.
    Agente { id: String, teclas: Vec<String> },
}

/// A resposta do app: se deu certo e o texto que volta ao Coordenador.
#[derive(Debug, Deserialize, Serialize)]
pub struct Resposta {
    pub ok: bool,
    pub texto: String,
}

pub fn pasta(session: &Path) -> PathBuf {
    session.join("pedidos")
}

pub fn pedido_file(session: &Path, id: &str) -> PathBuf {
    pasta(session).join(format!("{id}.json"))
}

pub fn resposta_file(session: &Path, id: &str) -> PathBuf {
    pasta(session).join(format!("{id}.resposta.json"))
}

/// Os pedidos publicados na sessão, em ordem. O temporário de uma publicação e as respostas não contam.
pub fn pedidos(session: &Path) -> Vec<String> {
    let mut ids = delegate::ids_json(&pasta(session));
    ids.retain(|id| !id.ends_with(".resposta"));
    ids
}

/// Publica o `pedido` e espera a resposta por até `prazo`, ou até `stop`. `Ok` é o texto do que foi feito; `Err`, o motivo de
/// não ter saído.
pub fn pedir(session: &Path, pedido: &Pedido, prazo: Duration, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let id = hook::unique();
    let file = pedido_file(session, &id);
    let bytes = serde_json::to_vec(pedido).map_err(|e| e.to_string())?;
    publicar(&file, &bytes).map_err(|e| format!("O pedido não pôde ser gravado em {}: {e}", file.display()))?;
    let resposta = resposta_file(session, &id);
    let r = delegate::esperar(session, prazo, stop, "A sessão do Coordenador terminou antes da resposta.", || {
        // Gravada com renomeação (`publicar`): quando existe, está inteira.
        let bytes = std::fs::read(&resposta).ok()?;
        Some(serde_json::from_slice::<Resposta>(&bytes).map_err(|e| format!("A resposta do app é ilegível: {e}")))
    })?;
    let r = r.ok_or("O app ainda não respondeu; confira com `esteira` antes de pedir de novo.")?;
    if r.ok { Ok(r.texto) } else { Err(r.texto) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::session;

    #[test]
    fn pedido_espera_a_resposta_do_app() {
        let s = &session("orq-pedido", "resposta", true).0;
        let s2 = s.to_path_buf();
        let app = std::thread::spawn(move || {
            let id = loop {
                if let Some(id) = pedidos(&s2).pop() {
                    break id;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            let pedido: Pedido = serde_json::from_slice(&std::fs::read(pedido_file(&s2, &id)).unwrap()).unwrap();
            assert_eq!(pedido, Pedido::Parar { alvo: "L1".into(), descartar: true });
            let r = serde_json::to_vec(&Resposta { ok: true, texto: "Lote L1 parado".into() }).unwrap();
            publicar(&resposta_file(&s2, &id), &r).unwrap();
        });
        let pedido = Pedido::Parar { alvo: "L1".into(), descartar: true };
        assert_eq!(pedir(s, &pedido, Duration::from_secs(10), &|| false), Ok("Lote L1 parado".into()));
        app.join().unwrap();
        assert!(pedidos(s).len() == 1, "a resposta não conta como pedido");
    }

    #[test]
    fn sessao_morta_ou_prazo_encerram_a_espera() {
        let s = &session("orq-pedido", "morta", false).0;
        assert_eq!(pedir(s, &Pedido::Esteira, Duration::from_secs(10), &|| false).unwrap_err(), "A sessão do Coordenador terminou antes da resposta.");
        let s = &session("orq-pedido", "prazo", true).0;
        assert!(pedir(s, &Pedido::Esteira, Duration::from_millis(300), &|| false).unwrap_err().contains("ainda não respondeu"));
    }
}
