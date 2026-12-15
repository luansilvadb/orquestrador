//! O commit do `commitar`, do lado do app: entra exatamente o que estava limpo na abertura da sessão e está alterado
//! agora, pela foto da sessão (`foto.rs`). O que já estava alterado antes da sessão fica de fora, mesmo que a sessão o
//! tenha mexido: o app não separa com segurança as linhas de antes das da sessão, e a resposta diz quais ficaram.
use crate::core::foto::{self, Git};
use crate::proc;
use std::path::Path;
use std::time::Duration;

/// O prazo do `git add` e do `git commit`, que rodam os hooks do projeto.
const PRAZO: Duration = Duration::from_secs(5 * 60);
const MAX_LINHAS: usize = 200;

/// Faz o commit das mudanças desta sessão em `dir` com `mensagem`, gravada em `arquivo_msg` para o `-F`. Devolve o texto
/// para o orquestrador e a foto depois do commit; `Err` diz por que não houve commit.
pub fn commitar(dir: &Path, sessao: &Git, mensagem: &str, arquivo_msg: &Path) -> Result<(String, Git), String> {
    let Git::Repo(antes) = sessao else {
        let Git::Sem(motivo) = sessao else { unreachable!() };
        return Err(format!("Sem a foto da abertura da sessão {motivo}, o app não sabe o que é desta sessão; nada foi commitado."));
    };
    let agora = match foto::fotografar(dir, foto_prazo()) {
        Git::Repo(agora) => agora,
        Git::Sem(motivo) => return Err(format!("Nada foi commitado: {motivo}")),
    };
    let (mut incluir, mut pendentes, mut pastas) = (Vec::new(), Vec::new(), Vec::new());
    for (path, sujo) in &agora.sujos {
        match antes.sujos.get(path) {
            Some(de_antes) if de_antes.conteudo != sujo.conteudo => pendentes.push(path.clone()),
            Some(_) => {}
            // Um repositório dentro do projeto viraria submódulo sem querer.
            None if sujo.conteudo == "(pasta)" => pastas.push(path.clone()),
            None => incluir.push(path.clone()),
        }
    }
    let mut nota = String::new();
    if !pendentes.is_empty() {
        nota += &format!("não incluídos, pendentes de antes da sessão e mexidos nela: {}\n", resumo(&pendentes));
    }
    if !pastas.is_empty() {
        nota += &format!("não incluídos, repositórios dentro do projeto: {}\n", resumo(&pastas));
    }
    if incluir.is_empty() {
        return Err(format!("Nada desta sessão para commitar.\n{nota}").trim_end().to_string());
    }
    std::fs::write(arquivo_msg, mensagem.as_bytes()).map_err(|e| format!("A mensagem não pôde ser gravada em {}: {e}", arquivo_msg.display()))?;
    let caminhos: Vec<u8> = incluir.iter().flat_map(|p| p.bytes().chain([0])).collect();
    let msg = arquivo_msg.to_string_lossy();
    // `add -A` também registra o apagado; o `commit` com caminhos leva só eles, e o que mais estiver no índice fica lá.
    for args in [
        &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"][..],
        &["commit", "-q", "-F", &msg, "--pathspec-from-file=-", "--pathspec-file-nul"][..],
    ] {
        match proc::git_com_prazo_entrada(dir, args, &caminhos, PRAZO) {
            Some(Ok(_)) => {}
            Some(Err(why)) => return Err(format!("git {} falhou; o commit não foi feito: {}", args[0], String::from(why))),
            None => return Err(format!("git {} não respondeu a tempo; confira com git status e git log.", args[0])),
        }
    }
    let depois = foto::fotografar(dir, foto_prazo());
    let head = match &depois {
        Git::Repo(f) => f.head.chars().take(7).collect(),
        Git::Sem(_) => "(desconhecido)".to_string(),
    };
    let lista: String = incluir.iter().take(MAX_LINHAS).map(|p| format!("{} {p}\n", agora.sujos[p].xy)).collect();
    let resto = if incluir.len() > MAX_LINHAS { format!("(… e mais {})\n", incluir.len() - MAX_LINHAS) } else { String::new() };
    Ok((format!("Commit {head} com {} arquivo(s):\n{lista}{resto}{nota}", incluir.len()), depois))
}

fn resumo(paths: &[String]) -> String {
    let nomes: Vec<&str> = paths.iter().take(MAX_LINHAS).map(String::as_str).collect();
    let resto = paths.len().saturating_sub(MAX_LINHAS);
    if resto > 0 { format!("{} (e mais {resto})", nomes.join(", ")) } else { nomes.join(", ") }
}

fn foto_prazo() -> Duration {
    Duration::from_secs(60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{commit_all, git, identity, write, Tmp};

    fn repo(tag: &str) -> Tmp {
        let t = Tmp::new("orq-commit-app", tag);
        git(&t.0, &["init", "-q", "-b", "main"]);
        identity(&t.0);
        for f in ["a.txt", "b.txt", "c.txt"] {
            write(&t.0, f, f);
        }
        commit_all(&t.0, "base");
        t
    }

    /// Entra o que a sessão criou, alterou e apagou; o que estava pendente antes fica de fora e é dito, e o que já estava
    /// no índice e não é da sessão continua lá, fora do commit.
    #[test]
    fn commit_leva_so_o_que_e_da_sessao() {
        let r = repo("sessao");
        let d = &r.0;
        write(d, "a.txt", "pendente antes");
        write(d, "c.txt", "pendente intocado");
        git(d, &["add", "c.txt"]);
        let sessao = foto::fotografar(d, foto_prazo());
        write(d, "a.txt", "pendente e mexido");
        write(d, "b.txt", "da sessão");
        write(d, "novo dir/n.txt", "novo");
        let (texto, depois) = commitar(d, &sessao, "Sessão: b e n\n\ncorpo", &d.join(".git").join("msg")).unwrap();
        assert!(texto.starts_with("Commit ") && texto.contains("com 2 arquivo(s):\n M b.txt\n?? novo dir/n.txt\n"), "{texto}");
        assert!(texto.ends_with("não incluídos, pendentes de antes da sessão e mexidos nela: a.txt\n"), "{texto}");
        assert_eq!(git(d, &["log", "-1", "--format=%B"]).trim(), "Sessão: b e n\n\ncorpo");
        assert_eq!(git(d, &["show", "--name-only", "--format=", "HEAD"]).trim(), "b.txt\nnovo dir/n.txt");
        assert_eq!(git(d, &["status", "--porcelain"]), " M a.txt\nM  c.txt\n", "o pendente e o índice de antes ficam");
        assert!(matches!(depois, Git::Repo(f) if !f.sujos.contains_key("b.txt")));
    }

    #[test]
    fn arquivo_apagado_pela_sessao_entra() {
        let r = repo("apagado");
        let sessao = foto::fotografar(&r.0, foto_prazo());
        std::fs::remove_file(r.0.join("b.txt")).unwrap();
        let (texto, _) = commitar(&r.0, &sessao, "Apaga b", &r.0.join(".git").join("msg")).unwrap();
        assert!(texto.contains(" D b.txt\n"), "{texto}");
        assert_eq!(git(&r.0, &["status", "--porcelain"]), "");
    }

    #[test]
    fn sem_nada_da_sessao_ou_sem_foto_nao_commita() {
        let r = repo("nada");
        write(&r.0, "a.txt", "pendente");
        let sessao = foto::fotografar(&r.0, foto_prazo());
        write(&r.0, "a.txt", "mexido");
        let msg = r.0.join(".git").join("msg");
        assert_eq!(
            commitar(&r.0, &sessao, "x", &msg).unwrap_err(),
            "Nada desta sessão para commitar.\nnão incluídos, pendentes de antes da sessão e mexidos nela: a.txt"
        );
        assert!(commitar(&r.0, &Git::Sem("(o Git não respondeu a tempo)".into()), "x", &msg).unwrap_err().contains("não sabe o que é desta sessão"));
        assert_eq!(git(&r.0, &["log", "--format=%s"]).trim(), "base");
    }
}
