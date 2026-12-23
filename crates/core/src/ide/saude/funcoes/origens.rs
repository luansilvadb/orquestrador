//! De onde vem cada nome solto de um arquivo: o que ele define fora de qualquer coisa e o que ele importa. É o que diz se duas
//! funções de texto igual, cada uma no seu arquivo, falam das mesmas coisas.
use super::super::caminho::{ate_a_raiz, nome_de, pasta_de};
use super::{fnv, marca, pasta_dos_modulos};
use tree_sitter::Node;

/// O nome que fica no lugar do que veio de um `*`.
pub(in super::super) const TUDO: &str = "*";

/// A marca de cada nome e a impressão do que ele é.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in super::super) struct Origens {
    /// O texto da definição.
    pub definidos: Vec<(u32, u64)>,
    /// O caminho do que se importou, a partir da raiz do projeto quando é dele.
    pub importados: Vec<(u32, u64)>,
}

/// O que só envolve uma ou mais definições ou imports.
const ENVOLVEM: [&str; 9] = [
    "export_statement", "lexical_declaration", "variable_declaration", "type_declaration", "const_declaration", "var_declaration", "var_spec_list",
    "import_declaration", "import_spec_list",
];

pub(super) fn de(raiz: Node, texto: &str, caminho: &str) -> Origens {
    let mut origens = Origens::default();
    let mut importar = |nome: &str, de_onde: &str| origens.importados.push((marca(nome), fnv(0, de_onde.as_bytes())));
    let (mut falta, mut cursor) = (vec![raiz], raiz.walk());
    while let Some(acima) = falta.pop() {
        for no in acima.named_children(&mut cursor) {
            match no.kind() {
                "use_declaration" => {
                    if let Some(no) = no.child_by_field_name("argument") {
                        abrir_use(no, "", texto, &mut |nome, de_onde| importar(nome, &modulo(caminho, de_onde)));
                    }
                }
                "import_spec" => importar_go(no, texto, &mut importar),
                "import_statement" => importar_ts(no, texto, caminho, &mut importar),
                tipo if ENVOLVEM.contains(&tipo) => falta.push(no),
                _ => {
                    let Some(nome) = no.child_by_field_name("name") else { continue };
                    let definicao = &texto[no.byte_range()];
                    // O `require('./x')` é outro arquivo em cada pasta.
                    let relativa = ["'./", "'../", "\"./", "\"../"].iter().any(|r| definicao.contains(r));
                    let base = if relativa { fnv(0, pasta_de(caminho).as_bytes()) } else { 0 };
                    let impressao = definicao.split_whitespace().fold(base, |h, parte| fnv(h, parte.as_bytes()));
                    origens.definidos.push((marca(&texto[nome.byte_range()]), impressao));
                }
            }
        }
    }
    origens
}

/// Cada nome de um `use` de Rust, com o caminho inteiro.
fn abrir_use(no: Node, antes: &str, texto: &str, importar: &mut impl FnMut(&str, &str)) {
    let campo = |nome: &str| no.child_by_field_name(nome).map(|filho| &texto[filho.byte_range()]);
    let com = |resto: &str| if antes.is_empty() { resto.to_string() } else { format!("{antes}::{resto}") };
    match no.kind() {
        "scoped_use_list" | "use_list" => {
            let dentro = campo("path").map_or(antes.to_string(), com);
            let lista = no.child_by_field_name("list").unwrap_or(no);
            for filho in lista.named_children(&mut lista.walk()) {
                abrir_use(filho, &dentro, texto, importar);
            }
        }
        "use_as_clause" => importar(campo("alias").unwrap_or_default(), &com(campo("path").unwrap_or_default())),
        "use_wildcard" => importar(TUDO, &com(&texto[no.byte_range()])),
        "self" => importar(antes.rsplit("::").next().unwrap_or(antes), antes),
        _ => {
            let caminho = &texto[no.byte_range()];
            importar(caminho.rsplit("::").next().unwrap_or(caminho), &com(caminho));
        }
    }
}

/// O caminho de um `use`; o que começa por `crate`, `self` ou `super`, a partir da raiz do projeto.
fn modulo(arquivo: &str, caminho: &str) -> String {
    let aqui = pasta_dos_modulos(arquivo);
    let mut partes = caminho.split("::").peekable();
    let mut base = match partes.peek() {
        Some(&"crate") => ate_a_raiz(&aqui).find(|pasta| nome_de(pasta) == "src").unwrap_or_default(),
        Some(&("self" | "super")) => aqui.as_str(),
        _ => return caminho.to_string(),
    };
    while let Some(parte) = partes.next_if(|parte| matches!(*parte, "crate" | "self" | "super")) {
        if parte == "super" {
            base = pasta_de(base);
        }
    }
    format!("{base}/{}", partes.collect::<Vec<_>>().join("/"))
}

fn importar_go(no: Node, texto: &str, importar: &mut impl FnMut(&str, &str)) {
    let campo = |nome: &str| no.child_by_field_name(nome).map(|filho| &texto[filho.byte_range()]);
    let caminho = campo("path").unwrap_or_default().trim_matches(['"', '`']);
    let e_versao = |parte: &&str| parte.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let ultima = caminho.rsplit('/').find(|parte| !e_versao(parte)).unwrap_or(caminho);
    match campo("name") {
        Some(".") => importar(TUDO, caminho),
        Some(nome) => importar(nome, caminho),
        None => importar(ultima.split('.').next().unwrap_or(ultima), caminho),
    }
}

fn importar_ts(no: Node, texto: &str, arquivo: &str, importar: &mut impl FnMut(&str, &str)) {
    let Some(fonte) = no.child_by_field_name("source") else { return };
    let fonte = resolver(pasta_de(arquivo), texto[fonte.byte_range()].trim_matches(['"', '\'']));
    let (mut falta, mut cursor) = (vec![no], no.walk());
    while let Some(acima) = falta.pop() {
        for no in acima.named_children(&mut cursor) {
            match no.kind() {
                "identifier" => importar(&texto[no.byte_range()], &format!("{fonte}#{}", acima.kind())),
                "import_specifier" => {
                    let Some(nome) = no.child_by_field_name("name") else { continue };
                    let aqui = no.child_by_field_name("alias").unwrap_or(nome);
                    importar(&texto[aqui.byte_range()], &format!("{fonte}#{}", &texto[nome.byte_range()]));
                }
                "import_clause" | "named_imports" | "namespace_import" => falta.push(no),
                _ => {}
            }
        }
    }
}

/// O caminho de um import a partir da raiz do projeto, quando ele é relativo; o de um pacote fica como está.
fn resolver(pasta: &str, fonte: &str) -> String {
    if !fonte.starts_with('.') {
        return fonte.to_string();
    }
    let mut partes: Vec<&str> = pasta.split('/').filter(|p| !p.is_empty()).collect();
    for parte in fonte.split('/') {
        match parte {
            "." | "" => {}
            ".." => drop(partes.pop()),
            _ => partes.push(parte),
        }
    }
    format!("./{}", partes.join("/"))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_caminho_do_import_e_o_mesmo_de_onde_quer_que_se_olhe() {
        assert_eq!(modulo("a/src/b/c.rs", "super::x::T"), "a/src/b/x/T");
        assert_eq!(modulo("a/src/b/mod.rs", "self::x::T"), "a/src/b/x/T");
        assert_eq!(modulo("a/src/z.rs", "crate::b::x::T"), "a/src/b/x/T");
        assert_eq!(modulo("a/src/z.rs", "super::super::T"), "a/T");
        assert_eq!(modulo("a/src/z.rs", "std::fmt"), "std::fmt");
        assert_eq!(resolver("a/b", "./x/../y"), "./a/b/y");
        assert_eq!(resolver("a/b", "../y"), "./a/y");
        assert_eq!(resolver("a/b", "react"), "react");
    }
}
