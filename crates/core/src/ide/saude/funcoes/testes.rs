//! A conta por função em cada linguagem, o que muda num corpo e quem é usado como função.
use super::super::leitores;
use super::*;
use std::sync::Arc;

/// As funções de um arquivo, como a análise as tira dele.
fn ler(caminho: &str, texto: &str) -> Arc<Funcoes> {
    let leitores = leitores();
    let leitor = leitores.iter().find(|l| l.extensoes().iter().any(|e| caminho.ends_with(&format!(".{e}")))).unwrap();
    leitor.extrair(caminho, texto).funcoes
}

/// De cada função, a chave e a complexidade.
fn contas(caminho: &str, texto: &str) -> Vec<(String, u32)> {
    ler(caminho, texto).funcoes.iter().map(|f| (f.chave.clone(), f.complexidade())).collect()
}

fn de_rust(corpo: &str) -> u32 {
    let contas = contas("a.rs", &format!("fn f() {{ {corpo} }}"));
    assert_eq!(contas.len(), 1, "{corpo}");
    contas[0].1
}

#[test]
fn em_rust_cada_caminho_a_mais_conta_um() {
    for (corpo, complexidade) in [
        ("", 1),
        ("if a { b() }", 2),
        ("if a { b() } else if c { d() } else { e() }", 3),
        ("if let Some(x) = a { x() }", 2),
        ("while a { b() }", 2),
        ("while let Some(x) = a() { x() }", 2),
        ("for x in a { x() }", 2),
        ("let Some(x) = a else { return };", 2),
        ("let x = a;", 1),
        ("match a { 1 => b(), 2 => c(), _ => d() }", 3),
        ("match a { x => b() }", 1),
        ("match a { x if x > 1 => b(), _ => d() }", 3),
        ("a && b || c;", 3),
        ("if let Some(x) = a && x.b() { c() }", 3),
        // O `?`, o `loop`, a referência dupla e a closure sem parâmetros não são caminhos.
        ("a()?; loop { b() }", 1),
        ("let x: &&str = &&a; let y = || b();", 1),
        // A closure é da função em volta.
        ("a.map(|x| if x { 1 } else { 2 });", 2),
    ] {
        assert_eq!(de_rust(corpo), complexidade, "{corpo}");
    }
}

#[test]
fn a_funcao_com_nome_dentro_de_outra_conta_a_parte() {
    let texto = "fn fora() { if a {} fn dentro() { if b {} if c {} } }\nimpl<T> Tipo<T> { fn m(&self) { if a {} } }\n\
                 impl fmt::Display for Tipo<u8> { fn m(&self) {} }\nmod x { trait T { fn padrao() { if a {} } fn sem_corpo(); } }\n\
                 #[cfg(windows)] fn dupla() {}\n#[cfg(unix)] fn dupla() { if a {} }\n";
    let esperado = [
        ("fora", 2), ("fora::dentro", 3), ("Tipo::m", 2), ("Tipo<fmt::Display>::m", 1), ("x::T::padrao", 2), ("dupla", 1), ("dupla#2", 2),
    ];
    assert_eq!(contas("a.rs", texto), esperado.map(|(chave, n)| (chave.to_string(), n)));
    assert_eq!(nome_da_chave("Tipo<fmt::Display>::m#2"), "Tipo::m");
    assert_eq!((ultimo_nome("Tipo<fmt::Display>::m#2"), ultimo_nome("Tipo.m"), ultimo_nome("f")), ("m", "m", "f"));
}

#[test]
fn as_decisoes_das_macros_e_as_soltas_ficam_fora_das_funcoes() {
    let f = ler("a.rs", "fn f() { vec![if a && b { 1 } else { 2 }]; }\nconst X: u8 = if A { 1 } else { 2 };\nmacro_rules! m { ($a:expr) => { while $a {} } }\n");
    assert_eq!((f.funcoes[0].decisoes, f.soltas, f.decisoes()), (0, 1, 1));
    // O `if`, o `&&` e o `while`; o `=>` da regra é dela.
    assert_eq!(f.em_macros, 3);
}

#[test]
fn o_que_so_existe_nos_testes_nao_e_do_projeto() {
    let texto = "#[cfg(test)]\nmod testes;\n#[cfg(test)]\npub mod apoio;\nmod normal;\nfn f() { if a {} }\n\
                 #[cfg(test)]\nmod t { fn ajuda() { if a {} } #[test] fn x() {} }\n#[test]\nfn solto() { if a {} }\n\
                 #[cfg(not(test))]\nfn de_verdade() {}\n#[cfg(feature = \"test\")]\nfn com_nome_parecido() {}\n#[inline]\nfn g() {}\n";
    let f = ler("src/a.rs", texto);
    let de_teste: Vec<(&str, bool)> = f.funcoes.iter().map(|f| (f.chave.as_str(), f.de_teste)).collect();
    let esperado = [
        ("f", false), ("t::ajuda", true), ("t::x", true), ("solto", true), ("de_verdade", false), ("com_nome_parecido", false), ("g", false),
    ];
    assert_eq!(de_teste, esperado);
    assert_eq!(f.decisoes(), 1);
    assert_eq!(f.modulos_de_teste, ["src/a/testes", "src/a/apoio"]);
    assert_eq!(ler("src/a/mod.rs", texto).modulos_de_teste, ["src/a/testes", "src/a/apoio"]);
    assert_eq!(ler("lib.rs", texto).modulos_de_teste, ["testes", "apoio"]);
    assert!(ler("a.rs", "#![cfg(test)]\nfn f() {}\n").funcoes[0].de_teste);
}

#[test]
fn as_linhas_que_so_existem_nos_testes() {
    let em_teste = |texto: &str| {
        let f = ler("a.rs", texto);
        (1..=texto.lines().count() as u32).filter(|&linha| f.em_teste(linha)).collect::<Vec<_>>()
    };
    let texto = "use a::A;\n#[cfg(test)]\nuse b::B;\nuse c::C;\n#[cfg(test)]\n#[path = \"x.rs\"]\nmod x;\n#[cfg(test)]\nmod t {\n    use d::D;\n}\n#[cfg(not(test))]\nuse e::E;\n";
    assert_eq!(em_teste(texto), [3, 7, 9, 10, 11]);
    assert_eq!(em_teste("mod t {\n    #![cfg(test)]\n    use a::A;\n}\nuse b::B;\n"), [1, 2, 3, 4]);
    assert_eq!(em_teste("#![cfg(test)]\nuse a::A;\nuse b::B;\n"), [1, 2, 3]);
}

#[test]
fn em_go_conta_cada_case_e_o_metodo_leva_o_tipo() {
    let texto = "package a\nfunc F(x int) {\n\tif x > 1 && x < 9 {\n\t}\n\tfor range x {\n\t}\n\tswitch x {\n\tcase 1:\n\tcase 2:\n\tdefault:\n\t}\n}\n\
                 func (t *Tipo[K]) M(v any) {\n\tswitch v.(type) {\n\tcase int:\n\t}\n\tselect {\n\tcase <-c:\n\t}\n\tgo func() {\n\t\tif v == nil {\n\t\t}\n\t}()\n}\n\
                 var raiz = &Comando{Rodar: func() {\n\tif x {\n\t}\n}}\n";
    assert_eq!(contas("a.go", texto), [("F".to_string(), 6), ("Tipo.M".to_string(), 4), ("raiz".to_string(), 2)]);
}

#[test]
fn em_ts_a_funcao_guardada_num_nome_e_dele() {
    let texto = "export function f(a) { if (a) {} for (const x of a) {} while (a) {} do {} while (a); return a ? 1 : 2; }\n\
                 const seta = (a) => a && b || c;\nconst Tela = memo(() => { const x = useMemo(() => a ?? b); return x; });\n\
                 class C { m() { switch (a) { case 1: case 2: break; default: } } campo = () => { a ||= b; }; }\n\
                 export default function () { if (a) {} }\nconst dado = 1;\n";
    let esperado = [("f", 6), ("seta", 3), ("Tela", 2), ("C.m", 3), ("C.campo", 2), ("default", 2)];
    for caminho in ["a.ts", "a.tsx", "a.js"] {
        assert_eq!(contas(caminho, texto), esperado.map(|(chave, n)| (chave.to_string(), n)), "{caminho}");
    }
    // O `?.` e o `catch` não contam.
    assert_eq!(contas("a.ts", "function f() { try { a?.b(); } catch (e) {} }"), [("f".to_string(), 1)]);
}

#[test]
fn a_funcao_que_a_gramatica_nao_entende_fica_marcada() {
    let f = ler("a.rs", "fn boa() { if a {} }\nfn ruim() { if a { ) } }\n");
    assert!(!f.funcoes[0].com_erro);
    assert!(f.funcoes.iter().any(|f| f.com_erro), "{f:?}");
}

/// A pilha de uma thread não aguentaria a recursão.
#[test]
fn codigo_muito_aninhado_nao_estoura_a_pilha() {
    let fundo = 20_000;
    let soma = format!("function f() {{ return {}1{}; }}", "(".repeat(fundo), ")".repeat(fundo));
    assert_eq!(contas("a.js", &soma).len(), 1);
}

fn corpo(texto: &str) -> Corpo {
    corpos(&super::super::rust::Rust, "a.rs", texto).pop().unwrap()
}

#[test]
fn formatar_e_comentar_nao_e_mudar() {
    let antes = corpo("fn f(a: u8) { b(a); if a > 1 { c(a, a) } }");
    let formatada = corpo("/// Doc.\nfn f(\n    a: u8,\n) {\n    // comenta\n    b(a);\n    if a > 1 {\n        c(a, a)\n    }\n}\n");
    assert_eq!(antes, formatada);
    let mudada = corpo("fn f(a: u8) { b(a); if a > 2 { c(a, a) } }");
    assert_ne!(antes.texto, mudada.texto);
    let outra = corpo("fn g() { let x = novo(); x.abrir(); x.fechar(); }");
    assert!(antes.semelhanca(&mudada) > 0.7, "{}", antes.semelhanca(&mudada));
    assert!(antes.semelhanca(&outra) < 0.3, "{}", antes.semelhanca(&outra));
    assert!(antes.semelhanca(&antes) == 1. && antes.proporcao(&outra) <= 1.);
}

fn usos_de(caminho: &str, texto: &str, nomes: &[&str]) -> Vec<usize> {
    let leitores = leitores();
    let leitor = leitores.iter().find(|l| l.extensoes().iter().any(|e| caminho.ends_with(&format!(".{e}")))).unwrap();
    let achados = usos(leitor.as_ref(), caminho, texto, &nomes.iter().copied().collect());
    nomes.iter().map(|nome| achados.get(*nome).copied().unwrap_or(0)).collect()
}

#[test]
fn so_conta_o_nome_usado_como_funcao() {
    let texto = "use m::repassada;\nfn definida() {}\nfn f() {\n    chamada(); x.metodo(1); T::associada(); m::caminho::<u8>();\n    a.map(passada); a.map(Self::passada_do_tipo);\n    \
                 let variavel = 1; variavel + 1; x.campo;\n    vec![na_macro(1)];\n    chamada();\n}\n#[test]\nfn t() { chamada(); }\n";
    let nomes = ["chamada", "metodo", "associada", "caminho", "passada", "passada_do_tipo", "na_macro", "definida", "repassada", "variavel", "campo"];
    assert_eq!(usos_de("a.rs", texto, &nomes), [2, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0]);
    assert_eq!(usos_de("a.go", "package a\nfunc F() { G(); x.H(); go I(J); k := 1; _ = k }\n", &["F", "G", "H", "I", "J", "k"]), [0, 1, 1, 1, 1, 0]);
    let tsx = "const A = () => <B onClick={abrir}>{lista(1)}</B>;\nexport { sair };\n";
    assert_eq!(usos_de("a.tsx", tsx, &["A", "B", "abrir", "lista", "sair"]), [0, 1, 1, 1, 0]);
}
