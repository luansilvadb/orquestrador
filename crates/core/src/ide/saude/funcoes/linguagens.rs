//! O que cada linguagem chama de função e de decisão. O `?` de Rust, o `?.` e o `catch` não contam: contados, puniriam o
//! jeito normal de tratar erro.
use super::{Gramatica, Nome, Papel};
use std::sync::LazyLock;
use tree_sitter::Node;

pub(in super::super) static RUST: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica { com_nomes: true, ..Gramatica::nova(&tree_sitter_rust::LANGUAGE.into(), "::", papel_rust, nomear_rust) });
pub(in super::super) static GO: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_go::LANGUAGE.into(), ".", papel_go, nomear_go));
pub(in super::super) static TS: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), ".", papel_ts, nomear_ts));
pub(in super::super) static TSX: LazyLock<Gramatica> =
    LazyLock::new(|| Gramatica::nova(&tree_sitter_typescript::LANGUAGE_TSX.into(), ".", papel_ts, nomear_ts));

fn papel_rust(tipo: &str) -> Papel {
    match tipo {
        "line_comment" | "block_comment" => Papel::Comentario,
        "identifier" | "type_identifier" | "package_identifier" | "shorthand_property_identifier" => Papel::Identificador,
        "if_expression" | "while_expression" | "for_expression" | "match_expression" => Papel::Decide,
        "let_declaration" => Papel::DecideCom("alternative"),
        "match_pattern" => Papel::DecideCom("condition"),
        "&&" | "||" => Papel::Operador,
        "binary_expression" | "let_chain" => Papel::Binaria,
        "attribute_item" => Papel::Atributo,
        "inner_attribute_item" => Papel::AtributoDeDentro,
        "visibility_modifier" => Papel::Visibilidade,
        "function_item" | "impl_item" | "trait_item" | "mod_item" => Papel::Nomeia,
        _ => Papel::Nada,
    }
}

fn papel_go(tipo: &str) -> Papel {
    match tipo {
        "comment" => Papel::Comentario,
        "identifier" | "type_identifier" | "package_identifier" | "shorthand_property_identifier" => Papel::Identificador,
        "if_statement" | "for_statement" | "expression_switch_statement" | "type_switch_statement" | "select_statement" => Papel::Decide,
        "&&" | "||" => Papel::Operador,
        "binary_expression" => Papel::Binaria,
        "function_declaration" | "method_declaration" | "var_spec" => Papel::Nomeia,
        _ => Papel::Nada,
    }
}

fn papel_ts(tipo: &str) -> Papel {
    match tipo {
        "comment" | "html_comment" => Papel::Comentario,
        "identifier" | "type_identifier" | "package_identifier" | "shorthand_property_identifier" => Papel::Identificador,
        "if_statement" | "for_statement" | "for_in_statement" | "while_statement" | "do_statement" | "switch_statement" | "ternary_expression" => {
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
            Some(match campo(no, "trait", texto) {
                Some(de) => Nome::Contrato(format!("{tipo}<{}>", sem_genericos(de))),
                None => Nome::Tipo(tipo.to_string()),
            })
        }
        "trait_item" => campo(no, "name", texto).map(|nome| Nome::Contrato(nome.to_string())),
        // O `mod x;` está noutro arquivo.
        _ => no.child_by_field_name("body").and_then(|_| campo(no, "name", texto)).map(|nome| Nome::Modulo(nome.to_string())),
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
            Some(Nome::Metodo(format!("{tipo}.{nome}")))
        }
        // `var raiz = &cobra.Command{ Run: func(…) { … } }`: sem função em volta, quem dá nome é a variável.
        "var_spec" => (!dentro && tem_funcao(no.child_by_field_name("value")?, &["func_literal"])).then(|| Nome::Metodo(nome.to_string())),
        _ => Some(Nome::Funcao(nome.to_string())),
    }
}

const FUNCOES_TS: [&str; 3] = ["arrow_function", "function_expression", "generator_function"];

fn nomear_ts(no: Node, texto: &str, dentro: bool) -> Option<Nome> {
    let e_funcao = |campo: &str| no.child_by_field_name(campo).is_some_and(|valor| FUNCOES_TS.contains(&sem_casca(valor).kind()));
    let sem_aspas = |nome: &str| nome.trim_matches(['"', '\'', '`']).to_string();
    let funcao = |nome: &str| Some(Nome::Funcao(sem_aspas(nome)));
    let metodo = |nome: &str| Some(Nome::Metodo(sem_aspas(nome)));
    match no.kind() {
        "function_declaration" | "generator_function_declaration" => funcao(campo(no, "name", texto)?),
        "method_definition" => metodo(campo(no, "name", texto)?),
        "variable_declarator" => {
            // `const Tela = memo(() => …)`: fora de uma função, a que se passa adiante leva o nome do que se guarda. Dentro
            // de uma, o `useMemo(() => …)` é dela.
            let passada = || !dentro && no.child_by_field_name("value").is_some_and(|v| sem_casca(v).kind() == "call_expression" && tem_funcao(v, &FUNCOES_TS));
            let nome = campo(no, "name", texto)?;
            if e_funcao("value") {
                funcao(nome)
            } else {
                passada().then(|| metodo(nome)).flatten()
            }
        }
        "public_field_definition" if e_funcao("value") => metodo(campo(no, "name", texto)?),
        "pair" if !dentro && e_funcao("value") => metodo(campo(no, "key", texto)?),
        "assignment_expression" if !dentro && e_funcao("right") => metodo(campo(no, "left", texto)?),
        "export_statement" if e_funcao("value") => funcao("default"),
        "class_declaration" | "abstract_class_declaration" | "class" => campo(no, "name", texto).map(|nome| Nome::Tipo(nome.to_string())),
        "internal_module" | "module" => campo(no, "name", texto).map(|nome| Nome::Modulo(nome.to_string())),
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
