//! O que há num arquivo de Rust para o compilador dizer quem usa, e o que nele o compilador pode não ver.
use super::dados::{bloco, constante, do_tipo, ja_obsoleto, so_cumpre, tipo};
use crate::ide::files;
use crate::ide::saude::grafo::percorrer;
use crate::ide::saude::funcoes::{e_de_teste, marca, nome_da_chave, nome_do_atributo, palavras, ultimo_nome, Alcance, Funcao, Funcoes};
use crate::ide::saude::leitura::{self, em_paralelo};
use crate::ide::saude::lingua::Lingua;
use crate::ide::saude::{de_terceiros, gerado, marcar_testes, Lido};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use tree_sitter::Node;

/// Um `allow` de regra que não existe: o compilador avisa em cada um que compila, e assim se sabe o que ele viu.
pub(super) const COMPILADO: &str = "saude_compilado";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Especie {
    Funcao,
    /// Também a estática.
    Constante,
    /// Também o trait.
    Tipo,
    Campo,
}

/// O que se julga: uma função, uma constante, um tipo ou um campo do projeto.
pub(super) struct Ponto {
    pub especie: Especie,
    pub nome: String,
    /// A marca do nome pelo qual se chama.
    pub marca: u32,
    pub linha: u32,
    pub trecho: Range<usize>,
    /// Leva a marca de obsoleta. Sem ela, não se sabe quem o usa: o trait que ele cumpre, ou o que um atributo faz com ele.
    pub marcado: bool,
    /// Se, sem marca, só o trait que cumpre pode usá-lo.
    pub so_cumpre: bool,
    /// Também quem depende do pacote pode usar.
    pub publico: bool,
    pub de_teste: bool,
}

/// Um `impl` ou um trait: o que está nele vive com o tipo dele.
pub(super) struct Bloco {
    pub trecho: Range<usize>,
    /// Onde está o nome do tipo; no trait, o dele mesmo.
    pub nome: Range<usize>,
    /// O que está nele cumpre um trait, e se chama sem que se veja.
    pub de_trait: bool,
}

/// Um arquivo de Rust do projeto.
pub(super) struct Fonte {
    pub caminho: String,
    pub texto: String,
    pub de_teste: bool,
    /// Na ordem do texto; o de dentro vem depois do que está em volta.
    pub pontos: Vec<Ponto>,
    pub blocos: Vec<Bloco>,
    /// Os arquivos que ele declara (`mod nome;`).
    pub modulos: Vec<String>,
    /// O compilador diz se o leu, mesmo sem nenhum ponto marcado.
    pub no_fim: bool,
    /// Os `use …;`: trazer um nome não é usá-lo.
    pub importacoes: Vec<Range<usize>>,
    /// Onde se dá valor a um campo, ao criar o tipo ou depois: preenchê-lo não é usá-lo.
    pub escritas: HashSet<Range<usize>>,
    /// O que só compila com alguma configuração, as macros, que só compilam onde alguém as chama, e os exemplos da documentação.
    pub condicionais: Vec<Range<usize>>,
    /// O texto como vai para a cópia.
    pub com_marcas: String,
    /// Onde cada marca está nele, e a posição no texto do ponto que ela marca.
    marcas: Vec<(Range<usize>, usize)>,
}

/// Os arquivos de Rust do projeto que a gramática entende. Os outros também se compilam, sem marca.
pub(super) fn ler(dir: &Path, arquivos: &[String]) -> Result<Vec<Fonte>, String> {
    let codigo: Vec<&String> = arquivos.iter().filter(|a| Lingua::de(a) == Some(Lingua::Rust) && !de_terceiros(a)).collect();
    let base = files::base_projeto(dir);
    let lidas = em_paralelo(&codigo, |caminho| ler_um(caminho, leitura::ler(dir, &base, caminho, Lingua::Rust.teto()).ok()?), |_| {})?;
    let mut lidas: Vec<(Fonte, Funcoes)> = lidas.into_iter().flatten().collect();
    // Só depois de ler todos se sabe que `mod` só existe nos testes.
    let mut lidos: Vec<Lido> = lidas.iter().map(|(fonte, funcoes)| Lido { caminho: &fonte.caminho, lingua: Lingua::Rust, funcoes, fora: false }).collect();
    marcar_testes(&mut lidos);
    let de_teste: Vec<bool> = lidos.iter().map(|l| l.fora).collect();
    for ((fonte, _), de_teste) in lidas.iter_mut().zip(de_teste) {
        fonte.de_teste = de_teste;
        for ponto in &mut fonte.pontos {
            ponto.de_teste |= de_teste;
        }
    }
    Ok(lidas.into_iter().map(|(fonte, _)| fonte).collect())
}

fn ler_um(caminho: &str, texto: String) -> Option<(Fonte, Funcoes)> {
    let arvore = Lingua::Rust.analisar(&texto)?;
    let raiz = arvore.root_node();
    let funcoes = Lingua::Rust.gramatica().funcoes(caminho, &texto, raiz);
    let aceita_fim = !raiz.has_error() && raiz.named_children(&mut raiz.walk()).all(|no| e_item(no.kind()));
    let mut fonte = Fonte {
        caminho: caminho.into(),
        texto,
        de_teste: false,
        pontos: Vec::new(),
        blocos: Vec::new(),
        modulos: Vec::new(),
        no_fim: aceita_fim,
        importacoes: Vec::new(),
        escritas: HashSet::new(),
        condicionais: Vec::new(),
        com_marcas: String::new(),
        marcas: Vec::new(),
    };
    let por_inicio: HashMap<usize, &Funcao> = funcoes.funcoes.iter().map(|f| (f.trecho.start, f)).collect();
    // O que um gerador escreveu não se arruma, mas usa o resto.
    let marcar = !gerado(&fonte.texto);
    let mut num_exemplo = false;
    percorrer(raiz, |no| {
        match no.kind() {
            "use_declaration" => fonte.importacoes.push(no.byte_range()),
            "mod_item" if no.child_by_field_name("body").is_none() => fonte.modulos.extend(no.child_by_field_name("name").map(|n| fonte.texto[n.byte_range()].to_string())),
            "impl_item" => fonte.blocos.extend(bloco(no)),
            "trait_item" => {
                fonte.blocos.extend(bloco(no));
                fonte.pontos.extend(tipo(no, &fonte.texto, marcar));
            }
            "struct_item" | "enum_item" | "union_item" | "type_item" => fonte.pontos.extend(tipo(no, &fonte.texto, marcar)),
            "function_item" => fonte.pontos.extend(por_inicio.get(&no.start_byte()).map(|f| ponto_da_funcao(f, no, &fonte.texto, marcar))),
            "const_item" | "static_item" => fonte.pontos.extend(constante(no, &fonte.texto, marcar)),
            "field_declaration" if marcar => fonte.pontos.extend(do_tipo(no, &fonte.texto)),
            "field_initializer" | "shorthand_field_initializer" => drop(fonte.escritas.insert(no.byte_range())),
            "assignment_expression" => fonte.escritas.extend(no.child_by_field_name("left").map(|n| n.byte_range())),
            "line_comment" | "block_comment" => fonte.condicionais.extend(exemplo(no, &fonte.texto, &mut num_exemplo)),
            _ => fonte.condicionais.extend(condicional(no, &fonte.texto)),
        }
        true
    });
    fonte.marcar(aceita_fim);
    Some((fonte, funcoes))
}

fn ponto_da_funcao(f: &Funcao, no: Node, texto: &str, marcar: bool) -> Ponto {
    let nome = ultimo_nome(&f.chave);
    Ponto {
        especie: Especie::Funcao,
        nome: nome_da_chave(&f.chave),
        marca: marca(nome),
        linha: f.linha,
        trecho: f.trecho.clone(),
        marcado: marcar && !f.com_erro && f.alcance != Alcance::Incerto && f.chave != "main" && !ja_obsoleto(no, texto),
        so_cumpre: marcar && so_cumpre(no, texto),
        publico: f.alcance == Alcance::Publico,
        de_teste: f.de_teste,
    }
}

/// Se o que está no começo de um arquivo com só isto pode ter outro item depois.
fn e_item(tipo: &str) -> bool {
    tipo.ends_with("_item") || tipo.ends_with("_comment") || matches!(tipo, "use_declaration" | "extern_crate_declaration" | "macro_definition" | "macro_invocation" | "expression_statement" | "empty_statement")
}

/// O trecho que `no` deixa condicional: o que vem depois de um `cfg`, uma macro que escolhe por ele, ou o corpo de uma macro.
fn condicional(no: Node, texto: &str) -> Option<Range<usize>> {
    let escrito = |no: Node| &texto[no.byte_range()];
    match no.kind() {
        "attribute_item" | "inner_attribute_item" if nome_do_atributo(escrito(no)).starts_with("cfg") && !e_de_teste(escrito(no)) => Some(alvo_do_atributo(no).byte_range()),
        "macro_definition" => Some(no.byte_range()),
        "macro_invocation" if escrito(no).contains("cfg") => Some(no.byte_range()),
        _ => None,
    }
}

/// O que o atributo atinge. Fora das listas em que ele vem solto antes do seu alvo, é tudo o que está em volta.
fn alvo_do_atributo(no: Node) -> Node {
    let Some(acima) = no.parent() else { return no };
    let em_lista = ["source_file", "declaration_list", "block", "field_declaration_list", "enum_variant_list"].contains(&acima.kind());
    if no.kind() == "inner_attribute_item" || !em_lista {
        return acima;
    }
    let depois = std::iter::successors(no.next_named_sibling(), |n| n.next_named_sibling());
    depois.into_iter().find(|n| !n.kind().ends_with("_comment") && n.kind() != "attribute_item").unwrap_or(no)
}

/// A linha de um exemplo da documentação, que é um teste que só o `rustdoc` compila. `num_exemplo` diz se já se está num.
fn exemplo(no: Node, texto: &str, num_exemplo: &mut bool) -> Option<Range<usize>> {
    let texto = texto[no.byte_range()].trim_end();
    let linha = texto.strip_prefix("///").or_else(|| texto.strip_prefix("//!"));
    let cerca = linha.is_some_and(|l| l.trim_start().starts_with("```"));
    *num_exemplo = linha.is_some() && *num_exemplo != cerca;
    (*num_exemplo || (no.kind() == "block_comment" && texto.contains("```"))).then(|| no.byte_range())
}

impl Fonte {
    /// Escreve as marcas, cada uma na linha do ponto dela: as linhas não mudam. Com `aceita_fim`, também um item no fim, para o
    /// compilador dizer se leu o arquivo.
    fn marcar(&mut self, aceita_fim: bool) {
        let (mut marcado, mut copiado) = (String::with_capacity(self.texto.len() * 2), 0);
        for (i, ponto) in self.pontos.iter().enumerate().filter(|(_, p)| p.marcado) {
            marcado.push_str(&self.texto[copiado..ponto.trecho.start]);
            copiado = ponto.trecho.start;
            let inicio = marcado.len();
            let nome = format!("saude:{}|{i}", self.caminho);
            marcado.push_str(&format!("#[allow({COMPILADO})] #[deprecated(note = {nome:?})] "));
            self.marcas.push((inicio..marcado.len(), copiado));
        }
        marcado.push_str(&self.texto[copiado..]);
        if aceita_fim {
            marcado.push_str(&format!("\n#[allow({COMPILADO})] const _: () = ();\n"));
        }
        self.com_marcas = marcado;
    }

    /// De uma posição no texto com as marcas para a do original; a que está numa marca vira a do ponto dela.
    pub(super) fn original(&self, posicao: usize) -> usize {
        let antes = self.marcas.partition_point(|(marca, _)| marca.start <= posicao);
        match self.marcas[..antes].last() {
            Some((marca, ponto)) => ponto + posicao.saturating_sub(marca.end),
            None => posicao,
        }
    }

    /// As marcas das palavras de `trecho`.
    pub(super) fn palavras(&self, trecho: Range<usize>) -> impl Iterator<Item = u32> + '_ {
        palavras(&self.texto[trecho]).map(marca)
    }
}
