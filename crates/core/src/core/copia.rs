//! A cópia isolada de cada lote: um `git worktree` com o que a pasta do projeto tem agora, inclusive o que ainda não foi
//! commitado, mais o que o `.gitignore` esconde e cabe (`node_modules`, `.env`). O lote trabalha nela, e a entrega traz para
//! ela o que mudou na pasta e só então passa o resultado para lá. Nada aqui toca o índice, os commits ou as branches do
//! usuário: as fotos são commits soltos, tirados com um índice temporário.
use crate::agents::session;
use crate::platform;
use crate::proc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Quanto do que o Git ignora vai para cada cópia, no total. Um `target` de 60 GB fica de fora e é dito ao agente.
const LIMITE_IGNORADOS: u64 = 2 << 30;
/// Quantas threads copiam o que o Git ignora: um `node_modules` são dezenas de milhares de arquivos pequenos.
const COPIADORAS: usize = 8;
/// O arquivo com que uma pasta se declara cache.
const CACHE: &str = "CACHEDIR.TAG";

/// Uma cópia e a foto da pasta do projeto de que ela partiu (um commit solto), trocada a cada `atualizar`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copia {
    pub dir: PathBuf,
    pub base: String,
    /// Os arquivos que as junções deixaram com as marcas de conflito.
    #[serde(default)]
    pub conflitos: Vec<String>,
    /// Os que conflitaram sem ter onde pôr as marcas (binário, ou apagado de um dos lados) e de que ninguém foi avisado ainda. Cada
    /// um no formato do `git show`, `<foto>:<arquivo>`, que mostra o que o lote tinha antes da junção.
    #[serde(default)]
    pub sem_marcas: Vec<String>,
}

/// Um arquivo de índice temporário, apagado ao sair de escopo.
pub struct Indice(PathBuf);

impl Indice {
    /// Um nome novo dentro de `pasta`.
    pub fn novo(pasta: &Path) -> Indice {
        Indice(pasta.join(format!("{}.indice", crate::agents::hook::unique())))
    }
}

impl std::ops::Deref for Indice {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Indice {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Fotografa `dir` como um commit solto, com `indice` de índice temporário, e devolve o hash dele. O índice da pasta só é
/// lido. Com `tolerante`, o arquivo que o Git não consegue ler (preso por outro programa) fica como estava na foto; sem ele,
/// é erro.
pub fn fotografar(dir: &Path, indice: &Path, tolerante: bool) -> Result<String, String> {
    let git = |args: &[&str]| proc::git_da_copia(dir, Some(indice), args);
    let atual = proc::git_da_copia(dir, None, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
    // Partir do índice da pasta poupa ler de novo os arquivos que ele já conhece. Num repositório sem nada ele não existe.
    let _ = std::fs::remove_file(indice);
    match std::fs::copy(atual.trim(), indice) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("o índice do Git não pôde ser lido: {e}")),
        _ => {}
    }
    if let Err(e) = git(&["add", "-A", "--ignore-errors"]) {
        if !tolerante {
            return Err(e);
        }
    }
    let arvore = git(&["write-tree"])?;
    let mut args = vec!["commit-tree", arvore.trim(), "-m", "Foto do Orquestrador"];
    // Sem commit ainda, a foto não tem pai.
    let head = git(&["rev-parse", "-q", "--verify", "HEAD"]).unwrap_or_default();
    if !head.trim().is_empty() {
        args.extend(["-p", head.trim()]);
    }
    Ok(git(&args)?.trim().to_string())
}

/// Se as duas fotos têm o mesmo conteúdo.
pub fn iguais(dir: &Path, a: &str, b: &str) -> Result<bool, String> {
    let arvore = |foto: &str| proc::git_da_copia(dir, None, &["rev-parse", &format!("{foto}^{{tree}}")]);
    Ok(a == b || arvore(a)? == arvore(b)?)
}

/// Cria a cópia de `projeto` em `dir` com o conteúdo da foto `base` e o que o Git ignora e cabe. Devolve também o que não
/// veio.
pub fn criar(projeto: &Path, dir: &Path, base: String) -> Result<(Copia, Vec<String>), String> {
    let destino = dir.to_string_lossy();
    proc::git_da_copia(projeto, None, &["worktree", "add", "--quiet", "--detach", &destino, &base])?;
    let faltou = copiar_ignorados(projeto, dir, LIMITE_IGNORADOS)?;
    Ok((Copia { dir: dir.to_path_buf(), base, conflitos: Vec::new(), sem_marcas: Vec::new() }, faltou))
}

impl Copia {
    fn git(&self, args: &[&str]) -> Result<String, String> {
        proc::git_da_copia(&self.dir, None, args)
    }

    /// Volta o HEAD da cópia para a base, sem mexer nos arquivos: o que o lote commitou nela volta a aparecer como alteração, e
    /// nenhuma branch se move.
    pub fn assentar(&self) -> Result<(), String> {
        self.git(&["update-ref", "--no-deref", "HEAD", &self.base])?;
        self.git(&["reset", "--quiet", "--mixed", "--refresh"]).map(drop)
    }

    /// Traz para a cópia o que mudou na pasta do projeto desde a base, que passa a ser `pasta`, a foto dela de agora. O arquivo
    /// em conflito fica na cópia com as marcas, e em `conflitos`; o que não tem onde pô-las, em `sem_marcas`. O que uma junção
    /// anterior deixou por resolver continua na lista.
    pub fn atualizar(&mut self, pasta: &str, indice: &Path) -> Result<(), String> {
        if iguais(&self.dir, &self.base, pasta)? {
            return Ok(());
        }
        let lote = fotografar(&self.dir, indice, false)?;
        let (junta, conflitos) = proc::git_juntar(&self.dir, &self.base, pasta, &lote)?;
        proc::git_da_copia(&self.dir, Some(indice), &["read-tree", "-m", "-u", &lote, &junta])?;
        self.base = pasta.to_string();
        for arquivo in conflitos {
            if !self.marcado(&arquivo) {
                self.sem_marcas.push(format!("{}:{arquivo}", lote.get(..12).unwrap_or(&lote)));
            } else if !self.conflitos.contains(&arquivo) {
                self.conflitos.push(arquivo);
            }
        }
        self.assentar()
    }

    fn marcado(&self, arquivo: &str) -> bool {
        let marca = |bytes: Vec<u8>| bytes.split(|&b| b == b'\n').any(|l| l.starts_with(b"<<<<<<< ") || l.starts_with(b">>>>>>> "));
        std::fs::read(self.dir.join(arquivo)).is_ok_and(marca)
    }

    /// Os arquivos em conflito que ainda têm as marcas.
    pub fn sem_resolver(&self) -> Vec<String> {
        self.conflitos.iter().filter(|p| self.marcado(p)).cloned().collect()
    }

    /// Apaga a cópia e o registro dela no repositório de `projeto`.
    pub fn apagar(&self, projeto: &Path) {
        apagar(projeto, &self.dir);
    }
}

/// Passa para a pasta `projeto` o que muda de `antes`, a foto que `fotografar` acabou de tirar dela com `indice`, para
/// `depois`. O Git recusa, sem tocar em nada, se um dos arquivos mudou depois da foto.
pub fn aplicar(projeto: &Path, indice: &Path, antes: &str, depois: &str) -> Result<(), String> {
    proc::git_da_copia(projeto, Some(indice), &["read-tree", "-m", "-u", antes, depois]).map(drop)
}

/// Apaga a cópia `dir` e o registro dela no repositório de `projeto`. O que um programa ainda segura fica para a limpeza da
/// próxima abertura.
pub fn apagar(projeto: &Path, dir: &Path) {
    // A pasta sai antes, por aqui: isto desfaz junção sem tocar o alvo. O Git só esquece o registro.
    match session::remove_dir(dir) {
        Some(aviso) => eprintln!("{aviso}"),
        None => drop(proc::git_da_copia(projeto, None, &["worktree", "remove", "--force", &dir.to_string_lossy()])),
    }
}

/// Apaga da cópia `dir` as pastas que o Git ignora e se declaram cache, como a `target` do Cargo: são gigabytes que se refazem.
/// Elas saem do lugar antes, para a cópia já poder continuar; a que não sai está em uso, por um lote retomado, e fica.
pub fn largar_cache(dir: &Path) {
    for pasta in ignorados(dir).unwrap_or_default().iter().map(|i| dir.join(i)).filter(|p| p.join(CACHE).exists()) {
        let fora = dir.with_file_name(format!("{}.cache", crate::agents::hook::unique()));
        // O processo recém-morto ainda segura a pasta por um instante.
        if (0..10).any(|_| std::fs::rename(&pasta, &fora).is_ok() || { std::thread::sleep(Duration::from_millis(200)); false }) {
            session::remove_dir(&fora);
        }
    }
}

/// O que o `.gitignore` esconde em `dir`, pelos caminhos relativos, com a pasta inteira num item só.
fn ignorados(dir: &Path) -> Result<Vec<String>, String> {
    let lista = proc::git_saida(dir, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"])?;
    Ok(lista.split('\0').map(|i| i.trim_end_matches('/')).filter(|i| !i.is_empty()).map(String::from).collect())
}

/// O que há numa pasta ignorada, pelos caminhos relativos ao projeto.
#[derive(Default)]
struct Conteudo {
    pastas: Vec<PathBuf>,
    arquivos: Vec<PathBuf>,
    links: Vec<PathBuf>,
    /// As subpastas que não vão: cache ou outro repositório.
    fora: Vec<PathBuf>,
}

/// Copia para `destino` o que o `.gitignore` esconde em `projeto`, até `limite` bytes no total, e devolve o que ficou de fora:
/// o que não cabe, o que se declara cache e o que tem outro repositório dentro.
fn copiar_ignorados(projeto: &Path, destino: &Path, limite: u64) -> Result<Vec<String>, String> {
    let (mut faltou, mut livre, mut tudo) = (Vec::new(), limite, Conteudo::default());
    for item in ignorados(projeto)? {
        match levantar(projeto, Path::new(&item), livre) {
            Some((conteudo, bytes)) => {
                livre -= bytes;
                tudo.pastas.extend(conteudo.pastas);
                tudo.arquivos.extend(conteudo.arquivos);
                tudo.links.extend(conteudo.links);
                faltou.extend(conteudo.fora.iter().map(|f| f.to_string_lossy().replace('\\', "/")));
            }
            None => faltou.push(item),
        }
    }
    for pasta in &tudo.pastas {
        std::fs::create_dir_all(destino.join(pasta)).map_err(|e| format!("a pasta {} não pôde ser criada na cópia: {e}", pasta.display()))?;
    }
    let (proximo, falhas) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..COPIADORAS.min(tudo.arquivos.len()) {
            s.spawn(|| {
                while let Some(arquivo) = tudo.arquivos.get(proximo.fetch_add(1, Ordering::Relaxed)) {
                    let para = destino.join(arquivo);
                    let feito = para.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::copy(projeto.join(arquivo), &para));
                    if feito.is_err() {
                        falhas.lock().unwrap_or_else(|e| e.into_inner()).push(arquivo.to_string_lossy().replace('\\', "/"));
                    }
                }
            });
        }
    });
    faltou.extend(falhas.into_inner().unwrap_or_else(|e| e.into_inner()));
    for link in &tudo.links {
        if religar(projeto, destino, link).is_err() {
            faltou.push(link.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(faltou)
}

/// O conteúdo de `item` e quantos bytes ele tem, ou `None` se ele não deve ir: passa de `livre`, é cache ou é outro repositório
/// (copiado, ele continuaria ligado ao original). A subpasta que é uma dessas duas fica de fora sozinha e não conta nos bytes: o
/// Vitest guarda o cache dele dentro do `node_modules`.
fn levantar(projeto: &Path, item: &Path, livre: u64) -> Option<(Conteudo, u64)> {
    let (mut c, mut bytes, mut fila) = (Conteudo::default(), 0u64, vec![item.to_path_buf()]);
    while let Some(rel) = fila.pop() {
        let meta = std::fs::symlink_metadata(projeto.join(&rel)).ok()?;
        if meta.is_symlink() {
            c.links.push(rel);
        } else if meta.is_dir() {
            let caminho = projeto.join(&rel);
            if caminho.join(CACHE).exists() || caminho.join(".git").exists() {
                if rel == item {
                    return None;
                }
                c.fora.push(rel);
                continue;
            }
            fila.extend(std::fs::read_dir(caminho).ok()?.flatten().map(|e| rel.join(e.file_name())));
            c.pastas.push(rel);
        } else {
            bytes += meta.len();
            if bytes > livre {
                return None;
            }
            c.arquivos.push(rel);
        }
    }
    Some((c, bytes))
}

/// Refaz na cópia o link `rel` do projeto. O que aponta para dentro do projeto passa a apontar para dentro da cópia (os
/// pacotes do pnpm e dos workspaces do npm); o resto aponta para o mesmo lugar.
fn religar(projeto: &Path, destino: &Path, rel: &Path) -> std::io::Result<()> {
    let (de, para) = (projeto.join(rel), destino.join(rel));
    let alvo = std::fs::read_link(&de)?;
    let alvo = de.parent().unwrap_or(projeto).join(alvo);
    let texto = alvo.to_string_lossy();
    let alvo = PathBuf::from(texto.strip_prefix(r"\\?\").unwrap_or(&texto));
    let novo = match alvo.strip_prefix(projeto) {
        Ok(dentro) => destino.join(dentro),
        Err(_) => alvo,
    };
    if let Some(pasta) = para.parent() {
        std::fs::create_dir_all(pasta)?;
    }
    if std::fs::metadata(&de)?.is_dir() {
        platform::juncao(&para, &novo)
    } else {
        // O link de arquivo pede privilégio no Windows: vai o conteúdo.
        std::fs::copy(&de, &para).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{commit_all, git, identity, junction, write, Tmp};

    /// Um projeto com base commitada, um arquivo preparado, um sujo e um novo; a pasta das cópias e o índice temporário.
    struct Cena {
        _tmp: Tmp,
        projeto: PathBuf,
        copias: PathBuf,
        indice: PathBuf,
    }

    fn cena(tag: &str) -> Cena {
        let tmp = Tmp::new("orq-copia", tag);
        let (projeto, copias) = (tmp.0.join("projeto"), tmp.0.join("copias"));
        std::fs::create_dir_all(&copias).unwrap();
        write(&projeto, "a.txt", "1\n2\n3\n4\n5\n");
        write(&projeto, "preparado.txt", "x\n");
        write(&projeto, "some.txt", "x\n");
        write(&projeto, ".gitignore", "ign/\ncache/\ngrande/\n.env\n");
        git(&projeto, &["init", "-q", "-b", "main"]);
        identity(&projeto);
        commit_all(&projeto, "base");
        write(&projeto, "preparado.txt", "preparado\n");
        git(&projeto, &["add", "preparado.txt"]);
        write(&projeto, "novo.txt", "novo\n");
        Cena { indice: tmp.0.join("indice"), _tmp: tmp, projeto, copias }
    }

    impl Cena {
        fn copiar(&self, nome: &str) -> (Copia, Vec<String>) {
            let base = fotografar(&self.projeto, &self.indice, true).unwrap();
            criar(&self.projeto, &self.copias.join(nome), base).unwrap()
        }

        /// O que a entrega faz com a pasta parada: junta, e sem conflito passa para a pasta.
        fn entregar(&self, copia: &mut Copia) -> Vec<String> {
            let indice_da_copia = self.copias.join("indice");
            let pasta = fotografar(&self.projeto, &self.indice, true).unwrap();
            copia.atualizar(&pasta, &indice_da_copia).unwrap();
            let conflitos = copia.sem_resolver();
            if conflitos.is_empty() {
                let lote = fotografar(&copia.dir, &indice_da_copia, false).unwrap();
                aplicar(&self.projeto, &self.indice, &pasta, &lote).unwrap();
            }
            conflitos
        }

        fn ler(&self, nome: &str) -> String {
            std::fs::read_to_string(self.projeto.join(nome)).unwrap()
        }
    }

    /// A cópia nasce com o que ainda não tem commit, dois lotes mexem no mesmo arquivo em linhas diferentes e os dois entram,
    /// inclusive o que um deles commitou na cópia. O índice, a branch e o histórico do usuário ficam como estavam.
    #[test]
    fn dois_lotes_entram_na_pasta_sem_tocar_o_indice_do_usuario() {
        let c = cena("dois");
        let antes = (git(&c.projeto, &["diff", "--cached", "--raw"]), git(&c.projeto, &["log", "--branches", "--oneline"]));
        let ((mut um, _), (mut dois, _)) = (c.copiar("L1"), c.copiar("L2"));
        assert_eq!(std::fs::read_to_string(um.dir.join("novo.txt")).unwrap(), "novo\n");
        assert_eq!(git(&um.dir, &["status", "--porcelain"]), "", "a cópia nasce limpa");

        write(&um.dir, "a.txt", "um\n2\n3\n4\n5\n");
        write(&um.dir, "d/e/n.txt", "n\n");
        std::fs::remove_file(um.dir.join("some.txt")).unwrap();
        commit_all(&um.dir, "do agente");
        write(&dois.dir, "a.txt", "1\n2\n3\n4\ndois\n");

        assert!(c.entregar(&mut um).is_empty() && c.entregar(&mut dois).is_empty());
        assert_eq!(c.ler("a.txt"), "um\n2\n3\n4\ndois\n");
        assert_eq!(c.ler("d/e/n.txt"), "n\n");
        assert_eq!(c.ler("novo.txt"), "novo\n", "o que o usuário tinha pendente fica");
        assert!(!c.projeto.join("some.txt").exists());
        assert_eq!((git(&c.projeto, &["diff", "--cached", "--raw"]), git(&c.projeto, &["log", "--branches", "--oneline"])), antes);
        // Depois de juntar, o Git da cópia mostra só o que é daquele lote.
        assert_eq!(git(&dois.dir, &["status", "--porcelain"]), " M a.txt\n");

        um.apagar(&c.projeto);
        dois.apagar(&c.projeto);
        assert!(!um.dir.exists());
        assert_eq!(git(&c.projeto, &["worktree", "list"]).lines().count(), 1, "o registro sai junto");
    }

    /// No conflito nada chega à pasta: a cópia fica com as marcas e com a pasta de agora como base, e a entrega depois de
    /// resolvido passa.
    #[test]
    fn conflito_fica_na_copia_e_passa_depois_de_resolvido() {
        let c = cena("conflito");
        let (mut copia, _) = c.copiar("L1");
        write(&copia.dir, "a.txt", "lote\n2\n3\n4\n5\n");
        write(&c.projeto, "a.txt", "usuário\n2\n3\n4\n5\n");
        assert_eq!(c.entregar(&mut copia), ["a.txt"]);
        assert_eq!(c.ler("a.txt"), "usuário\n2\n3\n4\n5\n");
        let marcado = std::fs::read_to_string(copia.dir.join("a.txt")).unwrap();
        assert!(marcado.contains("<<<<<<<") && marcado.contains("usuário\n=======\nlote\n"), "{marcado}");
        write(&copia.dir, "a.txt", "os dois\n2\n3\n4\n5\n");
        assert!(c.entregar(&mut copia).is_empty());
        assert_eq!(c.ler("a.txt"), "os dois\n2\n3\n4\n5\n");
    }

    /// Um arquivo salvo entre a foto e a entrega não é coberto: o Git recusa e nada muda.
    #[test]
    fn arquivo_salvo_depois_da_foto_nao_e_coberto() {
        let c = cena("corrida");
        let (copia, _) = c.copiar("L1");
        write(&copia.dir, "a.txt", "lote\n");
        write(&copia.dir, "novo.txt", "lote\n");
        let lote = fotografar(&copia.dir, &c.copias.join("indice"), false).unwrap();
        let pasta = fotografar(&c.projeto, &c.indice, true).unwrap();
        write(&c.projeto, "a.txt", "salvo agora\n");
        assert!(aplicar(&c.projeto, &c.indice, &pasta, &lote).is_err());
        assert_eq!((c.ler("a.txt"), c.ler("novo.txt")), ("salvo agora\n".into(), "novo\n".into()));
    }

    /// O repositório sem nenhum commit também tem cópia e entrega.
    #[test]
    fn repositorio_sem_commit_funciona() {
        let c = cena("sem-commit");
        std::fs::remove_dir_all(c.projeto.join(".git")).unwrap();
        git(&c.projeto, &["init", "-q", "-b", "main"]);
        identity(&c.projeto);
        let (mut copia, _) = c.copiar("L1");
        write(&copia.dir, "a.txt", "lote\n");
        assert!(c.entregar(&mut copia).is_empty());
        assert_eq!(c.ler("a.txt"), "lote\n");
        assert!(c.projeto.join(".git").exists() && git(&c.projeto, &["status", "--porcelain"]).contains("?? a.txt"));
    }

    /// O que o Git ignora vai junto, menos o que não cabe, o cache e outro repositório; a junção para dentro do projeto passa a
    /// apontar para dentro da cópia, e apagar a cópia não toca o alvo das junções.
    #[test]
    fn ignorados_vao_ate_o_limite_e_as_juncoes_sao_refeitas() {
        let c = cena("ignorados");
        write(&c.projeto, ".env", "SEGREDO=1");
        write(&c.projeto, "ign/pacote/i.js", "ação");
        write(&c.projeto, "cache/CACHEDIR.TAG", "");
        write(&c.projeto, "grande/g.bin", vec![0u8; 4096]);
        let fora = c.projeto.parent().unwrap().join("fora com espaço");
        write(&fora, "f.txt", "f");
        assert!(junction(&c.projeto.join("ign").join("dentro"), &c.projeto.join("ign").join("pacote")));
        assert!(junction(&c.projeto.join("ign").join("externo"), &fora));
        let base = fotografar(&c.projeto, &c.indice, true).unwrap();
        let dir = c.copias.join("L1");
        proc::git_da_copia(&c.projeto, None, &["worktree", "add", "--quiet", "--detach", &dir.to_string_lossy(), &base]).unwrap();
        let faltou = copiar_ignorados(&c.projeto, &dir, 2048).unwrap();
        assert_eq!(faltou, ["cache", "grande"]);
        assert_eq!(std::fs::read_to_string(dir.join(".env")).unwrap(), "SEGREDO=1");
        write(&dir, "ign/pacote/i.js", "só na cópia");
        assert_eq!(std::fs::read_to_string(dir.join("ign/dentro/i.js")).unwrap(), "só na cópia", "aponta para dentro da cópia");
        assert_eq!(c.ler("ign/pacote/i.js"), "ação");
        assert_eq!(std::fs::read_to_string(dir.join("ign/externo/f.txt")).unwrap(), "f");
        Copia { dir: dir.clone(), base, conflitos: Vec::new(), sem_marcas: Vec::new() }.apagar(&c.projeto);
        assert!(!dir.exists() && fora.join("f.txt").exists() && c.projeto.join("ign/pacote/i.js").exists());
    }

    /// O conflito por resolver continua barrando depois de outra junção, que só traz o que mudou em outro arquivo.
    #[test]
    fn conflito_por_resolver_sobrevive_a_outra_juncao() {
        let c = cena("conflito-fica");
        let (mut copia, _) = c.copiar("L1");
        write(&copia.dir, "a.txt", "lote\n");
        write(&c.projeto, "a.txt", "pasta\n");
        assert_eq!(c.entregar(&mut copia), ["a.txt"]);
        write(&c.projeto, "some.txt", "mudou depois\n");
        copia.assentar().unwrap();
        assert_eq!(c.entregar(&mut copia), ["a.txt"]);
        assert_eq!(c.ler("a.txt"), "pasta\n", "as marcas não chegam à pasta");
        write(&copia.dir, "a.txt", "os dois\n");
        copia.assentar().unwrap();
        assert!(c.entregar(&mut copia).is_empty());
        assert_eq!((c.ler("a.txt"), c.ler("some.txt")), ("os dois\n".into(), "mudou depois\n".into()));
    }

    /// Binário mudado dos dois lados e arquivo que um lado apagou não têm marcas: são ditos, com o que o lote tinha ao alcance.
    #[test]
    fn conflito_sem_marcas_e_dito_e_o_do_lote_nao_se_perde() {
        let c = cena("sem-marcas");
        write(&c.projeto, "i.bin", b"a\0base");
        let (mut copia, _) = c.copiar("L1");
        write(&copia.dir, "i.bin", b"a\0lote");
        std::fs::remove_file(copia.dir.join("some.txt")).unwrap();
        write(&c.projeto, "i.bin", b"a\0pasta");
        write(&c.projeto, "some.txt", "mudou\n");
        let pasta = fotografar(&c.projeto, &c.indice, true).unwrap();
        copia.atualizar(&pasta, &c.copias.join("indice")).unwrap();
        assert!(copia.sem_resolver().is_empty());
        let nomes: Vec<&str> = copia.sem_marcas.iter().map(|s| s.split_once(':').unwrap().1).collect();
        assert_eq!(nomes, ["i.bin", "some.txt"]);
        assert_eq!(proc::git_da_copia(&copia.dir, None, &["show", &copia.sem_marcas[0]]).unwrap(), "a\0lote");
    }

    /// O cache dentro de uma pasta ignorada, como o do Vitest no `node_modules`, fica de fora sozinho, sem contar no limite, e é
    /// dito. A pasta que é cache inteira, como a `target`, não vai.
    #[test]
    fn cache_dentro_do_ignorado_fica_de_fora_sozinho() {
        let c = cena("cache-dentro");
        write(&c.projeto, "ign/pacote/i.js", "x");
        write(&c.projeto, "ign/.vite/deps/d.js", "x");
        write(&c.projeto, "ign/.vite/vitest/CACHEDIR.TAG", "");
        write(&c.projeto, "ign/.vite/vitest/r.json", vec![0u8; 4096]);
        write(&c.projeto, "cache/CACHEDIR.TAG", "");
        write(&c.projeto, "cache/c.bin", "x");
        let dir = c.copias.join("L1");
        assert_eq!(copiar_ignorados(&c.projeto, &dir, 2048).unwrap(), ["cache", "ign/.vite/vitest"]);
        assert!(dir.join("ign/pacote/i.js").exists() && dir.join("ign/.vite/deps/d.js").exists());
        assert!(!dir.join("ign/.vite/vitest").exists() && !dir.join("cache").exists());
    }

    /// A cópia guardada fica com o código e com o que custou a instalar, sem a compilação.
    #[test]
    fn largar_cache_tira_so_a_compilacao() {
        let c = cena("larga-cache");
        let (copia, _) = c.copiar("L1");
        write(&copia.dir, "a.txt", "do lote");
        write(&copia.dir, "cache/CACHEDIR.TAG", "");
        write(&copia.dir, "cache/debug/x.bin", vec![0u8; 4096]);
        write(&copia.dir, "ign/pacote/i.js", "x");
        largar_cache(&copia.dir);
        assert!(!copia.dir.join("cache").exists() && copia.dir.join("ign/pacote/i.js").exists());
        assert_eq!(std::fs::read_to_string(copia.dir.join("a.txt")).unwrap(), "do lote");
        assert_eq!(crate::testutil::names(&c.copias), ["L1"], "nada fica ao lado");
    }

    /// Outro repositório dentro de uma pasta ignorada não é copiado: ele continuaria ligado ao original. O resto dela vai.
    #[test]
    fn repositorio_dentro_do_ignorado_nao_vai() {
        let c = cena("aninhado");
        write(&c.projeto, "ign/outro/.git", "gitdir: C:/x");
        write(&c.projeto, "ign/pacote/i.js", "x");
        let (copia, faltou) = c.copiar("L1");
        assert_eq!(faltou, ["ign/outro"]);
        assert!(!copia.dir.join("ign/outro").exists() && copia.dir.join("ign/pacote/i.js").exists());
    }
}
