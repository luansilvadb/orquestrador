//! A soma por pasta, as funções novas e as chamadas uma vez só.
use super::super::{Analisador, Config};
use crate::testutil::{write, Tmp};
use super::*;

fn analisado(t: &Tmp) -> (Analisador, Inventario) {
    let mut a = Analisador::novo(&t.0);
    a.analisar(&Config::default(), |_, _| {}).unwrap();
    let inventario = a.inventario();
    (a, inventario)
}

/// Uma função com `n` decisões.
fn com(nome: &str, n: usize) -> String {
    format!("fn {nome}() {{ {} }}\n", "if x { y(); } ".repeat(n))
}

#[test]
fn a_pasta_soma_as_subpastas_e_deixa_os_testes_fora() {
    let t = Tmp::new("orq-saude", "decisoes-soma");
    write(&t.0, "a/mod.rs", com("grande", 20) + &com("pequena", 2) + "#[cfg(test)]\nmod provas;\n");
    write(&t.0, "a/b/c.rs", com("media", 14));
    // `provas` só existe nos testes porque `a/mod.rs` o diz; o outro, pelo nome.
    write(&t.0, "a/provas.rs", com("ajuda", 40));
    write(&t.0, "a/provas/mais.rs", com("ajuda", 40));
    write(&t.0, "a/tests/x.rs", com("ajuda", 40));
    write(&t.0, "z.go", "package z\nfunc Z() {\n\tif x {\n\t}\n}\n");
    let (_, i) = analisado(&t);
    let decisoes = |maior: u32, nome: &str, soma| Decisoes { maior: Some((maior, nome.to_string())), soma, em_macros: 0 };
    assert_eq!(i.decisoes("a"), decisoes(21, "grande", 36));
    assert_eq!(i.decisoes("a/b"), decisoes(15, "media", 14));
    assert_eq!(i.decisoes(""), decisoes(21, "grande", 37));
    assert_eq!(i.decisoes("nada"), Decisoes::default());
    let complexas: Vec<(String, u32, u32)> = i.complexas().into_iter().map(|c| (c.arquivo, c.linha, c.complexidade)).collect();
    assert_eq!(complexas, [("a/b/c.rs".to_string(), 1, 15), ("a/mod.rs".to_string(), 1, 21)]);
}

#[test]
fn picotar_nao_muda_a_soma_e_as_partes_aparecem_como_novas_de_uma_chamada() {
    let t = Tmp::new("orq-saude", "decisoes-picotar");
    write(&t.0, "a/x.rs", com("tudo", 20) + &com("outra", 1));
    write(&t.0, "b/y.rs", com("mudada", 3));
    let (_, antes) = analisado(&t);
    write(&t.0, "a/x.rs", com("parte_1", 10) + &com("parte_2", 10) + "fn tudo() { parte_1(); parte_2(); usada(); usada(); }\n" + &com("outra", 1) + "fn usada() {}\n");
    // De um arquivo para outro ela não é nova, mesmo noutra pasta.
    std::fs::remove_dir_all(t.0.join("b")).unwrap();
    write(&t.0, "a/y.rs", com("mudada", 3));
    let (a, agora) = analisado(&t);
    assert_eq!((antes.decisoes("").soma, agora.decisoes("").soma), (24, 24));
    assert_eq!((antes.decisoes("a").maior.unwrap().0, agora.decisoes("a").maior.unwrap().0), (21, 11));
    let novas = agora.novas(&antes, "a");
    assert_eq!(novas, ["parte_1", "parte_2", "usada"]);
    assert_eq!(agora.novas(&antes, "b"), Vec::<&str>::new());
    assert_eq!(a.chamadas_uma_vez(&agora, &novas), Ok(2), "`usada` é chamada duas vezes");
    assert_eq!(a.chamadas_uma_vez(&agora, &[]), Ok(0));

    // Com outra `parte_1` no projeto, não se sabe de qual é a chamada.
    write(&t.0, "c/z.rs", com("parte_1", 0));
    let (a, agora) = analisado(&t);
    assert_eq!(a.chamadas_uma_vez(&agora, &novas), Ok(1));
}
