//! As fotos do Git que o app tira do projeto na abertura da sessão e da cópia de cada lote (`copia.rs`) no começo e no fim
//! dele. Comparadas, elas dizem o que é da sessão e o que cada lote mudou, sem depender do relato de ninguém: só aquele lote
//! trabalha na cópia, então o que muda nela é dele.
use crate::ide::git;
use crate::proc;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

/// Quantas linhas cada lista de arquivos mostra; o resto vira uma linha de contagem.
pub(super) const MAX_LINHAS: usize = 200;
const SEM_RESPOSTA: &str = "(o Git não respondeu a tempo)";

/// O `conteudo` de um caminho que é uma pasta (um repositório dentro do projeto).
const PASTA: &str = "(pasta)";

/// Um arquivo alterado na pasta de trabalho: o `XY` do `git status --porcelain` e o hash do conteúdo, que é vazio
/// quando o arquivo não existe e `PASTA` quando o caminho é uma pasta (um repositório dentro do projeto).
#[derive(Clone, Debug, PartialEq)]
pub struct Sujo {
    pub xy: String,
    pub conteudo: String,
}

impl Sujo {
    /// O caminho é uma pasta: um repositório dentro do projeto.
    pub fn e_pasta(&self) -> bool {
        self.conteudo == PASTA
    }
}

/// O estado do repositório num instante.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Foto {
    /// O hash do HEAD; vazio sem commit.
    pub head: String,
    /// `refs/remotes/*` -> hash.
    pub remotos: BTreeMap<String, String>,
    /// Os arquivos que o `git status` dá como alterados, pelo caminho relativo com "/".
    pub sujos: BTreeMap<String, Sujo>,
}

/// A foto de um projeto: a do repositório, ou a linha que diz por que não há.
#[derive(Clone, Debug, PartialEq)]
pub enum Git {
    Repo(Foto),
    Sem(String),
}

impl Git {
    fn foto(&self) -> Option<&Foto> {
        match self {
            Git::Repo(foto) => Some(foto),
            Git::Sem(_) => None,
        }
    }
}

/// Fotografa `dir` com um prazo só para todos os comandos do Git: um Git travado (um `core.fsmonitor` preso, por
/// exemplo) não segura o lote além dele.
pub fn fotografar(dir: &Path, prazo: Duration) -> Git {
    if dir.as_os_str().is_empty() {
        return Git::Sem("(sem projeto)".into());
    }
    let fim = Instant::now() + prazo;
    let rodar = |args: &[&str], entrada: &[u8]| proc::git_com_prazo_entrada(dir, args, entrada, fim.saturating_duration_since(Instant::now()));
    let Some(topo) = rodar(git::TOPO, b"") else { return Git::Sem(SEM_RESPOSTA.into()) };
    match git::modo_de(dir, topo) {
        Ok(git::Modo::Repo) => {}
        Ok(git::Modo::NoRepo) => return Git::Sem("(sem Git: a pasta não é um repositório Git)".into()),
        Ok(git::Modo::NoGit) => return Git::Sem("(sem Git: o Git não foi encontrado neste computador)".into()),
        Ok(git::Modo::RepoAbove(root)) => {
            return Git::Sem(format!("(sem Git: a pasta está dentro do repositório {root}, que não é a raiz do projeto)"))
        }
        Err(why) => return Git::Sem(format!("(o Git falhou: {why})")),
    }
    match ler(dir, &rodar) {
        Some(Ok(foto)) => Git::Repo(foto),
        Some(Err(why)) => Git::Sem(format!("(o Git falhou: {why})")),
        None => Git::Sem(SEM_RESPOSTA.into()),
    }
}

/// Um comando do Git com a entrada padrão, dentro do prazo da foto: `None` quando ele estourou.
type Rodar<'a> = &'a dyn Fn(&[&str], &[u8]) -> Option<Result<String, proc::Falha>>;

/// As partes da foto de um repositório. `None` quando um comando estourou o prazo.
fn ler(dir: &Path, rodar: Rodar) -> Option<Result<Foto, String>> {
    let status = match rodar(&["status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames"], b"")? {
        Ok(status) => status,
        Err(why) => return Some(Err(why.into())),
    };
    // Sem commit, o `rev-parse` falha: o HEAD fica vazio.
    let head = rodar(&["rev-parse", "-q", "--verify", "HEAD"], b"")?.map(|h| h.trim().to_string()).unwrap_or_default();
    let remotos = rodar(&["for-each-ref", "--format=%(refname) %(objectname)", "refs/remotes"], b"")?
        .map(|s| s.lines().filter_map(|l| l.split_once(' ')).map(|(r, h)| (r.to_string(), h.to_string())).collect())
        .unwrap_or_default();
    let mut sujos: BTreeMap<String, Sujo> = parse_status(&status)
        .into_iter()
        .map(|(xy, path)| (path, Sujo { xy, conteudo: String::new() }))
        .collect();
    // Um stat por caminho, na ordem de `sujos`: ele diz quem leva hash (arquivo) e quem é pasta.
    let tipos: Vec<Option<std::fs::FileType>> =
        sujos.keys().map(|p| std::fs::metadata(dir.join(p)).ok().map(|m| m.file_type())).collect();
    // O hash do conteúdo, num `hash-object` só e sem os filtros (o conteúdo como está no disco): é ele que diz se o lote
    // mexeu num arquivo que já estava alterado. Caminho com quebra de linha não passa pelo `--stdin-paths` e fica sem.
    let arquivos: Vec<String> = sujos.keys().zip(&tipos)
        .filter(|(p, tipo)| !p.contains('\n') && tipo.is_some_and(|t| t.is_file()))
        .map(|(p, _)| p.clone())
        .collect();
    if !arquivos.is_empty() {
        let entrada: String = arquivos.iter().map(|p| format!("{p}\n")).collect();
        match rodar(&["hash-object", "--no-filters", "--stdin-paths"], entrada.as_bytes())? {
            Ok(hashes) => {
                for (path, hash) in arquivos.iter().zip(hashes.lines()) {
                    sujos.get_mut(path).unwrap().conteudo = hash.trim().to_string();
                }
            }
            Err(why) => return Some(Err(why.into())),
        }
    }
    for (sujo, tipo) in sujos.values_mut().zip(&tipos) {
        if sujo.conteudo.is_empty() && tipo.is_some_and(|t| t.is_dir()) {
            sujo.conteudo = PASTA.into();
        }
    }
    Some(Ok(Foto { head, remotos, sujos }))
}

/// `XY caminho` de cada registro do `status --porcelain=v1 -z --no-renames`. A pasta de um repositório aninhado vem com
/// "/" no fim, que sai.
fn parse_status(out: &str) -> Vec<(String, String)> {
    out.split('\0')
        .filter(|r| r.len() > 3)
        .map(|r| (r[..2].to_string(), r[3..].trim_end_matches('/').to_string()))
        .collect()
}

/// Os caminhos cujo conteúdo é diferente nas duas fotos, inclusive os que só estão alterados numa delas.
fn mudados(antes: &Foto, depois: &Foto) -> BTreeSet<String> {
    antes.sujos.keys().chain(depois.sujos.keys())
        .filter(|p| antes.sujos.get(*p).map(|s| &s.conteudo) != depois.sujos.get(*p).map(|s| &s.conteudo))
        .cloned()
        .collect()
}

/// As chaves cujo valor difere entre os dois mapas, inclusive as que só estão num deles.
fn diferentes<'a>(a: &'a BTreeMap<String, String>, b: &'a BTreeMap<String, String>) -> BTreeSet<&'a String> {
    a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).collect()
}

/// Os primeiros `MAX_LINHAS` itens e quantos ficaram de fora.
pub(super) fn cortar<T>(itens: &[T]) -> (&[T], usize) {
    let n = itens.len().min(MAX_LINHAS);
    (&itens[..n], itens.len() - n)
}

/// Até `MAX_LINHAS` caminhos numa linha (`a, b`), depois a contagem do que ficou de fora.
pub(super) fn resumo<'a>(paths: impl Iterator<Item = &'a String>) -> String {
    let paths: Vec<&str> = paths.map(String::as_str).collect();
    let (mostrados, resto) = cortar(&paths);
    let nomes = mostrados.join(", ");
    if resto > 0 { format!("{nomes} (e mais {resto})") } else { nomes }
}

/// A linha de um arquivo: o `XY` de agora, ou a marca de que ele já não tem alteração.
pub(super) fn linha(agora: &Foto, path: &str) -> String {
    match agora.sujos.get(path) {
        Some(sujo) => format!("{} {path}\n", sujo.xy),
        None => format!("-- {path} (sem alteração agora)\n"),
    }
}

/// Até `MAX_LINHAS` linhas da lista, depois a contagem do que ficou de fora.
fn lista<'a>(agora: &Foto, paths: impl Iterator<Item = &'a String>) -> String {
    let paths: Vec<&String> = paths.collect();
    let (mostrados, resto) = cortar(&paths);
    let mut out: String = mostrados.iter().map(|p| linha(agora, p)).collect();
    if resto > 0 {
        let _ = writeln!(out, "(… e mais {resto} arquivos; rode git status para ver todos)");
    }
    out
}

/// Os arquivos de `quais` cujo conteúdo mudou entre as duas fotos, numa linha (`a, b`); `None` sem mudança ou sem uma delas.
pub fn alterados_entre(antes: &Git, depois: &Git, quais: &[String]) -> Option<String> {
    let mut paths = mudados(antes.foto()?, depois.foto()?);
    paths.retain(|p| quais.contains(p));
    (!paths.is_empty()).then(|| resumo(paths.iter()))
}

/// Se o lote alterou alguma coisa entre as fotos do começo e do fim: um arquivo ou o HEAD. Sem uma das fotos não dá
/// para saber, e conta como alterado.
pub fn lote_alterou(inicio: &Git, fim: &Git) -> bool {
    match (inicio.foto(), fim.foto()) {
        (Some(antes), Some(depois)) => antes.head != depois.head || !mudados(antes, depois).is_empty(),
        _ => true,
    }
}

pub(super) fn curto(hash: &str) -> &str {
    if hash.is_empty() { "(sem commit)" } else { &hash[..hash.len().min(7)] }
}

fn arquivos(n: usize) -> String {
    if n == 1 { "1 arquivo".into() } else { format!("{n} arquivos") }
}

/// A seção GIT do resultado de um lote: as fotos do `inicio` e do `fim` dizem o que ele mudou.
pub fn secao(inicio: &Git, fim: &Git) -> String {
    let mut out = String::from("--- GIT ---\n");
    let depois = match fim {
        Git::Repo(depois) => depois,
        Git::Sem(motivo) => return out + motivo + "\n",
    };
    let antes = match inicio {
        Git::Repo(antes) => antes,
        Git::Sem(motivo) => {
            let _ = writeln!(out, "git status agora (sem a foto do começo do lote: {motivo}):");
            return out + &lista(depois, depois.sujos.keys());
        }
    };
    let do_lote = mudados(antes, depois);
    out += "alterados por este lote:\n";
    out += &if do_lote.is_empty() { "(nada)\n".to_string() } else { lista(depois, do_lote.iter()) };
    // A cópia de um lote retomado já vem com o trabalho de antes.
    let anteriores = depois.sujos.keys().filter(|p| !do_lote.contains(*p)).count();
    if anteriores > 0 {
        let _ = writeln!(out, "já alterados nesta cópia antes de este lote continuar, intocados: {}", arquivos(anteriores));
    }
    let remotos: Vec<String> = diferentes(&antes.remotos, &depois.remotos)
        .into_iter()
        .map(|r| {
            let nome = r.strip_prefix("refs/remotes/").unwrap_or(r);
            let hash = |f: &Foto| f.remotos.get(r).map_or("(nenhum)", |h| curto(h)).to_string();
            format!("{nome} {} -> {}", hash(antes), hash(depois))
        })
        .collect();
    if !remotos.is_empty() {
        let _ = writeln!(out, "remotos: mudaram durante o lote: {}", remotos.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{commit_all, git, identity, write, Tmp};

    const PRAZO: Duration = Duration::from_secs(30);

    fn repo(tag: &str) -> Tmp {
        let tmp = Tmp::new("orq-foto", tag);
        git(&tmp.0, &["init", "-q", "-b", "main"]);
        identity(&tmp.0);
        write(&tmp.0, "a.txt", "a");
        write(&tmp.0, "b.txt", "b");
        write(&tmp.0, "c.txt", "c");
        commit_all(&tmp.0, "base");
        tmp
    }

    fn foto(dir: &Path) -> Git {
        fotografar(dir, PRAZO)
    }

    #[test]
    fn foto_traz_head_sujos_com_hash_e_remotos() {
        let r = repo("partes");
        let d = &r.0;
        write(d, "a.txt", "a2");
        write(d, "novo.txt", "n");
        std::fs::remove_file(d.join("c.txt")).unwrap();
        write(d, "b.txt", "b2");
        git(d, &["add", "b.txt"]);
        git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let Git::Repo(f) = foto(d) else { panic!("é repositório") };
        assert_eq!(f.head, git(d, &["rev-parse", "HEAD"]).trim());
        let xy: Vec<(&str, &str)> = f.sujos.iter().map(|(p, s)| (p.as_str(), s.xy.as_str())).collect();
        assert_eq!(xy, [("a.txt", " M"), ("b.txt", "M "), ("c.txt", " D"), ("novo.txt", "??")]);
        assert_eq!(f.sujos["a.txt"].conteudo, git(d, &["hash-object", "a.txt"]).trim());
        assert_eq!(f.sujos["c.txt"].conteudo, "", "apagado não tem conteúdo");
        assert_eq!(f.remotos.keys().collect::<Vec<_>>(), ["refs/remotes/origin/main"]);
    }

    #[test]
    fn pasta_fora_de_repositorio_da_so_o_motivo() {
        let tmp = Tmp::new("orq-foto", "sem-repo");
        let fim = foto(&tmp.0);
        assert_eq!(fim, Git::Sem("(sem Git: a pasta não é um repositório Git)".into()));
        assert_eq!(secao(&fim, &fim), "--- GIT ---\n(sem Git: a pasta não é um repositório Git)\n");
    }

    /// O que a cópia já trazia não conta como do lote; o que ele mexeu, sim, inclusive num arquivo que já estava alterado.
    #[test]
    fn secao_separa_o_lote_do_que_a_copia_ja_trazia() {
        let r = repo("secao");
        let d = &r.0;
        write(d, "a.txt", "de antes");
        write(d, "b.txt", "de antes");
        let inicio = foto(d);
        write(d, "b.txt", "de antes e mexido");
        write(d, "novo.txt", "n");
        assert_eq!(
            secao(&inicio, &foto(d)),
            "--- GIT ---\nalterados por este lote:\n M b.txt\n?? novo.txt\n\
             já alterados nesta cópia antes de este lote continuar, intocados: 1 arquivo\n"
        );
    }

    #[test]
    fn lote_sem_mudanca_diz_nada() {
        let r = repo("nada");
        let f = foto(&r.0);
        assert_eq!(secao(&f, &f), "--- GIT ---\nalterados por este lote:\n(nada)\n");
    }

    /// Um push durante o lote aparece como fato, sem barrar nada.
    #[test]
    fn push_durante_o_lote_aparece() {
        let r = repo("push");
        let d = &r.0;
        git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let inicio = foto(d);
        let antes = git(d, &["rev-parse", "HEAD"]).trim().to_string();
        write(d, "a.txt", "a2");
        commit_all(d, "do agente");
        let depois = git(d, &["rev-parse", "HEAD"]).trim().to_string();
        git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let texto = secao(&inicio, &foto(d));
        assert!(texto.contains(&format!("remotos: mudaram durante o lote: origin/main {} -> {}\n", &antes[..7], &depois[..7])), "{texto}");
    }

    #[test]
    fn arquivo_que_volta_ao_head_aparece_sem_alteracao() {
        let r = repo("volta");
        let d = &r.0;
        write(d, "a.txt", "pendente");
        let inicio = foto(d);
        write(d, "a.txt", "a");
        let texto = secao(&inicio, &foto(d));
        assert!(texto.contains("alterados por este lote:\n-- a.txt (sem alteração agora)\n"), "{texto}");
    }

    #[test]
    fn sem_a_foto_do_comeco_sai_o_status_inteiro_com_o_motivo() {
        let r = repo("sem-inicio");
        write(&r.0, "a.txt", "a2");
        let fim = foto(&r.0);
        let texto = secao(&Git::Sem(SEM_RESPOSTA.into()), &fim);
        assert_eq!(texto, "--- GIT ---\ngit status agora (sem a foto do começo do lote: (o Git não respondeu a tempo)):\n M a.txt\n");
    }

    #[test]
    fn lista_corta_em_200_e_conta_o_resto() {
        let r = repo("muitos");
        let inicio = foto(&r.0);
        for n in 0..203 {
            write(&r.0, &format!("n{n:03}.txt"), "x");
        }
        let texto = secao(&inicio, &foto(&r.0));
        assert!(texto.contains("?? n199.txt\n(… e mais 3 arquivos; rode git status para ver todos)\n"), "{texto}");
        assert!(!texto.contains("n200.txt"));
    }

    #[test]
    fn status_cru_e_lido_pelo_formato() {
        assert_eq!(parse_status(" M a.txt\0?? sub/\0"), [(" M".to_string(), "a.txt".to_string()), ("??".into(), "sub".into())]);
    }
}
