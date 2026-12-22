//! O que um HTML cita: o `src` de um `<script>`, o `href` de um `<link>` e os imports de um `<script>` embutido
//! (`import`, `import()` e `new URL(…, import.meta.url)`), resolvidos como num módulo na pasta dele. A leitura é do
//! `tree-sitter-html`: comentário não é elemento.
//!
//! Um HTML só une, nunca acusa (`Leitor::paginas`): o que ele cita fica no mesmo grupo nas pastas que contêm esses
//! arquivos, e o que dele não se sabe deixa a pasta dele e as de cima sem coesão avaliada. Outro HTML não é item de
//! grupo, e citá-lo daqui não une nada.
//!
//! Não se veem o `<a href>`, o `<img src>`, o `<base href>`, o `importmap` nem a pasta `public` de um empacotador: o
//! caminho que só existe por ela não se acha, e é dúvida.
use super::super::caminho::{ate_a_raiz, juntar, pasta_de, resolver_relativo, sob};
use super::super::extensao;
use super::super::leitor::{ImportBruto, Linhas, Projeto, Resolucao};
use super::fonte::{self, Tipo};
use super::instalado;
use super::resolucao::Indice;
use std::cell::RefCell;
use tree_sitter::{Node, Parser};

pub(super) const EXTENSOES: [&str; 2] = ["html", "htm"];

/// Como cada citação vai no `especificador`: o texto de um `src` ou `href`; um import do script embutido, como
/// `fonte` o codifica; e um `<script>` ou `<link>` que a gramática não entendeu.
const ATRIBUTO: &str = "a ";
const IMPORT: &str = "m ";
const PERDIDO: &str = "e ";

const MARCADOR: &str = "o caminho tem um marcador de template, que o servidor ou o empacotador troca";
const NAO_EXISTE: &str = "o arquivo citado não existe";
const NAO_ENTENDIDO: &str = "a gramática não entendeu um `<script>` ou `<link>`";
const DO_PROPRIO_PACOTE: &str = "o pacote em que o HTML está não leva a um arquivo";

thread_local! {
    static HTML: RefCell<Parser> = RefCell::new({
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_html::LANGUAGE.into()).expect("a gramática de HTML é da versão do tree-sitter");
        parser
    });
}

pub(super) fn e_pagina(caminho: &str) -> bool {
    EXTENSOES.contains(&extensao(caminho).as_str())
}

/// As citações do HTML, na ordem em que aparecem.
pub(super) fn extrair(texto: &str) -> Vec<ImportBruto> {
    let linhas = Linhas::de(texto);
    let mut achados = Vec::new();
    let Some(arvore) = HTML.with_borrow_mut(|parser| parser.parse(texto, None)) else { return vec![linhas.import(0, PERDIDO)] };
    let mut perdido = false;
    // Sem recursão, como em `fonte`. Cada nó leva se está num trecho que a gramática não entendeu.
    let mut falta = vec![(arvore.root_node(), false)];
    while let Some((no, em_erro)) = falta.pop() {
        let em_erro = em_erro || no.is_error();
        match no.kind() {
            "start_tag" | "self_closing_tag" => da_tag(texto, &linhas, no, &mut achados),
            // Só a tag que se perdeu importa: o erro em volta de outra (um `a < b` no texto) não esconde citação.
            "tag_name"
                if !perdido
                    && (em_erro || no.parent().is_some_and(|tag| tag.has_error()))
                    && ["script", "link"].iter().any(|t| texto[no.byte_range()].eq_ignore_ascii_case(t)) =>
            {
                perdido = true;
                achados.push(linhas.import(no.start_byte(), PERDIDO));
            }
            _ => {}
        }
        let mut cursor = no.walk();
        let filhos: Vec<Node> = no.children(&mut cursor).collect();
        falta.extend(filhos.into_iter().rev().map(|filho| (filho, em_erro)));
    }
    achados
}

fn filho_de<'t>(no: Node<'t>, tipo: &str) -> Option<Node<'t>> {
    let mut cursor = no.walk();
    let achado = no.named_children(&mut cursor).find(|f| f.kind() == tipo);
    achado
}

/// O valor do atributo `nome` e onde ele começa. Repetido, vale o primeiro, como no navegador.
fn atributo<'a>(texto: &'a str, tag: Node, nome: &str) -> Option<(usize, &'a str)> {
    let mut cursor = tag.walk();
    let achado = tag.named_children(&mut cursor).filter(|a| a.kind() == "attribute").find(|a| {
        filho_de(*a, "attribute_name").is_some_and(|n| texto[n.byte_range()].eq_ignore_ascii_case(nome))
    })?;
    let valor = filho_de(achado, "attribute_value").or_else(|| filho_de(filho_de(achado, "quoted_attribute_value")?, "attribute_value"))?;
    Some((valor.start_byte(), &texto[valor.byte_range()]))
}

fn da_tag(texto: &str, linhas: &Linhas, tag: Node, achados: &mut Vec<ImportBruto>) {
    let Some(nome) = filho_de(tag, "tag_name") else { return };
    let nome = &texto[nome.byte_range()];
    let citado = |(em, url): (usize, &str)| linhas.import(em, format!("{ATRIBUTO}{url}"));
    if nome.eq_ignore_ascii_case("link") {
        achados.extend(atributo(texto, tag, "href").map(citado));
    } else if nome.eq_ignore_ascii_case("script") {
        // Com `src`, o navegador não roda o que está dentro.
        if let Some(src) = atributo(texto, tag, "src") {
            achados.push(citado(src));
        } else if let Some(codigo) = tag.parent().filter(|p| p.kind() == "script_element").and_then(|p| filho_de(p, "raw_text")) {
            embutido(texto, linhas, atributo(texto, tag, "type").map_or("", |t| t.1), codigo, achados);
        }
    }
}

/// Os imports de um `<script>` embutido, na posição que têm no HTML. Um `type` que não é de JavaScript (um template, um
/// `importmap`, um JSON) não é código.
fn embutido(texto: &str, linhas: &Linhas, tipo: &str, codigo: Node, achados: &mut Vec<ImportBruto>) {
    let tipo = tipo.trim().to_ascii_lowercase();
    let outros = ["", "module", "module-shim", "text/babel", "text/jsx", "text/typescript", "text/tsx"];
    if !outros.contains(&tipo.as_str()) && !tipo.ends_with("javascript") && !tipo.ends_with("ecmascript") {
        return;
    }
    let modulo = if tipo == "text/typescript" { "x.ts" } else { "x.js" };
    let (imports, _, _) = fonte::ler(modulo, &texto[codigo.byte_range()]);
    let (primeira, coluna) = linhas.posicao(codigo.start_byte());
    achados.extend(imports.into_iter().map(|import| {
        let linha = primeira + import.linha - 1;
        ImportBruto {
            linha,
            coluna: if import.linha == 1 { coluna + import.coluna - 1 } else { import.coluna },
            trecho: texto.lines().nth(linha as usize - 1).unwrap_or("").trim().to_string(),
            especificador: format!("{IMPORT}{}", import.especificador),
        }
    }));
}

/// Um endereço com esquema (`https:`, `data:`, `virtual:`) ou `//host`.
fn externo(url: &str) -> bool {
    let esquema = |e: &str| e.starts_with(|c: char| c.is_ascii_alphabetic()) && e.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    url.starts_with("//") || url.split_once(':').is_some_and(|(antes, _)| esquema(antes))
}

/// `{{ x }}`, `{% x %}`, `<% x %>`, `${x}` e `%PUBLIC_URL%`. Os três caracteres no mínimo separam o último do `%C3%A9`
/// de um caminho codificado.
fn com_marcador(url: &str) -> bool {
    let variavel = |s: &&str| {
        s.len() >= 3 && s.starts_with(|c: char| c.is_ascii_uppercase()) && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    };
    let pedacos: Vec<&str> = url.split('%').collect();
    ["{{", "{%", "<%", "${"].iter().any(|m| url.contains(m)) || (pedacos.len() > 2 && pedacos[1..pedacos.len() - 1].iter().any(variavel))
}

/// `%20` e companhia; o que não é um código fica como está.
fn decodificado(caminho: &str) -> String {
    let mut bytes = caminho.bytes();
    let mut saida = Vec::with_capacity(caminho.len());
    while let Some(byte) = bytes.next() {
        let mut adiante = bytes.clone();
        let mut digito = || (adiante.next()? as char).to_digit(16);
        match (byte == b'%').then(|| Some(digito()? * 16 + digito()?)).flatten() {
            Some(codigo) => {
                saida.push(codigo as u8);
                bytes = adiante;
            }
            None => saida.push(byte),
        }
    }
    String::from_utf8(saida).unwrap_or_else(|_| caminho.to_string())
}

/// Onde um caminho local pode estar: a partir da pasta do HTML; o absoluto, também a partir das de cima, porque a raiz
/// que o servidor usa não se sabe.
fn candidatos<'a>(pagina: &'a str, caminho: &'a str) -> impl Iterator<Item = (&'a str, String)> {
    let absoluto = caminho.starts_with(['/', '\\']);
    let relativo = caminho.trim_start_matches(['/', '\\']);
    ate_a_raiz(pasta_de(pagina))
        .take(if absoluto { usize::MAX } else { 1 })
        .filter_map(move |pasta| Some((pasta, resolver_relativo(pasta, relativo)?)))
}

/// O que um endereço escrito no HTML cita.
fn citado(pagina: &str, url: &str, projeto: &Projeto) -> Resolucao {
    // O navegador tira os espaços das pontas e as quebras de linha do meio.
    let url = url.trim().replace(['\t', '\r', '\n'], "");
    if url.is_empty() || url.starts_with(['#', '?']) || externo(&url) {
        return Resolucao::Externa;
    }
    if com_marcador(&url) {
        return Resolucao::NaoResolvida(MARCADOR.into());
    }
    let caminho = decodificado(url.split(['?', '#']).next().unwrap_or(""));
    if instalado(&caminho) {
        return Resolucao::Externa;
    }
    let achado = candidatos(pagina, &caminho).map(|c| c.1).find(|alvo| projeto.tem_arquivo(alvo));
    match achado {
        Some(alvo) if e_pagina(&alvo) => Resolucao::Externa,
        Some(alvo) => Resolucao::Interna(alvo),
        None => Resolucao::NaoResolvida(NAO_EXISTE.into()),
    }
}

/// Um import do script embutido de `pagina`.
fn importado(indice: &Indice, pagina: &str, import: &str, projeto: &Projeto) -> Resolucao {
    let (tipo, especificador) = Tipo::decodificar(import);
    // O módulo que o script é: um que estivesse na pasta.
    let modulo_em = |pasta: &str| juntar(pasta, "_.js");
    match tipo {
        Tipo::Estatico | Tipo::Dinamico => {}
        // `new URL('.', import.meta.url)` é a própria pasta, a base de outros caminhos.
        Tipo::Url if candidatos(pagina, especificador).any(|c| projeto.tem_pasta(&c.1)) => return Resolucao::Externa,
        Tipo::Url => return citado(pagina, especificador, projeto),
        Tipo::NaoLiteral | Tipo::Padrao => return indice.resolver(&modulo_em(pasta_de(pagina)), tipo, especificador),
        // O navegador não os tem.
        Tipo::Require | Tipo::RequireDeFora | Tipo::Caminho | Tipo::CaminhoEmParte => return Resolucao::Externa,
    }
    if externo(especificador) || instalado(especificador) {
        return Resolucao::Externa;
    }
    if com_marcador(especificador) {
        return Resolucao::NaoResolvida(MARCADOR.into());
    }
    let resolucao = if especificador.starts_with('/') {
        // Em cada pasta, o arquivo como está ou como um módulo o acharia (sem a extensão, por exemplo).
        let achado = candidatos(pagina, especificador).find_map(|(pasta, alvo)| {
            if projeto.tem_arquivo(&alvo) {
                return Some(Resolucao::Interna(alvo));
            }
            let relativo = format!(".{especificador}");
            Some(indice.resolver(&modulo_em(pasta), tipo, &relativo)).filter(|r| matches!(r, Resolucao::Interna(_)))
        });
        achado.unwrap_or_else(|| Resolucao::NaoResolvida(NAO_EXISTE.into()))
    } else {
        indice.resolver(&modulo_em(pasta_de(pagina)), tipo, especificador)
    };
    match resolucao {
        Resolucao::Interna(alvo) if e_pagina(&alvo) => Resolucao::Externa,
        Resolucao::Pacote(raiz) if sob(pagina, &raiz) => Resolucao::NaoResolvida(DO_PROPRIO_PACOTE.into()),
        outra => outra,
    }
}

pub(super) fn resolver(indice: &Indice, pagina: &str, especificador: &str, projeto: &Projeto) -> Resolucao {
    if let Some(url) = especificador.strip_prefix(ATRIBUTO) {
        citado(pagina, url, projeto)
    } else if let Some(import) = especificador.strip_prefix(IMPORT) {
        importado(indice, pagina, import, projeto)
    } else {
        Resolucao::NaoResolvida(NAO_ENTENDIDO.into())
    }
}
