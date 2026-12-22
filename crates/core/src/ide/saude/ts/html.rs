//! O que um HTML cita: o `src` de um `<script>`, o `href` de um `<link>` que carrega o que aponta (`carrega`) e os
//! imports de um `<script>` embutido (`import`, `import()` e `new URL(…, import.meta.url)`), resolvidos como num módulo
//! na pasta dele. A leitura é do `tree-sitter-html`: comentário não é elemento.
//!
//! Um HTML só une, nunca acusa (`Leitor::paginas`): o que ele cita fica no mesmo grupo nas pastas que contêm esses
//! arquivos, e o que dele não se sabe deixa a pasta dele e as de cima sem coesão avaliada. Outro HTML não é item de
//! grupo, e citá-lo daqui não une nada.
//!
//! A dúvida é só a do que pode esconder uma ligação. Um endereço que é uma pasta não cita arquivo, a não ser o que um
//! empacotador carregaria por ele. O que começa com um marcador, ou é relativo e não se acha, é o arquivo que um
//! empacotador serviria no lugar, se há um só (`servido`). Um recurso (imagem, estilo, JSON…) que não se acha conta se o
//! projeto tem um arquivo com o nome dele; sem nenhum, só liga entre si as páginas que o citam
//! (`Resolucao::RecursoAusente`).
//!
//! Não se veem o `<a href>`, o `<img src>`, o `<base href>`, o `importmap` nem a configuração do servidor ou do
//! empacotador: o que só existe por ela (uma `publicDir` com outro nome, um prefixo de URL) não se acha.
use super::super::caminho::{ate_a_raiz, juntar, nome_de, pasta_de, resolver_relativo, sob};
use super::super::extensao;
use super::super::leitor::{ImportBruto, Linhas, Projeto, Resolucao};
use super::fonte::{self, Tipo};
use super::resolucao::Indice;
use super::{codigo_ao_lado, e_recurso, instalado, EXTENSOES as DE_CODIGO};
use std::borrow::Cow;
use std::cell::RefCell;
use tree_sitter::{Node, Parser};

pub(super) const EXTENSOES: [&str; 2] = ["html", "htm"];

/// Como cada citação vai no `especificador`: o texto de um `href`; o do `src` de um `<script>`; um import do script
/// embutido, como `fonte` o codifica; e um `<script>` ou `<link>` que a gramática não entendeu.
const ATRIBUTO: &str = "a ";
const SCRIPT: &str = "s ";
const IMPORT: &str = "m ";
const PERDIDO: &str = "e ";

const MARCADOR: &str = "o caminho tem um marcador de template, que o servidor ou o empacotador troca";
const NAO_EXISTE: &str = "o arquivo citado não existe";
const NAO_ENTENDIDO: &str = "a gramática não entendeu um `<script>` ou `<link>`";
const DO_PROPRIO_PACOTE: &str = "o pacote em que o HTML está não leva a um arquivo";
const VARIOS: &str = "mais de um arquivo pode ser o citado";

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

/// Se o `rel` de um `<link>` carrega o que ele aponta. Os outros (`canonical`, `alternate`, `next`, `author`…) são
/// endereços: não citam arquivo, e o que falta neles não esconde ligação.
fn carrega(rel: &str) -> bool {
    rel.split_ascii_whitespace().any(|tipo| {
        let tipo = tipo.to_ascii_lowercase();
        // O `icon` tem variantes: `apple-touch-icon`, `mask-icon`.
        ["stylesheet", "modulepreload", "preload", "prefetch", "manifest"].contains(&tipo.as_str()) || tipo.split('-').any(|p| p == "icon")
    })
}

fn da_tag(texto: &str, linhas: &Linhas, tag: Node, achados: &mut Vec<ImportBruto>) {
    let Some(nome) = filho_de(tag, "tag_name") else { return };
    let nome = &texto[nome.byte_range()];
    let citado = |como: &str, (em, url): (usize, &str)| linhas.import(em, format!("{como}{url}"));
    if nome.eq_ignore_ascii_case("link") {
        if atributo(texto, tag, "rel").is_some_and(|(_, rel)| carrega(rel)) {
            achados.extend(atributo(texto, tag, "href").map(|href| citado(ATRIBUTO, href)));
        }
    } else if nome.eq_ignore_ascii_case("script") {
        // Com `src`, o navegador não roda o que está dentro.
        if let Some(src) = atributo(texto, tag, "src") {
            achados.push(citado(SCRIPT, src));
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
    let trecho = &texto[codigo.byte_range()];
    let Some(arvore) = fonte::analisar(modulo, trecho) else { return };
    let (imports, _) = fonte::ler(modulo, trecho, arvore.root_node());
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

/// Quantos bytes ocupa o código de URL no começo de `texto` (`%20`, ou o `%C3%A9` inteiro). `None` quando não é um: o `%`
/// não tem dois hexadecimais depois, ou os bytes não são UTF-8, como o do `%ba` de `%base%`.
fn codigo_de_url(texto: &str) -> Option<usize> {
    let byte = |i: usize| match texto.as_bytes().get(i..i + 3)? {
        &[b'%', a, b] => Some(((a as char).to_digit(16)? * 16 + (b as char).to_digit(16)?) as u8),
        _ => None,
    };
    let quantos = match byte(0)? {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    let bytes = (0..quantos).map(|i| byte(3 * i)).collect::<Option<Vec<u8>>>()?;
    std::str::from_utf8(&bytes).ok().map(|_| 3 * quantos)
}

/// Quantos bytes ocupa o marcador `%nome%` no começo de `texto`, com qualquer nome sem espaço, como o Vite o troca
/// (`/%(\S+?)%/g`). O `%` de um código de URL não abre um, e o nome sem `<>{}` deixa de fora o `%>` de um `<% x %>`.
fn marcador_de_porcento(texto: &str) -> Option<usize> {
    let resto = texto.strip_prefix('%').filter(|_| codigo_de_url(texto).is_none())?;
    let (fim, _) = resto.match_indices('%').find(|&(i, _)| i > 0)?;
    let fora_do_nome = |c: char| c.is_whitespace() || "<>{}".contains(c);
    (!resto[..fim].contains(fora_do_nome)).then_some(fim + 2)
}

/// Onde acaba o último `%nome%` do texto, contados da esquerda e sem um dividir o `%` com outro.
fn fim_da_variavel(texto: &str) -> Option<usize> {
    let (mut em, mut fim) = (0, None);
    while let Some(porcento) = texto[em..].find('%') {
        let inicio = em + porcento;
        let aqui = &texto[inicio..];
        em = match (codigo_de_url(aqui), marcador_de_porcento(aqui)) {
            (Some(codigo), _) => inicio + codigo,
            (None, Some(marcador)) => {
                fim = Some(inicio + marcador);
                inicio + marcador
            }
            (None, None) => inicio + 1,
        };
    }
    fim
}

/// `{{ x }}`, `{% x %}`, `<% x %>`, `${x}` e `%nome%` (o `%PUBLIC_URL%`).
fn com_marcador(url: &str) -> bool {
    ["{{", "{%", "<%", "${"].iter().any(|m| url.contains(m)) || fim_da_variavel(url).is_some()
}

/// O caminho que vem depois de um marcador no começo do endereço (`%PUBLIC_URL%/x`, `<%= BASE_URL %>x`), já decodificado,
/// quando é texto fixo: sem outro marcador no meio ou no fim. A consulta não é parte dele.
fn parte_fixa(url: &str) -> Option<String> {
    let com_chaves = [("{{", "}}"), ("{%", "%}"), ("<%", "%>"), ("${", "}")];
    let chaves = com_chaves.iter().find_map(|&(abre, fecha)| url.strip_prefix(abre)?.split_once(fecha));
    let variavel = || marcador_de_porcento(url).map(|fim| &url[fim..]);
    let resto = chaves.map(|(_, resto)| resto).or_else(variavel)?;
    let caminho = resto.split(['?', '#']).next()?.trim_start_matches(['/', '\\']);
    let fixo = !caminho.is_empty() && !com_marcador(caminho) && !caminho.contains(['{', '}', '<', '>']);
    fixo.then(|| decodificado(caminho))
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

/// Onde um caminho local pode estar, com a pasta que se tomou por raiz: a do HTML; para o absoluto, também as de cima,
/// porque a raiz que o servidor usa não se sabe, e depois a `public/` de cada uma delas, que o Vite, o Create React App
/// e parecidos servem na raiz.
fn candidatos<'a>(pagina: &'a str, caminho: &'a str) -> impl Iterator<Item = (String, String)> + 'a {
    let absoluto = caminho.starts_with(['/', '\\']);
    let relativo = caminho.trim_start_matches(['/', '\\']);
    let pastas = move || ate_a_raiz(pasta_de(pagina)).take(if absoluto { usize::MAX } else { 1 });
    let publicas = pastas().filter(move |_| absoluto).map(|pasta| juntar(pasta, "public"));
    pastas().map(str::to_string).chain(publicas).filter_map(move |pasta| {
        let alvo = resolver_relativo(&pasta, relativo)?;
        Some((pasta, alvo))
    })
}

/// O que um empacotador pode servir por um caminho que, como está escrito, não leva a nada: o arquivo na pasta do HTML,
/// na `public/` dela ou na de uma pasta de cima (o `favicon.ico` do Angular, o `%PUBLIC_URL%/favicon.ico` do Create
/// React App). Um só entre eles é o citado; com mais de um, não se sabe qual. `None` sem nenhum.
fn servido(pagina: &str, caminho: &str, projeto: &Projeto) -> Option<Resolucao> {
    // Com `..` não se sabe de onde se parte.
    if caminho.split(['/', '\\']).any(|pedaco| pedaco == "..") {
        return None;
    }
    let pasta = pasta_de(pagina);
    let publicas = ate_a_raiz(pasta).map(|acima| juntar(acima, "public"));
    let mut achados = std::iter::once(pasta.to_string())
        .chain(publicas)
        .filter_map(|onde| resolver_relativo(&onde, caminho))
        // Outro HTML não é item.
        .filter(|a| projeto.tem_arquivo(a) && !instalado(a) && !e_pagina(a));
    let primeiro = achados.next()?;
    // No Create React App a pasta do HTML é a `public/` da raiz: o mesmo arquivo duas vezes é um só.
    Some(match achados.any(|outro| outro != primeiro) {
        true => Resolucao::NaoResolvida(VARIOS.into()),
        false => Resolucao::Interna(primeiro),
    })
}

/// O que fica de uma citação que não se achou, dada como está escrita. Do que pode ser código, dúvida. De um recurso,
/// dúvida se o projeto tem um arquivo com o nome, que o servidor pode servir de outra raiz; sem nenhum, só o que as
/// páginas têm em comum.
fn nao_achado(indice: &Indice, citado: &str, motivo: Cow<'static, str>) -> Resolucao {
    let caminho = citado.split(['?', '#']).next().unwrap_or("").replace('\\', "/");
    if e_pagina(&caminho) {
        return Resolucao::Externa;
    }
    // Sem extensão, ou com um marcador onde ela estaria, pode ser código.
    if !e_recurso(&caminho) {
        return Resolucao::NaoResolvida(motivo);
    }
    let nome = nome_de(&caminho);
    // Um marcador no nome (`<%= BASE_URL %>favicon.ico`) esconde o começo dele. O corte vem antes de decodificar: o `%` de
    // um `%20` não é marcador, e o `%BA` de `%BASE_URL%` não é um código.
    let corte = nome.rfind(['>', '}']).map(|i| i + 1).max(fim_da_variavel(nome));
    let nome = decodificado(&nome[corte.unwrap_or(0)..]);
    let ha = match corte {
        Some(_) => indice.ha_arquivo_com(&nome),
        None => indice.ha_arquivo_com(&format!("/{nome}")),
    };
    match ha {
        true => Resolucao::NaoResolvida(motivo),
        false => Resolucao::RecursoAusente(nome),
    }
}

/// Se um empacotador carrega código quando o `src` de um `<script>` é a pasta: ela tem um `index` ou um `package.json`.
fn tem_entrada(projeto: &Projeto, pasta: &str) -> bool {
    let index = |nome: &str| nome.rsplit_once('.').is_some_and(|(antes, e)| antes == "index" && DE_CODIGO.contains(&e));
    projeto.arquivos_de(pasta).iter().any(|nome| nome == "package.json" || index(nome))
}

/// Onde o endereço está, que diz o que se carrega quando ele é uma pasta.
#[derive(Clone, Copy, PartialEq)]
enum Onde {
    /// O `href` de um `<link>`: não carrega código.
    Link,
    /// O `src` de um `<script>`.
    Script,
    /// Um `new URL(…, import.meta.url)` do script embutido.
    Url,
}

/// O que um endereço escrito no HTML cita.
fn citado(indice: &Indice, pagina: &str, url: &str, onde: Onde, projeto: &Projeto) -> Resolucao {
    // O navegador tira os espaços das pontas e as quebras de linha do meio.
    let url = url.trim().replace(['\t', '\r', '\n'], "");
    if url.is_empty() || url.starts_with(['#', '?']) || externo(&url) {
        return Resolucao::Externa;
    }
    if com_marcador(&url) {
        let achado = parte_fixa(&url).and_then(|caminho| servido(pagina, &caminho, projeto));
        return achado.unwrap_or_else(|| nao_achado(indice, &url, MARCADOR.into()));
    }
    let caminho = decodificado(url.split(['?', '#']).next().unwrap_or(""));
    if instalado(&caminho) {
        return Resolucao::Externa;
    }
    if let Some((_, alvo)) = candidatos(pagina, &caminho).find(|(_, alvo)| projeto.tem_arquivo(alvo)) {
        return if e_pagina(&alvo) { Resolucao::Externa } else { Resolucao::Interna(alvo) };
    }
    // Uma pasta (`href="/"`) não cita arquivo, a não ser que um empacotador carregue código por ela.
    let pasta = candidatos(pagina, &caminho).find(|(_, alvo)| projeto.tem_pasta(alvo));
    let ao_lado = || candidatos(pagina, &caminho).any(|(_, alvo)| codigo_ao_lado(&caminho, &alvo, |a| projeto.tem_arquivo(a)));
    let falta = || nao_achado(indice, &url, NAO_EXISTE.into());
    match pasta {
        Some((_, pasta)) if onde == Onde::Link || !(ao_lado() || onde == Onde::Script && tem_entrada(projeto, &pasta)) => {
            Resolucao::Externa
        }
        Some(_) => falta(),
        // O absoluto já passou pelas `public/`.
        None if caminho.starts_with(['/', '\\']) => falta(),
        None => servido(pagina, &caminho, projeto).unwrap_or_else(falta),
    }
}

/// Um import do script embutido de `pagina`.
fn importado(indice: &Indice, pagina: &str, import: &str, projeto: &Projeto) -> Resolucao {
    let (tipo, especificador) = Tipo::decodificar(import);
    // O módulo que o script é: um que estivesse na pasta.
    let modulo_em = |pasta: &str| juntar(pasta, "_.js");
    match tipo {
        Tipo::Estatico | Tipo::Dinamico => {}
        Tipo::Url => return citado(indice, pagina, especificador, Onde::Url, projeto),
        Tipo::NaoLiteral | Tipo::Padrao => return indice.resolver(&modulo_em(pasta_de(pagina)), tipo, especificador),
        // O navegador não os tem.
        Tipo::Require | Tipo::RequireDeFora | Tipo::Caminho | Tipo::CaminhoEmParte => return Resolucao::Externa,
    }
    if externo(especificador) || instalado(especificador) {
        return Resolucao::Externa;
    }
    if com_marcador(especificador) {
        return nao_achado(indice, especificador, MARCADOR.into());
    }
    let resolucao = if especificador.starts_with('/') {
        // Em cada pasta, o arquivo como está ou como um módulo o acharia (sem a extensão, por exemplo).
        let achado = candidatos(pagina, especificador).find_map(|(pasta, alvo)| {
            if projeto.tem_arquivo(&alvo) {
                return Some(Resolucao::Interna(alvo));
            }
            let relativo = format!(".{especificador}");
            Some(indice.resolver(&modulo_em(&pasta), tipo, &relativo)).filter(|r| matches!(r, Resolucao::Interna(_)))
        });
        achado.unwrap_or_else(|| Resolucao::NaoResolvida(NAO_EXISTE.into()))
    } else {
        indice.resolver(&modulo_em(pasta_de(pagina)), tipo, especificador)
    };
    match resolucao {
        Resolucao::Interna(alvo) if e_pagina(&alvo) => Resolucao::Externa,
        Resolucao::Pacote(raiz) if sob(pagina, &raiz) => nao_achado(indice, especificador, DO_PROPRIO_PACOTE.into()),
        Resolucao::NaoResolvida(motivo) => nao_achado(indice, especificador, motivo),
        outra => outra,
    }
}

pub(super) fn resolver(indice: &Indice, pagina: &str, especificador: &str, projeto: &Projeto) -> Resolucao {
    if let Some(url) = especificador.strip_prefix(ATRIBUTO) {
        citado(indice, pagina, url, Onde::Link, projeto)
    } else if let Some(url) = especificador.strip_prefix(SCRIPT) {
        citado(indice, pagina, url, Onde::Script, projeto)
    } else if let Some(import) = especificador.strip_prefix(IMPORT) {
        importado(indice, pagina, import, projeto)
    } else {
        Resolucao::NaoResolvida(NAO_ENTENDIDO.into())
    }
}
