//! A leitura pela árvore do tree-sitter. A descida é por uma pilha própria, sem recursão: código gerado aninha mais do que
//! a pilha de uma thread aguenta.
use super::fichas;
use super::fonte::{Bloco, Coletor, Fim, Folha, Vis, GRUPOS_ANINHADOS};
use std::cell::RefCell;
use tree_sitter::{Node, Parser, Tree};

thread_local! {
    /// Um `Parser` por thread (`extrair` roda em várias), reaproveitado: um por arquivo alocaria tudo de novo.
    static PARSER: RefCell<Parser> = RefCell::new({
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_rust::LANGUAGE.into()).expect("a gramática de Rust é da versão do tree-sitter");
        parser
    });
}

/// A árvore de um texto em Rust.
pub(super) fn analisar(texto: &str) -> Option<Tree> {
    PARSER.with_borrow_mut(|parser| parser.parse(texto, None))
}

/// Se o nó é pontuação ou palavra-chave: uma folha sem nome, de que nenhuma das duas passadas tira nada. São boa parte
/// da árvore.
pub(super) fn e_ficha_solta(no: Node) -> bool {
    !no.is_named() && no.child_count() == 0
}

/// Um nó em que se desceu.
#[derive(Clone, Copy, Default)]
struct Quadro {
    /// Os filhos estão em posição de item: um atributo vale para o irmão seguinte, que encerra o que ficou pendente.
    itens: bool,
    /// O que o `declaration_list` filho abre.
    corpo: Option<Bloco>,
    /// O bloco a retomar ao sair.
    voltar: Option<usize>,
    /// Num `attribute`, o `id` do nó que é o nome dele.
    nome_de_atributo: Option<usize>,
}

pub(super) fn percorrer(coletor: &mut Coletor, raiz: Node) {
    let mut cursor = raiz.walk();
    let mut pilha: Vec<Quadro> = Vec::new();
    loop {
        let pai = pilha.last().copied().unwrap_or_default();
        let no = cursor.node();
        if let Some(quadro) = (!e_ficha_solta(no)).then(|| coletor.entrar(no, pai)).flatten() {
            if cursor.goto_first_child() {
                pilha.push(quadro);
                continue;
            }
            coletor.sair(quadro);
        }
        loop {
            let no = cursor.node();
            let encerra = no.is_named() && !no.is_extra() && no.kind() != "attribute_item";
            if encerra && pilha.last().is_some_and(|q| q.itens) {
                coletor.fim_do_item();
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
            if let Some(quadro) = pilha.pop() {
                coletor.sair(quadro);
            }
        }
    }
}

fn filhos(no: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = no.walk();
    let filhos = no.children(&mut cursor).filter(|f| !f.is_extra()).collect();
    filhos
}

impl<'a> Coletor<'a> {
    /// Anota o que o nó diz e devolve o quadro para descer nele, se há o que ver dentro.
    fn entrar(&mut self, no: Node, pai: Quadro) -> Option<Quadro> {
        let dentro = Quadro::default();
        match no.kind() {
            "source_file" => Some(Quadro { itens: true, ..dentro }),
            "declaration_list" => match pai.corpo {
                Some(bloco) => Some(self.entrar_no_bloco(no, bloco)),
                // O de um `mod`, que já abriu o bloco dele.
                None => Some(Quadro { itens: true, ..dentro }),
            },
            "block" => Some(self.entrar_no_bloco(no, Bloco::Local)),
            // Nada se declara num campo ou variante: o que uma macro escrita ali nomeia é do tipo.
            "field_declaration_list" | "enum_variant_list" => Some(Quadro { itens: false, ..self.entrar_no_bloco(no, Bloco::DeTipo) }),
            "expression_statement" => Some(Quadro { itens: pai.itens, ..dentro }),
            "attribute_item" => {
                if pai.itens {
                    self.atributo(no);
                }
                Some(dentro)
            }
            "attribute" => Some(Quadro { nome_de_atributo: no.named_child(0).map(|nome| nome.id()), ..dentro }),
            "mod_item" => self.modulo(no),
            "use_declaration" => {
                self.uso(no);
                None
            }
            "extern_crate_declaration" => {
                self.extern_crate_na_arvore(no);
                None
            }
            "struct_item" | "enum_item" | "union_item" | "type_item" | "associated_type" => {
                self.item(no, true);
                Some(dentro)
            }
            "function_item" | "function_signature_item" | "const_item" | "static_item" => {
                self.item(no, false);
                Some(dentro)
            }
            "trait_item" => {
                self.item(no, true);
                Some(Quadro { corpo: Some(Bloco::DeTipo), ..dentro })
            }
            "impl_item" => Some(Quadro { corpo: Some(Bloco::DeTipo), ..dentro }),
            "foreign_mod_item" => Some(Quadro { corpo: Some(Bloco::Transparente), ..dentro }),
            // O que uma macro recebe o tree-sitter deixa em fichas.
            "macro_definition" | "macro_invocation" => {
                self.por_fichas(no, pai.itens);
                None
            }
            // Os argumentos de um atributo: uma `{` neles não pode levar o que os atributos anteriores disseram.
            "token_tree" => {
                let pendente = std::mem::take(&mut self.pendente);
                self.por_fichas(no, false);
                self.pendente = pendente;
                None
            }
            // O caminho de um `pub(in …)` é visibilidade, não dependência.
            "visibility_modifier" => None,
            "scoped_identifier" | "scoped_type_identifier" => match self.achatar(no) {
                Some((global, segmentos)) => {
                    match pai.nome_de_atributo == Some(no.id()) {
                        true => self.citar_atributo(no.start_byte(), global, segmentos, false),
                        false => self.citar(no.start_byte(), global, segmentos, Fim::Item, false, false),
                    }
                    None
                }
                // `<T as X>::y`, `Vec::<u8>::new`: o que vem depois é do tipo, e só o de dentro diz algo.
                None => Some(dentro),
            },
            _ => Some(dentro),
        }
    }

    /// Lê `no` por fichas e volta ao bloco em que se estava, feche ele o que abriu ou não.
    fn por_fichas(&mut self, no: Node, comeca_item: bool) {
        let voltar = self.escopo;
        fichas::ler(self, no, comeca_item);
        self.escopo = voltar;
    }

    fn entrar_no_bloco(&mut self, no: Node, bloco: Bloco) -> Quadro {
        let voltar = self.escopo;
        self.escopo = self.abrir(bloco);
        self.blocos.insert(no.id(), self.escopo);
        Quadro { itens: true, voltar: Some(voltar), ..Quadro::default() }
    }

    fn sair(&mut self, quadro: Quadro) {
        if let Some(voltar) = quadro.voltar {
            self.escopo = voltar;
        }
    }

    fn texto_de(&self, no: Node) -> &'a str {
        let texto: &'a str = self.texto;
        &texto[no.byte_range()]
    }

    /// O nome que o nó é, já sem o `r#`.
    fn nome(&self, no: Node) -> Option<&'a str> {
        let e_nome = matches!(no.kind(), "identifier" | "type_identifier" | "crate" | "self" | "super");
        let texto = self.texto_de(no);
        e_nome.then(|| texto.strip_prefix("r#").unwrap_or(texto))
    }

    /// Os segmentos de um caminho só de nomes, e se começa em `::`; `None` com genérico ou `<…>` no meio.
    fn achatar(&self, mut no: Node) -> Option<(bool, Vec<String>)> {
        let mut segmentos = Vec::new();
        let global = loop {
            if !matches!(no.kind(), "scoped_identifier" | "scoped_type_identifier") {
                segmentos.push(self.nome(no)?.to_string());
                break false;
            }
            segmentos.push(self.nome(no.child_by_field_name("name")?)?.to_string());
            match no.child_by_field_name("path") {
                Some(caminho) => no = caminho,
                None => break true,
            }
        };
        segmentos.reverse();
        Some((global, segmentos))
    }

    /// Guarda o `#[cfg(…)]` (só que há um), o `#[path = "…"]`, os `path` de um `#[cfg_attr(…)]` e o `#[macro_export]`.
    fn atributo(&mut self, no: Node) {
        let Some(atributo) = filhos(no).into_iter().find(|f| f.kind() == "attribute") else { return };
        let partes = filhos(atributo);
        match partes.first().map(|p| self.texto_de(*p)) {
            Some("path") => {
                let valor = atributo.child_by_field_name("value").filter(|v| matches!(v.kind(), "string_literal" | "raw_string_literal"));
                self.pendente.atributo = valor.and_then(|v| fichas::conteudo_de_string(self.texto_de(v))).map(str::to_string);
            }
            Some("cfg") => self.pendente.cfg = true,
            Some("macro_export") => self.pendente.exportar = true,
            Some("cfg_attr") => {
                if let Some(argumentos) = atributo.child_by_field_name("arguments") {
                    self.pendente.condicionais.extend(fichas::paths(self.texto, argumentos));
                }
            }
            _ => {}
        }
    }

    fn visibilidade(&self, item: Node) -> Vis {
        let Some(vis) = filhos(item).into_iter().find(|f| f.kind() == "visibility_modifier") else { return Vis::Privada };
        // `pub`, `pub(alvo)` ou `pub(in caminho)`.
        let partes = filhos(vis);
        if partes.first().is_none_or(|p| p.kind() != "pub") {
            return Vis::Privada;
        }
        match partes.get(2).map(|p| p.kind()) {
            None => Vis::Publica,
            Some("crate") => Vis::Crate,
            Some("self") => Vis::Privada,
            Some("super") => Vis::Em(vec!["super".to_string()]),
            _ => Vis::Em(partes.get(3).and_then(|c| self.achatar(*c)).map_or_else(Vec::new, |(_, segmentos)| segmentos)),
        }
    }

    /// `struct`, `enum`, `union`, `trait`, `type`, `fn`, `const` e `static`.
    fn item(&mut self, no: Node, tipo: bool) {
        let Some(nome) = no.child_by_field_name("name").and_then(|n| self.nome(n)) else { return };
        self.pendente.vis = self.visibilidade(no);
        self.declarar_item(nome, tipo);
    }

    fn modulo(&mut self, no: Node) -> Option<Quadro> {
        let nome = no.child_by_field_name("name").and_then(|n| self.nome(n))?;
        let em = filhos(no).into_iter().find(|f| f.kind() == "mod")?.start_byte();
        self.pendente.vis = self.visibilidade(no);
        let com_corpo = no.child_by_field_name("body").is_some();
        let voltar = self.escopo;
        self.declarar_modulo(em, nome, com_corpo);
        if com_corpo {
            self.blocos.insert(no.id(), self.escopo);
        }
        com_corpo.then_some(Quadro { voltar: Some(voltar), ..Quadro::default() })
    }

    fn uso(&mut self, no: Node) {
        let Some(argumento) = no.child_by_field_name("argument") else { return };
        self.pendente.vis = self.visibilidade(no);
        let mut folhas = Vec::new();
        self.folhas(argumento, &mut Vec::new(), false, None, 0, &mut folhas);
        self.usar(folhas, false, false);
    }

    /// As pontas da árvore de um `use` a partir de `prefixo`, que volta como estava. `em` é o começo do caminho, se já
    /// começou.
    fn folhas(&self, no: Node, prefixo: &mut Vec<String>, mut global: bool, em: Option<usize>, fundo: usize, saida: &mut Vec<Folha>) {
        let base = prefixo.len();
        let inicio = em.unwrap_or(no.start_byte());
        match no.kind() {
            "use_list" if fundo < GRUPOS_ANINHADOS => {
                for filho in filhos(no).into_iter().filter(|f| f.is_named()) {
                    self.folhas(filho, prefixo, global, em, fundo + 1, saida);
                }
            }
            "scoped_use_list" => {
                let caminho = no.child_by_field_name("path");
                let comecou = caminho.is_some() || filhos(no).first().is_some_and(|f| f.kind() == "::");
                global |= caminho.is_none() && comecou;
                self.juntar(prefixo, &mut global, caminho);
                if let Some(lista) = no.child_by_field_name("list") {
                    self.folhas(lista, prefixo, global, em.or(comecou.then_some(inicio)), fundo, saida);
                }
            }
            "use_wildcard" => {
                let caminho = filhos(no).into_iter().find(|f| f.is_named());
                global |= caminho.is_none() && filhos(no).first().is_some_and(|f| f.kind() == "::");
                self.juntar(prefixo, &mut global, caminho);
                saida.push(Folha::glob(prefixo, global, inicio));
            }
            "use_as_clause" => {
                if self.juntar(prefixo, &mut global, no.child_by_field_name("path")) {
                    let apelido = no.child_by_field_name("alias").and_then(|a| self.nome(a));
                    saida.push(Folha::nomeada(prefixo, global, inicio, Some(apelido)));
                }
            }
            _ => {
                if self.juntar(prefixo, &mut global, Some(no)) {
                    saida.push(Folha::nomeada(prefixo, global, inicio, None));
                }
            }
        }
        prefixo.truncate(base);
    }

    /// Acrescenta um caminho ao prefixo de um `use`; um `::` na frente dele faz o `use` inteiro global.
    fn juntar(&self, prefixo: &mut Vec<String>, global: &mut bool, caminho: Option<Node>) -> bool {
        let Some((de_fora, segmentos)) = caminho.and_then(|c| self.achatar(c)) else { return false };
        *global |= de_fora;
        prefixo.extend(segmentos);
        true
    }

    fn extern_crate_na_arvore(&mut self, no: Node) {
        let Some(campo) = no.child_by_field_name("name") else { return };
        let Some(nome) = self.nome(campo) else { return };
        let apelido = no.child_by_field_name("alias").map_or(Some(nome), |a| self.nome(a));
        self.pendente.vis = self.visibilidade(no);
        self.extern_crate(campo.start_byte(), nome, apelido, false, false);
    }
}
