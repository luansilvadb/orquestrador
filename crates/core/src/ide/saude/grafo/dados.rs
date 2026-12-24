//! As constantes e os campos: o que neles se pode marcar, pela gramática.
use super::pontos::{Ponto, Tipo};
use crate::ide::saude::funcoes::{conhecido, e_de_teste, marca, nome_da_chave, nome_do_atributo};
use tree_sitter::Node;

/// Os `derive` que não leem o campo para o programa. Os outros (`PartialEq`, `Serialize`) leem, e o compilador não avisa.
const NAO_LEEM: [&str; 4] = ["Debug", "Clone", "Copy", "Default"];

/// Os tipos que são só um valor: deixar de guardar um deles não solta nada nem avisa ninguém.
const SO_VALOR: [&str; 6] = ["String", "str", "PathBuf", "Path", "Duration", "Instant"];
/// E os que são só um valor quando o que guardam é.
const DE_VALORES: [&str; 2] = ["Option", "Vec"];

/// A constante ou a estática de `no`. A que cumpre um trait, a de outro sistema e a que um atributo entrega a alguém ficam sem
/// marca; `const _` não tem nome por que chamar.
pub(super) fn constante(no: Node, texto: &str, marcar: bool) -> Option<Ponto> {
    let nome = campo(no, "name", texto).filter(|nome| *nome != "_")?;
    let do_projeto = acima(no).find_map(|a| match a.kind() {
        "impl_item" => Some(a.child_by_field_name("trait").is_none()),
        "trait_item" | "foreign_mod_item" => Some(false),
        "function_item" => Some(true),
        _ => None,
    });
    Some(Ponto {
        nome: format!("{}{nome}", escopo(no, texto)),
        marca: marca(nome),
        linha: no.start_position().row as u32 + 1,
        trecho: no.byte_range(),
        tipo: Tipo::Constante,
        marcado: marcar && do_projeto != Some(false) && !no.has_error() && em_volta(no, texto).all(conhecido) && !ja_obsoleto(no, texto),
        publico: e_publico(no, texto),
        de_teste: em_volta(no, texto).any(e_de_teste),
    })
}

/// O campo de `no`, quando o que ele guarda é só um valor e nada além do código escrito pode lê-lo.
pub(super) fn do_tipo(no: Node, texto: &str) -> Option<Ponto> {
    let nome = campo(no, "name", texto).filter(|nome| !nome.starts_with('_'))?;
    let dono = acima(no).find(|a| matches!(a.kind(), "struct_item" | "enum_item" | "union_item"))?;
    let so_o_codigo_le = dono.kind() != "union_item" && !no.has_error() && atributos(no, texto).next().is_none() && atributos(dono, texto).all(nao_le);
    if !so_o_codigo_le || !em_volta(dono, texto).all(|a| conhecido(a) || nao_le(a)) || !so_valor(no.child_by_field_name("type")?, texto) {
        return None;
    }
    Some(Ponto {
        nome: format!("{}.{nome}", escopo(no, texto).trim_end_matches(':')),
        marca: marca(nome),
        linha: no.start_position().row as u32 + 1,
        trecho: no.byte_range(),
        tipo: Tipo::Campo,
        marcado: true,
        publico: e_publico(no, texto),
        de_teste: em_volta(no, texto).any(e_de_teste),
    })
}

/// Se o item já é obsoleto: o compilador não aceita a marca duas vezes.
pub(super) fn ja_obsoleto(no: Node, texto: &str) -> bool {
    atributos(no, texto).any(|a| a.contains("deprecated"))
}

fn nao_le(atributo: &str) -> bool {
    match nome_do_atributo(atributo) {
        "derive" => {
            let lista = atributo.split_once('(').map_or("", |(_, lista)| lista);
            lista.split([',', ')', ']']).map(str::trim).filter(|d| !d.is_empty()).all(|d| NAO_LEEM.contains(&d))
        }
        _ => conhecido(atributo),
    }
}

fn so_valor(tipo: Node, texto: &str) -> bool {
    let dentro_e = |no: Node| no.named_children(&mut no.walk()).filter(|n| n.kind() != "lifetime").all(|n| so_valor(n, texto));
    match tipo.kind() {
        "primitive_type" => true,
        "type_identifier" => SO_VALOR.contains(&&texto[tipo.byte_range()]),
        "scoped_type_identifier" => campo(tipo, "name", texto).is_some_and(|nome| SO_VALOR.contains(&nome)),
        "reference_type" => tipo.child_by_field_name("type").is_some_and(|t| so_valor(t, texto)) && !texto[tipo.byte_range()].contains("mut "),
        "generic_type" => campo(tipo, "type", texto).is_some_and(|nome| DE_VALORES.contains(&nome)) && tipo.child_by_field_name("type_arguments").is_some_and(dentro_e),
        "array_type" => tipo.child_by_field_name("element").is_some_and(|t| so_valor(t, texto)),
        "tuple_type" => dentro_e(tipo),
        _ => false,
    }
}

fn campo<'a>(no: Node, nome: &str, texto: &'a str) -> Option<&'a str> {
    no.child_by_field_name(nome).map(|n| &texto[n.byte_range()])
}

/// O que está em volta de `no`, de dentro para fora.
fn acima(no: Node) -> impl Iterator<Item = Node> {
    std::iter::successors(no.parent(), |n| n.parent())
}

/// Os atributos escritos antes de `no`.
fn atributos<'a>(no: Node<'a>, texto: &'a str) -> impl Iterator<Item = &'a str> {
    let antes = std::iter::successors(no.prev_named_sibling(), |n| n.prev_named_sibling());
    let do_item = antes.take_while(|n| n.kind() == "attribute_item" || n.kind().ends_with("_comment"));
    do_item.filter(|n| n.kind() == "attribute_item").map(|n| &texto[n.byte_range()])
}

/// Os dele e os de tudo o que está em volta.
fn em_volta<'a>(no: Node<'a>, texto: &'a str) -> impl Iterator<Item = &'a str> {
    std::iter::once(no).chain(acima(no)).flat_map(|n| atributos(n, texto))
}

fn e_publico(no: Node, texto: &str) -> bool {
    no.named_child(0).is_some_and(|n| n.kind() == "visibility_modifier" && &texto[n.byte_range()] == "pub")
}

/// Os nomes do que está em volta, como na chave de uma função: `modulo::Tipo::`.
fn escopo(no: Node, texto: &str) -> String {
    let mut nomes: Vec<String> = acima(no)
        .filter_map(|a| match a.kind() {
            "impl_item" => campo(a, "type", texto).map(nome_da_chave),
            "mod_item" | "function_item" | "trait_item" | "struct_item" | "enum_item" | "enum_variant" => campo(a, "name", texto).map(String::from),
            _ => None,
        })
        .collect();
    nomes.reverse();
    nomes.iter().flat_map(|nome| [nome.as_str(), "::"]).collect()
}
