//! Quanto cada arquivo mudou, pelo Git. Só dá a ordem do que simplificar: o que mais se mexe vem antes.
use crate::proc;
use std::collections::HashMap;
use std::path::Path;

/// Em quantos commits dos últimos 30 dias cada arquivo mudou. Vazio sem histórico: a ordem fica a da complexidade.
pub(super) fn por_arquivo(dir: &Path) -> HashMap<String, u32> {
    let args = ["log", "--since=30.days", "--no-merges", "--no-renames", "--name-only", "-z", "--relative", "--no-show-signature", "--format=", "--", "."];
    let mut mudancas = HashMap::new();
    for arquivo in proc::git_saida(dir, &args).unwrap_or_default().split(['\0', '\n']).filter(|a| !a.is_empty()) {
        *mudancas.entry(arquivo.to_string()).or_default() += 1;
    }
    mudancas
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::testutil::{commit_all, git, identity, write, Tmp};

    #[test]
    fn conta_os_commits_de_cada_arquivo_da_pasta() {
        let t = Tmp::new("orq-saude", "mudancas");
        assert!(por_arquivo(&t.0).is_empty(), "sem repositório");
        git(&t.0, &["init", "-q"]);
        identity(&t.0);
        for versao in ["1", "2", "3"] {
            write(&t.0, "app/ação.rs", versao);
            write(&t.0, "fora.rs", versao);
            if versao == "2" {
                write(&t.0, "app/b.rs", versao);
            }
            commit_all(&t.0, versao);
        }
        let esperado = HashMap::from([("ação.rs".to_string(), 3), ("b.rs".to_string(), 1)]);
        assert_eq!(por_arquivo(&t.0.join("app")), esperado);
    }
}
