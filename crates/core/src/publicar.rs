//! Gravar um arquivo que outro processo (ou outra thread) lê, sem que ele o veja pela metade.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A renomeação é tentada `TENTATIVAS` vezes, com `PAUSA` entre elas: uns 1 s no total.
const TENTATIVAS: u32 = 10;
const PAUSA: Duration = Duration::from_millis(100);

/// Grava `bytes` num temporário ao lado de `destino`, força-os ao disco e o renomeia por cima, tentando de novo por um
/// instante: no Windows, um antivírus ou o indexador com o destino aberto faz a renomeação falhar. Na falha, o
/// temporário sai e o destino fica como estava.
pub fn publicar(destino: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = temporario(destino);
    let gravado = gravar(&tmp, bytes).and_then(|()| renomear(&tmp, destino));
    if gravado.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    gravado
}

/// `<destino>.<pid>-<n>.tmp`: único por processo e por chamada, para duas publicações simultâneas não dividirem o
/// temporário.
fn temporario(destino: &Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let nome = destino.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    destino.with_file_name(format!("{nome}.{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

fn gravar(tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn renomear(de: &Path, para: &Path) -> std::io::Result<()> {
    let mut tentativa = 1;
    loop {
        match std::fs::rename(de, para) {
            Err(_) if tentativa < TENTATIVAS => {
                tentativa += 1;
                std::thread::sleep(PAUSA);
            }
            feito => return feito,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tmp;

    fn nomes(dir: &Path) -> Vec<String> {
        let mut nomes: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        nomes.sort();
        nomes
    }

    #[test]
    fn grava_e_regrava_sem_deixar_temporario() {
        let dir = &Tmp::new("orq-publicar", "grava").0;
        let destino = dir.join("a.txt");
        publicar(&destino, "ação".as_bytes()).unwrap();
        publicar(&destino, b"segunda").unwrap();
        assert_eq!(std::fs::read_to_string(&destino).unwrap(), "segunda");
        assert_eq!(nomes(dir), ["a.txt"]);
    }

    /// A falha não deixa temporário e não toca o destino: aqui o destino é uma pasta, que a renomeação não substitui.
    #[test]
    fn falha_nao_deixa_temporario() {
        let dir = &Tmp::new("orq-publicar", "falha").0;
        let destino = dir.join("b.txt");
        std::fs::create_dir(&destino).unwrap();
        assert!(publicar(&destino, b"x").is_err());
        assert!(destino.is_dir());
        assert_eq!(nomes(dir), ["b.txt"]);
        // Pasta que não existe: nem o temporário chega a ser criado.
        assert!(publicar(&dir.join("sumida").join("c.txt"), b"x").is_err());
        assert_eq!(nomes(dir), ["b.txt"]);
    }

    /// Um antivírus ou o indexador com o destino aberto (sem compartilhar exclusão) faz a renomeação falhar por um
    /// instante; a nova tentativa passa quando ele solta. Preso além das tentativas, falha sem deixar temporário.
    #[cfg(windows)]
    #[test]
    fn destino_preso_espera_e_passa_ou_falha_limpo() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = &Tmp::new("orq-publicar", "preso").0;
        let destino = dir.join("a.json");
        std::fs::write(&destino, "velho").unwrap();
        let preso = || std::fs::OpenOptions::new().read(true).share_mode(1).open(&destino).unwrap(); // só FILE_SHARE_READ
        let held = preso();
        let solta = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        publicar(&destino, b"novo").unwrap();
        solta.join().unwrap();
        assert_eq!(std::fs::read_to_string(&destino).unwrap(), "novo");
        assert_eq!(nomes(dir), ["a.json"]);

        let held = preso();
        assert!(publicar(&destino, b"outro").is_err(), "preso o tempo todo, a publicação desiste");
        drop(held);
        assert_eq!(std::fs::read_to_string(&destino).unwrap(), "novo", "o destino fica como estava");
        assert_eq!(nomes(dir), ["a.json"], "sem temporário para trás");
    }
}
