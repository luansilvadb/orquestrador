//! A referência em repositórios de verdade: o que desce, o que não sobe sozinho e os jeitos de a zerar.
use super::super::testes_conascencia::GO_MOD;
use super::*;
use crate::testutil::{commit_all, git, identity, names, write, Tmp};

/// O projeto e o que a tela guarda dele entre as rodadas.
struct Caso {
    t: Tmp,
    analisador: Analisador,
    historico: Historico,
    referencia: Referencia,
    excluidas: Vec<String>,
}

impl Caso {
    /// Um repositório com `arquivos` num commit e a referência já começada.
    fn novo(tag: &str, arquivos: &[(&str, &str)]) -> Caso {
        let t = Tmp::new("orq-saude", tag);
        git(&t.0, &["init", "-q", "-b", "main"]);
        identity(&t.0);
        let mut c = Caso::sem_git(t, arquivos);
        commit_all(&c.t.0, "começo");
        assert_eq!(c.pioras(), Vec::<String>::new(), "a primeira análise é a referência");
        c
    }

    fn sem_git(t: Tmp, arquivos: &[(&str, &str)]) -> Caso {
        for (caminho, texto) in arquivos {
            write(&t.0, caminho, texto);
        }
        Caso {
            analisador: Analisador::novo(&t.0),
            historico: Historico::novo(&t.0),
            referencia: Referencia::nova(&t.0, None),
            excluidas: Vec::new(),
            t,
        }
    }

    fn comparar(&mut self) -> Comparacao {
        let (_, medida) = self.analisador.analisar_com_medida(None, &self.excluidas, |_, _| {}).unwrap();
        self.referencia.comparar(&medida, &self.historico)
    }

    /// `<pasta>: <o quê> <números>`, com "novo" no que ainda não tem limite próprio.
    fn pioras(&mut self) -> Vec<String> {
        let c = self.comparar();
        assert_eq!(c.aviso, None);
        c.pioras.iter().map(|p| format!("{}: {} {}{}", p.pasta, p.titulo(), p.numeros(), if p.novo { " novo" } else { "" })).collect()
    }

    fn escrever(&mut self, caminho: &str, texto: &str) {
        write(&self.t.0, caminho, texto);
    }

    fn gravar(&mut self, caminho: &str, texto: &str) {
        self.escrever(caminho, texto);
        self.commit();
    }

    fn commit(&mut self) {
        commit_all(&self.t.0, "x");
    }

    fn aceitar(&mut self, qual: usize) {
        let piora = self.comparar().pioras[qual].clone();
        self.referencia.aceitar(&piora).unwrap();
    }
}

/// Uma função Rust que decide `peso`. Cada `if` é diferente, para ela se parecer só com ela mesma.
fn funcao(nome: &str, peso: usize) -> String {
    let ramos: String = (1..peso).map(|i| format!("    if a == {i} {{ return {nome}_{i}(); }}\n")).collect();
    format!("fn {nome}(a: usize) -> usize {{\n{ramos}    a\n}}\n").replace(&format!("{nome}_"), "g")
}

const NADA: Vec<String> = Vec::new();

#[test]
fn a_piora_de_um_aparece_ate_ser_desfeita() {
    let mut c = Caso::novo("ref-um", &[("a.rs", &funcao("f", 5))]);
    c.escrever("a.rs", &funcao("f", 6));
    assert_eq!(c.pioras(), [": f 5 → 6"], "antes de qualquer commit");
    c.commit();
    assert_eq!(c.pioras(), [": f 5 → 6"], "o commit não a aceita");
    c.gravar("a.rs", &funcao("f", 5));
    assert_eq!(c.pioras(), NADA);
}

#[test]
fn o_limite_desce_com_a_melhora_e_nao_volta_a_subir() {
    let mut c = Caso::novo("ref-desce", &[("a.rs", &funcao("f", 9))]);
    // Pela metade, sem commit: não é uma melhora.
    c.escrever("a.rs", &funcao("f", 2));
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 9));
    assert_eq!(c.pioras(), NADA, "o limite não desceu com o que nunca foi a um commit");

    c.gravar("a.rs", &funcao("f", 6));
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 7));
    assert_eq!(c.pioras(), [": f 6 → 7"], "7 ainda é menos que os 9 do começo");
}

#[test]
fn a_melhora_num_arquivo_vale_com_outro_por_gravar() {
    let mut c = Caso::novo("ref-parcial", &[("a.rs", &funcao("f", 9)), ("b.rs", &funcao("g", 9))]);
    c.escrever("a.rs", &funcao("f", 6));
    c.escrever("b.rs", &funcao("g", 6));
    git(&c.t.0, &["commit", "-q", "-m", "só um", "a.rs"]);
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 9));
    c.escrever("b.rs", &funcao("g", 9));
    assert_eq!(c.pioras(), [": f 6 → 9"]);
}

#[test]
fn a_decisao_levada_para_uma_macro_continua_na_conta() {
    let mut c = Caso::novo("ref-macro", &[("a.rs", "fn f(a: bool) -> u8 {\n    if a { return 1; }\n    0\n}\n")]);
    c.gravar("a.rs", "fn f(a: bool) -> u8 {\n    m!(if a { return 1; });\n    0\n}\n");
    assert_eq!(c.pioras(), NADA);
    c.gravar("a.rs", "fn f(a: bool) -> u8 {\n    m!(if a { return 1; });\n    m!(if a { return 2; });\n    0\n}\n");
    assert_eq!(c.pioras(), [": f 2 → 3"]);
}

#[test]
fn a_funcao_nova_aparece_a_partir_de_15_ate_ser_simplificada_ou_aceita() {
    let mut c = Caso::novo("ref-nova", &[("a.rs", &funcao("f", 3))]);
    c.gravar("b.rs", &(funcao("cabe", 14) + &funcao("passa", 15)));
    assert_eq!(c.pioras(), [": passa 15 novo"], "o commit não lhe dá um limite próprio");
    assert_eq!(c.comparar().pioras[0].porque().as_deref(), Some("função nova: aparece a partir de 15"));
    // A que coube já tem o dela.
    c.escrever("b.rs", &(funcao("cabe", 15) + &funcao("passa", 15)));
    assert_eq!(c.pioras(), [": cabe 14 → 15", ": passa 15 novo"]);
    c.aceitar(1);
    c.gravar("b.rs", &(funcao("cabe", 14) + &funcao("passa", 16)));
    assert_eq!(c.pioras(), [": passa 15 → 16"]);
    c.gravar("b.rs", &(funcao("cabe", 14) + &funcao("passa", 4)));
    c.pioras();
    c.escrever("b.rs", &(funcao("cabe", 14) + &funcao("passa", 5)));
    assert_eq!(c.pioras(), [": passa 4 → 5"]);
}

#[test]
fn mudar_de_nome_ou_de_arquivo_leva_o_limite() {
    let mut c = Caso::novo("ref-renomear", &[("a.rs", &(funcao("f", 12) + &funcao("fica", 2)))]);
    // De nome e de arquivo, e com um `if` a mais, ainda sem commit.
    c.escrever("a.rs", &funcao("fica", 2));
    c.escrever("b.rs", &funcao("outra", 13));
    assert_eq!(c.pioras(), [": outra 12 → 13"]);
    c.commit();
    assert_eq!(c.pioras(), [": outra 12 → 13"]);
    // O arquivo inteiro.
    git(&c.t.0, &["mv", "b.rs", "c.rs"]);
    c.commit();
    assert_eq!(c.pioras(), [": outra 12 → 13"]);
    // Com o app fechado: a referência só vê o fim.
    git(&c.t.0, &["mv", "c.rs", "d.rs"]);
    c.commit();
    c.gravar("d.rs", &funcao("terceira", 14));
    assert_eq!(c.pioras(), [": terceira 12 → 14"]);
}

#[test]
fn apagar_num_commit_e_recriar_no_outro_da_no_limite_de_antes() {
    let mut c = Caso::novo("ref-recriar", &[("a.rs", &(funcao("f", 6) + &funcao("fica", 2)))]);
    c.gravar("a.rs", &funcao("fica", 2));
    assert_eq!(c.pioras(), NADA);
    c.gravar("a.rs", &(funcao("f", 7) + &funcao("fica", 2)));
    assert_eq!(c.pioras(), [": f 6 → 7"]);
}

#[test]
fn a_melhora_de_um_branch_so_vale_onde_ela_esta() {
    let mut c = Caso::novo("ref-branch", &[("a.rs", &funcao("f", 9))]);
    git(&c.t.0, &["checkout", "-q", "-b", "melhora"]);
    c.gravar("a.rs", &funcao("f", 5));
    assert_eq!(c.pioras(), NADA);
    git(&c.t.0, &["checkout", "-q", "main"]);
    assert_eq!(c.pioras(), NADA, "o main continua com os 9 dele");
    c.gravar("a.rs", &funcao("f", 10));
    assert_eq!(c.pioras(), [": f 9 → 10"]);
    git(&c.t.0, &["reset", "-q", "--hard", "HEAD~1"]);
    git(&c.t.0, &["merge", "-q", "melhora"]);
    c.escrever("a.rs", &funcao("f", 6));
    assert_eq!(c.pioras(), [": f 5 → 6"], "com o merge, vale a melhora");
}

#[test]
fn num_commit_de_antes_da_referencia_nao_se_compara() {
    let t = Tmp::new("orq-saude", "ref-antes");
    git(&t.0, &["init", "-q", "-b", "main"]);
    identity(&t.0);
    let mut c = Caso::sem_git(t, &[("a.rs", &funcao("f", 9))]);
    c.commit();
    c.gravar("a.rs", &funcao("f", 5));
    assert_eq!(c.pioras(), NADA);
    git(&c.t.0, &["checkout", "-q", "HEAD~1"]);
    let antiga = c.comparar();
    assert_eq!(antiga.pioras, []);
    assert!(antiga.aviso.is_some_and(|a| a.contains("anterior a ela")));
    git(&c.t.0, &["checkout", "-q", "main"]);
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 6));
    assert_eq!(c.pioras(), [": f 5 → 6"], "a visita não mexeu na referência");
}

#[test]
fn reescrever_o_commit_nao_zera_a_referencia() {
    let mut c = Caso::novo("ref-amend", &[("a.rs", &funcao("f", 9))]);
    c.gravar("a.rs", &funcao("f", 5));
    assert_eq!(c.pioras(), NADA);
    c.escrever("b.rs", "struct S;\n");
    git(&c.t.0, &["add", "-A"]);
    git(&c.t.0, &["commit", "-q", "--amend", "-m", "de novo"]);
    c.escrever("a.rs", &funcao("f", 6));
    assert_eq!(c.pioras(), [": f 5 → 6"]);
    // Também o primeiro commit, o da própria referência.
    let mut c = Caso::novo("ref-amend-inicio", &[("a.rs", &funcao("f", 5))]);
    c.escrever("a.rs", &funcao("f", 6));
    git(&c.t.0, &["commit", "-q", "-a", "--amend", "-m", "de novo"]);
    assert_eq!(c.pioras(), [": f 5 → 6"]);
}

/// `app` usa dois nomes de `x`; `lib/a` usa um de `y`.
fn go() -> Vec<(&'static str, &'static str)> {
    vec![
        ("go.mod", GO_MOD),
        ("app/a.go", "package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc A() { x.F(); x.G(); y.H() }\n"),
        ("lib/a/a.go", "package a\nimport \"ex.com/app/y\"\nfunc A() { y.H() }\n"),
        ("x/x.go", "package x\nfunc F() {}\nfunc G() {}\n"),
        ("y/y.go", "package y\nfunc H() {}\nfunc I() {}\nfunc J() {}\n"),
    ]
}

#[test]
fn a_pasta_e_as_de_cima_pioram_e_se_aceitam_juntas() {
    let mut c = Caso::novo("ref-pasta", &go());
    c.gravar("lib/a/a.go", "package a\nimport \"ex.com/app/y\"\nfunc A() { y.H(); y.I() }\n");
    assert_eq!(c.pioras(), ["lib: Nomes externos 1 → 2", "lib/a: Nomes externos 1 → 2"]);
    // Uma segunda pasta em `lib`, que não é de `lib/a`: aceitar `lib/a` não a esconde em `lib`.
    c.escrever("lib/b/b.go", "package b\nimport \"ex.com/app/y\"\nfunc B() { y.J() }\n");
    assert_eq!(c.pioras(), ["lib: Nomes externos 1 → 3", "lib/a: Nomes externos 1 → 2"]);
    c.aceitar(1);
    assert_eq!(c.pioras(), ["lib: Nomes externos 2 → 3"]);
}

#[test]
fn dois_grupos_pioram_e_o_primeiro_nao() {
    let item = |nome: &str, usa: &str| (format!("p/{nome}/{nome}.go"), format!("package {nome}\nimport \"ex.com/app/p/{usa}\"\nfunc F() {{ {usa}.B() }}\n"));
    let base = |nome: &str| (format!("p/{nome}/{nome}.go"), format!("package {nome}\nfunc B() {{}}\n"));
    let mut c = Caso::novo("ref-grupos", &[("go.mod", GO_MOD), ("p/a/a.go", "package a\nfunc B() {}\n")]);
    for (caminho, texto) in [item("b", "a"), item("c", "a")] {
        c.escrever(&caminho, &texto);
    }
    // As pastas novas também aparecem, pelos nomes: num projeto deste tamanho o máximo das outras é nenhum.
    let grupos = |c: &mut Caso| c.pioras().into_iter().filter(|p| p.contains("Grupos")).collect::<Vec<_>>();
    assert_eq!(grupos(&mut c), NADA, "três itens ligados");
    for (caminho, texto) in [base("x"), item("y", "x"), item("z", "x")] {
        c.escrever(&caminho, &texto);
    }
    assert_eq!(grupos(&mut c), ["p: Grupos por import 1 → 2"]);
}

#[test]
fn trocar_nomes_por_um_curinga_aparece() {
    let mut c = Caso::novo("ref-curinga", &go());
    c.gravar("lib/a/a.go", "package a\nimport . \"ex.com/app/y\"\nfunc A() { H() }\n");
    assert_eq!(c.pioras(), ["lib: Imports curinga 0 → 1", "lib/a: Imports curinga 0 → 1"]);
}

#[test]
fn a_pasta_nova_se_compara_com_a_pior_das_outras_fora_a_que_junta_o_app() {
    let mut c = Caso::novo("ref-pasta-nova", &go());
    // `app` usa três nomes, e é a que junta o app: o máximo é o um de `lib`.
    c.gravar("nova/n.go", "package nova\nimport \"ex.com/app/y\"\nfunc N() { y.H(); y.I() }\n");
    assert_eq!(c.pioras(), ["nova: Nomes externos 2 novo"]);
    assert_eq!(c.comparar().pioras[0].porque().as_deref(), Some("pasta nova: o máximo entre as outras é 1"));
    c.gravar("nova/n.go", "package nova\nimport \"ex.com/app/y\"\nfunc N() { y.H() }\n");
    assert_eq!(c.pioras(), NADA);
    c.gravar("nova/n.go", "package nova\nimport \"ex.com/app/y\"\nfunc N() { y.H(); y.I() }\n");
    assert_eq!(c.pioras(), ["nova: Nomes externos 1 → 2"], "coube, e ficou com o limite dela");

    c.gravar("outra/o.go", "package outra\nimport . \"ex.com/app/x\"\nimport \"ex.com/app/y\"\nfunc O() { y.H(); y.I(); F() }\n");
    assert_eq!(c.pioras(), ["nova: Nomes externos 1 → 2", "outra: Nomes externos 2 novo", "outra: Imports curinga 1 novo"]);
    c.aceitar(1);
    assert_eq!(c.pioras(), ["nova: Nomes externos 1 → 2", "outra: Imports curinga 0 → 1"], "só o que se aceitou");
}

#[test]
fn a_pasta_movida_leva_o_limite() {
    let mut c = Caso::novo("ref-mover", &go());
    std::fs::create_dir_all(c.t.0.join("pacotes")).unwrap();
    std::fs::rename(c.t.0.join("lib/a"), c.t.0.join("pacotes/a")).unwrap();
    c.escrever("pacotes/a/a.go", "package a\nimport \"ex.com/app/y\"\nfunc A() { y.H(); y.I() }\n");
    let esperado = ["pacotes: Nomes externos 1 → 2", "pacotes/a: Nomes externos 1 → 2"];
    assert_eq!(c.pioras(), esperado, "antes do commit");
    c.commit();
    assert_eq!(c.pioras(), esperado);
}

#[test]
fn excluir_e_incluir_de_novo_nao_mexe_no_limite() {
    let mut c = Caso::novo("ref-excluir", &go());
    c.excluidas = vec!["y".into()];
    assert_eq!(c.pioras(), NADA);
    c.excluidas.clear();
    assert_eq!(c.pioras(), NADA, "os nomes de `y` voltam, e não são piora");
    c.excluidas = vec!["y/".into()];
    c.gravar("lib/a/a.go", "package a\nimport \"ex.com/app/x\"\nfunc A() { x.F() }\n");
    assert_eq!(c.pioras(), ["lib: Nomes externos 0 → 1", "lib/a: Nomes externos 0 → 1"], "cada conjunto tem o seu limite");
}

#[test]
fn excluir_outra_pasta_nao_esconde_o_que_ja_tinha_piorado() {
    let mut c = Caso::novo("ref-excluir-piora", &go());
    c.gravar("lib/a/a.go", "package a\nimport \"ex.com/app/y\"\nfunc A() { y.H(); y.I() }\n");
    let piorou = ["lib: Nomes externos 1 → 2", "lib/a: Nomes externos 1 → 2"];
    assert_eq!(c.pioras(), piorou);
    c.excluidas = vec!["x/".into()];
    assert_eq!(c.pioras(), piorou, "ninguém em `lib` usa `x`");
    c.excluidas = vec!["x/".into(), "y/".into()];
    assert_eq!(c.pioras(), NADA, "sem `y`, não há o que contar");
    // A pasta nova que passava do máximo não ganha um limite por isso.
    c.excluidas.clear();
    c.gravar("nova/n.go", "package nova\nimport \"ex.com/app/y\"\nfunc N() { y.H(); y.I(); y.J() }\n");
    let nova = "nova: Nomes externos 3 novo";
    assert_eq!(c.pioras(), [piorou[0], piorou[1], nova]);
    c.excluidas = vec!["app/".into()];
    assert!(c.pioras().iter().any(|p| p.starts_with("nova: ")), "{:?}", c.pioras());
}

/// Como `Caso::novo`, com a referência começada com `vendor/` fora da análise.
fn sem_vendor(tag: &str, arquivos: &[(&str, &str)]) -> Caso {
    let t = Tmp::new("orq-saude", tag);
    git(&t.0, &["init", "-q", "-b", "main"]);
    identity(&t.0);
    let mut c = Caso::sem_git(t, arquivos);
    c.excluidas = vec!["vendor/".into()];
    commit_all(&c.t.0, "começo");
    assert_eq!(c.pioras(), NADA);
    c
}

#[test]
fn a_funcao_que_ja_existia_na_pasta_reincluida_nao_e_nova() {
    let velhas = funcao("velha", 20) + &funcao("pequena", 3);
    let mut c = sem_vendor("ref-voltou", &[("a.rs", &funcao("f", 3)), ("vendor/v.rs", &velhas), ("vendor/w.rs", &funcao("antiga", 18))]);
    // De nome e de arquivo com a pasta ainda fora: é a que já havia.
    std::fs::remove_file(c.t.0.join("vendor/w.rs")).unwrap();
    c.gravar("vendor/x.rs", &funcao("trocada", 18));
    c.excluidas.clear();
    assert_eq!(c.pioras(), NADA);
    c.escrever("vendor/v.rs", &(funcao("velha", 21) + &funcao("pequena", 4)));
    c.escrever("vendor/x.rs", &funcao("trocada", 19));
    assert_eq!(c.pioras(), ["vendor: velha 20 → 21", "vendor: pequena 3 → 4", "vendor: trocada 18 → 19"]);
}

#[test]
fn a_funcao_criada_na_pasta_depois_que_ela_saiu_continua_nova() {
    let mut c = sem_vendor("ref-voltou-nova", &[("vendor/v.rs", &funcao("velha", 20))]);
    // Com a pasta ainda fora: uma no arquivo que havia, com commit, e outra num arquivo novo, sem.
    c.gravar("vendor/v.rs", &(funcao("velha", 20) + &funcao("cedo", 15)));
    c.escrever("vendor/w.rs", &funcao("solta", 16));
    c.excluidas.clear();
    assert_eq!(c.pioras(), ["vendor: cedo 15 novo", "vendor: solta 16 novo"]);
    // E com ela já de volta.
    c.gravar("vendor/x.rs", &funcao("tarde", 17));
    assert_eq!(c.pioras(), ["vendor: cedo 15 novo", "vendor: solta 16 novo", "vendor: tarde 17 novo"]);
}

#[test]
fn excluir_e_reincluir_nao_esconde_a_funcao_nova() {
    let mut c = Caso::novo("ref-voltou-piora", &[("a.rs", &funcao("f", 3)), ("vendor/v.rs", &funcao("velha", 3))]);
    c.gravar("vendor/v.rs", &(funcao("velha", 3) + &funcao("passa", 15)));
    let passa = ["vendor: passa 15 novo"];
    assert_eq!(c.pioras(), passa);
    c.excluidas = vec!["vendor/".into()];
    // Um registro com a pasta fora, num commit em que a função já existe.
    c.gravar("a.rs", &funcao("f", 2));
    assert_eq!(c.pioras(), NADA);
    c.excluidas.clear();
    assert_eq!(c.pioras(), passa);
}

#[test]
fn a_funcao_nova_levada_para_a_pasta_reincluida_continua_nova() {
    let mut c = sem_vendor("ref-voltou-movida", &[("a.rs", &funcao("f", 3)), ("vendor/v.rs", &funcao("velha", 20))]);
    // A melhora de `f` registra um commit em que `passa` já existe, fora de `vendor/`.
    c.gravar("a.rs", &(funcao("f", 2) + &funcao("passa", 15)));
    assert_eq!(c.pioras(), [": passa 15 novo"]);
    c.escrever("a.rs", &funcao("f", 2));
    c.gravar("vendor/v.rs", &(funcao("velha", 20) + &funcao("passa", 15)));
    c.excluidas.clear();
    assert_eq!(c.pioras(), ["vendor: passa 15 novo"]);
}

#[test]
fn a_funcao_nova_de_uma_pasta_excluida_depois_continua_nova_na_reincluida() {
    let arquivos = [("a.rs", funcao("f", 3)), ("lib/l.rs", funcao("g", 3)), ("vendor/v.rs", funcao("velha", 20))];
    let mut c = sem_vendor("ref-voltou-de-lib", &arquivos.each_ref().map(|(a, t)| (*a, t.as_str())));
    c.gravar("lib/l.rs", &(funcao("g", 3) + &funcao("passa", 15)));
    assert_eq!(c.pioras(), ["lib: passa 15 novo"]);
    c.excluidas.push("lib/".into());
    // Um registro com `lib/` também fora, num commit em que `passa` ainda está lá.
    c.gravar("a.rs", &funcao("f", 2));
    assert_eq!(c.pioras(), NADA);
    c.escrever("lib/l.rs", &funcao("g", 3));
    c.gravar("vendor/v.rs", &(funcao("velha", 20) + &funcao("passa", 15)));
    c.excluidas.clear();
    assert_eq!(c.pioras(), ["vendor: passa 15 novo"]);
}

#[test]
fn a_pasta_que_voltou_sem_limite_para_as_funcoes_se_acerta_sozinha() {
    let mut c = sem_vendor("ref-voltou-antiga", &[("vendor/v.rs", &(funcao("velha", 20) + &funcao("pequena", 3)))]);
    c.excluidas.clear();
    c.comparar();
    // O que se gravava antes: das funções da pasta que voltava, só as que cabiam. E o app reaberto.
    let eventos = c.referencia.eventos.as_mut().unwrap().iter_mut().filter(|e| e.excluidas.is_empty());
    eventos.flat_map(|e| e.funcoes.values_mut()).for_each(|f| f.retain(|_, valor| *valor <= FUNCAO_NOVA));
    c.referencia.anterior = None;
    assert_eq!(c.pioras(), NADA);
    c.escrever("vendor/v.rs", &(funcao("velha", 21) + &funcao("pequena", 3)));
    assert_eq!(c.pioras(), ["vendor: velha 20 → 21"]);
}

#[test]
fn sem_git_a_pasta_reincluida_vale_o_dia_so_na_primeira_comparacao() {
    let arquivos = [("a.rs", funcao("f", 3)), ("vendor/v.rs", funcao("velha", 20))];
    let mut c = Caso::sem_git(Tmp::new("orq-saude", "ref-voltou-sem-git"), &arquivos.each_ref().map(|(a, t)| (*a, t.as_str())));
    c.excluidas = vec!["vendor/".into()];
    assert_eq!(c.pioras(), NADA);
    c.excluidas.clear();
    assert_eq!(c.pioras(), NADA);
    c.escrever("vendor/v.rs", &(funcao("velha", 21) + &funcao("depois", 15)));
    let esperado = ["vendor: velha 20 → 21", "vendor: depois 15 novo"];
    assert_eq!(c.pioras(), esperado);
    c.excluidas = vec!["vendor/".into()];
    assert_eq!(c.pioras(), NADA);
    c.excluidas.clear();
    assert_eq!(c.pioras(), esperado);
}

#[test]
fn a_pasta_reincluida_depois_de_o_commit_sumir_nao_e_erro() {
    let mut c = sem_vendor("ref-voltou-amend", &[("vendor/v.rs", &funcao("velha", 20))]);
    let antes = git(&c.t.0, &["rev-parse", "HEAD"]);
    c.escrever("b.rs", "struct S;\n");
    git(&c.t.0, &["add", "-A"]);
    git(&c.t.0, &["commit", "-q", "--amend", "-m", "de novo"]);
    // Como depois de um `git gc`: o commit de antes já não está no repositório.
    git(&c.t.0, &["reflog", "expire", "--expire=now", "--all"]);
    git(&c.t.0, &["prune", "--expire=now"]);
    assert!(c.historico.arquivos_em(antes.trim()).is_err());
    c.excluidas.clear();
    assert_eq!(c.pioras(), NADA);
    c.escrever("vendor/v.rs", &funcao("velha", 21));
    assert_eq!(c.pioras(), ["vendor: velha 20 → 21"]);
}

#[test]
fn o_resumo_dos_eventos_nao_faz_de_uma_pasta_ja_medida_uma_que_sempre_esteve_fora() {
    let arquivos = [("a.rs", funcao("f", 9)), ("lib/l.rs", funcao("g", 3)), ("vendor/v.rs", funcao("velha", 20))];
    let mut c = sem_vendor("ref-voltou-resumo", &arquivos.each_ref().map(|(a, t)| (*a, t.as_str())));
    c.gravar("lib/l.rs", &(funcao("g", 3) + &funcao("passa", 15)));
    assert_eq!(c.pioras(), ["lib: passa 15 novo"]);
    c.excluidas = vec!["vendor/".into(), "lib/".into()];
    assert_eq!(c.pioras(), NADA);
    let eventos = c.referencia.eventos.as_mut().unwrap();
    let ultimo = eventos.last().unwrap().clone();
    eventos.resize(EVENTOS, ultimo);
    c.gravar("a.rs", &funcao("f", 5));
    assert_eq!(c.pioras(), NADA);
    assert!(c.referencia.eventos.as_ref().unwrap().len() < EVENTOS, "resumiu");
    c.excluidas.clear();
    assert_eq!(c.pioras(), ["lib: passa 15 novo"], "`vendor/` sempre esteve fora, e `lib/` não");
}

#[test]
fn sem_git_o_limite_so_muda_quando_se_aceita() {
    let mut c = Caso::sem_git(Tmp::new("orq-saude", "ref-sem-git"), &[("a.rs", &funcao("f", 5))]);
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 3));
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 6));
    assert_eq!(c.pioras(), [": f 5 → 6"]);
    c.aceitar(0);
    assert_eq!(c.pioras(), NADA);
}

#[test]
fn a_referencia_fica_no_disco_e_a_que_nao_se_entende_nao_e_trocada() {
    let mut c = Caso::novo("ref-disco", &[("a.rs", &funcao("f", 5))]);
    let dados = Tmp::new("orq-saude", "ref-disco-dados");
    c.referencia = Referencia::nova(&c.t.0, Some(&dados.0));
    assert_eq!(c.pioras(), NADA);
    c.escrever("a.rs", &funcao("f", 6));
    c.referencia = Referencia::nova(&c.t.0, Some(&dados.0));
    assert_eq!(c.pioras(), [": f 5 → 6"], "o app reaberto");

    let arquivo = dados.0.join(&names(&dados.0)[0]);
    std::fs::write(&arquivo, "{ pela metade").unwrap();
    c.referencia = Referencia::nova(&c.t.0, Some(&dados.0));
    let c1 = c.comparar();
    assert_eq!(c1.pioras, []);
    assert!(c1.aviso.is_some_and(|a| a.contains("não foi possível entender")));
    assert_eq!(std::fs::read_to_string(&arquivo).unwrap(), "{ pela metade");

    // De outra conta: os números seriam de outra coisa.
    std::fs::write(&arquivo, "{\"conta\":0,\"eventos\":[]}").unwrap();
    c.referencia = Referencia::nova(&c.t.0, Some(&dados.0));
    assert_eq!(c.pioras(), NADA);
}

#[test]
fn a_gravacao_que_falha_e_dita_e_tentada_de_novo() {
    let mut c = Caso::novo("ref-falha", &[("a.rs", &funcao("f", 5))]);
    let dados = Tmp::new("orq-saude", "ref-falha-dados");
    // Um arquivo no lugar da pasta.
    let pasta = dados.0.join("saude");
    std::fs::write(&pasta, "").unwrap();
    c.referencia = Referencia::nova(&c.t.0, Some(&pasta));
    // A leitura já diz que ali não há pasta, ou a gravação é que falha: das duas formas a pessoa sabe.
    assert!(c.comparar().aviso.is_some());
    std::fs::remove_file(&pasta).unwrap();
    assert_eq!(c.pioras(), NADA);
    assert_eq!(names(&pasta).len(), 1);
}

#[test]
fn eventos_demais_viram_um_so_com_os_mesmos_limites() {
    let mut c = Caso::novo("ref-resumo", &[("a.rs", &funcao("f", 9))]);
    c.gravar("a.rs", &funcao("f", 5));
    c.pioras();
    let eventos = c.referencia.eventos.as_mut().unwrap();
    let ultimo = eventos.last().unwrap().clone();
    eventos.resize(EVENTOS, ultimo);
    c.gravar("b.rs", &funcao("g", 3));
    c.pioras();
    assert_eq!(c.referencia.eventos.as_ref().unwrap().len(), 1);
    c.escrever("a.rs", &funcao("f", 6));
    c.escrever("b.rs", &funcao("g", 4));
    assert_eq!(c.pioras(), [": f 5 → 6", ": g 3 → 4"]);
}

#[test]
fn o_texto_do_chat_diz_o_que_piorou_e_de_onde_vem_o_limite() {
    let mut c = Caso::novo("ref-chat", &go());
    c.escrever("lib/a/a.go", "package a\nimport \"ex.com/app/y\"\nfunc A() { y.H(); y.I() }\n");
    let ramos: String = (0..14).map(|i| format!("\tif n == {i} {{ return {i} }}\n")).collect();
    c.escrever("lib/a/b.go", &format!("package a\n\nfunc B(n int) int {{\n{ramos}\treturn n\n}}\n"));
    let pioras = c.comparar().pioras;
    let modulos = com_pioras(Vec::new(), &pioras);
    let texto = super::super::texto_para_chat(&c.t.0, &super::super::Config::default(), modulos.iter().filter(|m| m.caminho == "lib/a"));
    let esperado = "Piorou desde a referência (o melhor valor que cada item já teve):\n\
        - nomes externos: 1 → 2\n\
        - complexidade de B (b.go:3): 15 (função nova: aparece a partir de 15)\n";
    assert!(texto.contains(esperado), "{texto}");
}

#[test]
fn o_que_piorou_entra_na_pasta_dele() {
    let piora = |pasta: &str| Piora { pasta: pasta.into(), medido: Medido::NomesExternos, limite: 1, atual: 2, novo: false };
    let modulos = com_pioras(vec![Modulo::sem_medidas("a")], &[piora("a"), piora("b"), piora("b")]);
    let lista: Vec<(&str, usize)> = modulos.iter().map(|m| (m.caminho.as_str(), m.pioras.len())).collect();
    assert_eq!(lista, [("a", 1), ("b", 2)]);
}
