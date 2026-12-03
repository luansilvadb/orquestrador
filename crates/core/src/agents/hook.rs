//! O modo `--hook` do executável, sem janela, chamado pelos CLIs dos executores no fim de cada rodada.
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// `orquestrador.exe --hook <pasta> [json]`: o sinal de fim de rodada. O Claude Code entrega o
/// JSON do hook `Stop` por stdin; o Codex, como último argumento do `notify`. Grava o que recebeu,
/// sem interpretar, num arquivo novo da pasta (publicado por renomeação); quem lê é o app.
/// Um arquivo por chamada: medido no Codex 0.162, o `notify` também dispara para a rodada interna
/// que gera o título da conversa, e uma chamada não pode apagar a outra.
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
    match put(Path::new(dir), &format!("{}.json", unique()), &payload) {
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
/// (o servidor MCP publica todos os lotes da sessão, e a ordem deles decide o `aguardar`) o número só
/// cresce, mesmo que o relógio volte.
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

/// Publica `bytes` como `dir\name`, por renomeação: quem lê a pasta nunca pega o arquivo pela metade.
fn put(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    rename_retrying(&tmp, &dir.join(name))
}

/// Renomeia `from` para `to`, tentando de novo por até 1 s. No Windows, um antivírus ou o indexador que abre o
/// arquivo (ou a pasta) recém-gravado faz a renomeação falhar com acesso negado por um instante, e uma falha aqui
/// custa caro: sem o sinal de fim, o lote não fecha.
pub fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 1;
    loop {
        match std::fs::rename(from, to) {
            Err(_) if tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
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

    /// Um antivírus ou o indexador com o arquivo recém-gravado aberto (sem compartilhar exclusão) faz a renomeação
    /// falhar por um instante; a nova tentativa passa quando ele solta.
    #[cfg(windows)]
    #[test]
    fn renomeacao_espera_o_arquivo_preso_por_um_instante() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = &Tmp::new("orq-hook", "preso").0;
        let (from, to) = (dir.join("a.json.tmp"), dir.join("a.json"));
        std::fs::write(&from, "{}").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&from).unwrap(); // só FILE_SHARE_READ
        assert!(std::fs::rename(&from, &to).is_err(), "preso, a renomeação simples falha");
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(held);
        });
        rename_retrying(&from, &to).unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "{}");
        assert!(!from.exists());
    }
}
