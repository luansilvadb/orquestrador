//! A cópia do projeto com as marcas, que o compilador lê no lugar dele: o código de quem trabalha nele nunca é tocado.
use super::pontos::Fonte;
use crate::ide::saude::cargo::sem_gravar;
use crate::ide::saude::leitura::em_paralelo;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

/// O que está na cópia por ter vindo do projeto.
const LISTA: &str = ".saude-copiados";

pub(super) struct Copia {
    /// Onde está o que era do projeto, com os mesmos caminhos.
    pub pasta: PathBuf,
    /// Duas análises ao mesmo tempo (a da tela e a do fim do lote) mexeriam na mesma cópia. Solta sozinha, no fim.
    _trava: File,
}

impl Copia {
    /// Deixa a cópia igual ao projeto, com as marcas de `fontes`. Só escreve o que mudou: o resto o Cargo não recompila.
    pub(super) fn acertar(dir: &Path, destino: &Path, arquivos: &[String], fontes: &[Fonte]) -> Result<Copia, String> {
        let (pasta, trava) = (destino.join("copia"), destino.join("copia.trava"));
        let com_erro = |e: io::Error| sem_gravar(&pasta, &e);
        fs::create_dir_all(&pasta).map_err(com_erro)?;
        let trava = File::create(trava).map_err(com_erro)?;
        trava.lock().map_err(com_erro)?;

        tirar_os_que_sairam(&pasta, arquivos).map_err(com_erro)?;
        let marcados: HashMap<&str, &Fonte> = fontes.iter().map(|f| (f.caminho.as_str(), f)).collect();
        let copiar = |rel: &String| match marcados.get(rel.as_str()) {
            Some(fonte) => gravar_se_mudou(&pasta.join(rel), &fonte.com_marcas),
            None => copiar_se_mudou(&dir.join(rel), &pasta.join(rel)),
        };
        em_paralelo(arquivos, copiar, |_| {})?.into_iter().collect::<io::Result<()>>().map_err(com_erro)?;
        Ok(Copia { pasta, _trava: trava })
    }

    /// O caminho no projeto de um arquivo que o compilador citou; `None` é o que não veio da cópia.
    pub(super) fn relativo(&self, arquivo: &str) -> Option<String> {
        let mut limpo = PathBuf::new();
        for parte in Path::new(arquivo).components() {
            match parte {
                Component::ParentDir => drop(limpo.pop()),
                Component::CurDir => {}
                _ => limpo.push(parte),
            }
        }
        Some(limpo.strip_prefix(&self.pasta).ok()?.to_str()?.replace('\\', "/"))
    }
}

/// Tira da cópia o que não é mais do projeto: um `mod` que ficou sem arquivo tem de falhar nela como falha nele.
fn tirar_os_que_sairam(pasta: &Path, arquivos: &[String]) -> io::Result<()> {
    let ficam: HashSet<&str> = arquivos.iter().map(String::as_str).collect();
    let antes = fs::read_to_string(pasta.join(LISTA)).unwrap_or_default();
    for rel in antes.lines().filter(|rel| !ficam.contains(rel)) {
        match fs::remove_file(pasta.join(rel)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    fs::write(pasta.join(LISTA), arquivos.join("\n"))
}

fn gravar_se_mudou(para: &Path, texto: &str) -> io::Result<()> {
    if fs::read(para).is_ok_and(|atual| atual == texto.as_bytes()) {
        return Ok(());
    }
    gravar(para, texto.as_bytes())
}

/// Copia o que não é marcado. O tamanho e a data dizem se mudou; um link não se segue, porque leva para fora do projeto.
fn copiar_se_mudou(de: &Path, para: &Path) -> io::Result<()> {
    // Pode ter sido apagado desde a listagem.
    let Ok(meta) = fs::symlink_metadata(de) else { return Ok(()) };
    if !meta.is_file() {
        return Ok(());
    }
    if fs::metadata(para).is_ok_and(|atual| atual.len() == meta.len() && atual.modified().ok() >= meta.modified().ok()) {
        return Ok(());
    }
    // Sem o `fs::copy`, que levaria a data e o somente leitura: com a data antiga, o Cargo não veria a mudança.
    gravar(para, &fs::read(de)?)
}

fn gravar(para: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(pasta) = para.parent() {
        fs::create_dir_all(pasta)?;
    }
    fs::write(para, bytes)
}
