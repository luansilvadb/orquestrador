//! As mudanças de cada função contadas em repositórios de verdade.
use super::super::{Analisador, Config};
use super::*;
use crate::testutil::{commit_all, git, identity, write, Tmp};

/// Uma função Rust de complexidade 35; `versao` só muda um número do corpo.
fn grande(nome: &str, versao: usize) -> String {
    com_ramos(nome, 34, versao)
}

fn com_ramos(nome: &str, ramos: usize, versao: usize) -> String {
    let ramos: String = (0..ramos).map(|i| format!("    if a == {i} {{ return {i} + {versao}; }}\n")).collect();
    format!("fn {nome}(a: usize) -> usize {{\n{ramos}    a\n}}\n")
}

fn repositorio(tag: &str) -> Tmp {
    let t = Tmp::new("orq-saude", tag);
    git(&t.0, &["init", "-q", "-b", "main"]);
    identity(&t.0);
    t
}

/// Um commit de `dias` atrás.
fn commit_de(t: &Tmp, dias: u64) {
    let quando = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() - dias * SEGUNDOS_DO_DIA;
    git(&t.0, &["add", "-A"]);
    let data = format!("{quando} +0000");
    let saida = std::process::Command::new("git").current_dir(&t.0).args(["commit", "-q", "-m", "x"]).env("GIT_COMMITTER_DATE", &data).env("GIT_AUTHOR_DATE", &data).output();
    let saida = saida.unwrap();
    assert!(saida.status.success(), "{}", String::from_utf8_lossy(&saida.stderr));
}

fn dia(t: &Tmp, rev: &str) -> String {
    git(&t.0, &["log", "-1", "--date=format-local:%d/%m/%Y", "--format=%cd", rev]).trim().to_string()
}

fn cruzar_com(historico: &mut Historico, t: &Tmp, corte: usize) -> Result<Mudancas, SemHistorico> {
    let r = Analisador::novo(&t.0).analisar(&Config::default(), |_, _| {}).unwrap();
    historico.cruzar(&r.complexas, corte)
}

/// Cada função com as mudanças dela, com o corte em 1.
fn mudancas(t: &Tmp) -> Vec<(String, usize)> {
    let m = cruzar_com(&mut Historico::novo(&t.0), t, 1).unwrap();
    m.funcoes.into_iter().map(|f| (f.nome, f.mudancas)).collect()
}

#[test]
fn so_conta_o_commit_que_mudou_o_corpo() {
    let t = repositorio("hist-corpo");
    write(&t.0, "a.rs", grande("f", 0) + &grande("parada", 0));
    commit_all(&t.0, "nasce");
    for versao in 1..=3 {
        write(&t.0, "a.rs", grande("f", versao) + &grande("parada", 0));
        commit_all(&t.0, "muda f");
    }
    // Comentário, formatação e o resto do arquivo não são mudança dela.
    write(&t.0, "a.rs", format!("// oi\n{}{}struct Nova;\n", grande("f", 3).replace("    if", "  if"), grande("parada", 0)));
    commit_all(&t.0, "formata");
    let mut historico = Historico::novo(&t.0);
    let m = cruzar_com(&mut historico, &t, 100).unwrap();
    assert_eq!(m.commits, 5);
    let f = Quente {
        arquivo: "a.rs".into(), linha: 2, nome: "f".into(), complexidade: 35, mudancas: 3, simplificada: None, nasceu: Nascimento::Em(dia(&t, "HEAD")),
    };
    assert_eq!((m.funcoes.as_slice(), f.conta()), (&[f.clone()][..], 105));
    // O corte só escolhe; e duas mudanças não bastam, por mais complexa que ela seja.
    assert_eq!(cruzar_com(&mut historico, &t, 106).unwrap().funcoes, []);
    // O que está só no disco não conta como mudança, mas a linha é a do disco.
    write(&t.0, "a.rs", format!("\n\n{}", grande("f", 9)));
    let m = cruzar_com(&mut historico, &t, 100).unwrap();
    assert_eq!((m.funcoes[0].linha, m.funcoes[0].mudancas), (3, 3));
    // Só o commit novo é lido, e a conta anda.
    commit_all(&t.0, "muda mais");
    assert_eq!(cruzar_com(&mut historico, &t, 100).unwrap().funcoes[0].mudancas, 4);
}

/// A função corrigida sai da lista, e só volta se tornar a mudar tanto quanto as outras.
#[test]
fn simplificar_recomeca_a_conta() {
    let t = repositorio("hist-simplifica");
    let mut historico = Historico::novo(&t.0);
    let mut gravar = |ramos: usize, versao: usize| {
        write(&t.0, "a.rs", com_ramos("f", ramos, versao));
        commit_all(&t.0, "versão");
        let m = cruzar_com(&mut historico, &t, 1).unwrap();
        (m.funcoes.first().map(|f| (f.complexidade, f.mudancas, f.simplificada.is_some())), m.simplificadas)
    };
    for versao in 0..=2 {
        gravar(34, versao);
    }
    assert_eq!(gravar(34, 3), (Some((35, 3, false)), 0));
    // Três decisões de 35 são menos de um décimo: é uma mudança como as outras.
    assert_eq!(gravar(31, 3), (Some((32, 4, false)), 0));
    assert_eq!(gravar(24, 3), (None, 1), "simplificada, ainda complexa");
    // Crescer de novo não desfaz a simplificação, e conta como mudança.
    assert_eq!(gravar(26, 3), (None, 1));
    assert_eq!(gravar(26, 4), (None, 1));
    assert_eq!(gravar(26, 5), (Some((27, 3, true)), 0), "voltou a mudar");
    // Só no disco: a correção já vale, sem esperar o commit.
    write(&t.0, "a.rs", com_ramos("f", 20, 5));
    let m = cruzar_com(&mut historico, &t, 1).unwrap();
    assert_eq!((m.funcoes.len(), m.simplificadas), (0, 1));
    // Desfeita no disco, a função volta.
    write(&t.0, "a.rs", com_ramos("f", 26, 5));
    assert_eq!(cruzar_com(&mut historico, &t, 1).unwrap().funcoes.len(), 1);
    // Simplificada ao trocar de nome e de arquivo: segue sendo ela.
    std::fs::remove_file(t.0.join("a.rs")).unwrap();
    write(&t.0, "b.rs", com_ramos("g", 22, 5));
    commit_all(&t.0, "muda de lugar e simplifica");
    let m = cruzar_com(&mut historico, &t, 1).unwrap();
    assert_eq!((m.funcoes.len(), m.simplificadas), (0, 1));
}

#[test]
fn trocar_de_nome_ou_de_arquivo_nao_zera_a_conta() {
    let t = repositorio("hist-linhagem");
    write(&t.0, "a.rs", grande("f", 0));
    commit_all(&t.0, "nasce");
    write(&t.0, "a.rs", grande("f", 1));
    commit_all(&t.0, "muda 1");
    // Renomeada junto com uma mudança do corpo.
    write(&t.0, "a.rs", grande("g", 2));
    commit_all(&t.0, "muda 2 e renomeia");
    // Movida para outro arquivo, com o antigo ainda lá.
    write(&t.0, "a.rs", "struct Resto;\n");
    write(&t.0, "b/c.rs", grande("g", 2) + "struct Vizinha;\n");
    commit_all(&t.0, "só move");
    // O arquivo inteiro muda de nome, e no mesmo commit ela muda.
    git(&t.0, &["mv", "b/c.rs", "b/d.rs"]);
    write(&t.0, "b/d.rs", grande("g", 3) + "struct Vizinha;\n");
    commit_all(&t.0, "muda 3");
    assert_eq!(mudancas(&t), [("g".to_string(), 3)], "só mover não é mudança");
    // Movida só no disco: segue de onde estava.
    std::fs::remove_file(t.0.join("b/d.rs")).unwrap();
    write(&t.0, "e.rs", grande("g", 3));
    assert_eq!(mudancas(&t), [("g".to_string(), 3)]);
}

/// Deixar o nome antigo numa função que só chama a nova não esconde o corpo, que continuou o mesmo.
#[test]
fn a_casca_com_o_nome_antigo_nao_esconde_o_corpo() {
    let t = repositorio("hist-casca");
    for versao in 0..=3 {
        write(&t.0, "a.rs", grande("f", versao));
        commit_all(&t.0, "versão");
    }
    write(&t.0, "a.rs", "fn f(a: usize) -> usize {\n    dentro(a)\n}\n".to_string() + &grande("dentro", 3));
    commit_all(&t.0, "casca");
    assert_eq!(mudancas(&t), [("dentro".to_string(), 4)]);
}

#[test]
fn o_nascimento_se_acha_antes_da_janela_e_atraves_dos_arquivos() {
    let t = repositorio("hist-nasce");
    write(&t.0, "velho.rs", "struct Antes;\n");
    commit_de(&t, 90);
    write(&t.0, "velho.rs", "struct Antes;\n".to_string() + &grande("f", 0));
    commit_de(&t, 80);
    write(&t.0, "velho.rs", "struct Antes;\n".to_string() + &grande("f", 1));
    commit_de(&t, 70);
    write(&t.0, "velho.rs", "struct Antes;\n");
    write(&t.0, "novo.rs", grande("f", 1));
    commit_de(&t, 60);
    for versao in 2..=4 {
        write(&t.0, "novo.rs", grande("f", versao));
        commit_de(&t, 5 - versao as u64);
    }
    let m = cruzar_com(&mut Historico::novo(&t.0), &t, 100).unwrap();
    assert_eq!(m.commits, 3, "os de antes da janela não contam");
    assert_eq!((m.funcoes[0].mudancas, &m.funcoes[0].nasceu), (3, &Nascimento::Em(dia(&t, "HEAD~5"))));

    // Um clone raso que cobre a janela serve; o nascimento é que não se sabe.
    let raso = Tmp::new("orq-saude", "hist-nasce-raso");
    let origem = format!("file://{}", t.0.to_string_lossy().replace('\\', "/"));
    git(&t.0, &["clone", "-q", "--depth", "4", &origem, &raso.0.join("c").to_string_lossy()]);
    let clone = raso.0.join("c");
    let r = Analisador::novo(&clone).analisar(&Config::default(), |_, _| {}).unwrap();
    let m = Historico::novo(&clone).cruzar(&r.complexas, 100).unwrap();
    assert_eq!((m.funcoes[0].mudancas, &m.funcoes[0].nasceu), (3, &Nascimento::AntesDe(dia(&t, "HEAD~3"))));
}

#[test]
fn sem_historico_diz_por_que() {
    let t = Tmp::new("orq-saude", "hist-sem");
    write(&t.0, "a.rs", grande("f", 0));
    let motivo = |dir: &Path| Historico::novo(dir).cruzar(&[], 100).unwrap_err();
    assert_eq!(motivo(&t.0), SemHistorico::ForaDeRepositorio);
    git(&t.0, &["init", "-q", "-b", "main"]);
    identity(&t.0);
    assert_eq!(motivo(&t.0), SemHistorico::SemCommits);
    for versao in 0..=2 {
        write(&t.0, "a.rs", grande("f", versao));
        commit_all(&t.0, "versão");
    }
    // Uma pasta que o repositório de cima não versiona.
    write(&t.0, ".gitignore", "fora/\n");
    write(&t.0, "fora/x.rs", grande("f", 0));
    assert_eq!(motivo(&t.0.join("fora")), SemHistorico::ForaDeRepositorio);

    let clones = Tmp::new("orq-saude", "hist-sem-clones");
    let origem = format!("file://{}", t.0.to_string_lossy().replace('\\', "/"));
    let clone = |nome: &str, opcao: &[&str]| {
        let para = clones.0.join(nome);
        git(&t.0, &[&["-c", "protocol.file.allow=always", "clone", "-q"], opcao, &[&origem, &para.to_string_lossy()]].concat());
        para
    };
    assert_eq!(motivo(&clone("raso", &["--depth", "2"])), SemHistorico::Raso);
    git(&t.0, &["config", "uploadpack.allowFilter", "true"]);
    assert_eq!(motivo(&clone("parcial", &["--filter=blob:none"])), SemHistorico::Parcial);
}

#[test]
fn a_pasta_dentro_do_repositorio_ve_os_caminhos_dela() {
    let t = repositorio("hist-subpasta");
    for versao in 0..=3 {
        write(&t.0, "app/src/a.rs", grande("f", versao));
        write(&t.0, "fora.rs", grande("g", versao));
        commit_all(&t.0, "versão");
    }
    write(&t.0, "fora.rs", "");
    commit_all(&t.0, "só fora dela");
    let app = t.0.join("app");
    let r = Analisador::novo(&app).analisar(&Config::default(), |_, _| {}).unwrap();
    let m = Historico::novo(&app).cruzar(&r.complexas, 100).unwrap();
    assert_eq!(m.commits, 4);
    assert_eq!((m.funcoes.len(), m.funcoes[0].arquivo.as_str()), (1, "src/a.rs"));
}

#[test]
fn as_funcoes_entram_na_pasta_delas_e_as_outras_pastas_vem_depois() {
    let funcao = |arquivo: &str, complexidade| Quente {
        arquivo: arquivo.into(), linha: 1, nome: "f".into(), complexidade, mudancas: 5, simplificada: None, nasceu: Nascimento::Em("01/01/2026".into()),
    };
    let violacoes = [Modulo { funcoes: Vec::new(), ..Modulo::so_com("a", funcao("a/x.rs", 1)) }];
    let modulos = com_funcoes(&violacoes, &[funcao("b/y.rs", 40), funcao("a/x.rs", 30), funcao("a/sub/z.rs", 20), funcao("b/w.rs", 15)]);
    let lista: Vec<(&str, usize)> = modulos.iter().map(|m| (m.caminho.as_str(), m.funcoes.len())).collect();
    assert_eq!(lista, [("a", 1), ("b", 2), ("a/sub", 1)]);
}

#[test]
fn os_pares_do_log_com_nome_trocado_e_o_que_nao_e_arquivo() {
    let zeros = "0".repeat(40);
    let linhas = [
        format!("\u{1}abc 21/12/2026\0\n:100644 100644 a1 b1 M\0x.rs\0:100644 100644 a2 b2 R090\0de.rs\0para.rs\0:000000 100644 {zeros} b3 A\0novo.rs\0"),
        // Um submódulo e um apagado.
        format!(":000000 160000 {zeros} b4 A\0sub\0:100644 000000 a5 {zeros} D\0fim.rs\0\u{1}def 20/12/2026\0"),
    ];
    let commits = ler_log(linhas.concat().as_bytes());
    let ponta = |v: &Option<Versao>| v.as_ref().map(|v| format!("{} {}", v.caminho, v.blob.as_deref().unwrap_or("disco")));
    let pares: Vec<_> = commits[0].pares.iter().map(|p| (ponta(&p.antes), ponta(&p.depois))).collect();
    let par = |a: &str, d: &str| (Some(a.to_string()).filter(|a| !a.is_empty()), Some(d.to_string()).filter(|d| !d.is_empty()));
    assert_eq!(pares, [par("x.rs a1", "x.rs b1"), par("de.rs a2", "para.rs b2"), par("", "novo.rs b3"), par("", ""), par("fim.rs a5", "")]);
    assert_eq!((commits.len(), commits[1].id.as_str(), commits[1].data.as_str(), commits[1].pares.len()), (2, "def", "20/12/2026", 0));
}
