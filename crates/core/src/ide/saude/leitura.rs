//! A leitura do disco: o carimbo que diz se um arquivo mudou, o texto com as recusas da pesquisa e o trabalho em
//! várias threads.
use crate::ide::files;
use crate::ide::search::SkipReason;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

/// Tamanho e data de modificação: iguais aos da rodada anterior, o arquivo não é relido.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Carimbo {
    tamanho: u64,
    modificado: Option<SystemTime>,
}

impl Carimbo {
    pub(super) fn tamanho(&self) -> u64 {
        self.tamanho
    }
}

/// O carimbo de `rel`, ou `None` quando não é um arquivo do projeto: apagado da pasta (o Git ainda lista o rastreado) ou
/// uma pasta (submódulo, repositório aninhado).
pub(super) fn carimbo(dir: &Path, rel: &str) -> Option<Carimbo> {
    let meta = std::fs::symlink_metadata(dir.join(rel)).ok()?;
    (!meta.is_dir()).then(|| Carimbo { tamanho: meta.len(), modificado: meta.modified().ok() })
}

/// O texto de `rel`, sem BOM, com as recusas e o teto da pesquisa. `base` é o projeto canonizado (`files::base_projeto`).
pub(super) fn ler(dir: &Path, base: &Result<PathBuf, String>, rel: &str) -> Result<String, SkipReason> {
    // Link ou junção em qualquer parte do caminho levaria a ler o que está fora do projeto.
    files::plain_em(dir, base, rel, false).map_err(|_| SkipReason::NotFile)?;
    let arquivo = std::fs::File::open(dir.join(rel)).map_err(|_| SkipReason::Unreadable)?;
    if arquivo.metadata().map_err(|_| SkipReason::Unreadable)?.len() > files::MAX_FILE {
        return Err(SkipReason::TooLarge);
    }
    let bytes = files::ler_ate(arquivo, files::MAX_FILE).map_err(|_| SkipReason::Unreadable)?;
    match files::classificar(&bytes, files::MAX_FILE) {
        files::Texto::Grande => Err(SkipReason::TooLarge),
        files::Texto::Binario => Err(SkipReason::Binary),
        files::Texto::Lido { utf8: None, .. } => Err(SkipReason::NotUtf8),
        files::Texto::Lido { utf8: Some(texto), .. } => Ok(texto.to_string()),
    }
}

/// Roda `f` em cada item, em várias threads, e devolve as respostas na ordem dos itens. `pronto` roda na thread que
/// chamou, a cada item feito, com quantos já saíram.
pub(super) fn em_paralelo<T: Sync, R: Send>(itens: &[T], f: impl Fn(&T) -> R + Sync, mut pronto: impl FnMut(usize)) -> Result<Vec<R>, String> {
    let threads = std::thread::available_parallelism().map_or(1, NonZeroUsize::get).min(itens.len());
    let proximo = AtomicUsize::new(0);
    let (envio, recebo) = std::sync::mpsc::channel();
    let mut saidas: Vec<Option<R>> = itens.iter().map(|_| None).collect();
    let falhou = std::thread::scope(|escopo| {
        let trabalhadores: Vec<_> = (0..threads)
            .map(|_| {
                let (envio, proximo, f) = (envio.clone(), &proximo, &f);
                escopo.spawn(move || loop {
                    let i = proximo.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = itens.get(i) else { break };
                    if envio.send((i, f(item))).is_err() {
                        break;
                    }
                })
            })
            .collect();
        drop(envio);
        for (feitos, (i, saida)) in recebo.iter().enumerate() {
            saidas[i] = Some(saida);
            pronto(feitos + 1);
        }
        // Junta todas antes de responder: o pânico de uma vira erro, não derruba a thread de quem chamou.
        trabalhadores.into_iter().map(|t| t.join().is_err()).fold(false, |a, b| a | b)
    });
    match saidas.into_iter().collect::<Option<Vec<R>>>() {
        Some(saidas) if !falhou => Ok(saidas),
        _ => Err("Falha interna ao ler os arquivos do projeto.".into()),
    }
}
