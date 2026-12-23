//! A conta por função em cada linguagem, a impressão do que ela é e, em Rust, quem pode chamá-la.
use super::*;
use crate::ide::saude::lingua::Lingua;

/// As funções de um arquivo, como a análise as tira dele.
fn ler(caminho: &str, texto: &str) -> Funcoes {
    let lingua = Lingua::de(caminho).unwrap();
    lingua.gramatica().funcoes(caminho, texto, lingua.analisar(texto).unwrap().root_node())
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
        ("match a { 1 => b(), 2 => c(), _ => d() }", 2),
        ("match a { 1 => b(), 2 => if c { d() }, _ => {} }", 3),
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
fn as_decisoes_fora_das_funcoes_sao_do_arquivo() {
    let f = ler("a.rs", "fn f() { if a {} }\nconst X: u8 = if A { 1 } else { 2 };\n");
    assert_eq!((f.funcoes[0].decisoes, f.soltas, f.decisoes()), (1, 1, 2));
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
fn em_go_o_switch_inteiro_e_um_caminho_e_o_metodo_leva_o_tipo() {
    let texto = "package a\nfunc F(x int) {\n\tif x > 1 && x < 9 {\n\t}\n\tfor range x {\n\t}\n\tswitch x {\n\tcase 1:\n\tcase 2:\n\tdefault:\n\t}\n}\n\
                 func (t *Tipo[K]) M(v any) {\n\tswitch v.(type) {\n\tcase int:\n\t}\n\tselect {\n\tcase <-c:\n\t}\n\tgo func() {\n\t\tif v == nil {\n\t\t}\n\t}()\n}\n\
                 var raiz = &Comando{Rodar: func() {\n\tif x {\n\t}\n}}\n";
    assert_eq!(contas("a.go", texto), [("F".to_string(), 5), ("Tipo.M".to_string(), 4), ("raiz".to_string(), 2)]);
}

#[test]
fn em_ts_a_funcao_guardada_num_nome_e_dele() {
    let texto = "export function f(a) { if (a) {} for (const x of a) {} while (a) {} do {} while (a); return a ? 1 : 2; }\n\
                 const seta = (a) => a && b || c;\nconst Tela = memo(() => { const x = useMemo(() => a ?? b); return x; });\n\
                 class C { m() { switch (a) { case 1: case 2: break; default: } } campo = () => { a ||= b; }; }\n\
                 export default function () { if (a) {} }\nconst dado = 1;\n";
    let esperado = [("f", 6), ("seta", 3), ("Tela", 2), ("C.m", 2), ("C.campo", 2), ("default", 2)];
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

/// A impressão da última função do arquivo.
fn impressao(caminho: &str, texto: &str) -> (u64, u32) {
    let funcoes = ler(caminho, texto).funcoes;
    let funcao = funcoes.last().unwrap();
    (funcao.impressao, funcao.fichas)
}

#[test]
fn a_impressao_e_do_que_a_funcao_faz_e_nao_do_nome_nem_da_forma() {
    let uma = impressao("a.rs", "fn f(a: u8) { b(a); if a > 1 { c(a, a) } }");
    assert_eq!(uma, impressao("b.rs", "/// Doc.\npub(crate) fn g(\n    a: u8,\n) {\n    // comenta\n    b(a);\n    if a > 1 {\n        c(a, a)\n    }\n}\n"));
    assert_ne!(uma, impressao("a.rs", "fn f(a: u8) { b(a); if a > 2 { c(a, a) } }"));
    assert_ne!(uma, impressao("a.rs", "async fn f(a: u8) { b(a); if a > 1 { c(a, a) } }"));
    assert_eq!(impressao("a.ts", "function f(a) { return a + 1; }"), impressao("a.js", "export function g(a) {\n  return a + 1;\n}\n"));
    assert_ne!(impressao("a.js", "function f() { return 'a b'; }"), impressao("a.js", "function f() { return 'ab'; }"));
}

/// Duas funções que só diferem na de dentro não são iguais.
#[test]
fn a_funcao_de_dentro_faz_parte_da_de_fora() {
    let fora = |dentro: &str| {
        let f = ler("a.rs", &format!("fn fora() {{ a(); {dentro} b(); }}"));
        f.funcoes[0].impressao
    };
    assert_eq!(fora("fn d() { x() }"), fora("fn d() {\n x() }"));
    assert_ne!(fora("fn d() { x() }"), fora("fn d() { y() }"));
    assert_ne!(fora("fn d() { x() }"), fora("fn e() { x() }"));
}

#[test]
fn so_e_livre_a_que_nao_e_de_um_tipo_nem_de_outra() {
    let livres = |caminho: &str, texto: &str| -> Vec<String> { ler(caminho, texto).funcoes.into_iter().filter(|f| f.livre).map(|f| f.chave).collect() };
    let rust = "fn a() { fn b() {} }\nimpl T { fn c() {} }\nimpl X for T { fn d() {} }\ntrait Y { fn e() {} }\nmod m { fn g() {} }\n";
    assert_eq!(livres("a.rs", rust), ["a", "m::g"]);
    assert_eq!(livres("a.go", "package a\nfunc F() {}\nfunc (t T) M() {}\nvar v = func() {}\n"), ["F"]);
    let ts = "function a() { const b = () => 1; }\nconst c = () => 2;\nclass D { e() {} }\nconst g = { h() {}, i: () => 3 };\nconst J = memo(() => 4);\n";
    assert_eq!(livres("a.ts", ts), ["a", "c"]);
}

#[test]
fn em_rust_se_sabe_quem_pode_chamar_e_se_o_nome_aparece_de_novo() {
    let texto = "fn so_aqui() {}\npub fn de_fora() {}\npub(crate) fn do_pacote() {}\n#[inline]\n#[must_use]\nfn com_atributo() {}\n#[no_mangle]\nfn exportada() {}\n\
                 impl T { pub fn metodo() {} }\nimpl X for T { fn do_trait() {} }\n#[wasm_bindgen]\nimpl U { pub fn entregue() {} }\n\
                 fn chamada() { chamada() }\n/// chama a `so_aqui`\nfn em_texto() { println!(\"{do_pacote}\") }\n#[serde(default = \"com_atributo\")]\nstruct S;\n";
    let f = ler("a.rs", texto);
    let de = |f: &Funcao| (ultimo_nome(&f.chave).to_string(), f.alcance, f.nome_unico);
    use Alcance::{Incerto, Projeto, Publico};
    let esperado = [
        ("so_aqui", Projeto, true),
        ("de_fora", Publico, true),
        ("do_pacote", Projeto, false),
        ("com_atributo", Projeto, false),
        ("exportada", Incerto, true),
        ("metodo", Publico, true),
        ("do_trait", Incerto, true),
        ("entregue", Incerto, true),
        ("chamada", Projeto, false),
        ("em_texto", Projeto, true),
    ];
    assert_eq!(f.funcoes.iter().map(de).collect::<Vec<_>>(), esperado.map(|(nome, alcance, unico)| (nome.to_string(), alcance, unico)));
    assert!(f.nomes.is_sorted() && f.nomes.contains(&marca("serde")) && !f.nomes.contains(&marca("chama")));
    // Do que a gramática não entendeu não se sabe o que é nome: nada ali é dado por único.
    assert!(ler("a.rs", "fn a() {}\nfn ruim( { a ) }\n").funcoes.iter().all(|f| !f.nome_unico));
}
