//! O que cada linguagem chama de função e de decisão. O `?` de Rust, o `?.` e o `catch` não contam: contados, puniriam o
//! jeito normal de tratar erro.
use super::{Gramatica, Nome, Papel};
use std::sync::LazyLock;
use tree_sitter::Node;

pub(in super::super) static RUST: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_rust::LANGUAGE.into(), "::", papel_rust, nomear_rust));
pub(in super::super) static GO: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_go::LANGUAGE.into(), ".", papel_go, nomear_go));
/// `.ts`, `.mts` e `.cts`; o resto é `TSX`, como em `ts::fonte`.
pub(in super::super) static TS: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), ".", papel_ts, nomear_ts));
pub(in super::super) static TSX: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_typescript::LANGUAGE_TSX.into(), ".", papel_ts, nomear_ts));

fn papel_rust(tipo: &str) -> Papel {
    match tipo {
        "line_comment" | "block_comment" => Papel::Comentario,
        "if_expression" | "while_expression" | "for_expression" => Papel::Decide,
        "let_declaration" => Papel::DecideCom("alternative"),
        "match_pattern" => Papel::DecideCom("condition"),
        "match_block" => Papel::Bracos("match_arm"),
        "&&" | "||" => Papel::Operador,
        "binary_expression" | "let_chain" => Papel::Binaria,
        "token_tree" => Papel::Fichas,
        "attribute_item" => Papel::Atributo,
        "inner_attribute_item" => Papel::AtributoDeDentro,
        "function_item" | "impl_item" | "trait_item" | "mod_item" => Papel::Nomeia,
        _ => Papel::Nada,
    }
}

fn papel_go(tipo: &str) -> Papel {
    match tipo {
        "comment" => Papel::Comentario,
        // O `default` é o caminho que sobra, como o primeiro braço de um `match`.
        "if_statement" | "for_statement" | "expression_case" | "type_case" | "communication_case" => Papel::Decide,
        "&&" | "||" => Papel::Operador,
        "binary_expression" => Papel::Binaria,
        "function_declaration" | "method_declaration" | "var_spec" => Papel::Nomeia,
        _ => Papel::Nada,
    }
}

fn papel_ts(tipo: &str) -> Papel {
    match tipo {
        "comment" | "html_comment" => Papel::Comentario,
        "if_statement" | "for_statement" | "for_in_statement" | "while_statement" | "do_statement" | "switch_case" | "ternary_expression" => {
            Papel::Decide
        }
        "&&=" | "||=" | "??=" => Papel::Decide,
        "&&" | "||" | "??" => Papel::Operador,
        "binary_expression" => Papel::Binaria,
        "function_declaration" | "generator_function_declaration" | "method_definition" | "variable_declarator" | "public_field_definition"
        | "pair" | "assignment_expression" | "export_statement" | "class_declaration" | "abstract_class_declaration" | "class"
        | "internal_module" | "module" => Papel::Nomeia,
        _ => Papel::Nada,
    }
}

fn campo<'t>(no: Node, nome: &str, texto: &'t str) -> Option<&'t str> {
    no.child_by_field_name(nome).map(|filho| &texto[filho.byte_range()])
}

fn sem_genericos(tipo: &str) -> &str {
    tipo.split('<').next().unwrap_or(tipo).trim()
}

fn nomear_rust(no: Node, texto: &str, _dentro: bool) -> Option<Nome> {
    match no.kind() {
        "function_item" => campo(no, "name", texto).map(|nome| Nome::Funcao(nome.to_string())),
        "impl_item" => {
            let tipo = sem_genericos(campo(no, "type", texto)?);
            let nome = campo(no, "trait", texto).map_or(tipo.to_string(), |de| format!("{tipo}<{}>", sem_genericos(de)));
            Some(Nome::Escopo(nome))
        }
        // O `mod x;` está noutro arquivo.
        _ => no.child_by_field_name("body").and_then(|_| campo(no, "name", texto)).map(|nome| Nome::Escopo(nome.to_string())),
    }
}

/// O nome em `mod x;`.
pub(super) fn modulo_noutro_arquivo(no: Node) -> Option<Node> {
    (no.kind() == "mod_item" && no.child_by_field_name("body").is_none()).then(|| no.child_by_field_name("name")).flatten()
}

fn nomear_go(no: Node, texto: &str, dentro: bool) -> Option<Nome> {
    let nome = campo(no, "name", texto)?;
    match no.kind() {
        "method_declaration" => {
            // `(r *Tipo[T])`: o tipo é a última palavra.
            let receptor = campo(no, "receiver", texto)?.trim_matches(['(', ')', ' ']);
            let tipo = receptor.split('[').next().unwrap_or(receptor).split([' ', '*']).rfind(|p| !p.is_empty())?;
            Some(Nome::Funcao(format!("{tipo}.{nome}")))
        }
        // `var raiz = &cobra.Command{ Run: func(…) { … } }`: sem função em volta, quem dá nome é a variável.
        "var_spec" => (!dentro && tem_funcao(no.child_by_field_name("value")?, &["func_literal"])).then(|| Nome::Funcao(nome.to_string())),
        _ => Some(Nome::Funcao(nome.to_string())),
    }
}

const FUNCOES_TS: [&str; 3] = ["arrow_function", "function_expression", "generator_function"];

fn nomear_ts(no: Node, texto: &str, dentro: bool) -> Option<Nome> {
    let e_funcao = |campo: &str| no.child_by_field_name(campo).is_some_and(|valor| FUNCOES_TS.contains(&sem_casca(valor).kind()));
    let funcao = |nome: &str| Some(Nome::Funcao(nome.trim_matches(['"', '\'', '`']).to_string()));
    match no.kind() {
        "function_declaration" | "generator_function_declaration" | "method_definition" => funcao(campo(no, "name", texto)?),
        "variable_declarator" => {
            // `const Tela = memo(() => …)`: fora de uma função, a que se passa adiante leva o nome do que se guarda. Dentro
            // de uma, o `useMemo(() => …)` é dela.
            let passada = || !dentro && no.child_by_field_name("value").is_some_and(|v| sem_casca(v).kind() == "call_expression" && tem_funcao(v, &FUNCOES_TS));
            (e_funcao("value") || passada()).then(|| campo(no, "name", texto)).flatten().and_then(funcao)
        }
        "public_field_definition" if e_funcao("value") => funcao(campo(no, "name", texto)?),
        "pair" if !dentro && e_funcao("value") => funcao(campo(no, "key", texto)?),
        "assignment_expression" if !dentro && e_funcao("right") => funcao(campo(no, "left", texto)?),
        "export_statement" if e_funcao("value") => funcao("default"),
        "class_declaration" | "abstract_class_declaration" | "class" | "internal_module" | "module" => {
            campo(no, "name", texto).map(|nome| Nome::Escopo(nome.to_string()))
        }
        _ => None,
    }
}

/// O valor sem os parênteses e as anotações de tipo em volta.
fn sem_casca(mut no: Node) -> Node {
    while matches!(no.kind(), "parenthesized_expression" | "as_expression" | "satisfies_expression" | "non_null_expression") {
        let Some(dentro) = no.named_child(0) else { break };
        no = dentro;
    }
    no
}

/// Se há uma função de um dos `tipos` em `no`.
fn tem_funcao(no: Node, tipos: &[&str]) -> bool {
    let mut cursor = no.walk();
    let mut falta = vec![no];
    while let Some(no) = falta.pop() {
        if tipos.contains(&no.kind()) {
            return true;
        }
        falta.extend(no.named_children(&mut cursor));
    }
    false
}

/// Se o nome `no` está ali como função: chamado (`f(…)`, `x.f(…)`, `T::f(…)`, `<F />`), ou passado adiante (`map(f)`,
/// `Self::f`). Uma variável de mesmo nome passada adiante também conta: a conta erra para mais usos, nunca para menos.
pub(super) fn usa_como_funcao(no: Node) -> bool {
    let Some(mut acima) = no.parent() else { return false };
    if acima.kind() == "token_tree" {
        return no.next_sibling().is_some_and(|depois| depois.kind() == "token_tree" && depois.child(0).is_some_and(|c| c.kind() == "("));
    }
    let mut nome = no;
    let com_caminho = [("scoped_identifier", "name"), ("field_expression", "field"), ("member_expression", "property"), ("selector_expression", "field")];
    let caminho = com_caminho.iter().find(|(tipo, _)| *tipo == acima.kind());
    if let Some((_, campo)) = caminho {
        if acima.child_by_field_name(campo) != Some(no) {
            return false;
        }
        nome = acima;
        let Some(seguinte) = acima.parent() else { return false };
        acima = seguinte;
    }
    if acima.kind() == "generic_function" {
        nome = acima;
        let Some(seguinte) = acima.parent() else { return false };
        acima = seguinte;
    }
    match acima.kind() {
        "call_expression" => acima.child_by_field_name("function") == Some(nome),
        "arguments" | "argument_list" | "jsx_expression" => true,
        "jsx_opening_element" | "jsx_self_closing_element" => acima.child_by_field_name("name") == Some(nome),
        // `Self::f` guardado ou devolvido; num `use`, só se diz de onde vem.
        tipo => nome.kind() == "scoped_identifier" && !matches!(tipo, "use_declaration" | "use_as_clause" | "use_list" | "scoped_use_list" | "scoped_identifier"),
    }
}
