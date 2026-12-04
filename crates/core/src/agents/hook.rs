//! O modo `--hook` do executável, sem janela, chamado pelos CLIs dos executores no fim de cada rodada.
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// `orquestrador.exe --hook <pasta> [json]`: o sinal de fim de rodada. O Claude Code entrega o
/// JSON do hook `Stop` por stdin; o Codex, como último argumento do `notify`. Grava o que recebeu,
/// sem interpretar, num arquivo novo da pasta, de que é o único escritor; quem lê é o app, que nunca o
/// renomeia nem apaga. Gravado direto, sem renomeação: o app pode pegar o JSON pela metade, que é
/// inválido, e o relê na volta seguinte. Um arquivo por chamada: medido no Codex 0.162, o `notify`
/// também dispara para a rodada interna que gera o título da conversa, e uma chamada não pode apagar a outra.
pub fn run(args: &[String]) -> i32 {
    let Some(dir) = args.first() else { return 2 };
    let payload = match args.get(1) {
        Some(json) => json.clone().into_bytes(),
        None => {
            let mut buf = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut buf);
            buf
        }
    };
    match put(&Path::new(dir).join(format!("{}.json", unique())), &payload) {
        Ok(()) => 0,
        // Vai para o log do CLI: sem o sinal, o app não vê o fim da rodada e o executor fica rodando.
        Err(e) => {
            eprintln!("orquestrador --hook: o sinal de fim de rodada não foi gravado em {dir}: {e}");
            1
        }
    }
}

/// Nome de um arquivo novo da pasta: os nanossegundos com zeros à esquerda (a ordem alfabética é a
/// cronológica) e o pid, para duas chamadas no mesmo instante não se confundirem. No mesmo processo
/// (o servidor MCP publica todos os lotes da sessão: um nome repetido cobriria o outro lote, e a ordem
/// decide qual dos prontos o `aguardar` entrega primeiro) o número só cresce, mesmo que o relógio volte.
pub fn unique() -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    format!("{:032}-{}", next(&LAST, now), std::process::id())
}

/// `now`, ou um a mais que o último número dado por `last`, se o relógio não andou ou voltou.
fn next(last: &AtomicU64, now: u64) -> u64 {
    let prev = last.update(Ordering::Relaxed, Ordering::Relaxed, |prev| now.max(prev + 1));
    now.max(prev + 1)
}

/// Grava `bytes` num arquivo que ainda não existe: um nome repetido falha em vez de cobrir o sinal de outra chamada.
fn put(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(file)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tmp;

    #[test]
    fn hook_grava_um_arquivo_por_chamada() {
        let dir = &Tmp::new("orq-hook", "hook").0;
        let d = dir.to_string_lossy().to_string();
        assert_eq!(run(&[d.clone(), r#"{"a":"ação"}"#.into()]), 0);
        assert_eq!(run(&[d.clone(), r#"{"b":2}"#.into()]), 0);
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        assert_eq!(files.len(), 2);
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), r#"{"a":"ação"}"#);
        assert_eq!(run(&[]), 2);
    }

    /// No mesmo processo (o servidor MCP publica todos os lotes da sessão), os nomes só crescem: duas chamadas no mesmo
    /// tique do relógio (100 ns no Windows) não colidem, e a ordem não depende de o relógio nunca voltar.
    #[test]
    fn nomes_do_mesmo_processo_sempre_crescem() {
        let names: Vec<String> = (0..20_000).map(|_| unique()).collect();
        assert!(names.windows(2).all(|w| w[0] < w[1]), "nome repetido ou fora de ordem");
    }

    /// O relógio que volta (ajuste de NTP ou manual) ou não anda não inverte nem repete a ordem.
    #[test]
    fn relogio_que_volta_nao_inverte_a_ordem() {
        let last = AtomicU64::new(0);
        assert_eq!(next(&last, 1_000), 1_000);
        assert_eq!(next(&last, 400), 1_001, "voltou: segue do último");
        assert_eq!(next(&last, 1_001), 1_002, "não andou: um a mais");
        assert_eq!(next(&last, 5_000), 5_000, "andou: o relógio de novo");
    }

    /// O nome já ocupado não é coberto: o sinal que estava lá fica intacto.
    #[test]
    fn nome_repetido_nao_cobre_o_sinal_anterior() {
        let dir = &Tmp::new("orq-hook", "repetido").0;
        let file = dir.join("a.json");
        put(&file, b"primeiro").unwrap();
        assert!(put(&file, b"segundo").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "primeiro");
    }
}
