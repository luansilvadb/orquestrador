//! O que o código escreve e só a conascência precisa, numa segunda descida pela árvore (a de um arquivo que a gramática
//! entende): os nomes soltos, as chamadas com muitos argumentos posicionais e o que cada tipo do arquivo tem. A descida é
//! por uma pilha própria, como a de `sintaxe`. De um caminho `a::b` só o primeiro nome é daqui: o que começa num item em
//! escopo (`Tipo::novo`) usa o `use` que o traz, e para a resolução não é dependência; o que começa num módulo ela conta.
//!
//! **Nomes locais.** Um parâmetro, `let`, padrão ou genérico encobre o que um `use` trouxe. O leitor não avalia até onde
//! ele vale: dentro do item (função, `impl`, tipo) em que aparece, o nome deixa de contar.
use super::super::leitor::MUITOS_ARGUMENTOS;
use super::chamado::{self, argumentos, Peca};
use super::fonte::{Caminho, Chamada, Coletor};
use super::sintaxe::e_ficha_solta;
use std::collections::{BTreeMap, HashSet};
use tree_sitter::{Node, TreeCursor};

/// Macros da biblioteca padrão que avaliam como expressões o que recebem: uma chamada dentro delas é uma chamada.
const DE_EXPRESSAO: [&str; 20] = [
    "assert", "assert_eq", "assert_ne", "dbg", "debug_assert", "debug_assert_eq", "debug_assert_ne", "eprint", "eprintln", "format",
    "format_args", "panic", "print", "println", "todo", "unimplemented", "unreachable", "vec", "write", "writeln",
];

/// Os nós cujo campo `name` declara um nome em vez de usar um.
const DECLARAM: [&str; 13] = [
    "associated_type", "const_item", "const_parameter", "enum_item", "enum_variant", "function_item", "function_signature_item",
    "mod_item", "static_item", "struct_item", "trait_item", "type_item", "type_parameter",
];

/// Um nó em que se desceu.
struct Quadro<'t> {
    tipo: &'t str,
    /// O bloco a retomar ao sair.
    voltar: usize,
    /// Um identificador aqui é parte de um padrão.
    padrao: bool,
    /// Abriu um item cujos nomes locais valem só nele.
    unidade: bool,
}

/// Quantas vezes cada nome é escrito solto, por (bloco, nome).
type Referencias = BTreeMap<(usize, String), usize>;

/// Um item aberto: quantas chamadas havia antes dele, o que se escreveu nele, os nomes locais vistos e, num `impl`, o que
/// o `Self` é.
struct Unidade<'a> {
    chamadas: usize,
    referencias: Referencias,
    locais: HashSet<&'a str>,
    proprio: Option<Proprio>,
}

/// O tipo de um `impl` e as funções escritas nele.
struct Proprio {
    tipo: Caminho,
    funcoes: HashSet<String>,
}

/// Como tratar o que uma macro recebe.
#[derive(Clone, Copy)]
struct NaMacro {
    /// As chamadas são chamadas; senão, o destino delas é incerto.
    certa: bool,
    /// Os nomes soltos são usos.
    nomes: bool,
    /// Há chamadas a ler; nos argumentos de um atributo, não.
    chamadas: bool,
    /// É o molde de um `macro_rules!`.
    molde: bool,
    /// Só o primeiro argumento é expressão (`matches!`); o resto é padrão.
    primeiro: bool,
}

struct Escritos<'c, 'a> {
    coletor: &'c mut Coletor<'a>,
    /// Os nomes que algum `use` traz: só o que se escreve deles interessa guardar.
    trazidos: HashSet<String>,
    escopo: usize,
    unidades: Vec<Unidade<'a>>,
}

pub(super) fn coletar(coletor: &mut Coletor, raiz: Node) {
    let trazidos = coletor.fonte.usos.iter().filter_map(|u| u.nome.clone()).collect();
    let mut escritos = Escritos { coletor, trazidos, escopo: 0, unidades: Vec::new() };
    let mut cursor = raiz.walk();
    let mut pilha: Vec<Quadro> = Vec::new();
    loop {
        let no = cursor.node();
        if let Some(quadro) = (!e_ficha_solta(no)).then(|| escritos.visitar(no, &cursor, pilha.last())).flatten() {
            if cursor.goto_first_child() {
                pilha.push(quadro);
                continue;
            }
            escritos.sair(quadro);
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            if let Some(quadro) = pilha.pop() {
                escritos.sair(quadro);
            }
        }
    }
}

fn filhos(no: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = no.walk();
    let filhos = no.children(&mut cursor).filter(|f| !f.is_extra()).collect();
    filhos
}

/// Se a ficha pode ser o nome de uma função. Numa macro, a gramática não chama de `identifier` o `str`, o `bool` ou o
/// `u8` (são `primitive_type`) nem `default`, `union` e `gen`, que só são palavras em alguns lugares.
fn pode_ser_funcao(tipo: &str) -> bool {
    matches!(tipo, "identifier" | "type_identifier" | "primitive_type" | "default" | "union" | "gen")
}

/// O que uma ficha de macro é para quem procura o caminho de uma chamada.
fn peca_de<'a>(texto: &'a str, ficha: Node) -> Peca<'a> {
    let escrito = &texto[ficha.byte_range()];
    match ficha.kind() {
        "crate" | "self" | "super" => Peca::Nome(escrito),
        tipo if pode_ser_funcao(tipo) => Peca::Nome(escrito.strip_prefix("r#").unwrap_or(escrito)),
        "metavariable" => Peca::Metavariavel(escrito),
        "::" => Peca::DoisPontos,
        "<" => Peca::Menor(1),
        "<<" => Peca::Menor(2),
        ">" => Peca::Maior(1),
        ">>" => Peca::Maior(2),
        "$" => Peca::Dolar,
        "." => Peca::Ponto,
        "as" => Peca::As,
        "fn" | "struct" => Peca::Declara,
        _ => Peca::Outra,
    }
}

/// Um nome de variável ou parâmetro, que pela convenção começa em minúscula ou `_`; o resto num padrão é constante, tipo
/// ou variante.
fn de_variavel(nome: &str) -> bool {
    nome.starts_with(|c: char| c.is_lowercase() || c == '_')
}

impl<'a> Escritos<'_, 'a> {
    fn texto(&self, no: Node) -> &'a str {
        let texto: &'a str = self.coletor.texto;
        let nome = &texto[no.byte_range()];
        nome.strip_prefix("r#").unwrap_or(nome)
    }

    /// Anota o que o nó diz e devolve o quadro para descer nele, se há o que ver dentro. `cursor` está em `no`.
    fn visitar<'t>(&mut self, no: Node<'t>, cursor: &TreeCursor<'t>, pai: Option<&Quadro>) -> Option<Quadro<'t>> {
        let tipo = no.kind();
        let de = pai.map_or("", |p| p.tipo);
        let herdado = pai.is_some_and(|p| p.padrao);
        // O campo custa caro e só decide num nome ou onde há padrão.
        let importa = herdado
            || matches!(tipo, "identifier" | "type_identifier")
            || matches!(de, "let_declaration" | "parameter" | "for_expression" | "let_condition" | "closure_parameters" | "match_pattern");
        let campo = importa.then(|| cursor.field_name()).flatten();
        let padrao = match (de, campo) {
            (_, Some("type" | "condition")) => false,
            ("let_declaration" | "parameter" | "for_expression" | "let_condition", Some("pattern")) => true,
            ("closure_parameters" | "match_pattern", _) => true,
            _ => herdado,
        };
        let voltar = self.escopo;
        // Um nó que abre bloco tem filhos.
        if let Some(&escopo) = (no.child_count() > 0).then(|| self.coletor.blocos.get(&no.id())).flatten() {
            self.escopo = escopo;
        }
        let (mut unidade, mut proprio) = (false, None);
        match tipo {
            "use_declaration" | "extern_crate_declaration" | "visibility_modifier" | "attribute_item" | "inner_attribute_item" | "line_comment"
            | "block_comment" | "string_literal" | "raw_string_literal" | "char_literal" | "lifetime" | "label" => return None,
            "macro_definition" => {
                // O que a regra devolve é molde: não se sabe onde vai parar.
                for regra in filhos(no) {
                    if let Some(corpo) = regra.child_by_field_name("right") {
                        self.na_macro(corpo, NaMacro { certa: false, nomes: false, chamadas: true, molde: true, primeiro: false });
                    }
                }
                return None;
            }
            "macro_invocation" => {
                self.invocacao(no);
                return None;
            }
            "identifier" | "type_identifier" => {
                self.nome_solto(no, campo, de, padrao);
                return None;
            }
            // `Tipo { x }` num padrão liga a variável `x`.
            "shorthand_field_identifier" => {
                self.local(self.texto(no));
                return None;
            }
            "call_expression" => self.chamada(no),
            "function_item" | "struct_item" | "union_item" | "const_item" | "static_item" => unidade = true,
            "type_item" => {
                self.do_tipo_apelidado(no);
                unidade = true;
            }
            "impl_item" => {
                proprio = self.do_impl(no);
                unidade = true;
            }
            "trait_item" => {
                self.do_trait(no);
                unidade = true;
            }
            "enum_item" => {
                self.do_enum(no);
                unidade = true;
            }
            _ => {}
        }
        if unidade {
            let chamadas = self.coletor.fonte.chamadas.len();
            self.unidades.push(Unidade { chamadas, referencias: Referencias::new(), locais: HashSet::new(), proprio });
        }
        Some(Quadro { tipo, voltar, padrao, unidade })
    }

    fn sair(&mut self, quadro: Quadro) {
        self.escopo = quadro.voltar;
        let Some(unidade) = self.unidades.pop_if(|_| quadro.unidade) else { return };
        for (chave, vezes) in unidade.referencias {
            if !unidade.locais.contains(chave.1.as_str()) {
                *self.referencias().entry(chave).or_default() += vezes;
            }
        }
        for chamada in &mut self.coletor.fonte.chamadas[unidade.chamadas..] {
            let primeiro = &chamada.caminho.segmentos[0];
            // Uma variável não encobre `nome::…`, que é de módulos e tipos; um genérico encobre.
            let pode = chamada.caminho.segmentos.len() == 1 || !de_variavel(primeiro);
            if pode && !chamada.caminho.global && unidade.locais.contains(primeiro.as_str()) {
                chamada.incerta = true;
                chamada.generico |= chamada.caminho.segmentos.len() > 1;
            }
        }
    }

    /// Onde o que se escreve agora é anotado: no item aberto, ou no arquivo.
    fn referencias(&mut self) -> &mut Referencias {
        match self.unidades.last_mut() {
            Some(unidade) => &mut unidade.referencias,
            None => &mut self.coletor.fonte.referencias,
        }
    }

    fn referencia(&mut self, nome: &str) {
        if self.trazidos.contains(nome) {
            let chave = (self.escopo, nome.to_string());
            *self.referencias().entry(chave).or_default() += 1;
        }
    }

    fn local(&mut self, nome: &'a str) {
        if let Some(unidade) = self.unidades.last_mut() {
            unidade.locais.insert(nome);
        }
    }

    fn nome_solto(&mut self, no: Node, campo: Option<&str>, de: &str, padrao: bool) {
        let nome = self.texto(no);
        if campo == Some("name") && DECLARAM.contains(&de) {
            if matches!(de, "type_parameter" | "const_parameter") {
                self.local(nome);
            }
        } else if matches!(de, "scoped_identifier" | "scoped_type_identifier") {
            // Só o primeiro segmento é um nome em escopo. O de um módulo não conta: é o `use` dele que não traz item.
            if campo == Some("path") {
                self.referencia(nome);
            }
        } else if padrao && de_variavel(nome) {
            self.local(nome);
        } else {
            self.referencia(nome);
        }
    }

    /// Os segmentos da função chamada, sem os argumentos genéricos, e se é `<T>::f` ou `<T as X>::f`, de que vale o `X`;
    /// `None` em método e no que não é um caminho.
    fn caminho_de(&self, mut no: Node) -> Option<(Caminho, bool)> {
        let mut segmentos = Vec::new();
        let mut qualificada = false;
        let global = loop {
            match no.kind() {
                "scoped_identifier" | "scoped_type_identifier" => {
                    segmentos.push(self.texto(no.child_by_field_name("name")?).to_string());
                    match no.child_by_field_name("path") {
                        Some(caminho) => no = caminho,
                        None => break true,
                    }
                }
                "generic_type" => no = no.child_by_field_name("type")?,
                "bracketed_type" => {
                    let dentro = no.named_child(0)?;
                    no = if dentro.kind() == "qualified_type" { dentro.child_by_field_name("alias")? } else { dentro };
                    qualificada = true;
                }
                "identifier" | "type_identifier" | "crate" | "self" | "super" => {
                    segmentos.push(self.texto(no).to_string());
                    break false;
                }
                _ => return None,
            }
        };
        segmentos.reverse();
        Some((Caminho { global, segmentos }, qualificada))
    }

    /// `em` é o byte em que a chamada começa.
    fn anotar(&mut self, em: usize, mut caminho: Caminho, argumentos: usize, mut incerta: bool, desconhecida: bool, molde: bool) {
        // `Self::f` e `Self(…)` são do tipo do `impl`, que pode ser de outro módulo, com funções noutros arquivos: procura-se
        // pelo nome dele, e o destino nunca é certo.
        if let ([primeiro, resto @ ..], false) = (caminho.segmentos.as_slice(), caminho.global) {
            let proprio = self.unidades.iter().rev().find_map(|u| u.proprio.as_ref()).filter(|_| primeiro == "Self");
            // A função escrita no próprio `impl` é daqui: fica o `Self`, que não leva a lugar nenhum.
            if let Some(Proprio { tipo, .. }) = proprio.filter(|p| !matches!(resto, [funcao] if p.funcoes.contains(funcao))) {
                caminho = Caminho { global: tipo.global, segmentos: tipo.segmentos.iter().chain(resto).cloned().collect() };
                incerta = true;
            }
        }
        let (linha, coluna) = self.coletor.linhas.posicao(em);
        let chamada = Chamada { escopo: self.escopo, caminho, argumentos, linha, coluna, incerta, desconhecida, generico: false, molde };
        self.coletor.fonte.chamadas.push(chamada);
    }

    fn chamada(&mut self, no: Node) {
        let Some(mut funcao) = no.child_by_field_name("function") else { return };
        // `(a::f)(…)` chama o mesmo que `a::f(…)`.
        while funcao.kind() == "parenthesized_expression" {
            let Some(dentro) = funcao.named_child(0) else { return };
            funcao = dentro;
        }
        if funcao.kind() == "generic_function" {
            let Some(sem_genericos) = funcao.child_by_field_name("function") else { return };
            funcao = sem_genericos;
        }
        let Some(quantos) = no.child_by_field_name("arguments").map(argumentos) else { return };
        if quantos < MUITOS_ARGUMENTOS {
            return;
        }
        if let Some((caminho, qualificada)) = self.caminho_de(funcao) {
            self.anotar(funcao.start_byte(), caminho, quantos, qualificada, false, false);
        }
    }

    /// Anota as funções do `impl` e devolve o que o `Self` é nele.
    fn do_impl(&mut self, no: Node) -> Option<Proprio> {
        let mut tipo = no.child_by_field_name("type")?;
        if tipo.kind() == "generic_type" {
            tipo = tipo.child_by_field_name("type")?;
        }
        let corpo = no.child_by_field_name("body")?;
        let mut funcoes = HashSet::new();
        for funcao in filhos(corpo).into_iter().filter(|f| matches!(f.kind(), "function_item" | "function_signature_item")) {
            let Some(nome) = funcao.child_by_field_name("name").map(|nome| self.texto(nome)) else { continue };
            funcoes.insert(nome.to_string());
            // O `impl` de um tipo escrito com caminho é de um tipo de outro lugar.
            if tipo.kind() == "type_identifier" {
                let chave = (self.coletor.fonte.escopos[self.escopo].modulo, self.texto(tipo).to_string(), nome.to_string());
                // Sem corpo, quem completa é uma macro: não dá destino certo.
                match funcao.kind() {
                    "function_item" => self.coletor.fonte.associadas.insert(chave),
                    _ => self.coletor.fonte.associadas_incertas.insert(chave),
                };
            }
        }
        self.caminho_de(tipo).map(|(tipo, _)| Proprio { tipo, funcoes })
    }

    fn do_tipo_apelidado(&mut self, no: Node) {
        let (Some(nome), Some(mut tipo)) = (no.child_by_field_name("name"), no.child_by_field_name("type")) else { return };
        if tipo.kind() == "generic_type" {
            let Some(sem_genericos) = tipo.child_by_field_name("type") else { return };
            tipo = sem_genericos;
        }
        if let Some((caminho, false)) = self.caminho_de(tipo) {
            let modulo = self.coletor.fonte.escopos[self.escopo].modulo;
            self.coletor.fonte.tipos_apelidados.push((modulo, self.texto(nome).to_string(), caminho));
        }
    }

    fn do_trait(&mut self, no: Node) {
        let (Some(nome), Some(corpo)) = (no.child_by_field_name("name"), no.child_by_field_name("body")) else { return };
        let modulo = self.coletor.fonte.escopos[self.escopo].modulo;
        for funcao in filhos(corpo).into_iter().filter(|f| matches!(f.kind(), "function_item" | "function_signature_item")) {
            if let Some(funcao) = funcao.child_by_field_name("name") {
                self.coletor.fonte.de_trait.insert((modulo, self.texto(nome).to_string(), self.texto(funcao).to_string()));
            }
        }
    }

    fn do_enum(&mut self, no: Node) {
        let (Some(tipo), Some(corpo)) = (no.child_by_field_name("name"), no.child_by_field_name("body")) else { return };
        let modulo = self.coletor.fonte.escopos[self.escopo].modulo;
        for variante in filhos(corpo).into_iter().filter(|v| v.kind() == "enum_variant") {
            let de_tupla = variante.child_by_field_name("body").is_some_and(|b| b.kind() == "ordered_field_declaration_list");
            if let (Some(nome), true) = (variante.child_by_field_name("name"), de_tupla) {
                self.coletor.fonte.associadas.insert((modulo, self.texto(tipo).to_string(), self.texto(nome).to_string()));
            }
        }
    }

    fn invocacao(&mut self, no: Node) {
        let Some(nome) = no.child_by_field_name("macro") else { return };
        let Some((caminho, _)) = self.caminho_de(nome) else { return };
        // Um `nome!` usa o que um `use` trouxe; um `a::nome!` é um caminho, que a resolução conta.
        if nome.kind() == "identifier" {
            self.referencia(self.texto(nome));
        }
        let Some(corpo) = filhos(no).into_iter().find(|f| f.kind() == "token_tree") else { return };
        let segmentos: Vec<&str> = caminho.segmentos.iter().map(String::as_str).collect();
        let modo = NaMacro { certa: false, nomes: true, chamadas: true, molde: false, primeiro: false };
        match segmentos.as_slice() {
            // O segundo argumento é um padrão: só no primeiro pode haver chamada.
            [.., "matches"] => {
                let certa = matches!(segmentos.as_slice(), ["matches"] | ["std" | "core", "matches"]);
                self.na_macro(corpo, NaMacro { certa, nomes: false, primeiro: true, ..modo });
            }
            [nome] | ["std" | "core" | "alloc", nome] => self.na_macro(corpo, NaMacro { certa: DE_EXPRESSAO.contains(nome), ..modo }),
            _ => self.na_macro(corpo, modo),
        }
    }

    /// Lê as fichas que uma macro recebe: os nomes soltos e as chamadas.
    fn na_macro(&mut self, corpo: Node, modo: NaMacro) {
        let mut pendentes = vec![(corpo, modo)];
        while let Some((no, modo)) = pendentes.pop() {
            let mut fichas = filhos(no);
            if modo.primeiro {
                fichas.truncate(fichas.iter().position(|f| f.kind() == ",").unwrap_or(fichas.len()));
            }
            let dentro = NaMacro { primeiro: false, ..modo };
            for (i, ficha) in fichas.iter().enumerate() {
                let antes = |quanto: usize| i.checked_sub(quanto).map(|j| fichas[j].kind());
                match ficha.kind() {
                    "token_tree" | "token_repetition" if antes(1) == Some("!") => {
                        // Uma macro dentro da outra: só continua certa se as duas forem de expressão.
                        let Some(nome) = i.checked_sub(2).map(|j| self.texto(fichas[j])) else { continue };
                        if nome == "matches" {
                            pendentes.push((*ficha, NaMacro { nomes: false, primeiro: true, ..modo }));
                        } else {
                            pendentes.push((*ficha, NaMacro { certa: modo.certa && DE_EXPRESSAO.contains(&nome), ..dentro }));
                        }
                    }
                    "token_tree" | "token_repetition" => {
                        if modo.chamadas && antes(1).is_some_and(|a| pode_ser_funcao(a) || matches!(a, ">" | ">>" | "metavariable")) {
                            self.chamada_em_macro(&fichas, i, modo);
                        }
                        // Os argumentos de um atributo (`#[derive(…)]`) não são chamadas.
                        let chamadas = modo.chamadas && antes(1) != Some("#");
                        pendentes.push((*ficha, NaMacro { chamadas, ..dentro }));
                    }
                    "identifier" if modo.nomes => {
                        // Depois de `.`, `::` ou `$` não é um nome em escopo; antes de `:` ou `=` é o nome de um campo ou de
                        // um argumento.
                        let depois = fichas.get(i + 1).map(|f| f.kind());
                        if !matches!(antes(1), Some("." | "::" | "$")) && !matches!(depois, Some(":" | "=")) {
                            self.referencia(self.texto(*ficha));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// A chamada cujos parênteses estão em `fichas[i]`.
    fn chamada_em_macro(&mut self, fichas: &[Node], i: usize, modo: NaMacro) {
        let texto: &str = self.coletor.texto;
        let parenteses = &texto[fichas[i].byte_range()];
        // Sem três vírgulas não há quatro argumentos: nem se lê de novo.
        if !parenteses.starts_with('(') || filhos(fichas[i]).iter().filter(|f| f.kind() == ",").count() + 1 < MUITOS_ARGUMENTOS {
            return;
        }
        let Some(escrita) = chamado::caminho_antes(|k| peca_de(texto, fichas[k]), i) else { return };
        let Some(quantos) = chamado::argumentos_de(parenteses).filter(|&q| q >= MUITOS_ARGUMENTOS) else { return };
        let incerta = !modo.certa || escrita.qualificada || escrita.desconhecida;
        self.anotar(fichas[escrita.em].start_byte(), escrita.caminho, quantos, incerta, escrita.desconhecida, modo.molde);
    }
}
