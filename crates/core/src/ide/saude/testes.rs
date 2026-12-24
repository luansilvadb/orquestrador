//! O motor num projeto de verdade, em disco: o que entra na lista, o que não entra e o que sai dela sozinho.
use super::*;
use crate::testutil::{commit_all, git, identity, write, Tmp};

fn projeto(nome: &str, arquivos: &[(&str, &str)]) -> Tmp {
    let t = Tmp::new("orq-saude", nome);
    for (arquivo, texto) in arquivos {
        write(&t.0, arquivo, texto);
    }
    t
}

fn analisar(t: &Tmp) -> Resultado {
    Analisador::novo(&t.0).analisar(|_, _| {}).unwrap()
}

fn linhas(r: &Resultado) -> Vec<String> {
    r.itens.iter().map(Item::linha).collect()
}

/// Uma função de Rust de complexidade 16.
fn densa(nome: &str) -> String {
    format!("fn {nome}(x: u8) {{\n{}}}\n", "    if x > 1 { feito(); }\n".repeat(15))
}

const SOMA: &str = "(a: u8, b: u8, c: u8) -> u8 {\n    let total = a + b + c;\n    total * 2 + a\n}\n";

#[test]
fn a_lista_vem_na_ordem_das_etapas_e_cada_item_sai_quando_e_feito() {
    let principal = format!("mod outro;\nfn main() {{ densa(1); soma(1, 2, 3); outro::total(1, 2, 3); }}\nfn feito() {{}}\nfn esquecida() {{}}\n{}fn soma{SOMA}", densa("densa"));
    let t = projeto("etapas", &[("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/main.rs", &principal), ("src/outro.rs", &format!("pub fn total{SOMA}"))]);
    let mut motor = Analisador::novo(&t.0);
    let r = motor.analisar(|_, _| {}).unwrap();
    let esperado = [
        "APAGAR       esquecida · src/main.rs:4 · ninguém usa",
        "JUNTAR       soma ×2 · src/main.rs:22, src/outro.rs:1",
        "SIMPLIFICAR  densa · src/main.rs:5 · complexidade 16, meta abaixo de 15",
    ];
    assert_eq!(linhas(&r), esperado);
    assert_eq!((r.decisoes, r.tem_testes, r.linguagem_suportada(), r.ressalvas.len()), (15, false, true, 0));
    assert_eq!(r.ferramentas.iter().map(|(f, _)| *f).collect::<Vec<_>>(), [Ferramenta::Rustc, Ferramenta::Clippy]);

    // Nada mudou: nada é relido, e a resposta é a mesma.
    let de_novo = motor.analisar(|_, _| {}).unwrap();
    assert_eq!((de_novo.diagnostico.lidos, &de_novo.itens, &de_novo.ferramentas), (0, &r.itens, &r.ferramentas));

    let limpo = principal.replace("fn esquecida() {}\n", "").replacen("    if x > 1 { feito(); }\n", "", 2).replace(&format!("fn soma{SOMA}"), "").replace("soma(1, 2, 3); ", "");
    write(&t.0, "src/main.rs", limpo);
    let r = motor.analisar(|_, _| {}).unwrap();
    assert_eq!((linhas(&r), r.diagnostico.lidos), (Vec::new(), 1));
    assert_ne!(r.ferramentas, de_novo.ferramentas);
}

#[test]
fn o_nome_citado_em_qualquer_lugar_nao_e_apontado() {
    let codigo = "fn main() { let _ = \"em_texto\"; roda!(em_macro); }\nfn em_texto() {}\nfn em_macro() {}\nfn em_pagina() {}\nfn so_no_teste() {}\nfn morta() {}\nfn em_comentario() {} // em_comentario\n\
                  #[no_mangle]\nfn entregue() {}\n";
    let t = projeto(
        "citados",
        &[("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/main.rs", codigo), ("modelos/pagina.html", "<b>{{ em_pagina() }}</b>"), ("tests/t.rs", "#[test]\nfn t() { so_no_teste() }\n")],
    );
    let mut motor = Analisador::novo(&t.0);
    let nomes = |r: &Resultado| r.itens.iter().map(|i| i.nome.clone()).collect::<Vec<_>>();
    let r = motor.analisar(|_, _| {}).unwrap();
    assert_eq!(nomes(&r), ["morta", "em_comentario"]);
    assert!(r.tem_testes);
    // A página que deixa de citar devolve a função à lista.
    write(&t.0, "modelos/pagina.html", "<b></b>");
    assert_eq!(nomes(&motor.analisar(|_, _| {}).unwrap()), ["em_pagina", "morta", "em_comentario"]);
}

#[test]
fn o_que_e_pub_so_e_apontado_quando_ninguem_de_fora_pode_usar() {
    let nomes = |arquivos: &[(&str, &str)]| {
        let t = projeto("publico", arquivos);
        analisar(&t).itens.into_iter().map(|i| i.nome).collect::<Vec<_>>()
    };
    let biblioteca = ("lib/src/lib.rs", "pub fn aberta() {}\nfn fechada() {}\n");
    let programa = ("app/src/main.rs", "fn main() {}\n");
    let raiz = ("Cargo.toml", "[workspace]\nmembers = [\"*\"]\n");
    let app = ("app/Cargo.toml", "[package]\nname = \"app\"\n");
    let so_nome = ("lib/Cargo.toml", "[package]\nname = \"lib\"\n");
    let publicada = ("lib/Cargo.toml", "[package]\nname = \"lib\"\ndescription.workspace = true\nlicense = \"MIT\"\n");
    let fechada = ("lib/Cargo.toml", "[package]\nname = \"lib\"\ndescription = \"x\"\nlicense = \"MIT\"\npublish = false\n");
    assert_eq!(nomes(&[raiz, app, programa, so_nome, biblioteca]), ["aberta", "fechada"]);
    assert_eq!(nomes(&[raiz, app, programa, fechada, biblioteca]), ["aberta", "fechada"]);
    assert_eq!(nomes(&[raiz, app, programa, publicada, biblioteca]), ["fechada"]);
    let herda = ("lib/Cargo.toml", "[package]\nname = \"lib\"\ndescription = \"x\"\nlicense = \"MIT\"\npublish.workspace = true\n");
    let proibe = ("Cargo.toml", "[workspace]\nmembers = [\"*\"]\n[workspace.package]\npublish = false\n");
    let deixa = ("Cargo.toml", "[workspace]\nmembers = [\"*\"]\n[workspace.package]\npublish = true\n");
    assert_eq!(nomes(&[proibe, app, programa, herda, biblioteca]), ["aberta", "fechada"], "o `publish` vem da raiz do workspace");
    assert_eq!(nomes(&[deixa, app, programa, herda, biblioteca]), ["fechada"]);
    assert_eq!(nomes(&[so_nome, biblioteca]), ["fechada"], "sem programa, a biblioteca é para os outros");
    assert_eq!(nomes(&[("lib/Cargo.toml", "[package]\nname = \"lib\"\n[[bin]]\nname = \"b\"\npath = \"b.rs\"\n"), biblioteca]), ["aberta", "fechada"]);
}

#[test]
fn so_se_junta_a_funcao_livre_do_programa_igual_a_igual() {
    let corpo = "(a, b) {\n  const total = a.map((x) => x * b);\n  return total.filter((x) => x > b).length;\n}\n";
    let metodo = "class C {\n  soma(a, b) { return a.map((x) => x * b).filter((x) => x > b).length; }\n}\n";
    let t = projeto(
        "juntar",
        &[
            ("a.ts", &format!("export function um{corpo}{metodo}function curta(a) {{ return a; }}\n")),
            ("b.js", &format!("// a mesma\nfunction dois{corpo}{metodo}function curta(a) {{ return a; }}\n")),
            ("c.tsx", &format!("function outra{}", corpo.replace('*', "+"))),
            ("a.test.ts", &format!("function tres{corpo}")),
            ("vendor/x.js", &format!("function quatro{corpo}")),
            ("gerado.ts", &format!("// @generated\nfunction cinco{corpo}")),
            ("examples/x.js", &format!("function seis{corpo}")),
        ],
    );
    let r = analisar(&t);
    assert_eq!(linhas(&r), ["JUNTAR       um ×2 · a.ts:1, b.js:2"]);
    assert_eq!(r.ressalvas, ["APAGAR em TypeScript/JavaScript não verificado: falta o package.json."]);
}

#[test]
fn o_arquivo_que_mais_muda_vem_antes_do_mais_complexo() {
    let t = projeto("ordem", &[("a.rs", &densa("muito").replacen("feito();", "if x > 2 {}", 9)), ("b.rs", &densa("mexida"))]);
    let nomes = |t: &Tmp| analisar(t).itens.iter().filter(|i| i.etapa == Etapa::Simplificar).map(|i| i.nome.clone()).collect::<Vec<_>>();
    assert_eq!(nomes(&t), ["muito", "mexida"], "sem Git, a mais complexa");
    git(&t.0, &["init", "-q"]);
    identity(&t.0);
    commit_all(&t.0, "um");
    write(&t.0, "b.rs", format!("// dois\n{}", densa("mexida")));
    commit_all(&t.0, "dois");
    assert_eq!(nomes(&t), ["mexida", "muito"]);
}

#[test]
fn as_ferramentas_rodam_onde_comeca_o_projeto_e_so_quando_muda_o_que_elas_leem() {
    let t = projeto(
        "ferramentas",
        &[
            ("web/package.json", "{}"),
            ("web/pacote/package.json", "{}"),
            ("web/src/a.ts", ""),
            ("tests/caso/package.json", "{}"),
            ("vendor/x/Cargo.toml", ""),
            ("motor/Cargo.toml", ""),
            ("motor/src/main.rs", "fn main() {}\n"),
            ("servico/go.mod", "module servico\n"),
            ("servico/main.go", "package main\n"),
            ("leia.md", ""),
        ],
    );
    let mut motor = Analisador::novo(&t.0);
    let r = motor.analisar(|_, _| {}).unwrap();
    assert_eq!((Ferramenta::Fallow.raizes(&r.arquivos), Ferramenta::Clippy.raizes(&r.arquivos)), (vec!["web"], vec!["motor"]));
    assert_eq!((Ferramenta::Go.raizes(&r.arquivos), r.ressalvas.len()), (vec!["servico"], 0));
    let mut assinaturas = |arquivo: &str| {
        write(&t.0, arquivo, "// mudou\n");
        let r = motor.analisar(|_, _| {}).unwrap();
        r.ferramentas.into_iter().map(|(_, a)| a).collect::<Vec<_>>()
    };
    let antes = r.ferramentas.iter().map(|(_, a)| *a).collect::<Vec<_>>();
    assert_eq!(assinaturas("leia.md"), antes);
    // O fallow, o TypeScript, o Rust, o Go, o Clippy, o go fix e o oxlint. O Go também lê o que as páginas citam dele.
    let mudaram = |a: &[u64], b: &[u64]| a.iter().zip(b).map(|(a, b)| a != b).collect::<Vec<_>>();
    let com_go = assinaturas("servico/main.go");
    assert_eq!(mudaram(&antes, &com_go), [false, false, false, true, false, true, false]);
    let com_ts = assinaturas("web/src/a.ts");
    assert_eq!(mudaram(&com_go, &com_ts), [true, true, false, true, false, false, true]);
    assert_eq!(mudaram(&com_ts, &assinaturas("motor/src/main.rs")), [false, false, true, false, true, false, false]);
}

#[test]
fn sem_ler_um_arquivo_de_rust_nao_se_diz_que_algo_nao_e_usado() {
    let t = projeto("ilegivel", &[("Cargo.toml", ""), ("src/main.rs", "fn main() {}\nfn morta() {}\n")]);
    write(&t.0, "src/latin.rs", b"// a\xe7\xe3o\n");
    let r = analisar(&t);
    assert!(r.itens.is_empty(), "{:?}", r.itens);
    assert_eq!(r.ressalvas.len(), 1);
    assert!(r.ressalvas[0].starts_with("APAGAR não verificado em Rust: src/latin.rs não foi lido ("), "{:?}", r.ressalvas);
    let sem_codigo = projeto("sem-codigo", &[("a.py", "print(1)\n")]);
    assert!(!analisar(&sem_codigo).linguagem_suportada());
}

#[test]
fn o_modulo_de_teste_noutro_arquivo_nao_conta() {
    let t = projeto(
        "modulo-de-teste",
        &[("src/main.rs", "#[cfg(test)]\nmod provas;\nfn main() {}\n"), ("src/provas.rs", &format!("mod dentro;\n{}", densa("a"))), ("src/provas/dentro.rs", &densa("b"))],
    );
    let r = analisar(&t);
    assert_eq!((linhas(&r), r.decisoes, r.tem_testes), (Vec::new(), 0, true));
}
