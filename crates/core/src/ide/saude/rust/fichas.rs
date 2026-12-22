//! A leitura por fichas, para o que o tree-sitter não interpreta: o que uma macro recebe (`token_tree`), que ele não
//! expande, e um arquivo que a gramática não entende por inteiro. As fichas são as folhas da árvore dele.
use super::super::leitor::MUITOS_ARGUMENTOS;
use super::chamado::{self, Peca};
use super::fonte::{Bloco, Chamada, Coletor, Fim, Folha, Vis, DO_MANIFESTO, GRUPOS_ANINHADOS, INCLUIDO, LIDO_COMO_TEXTO, MONTADO};
use super::sintaxe;
use tree_sitter::Node;

/// O começo do embrulho de `ler_arquivo`.
const EMBRULHO: &str = "m!{";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ficha<'a> {
    /// Identificador, palavra reservada ou número.
    Nome(&'a str),
    /// Identificador cru (`r#nome`), já sem o prefixo: nunca é palavra reservada.
    Cru(&'a str),
    /// O conteúdo de uma string, comum ou crua, sem as aspas e sem tratar os escapes.
    Cadeia(&'a str),
    /// `::`
    Caminho,
    /// `->` e `=>`, para o `>` deles não parecer o que fecha um genérico.
    Seta,
    /// Pontuação, um caractere.
    Sinal(char),
    /// Literal de caractere, número ou bytes, string C e lifetime: só ocupa lugar.
    Outra,
}

/// Lê o que está sob `no`. `comeca_item` diz se a primeira ficha está onde vai um item.
pub(super) fn ler(coletor: &mut Coletor, no: Node, comeca_item: bool) {
    let fichas = fichas(coletor.texto, no, 0);
    interpretar(coletor, fichas, comeca_item, false);
}

/// Um arquivo que a gramática não entende por inteiro. Embrulhado numa invocação, ele é um `token_tree`, que aceita
/// qualquer sequência balanceada de fichas. O que nem assim passa (chaves que não fecham, literal sem fim) é lido das
/// folhas da árvore com erro, `com_erro`. Aqui ninguém passa depois para ler as chamadas: elas saem daqui também.
pub(super) fn ler_arquivo(coletor: &mut Coletor, com_erro: Node) {
    let embrulhado = embrulhar(coletor.texto);
    let fichas = match sintaxe::analisar(&embrulhado).filter(|a| !a.root_node().has_error()) {
        Some(arvore) => fichas(coletor.texto, arvore.root_node(), EMBRULHO.len()),
        None => fichas(coletor.texto, com_erro, 0),
    };
    interpretar(coletor, fichas, true, true);
}

/// `texto` dentro de uma invocação. O que o Rust aceita e a gramática não (o `~` e o `_` de um `\u{…}`) vira algo do
/// mesmo tamanho; as fichas continuam saindo do texto como está.
fn embrulhar(texto: &str) -> String {
    let mut embrulhado = String::from(EMBRULHO);
    for (i, parte) in texto.replace('~', "?").split("\\u{").enumerate() {
        let escape = if i == 0 { 0 } else { parte.find('}').unwrap_or(0) };
        if i > 0 {
            embrulhado.push_str("\\u{");
        }
        embrulhado.push_str(&parte[..escape].replace('_', "0"));
        embrulhado.push_str(&parte[escape..]);
    }
    embrulhado.push_str("\n}");
    embrulhado
}

fn interpretar<'a>(coletor: &mut Coletor<'a>, fichas: Vec<(usize, Ficha<'a>)>, comeca_item: bool, chamadas: bool) {
    let (pos, fim_da_macro, fim_da_invocacao, fim_do_atributo, impls) = (0, 0, 0, 0, Vec::new());
    let (macro_atual, proximo, impl_pendente) = (None, None, None);
    let leitura = Leitura { coletor, fichas, pos, comeca_item, fim_da_macro, macro_atual, fim_da_invocacao, proximo, chamadas, fim_do_atributo, impl_pendente, impls };
    leitura.ler();
}

/// O conteúdo de um literal de string, comum ou cru; `None` no de bytes e no de C (`b"…"`, `c"…"`).
pub(super) fn conteudo_de_string(literal: &str) -> Option<&str> {
    literal.starts_with(['"', 'r']).then(|| literal.get(literal.find('"')? + 1..literal.rfind('"')?))?
}

/// Os `path = "…"` escritos nos argumentos de um `#[cfg_attr(…)]`.
pub(super) fn paths(texto: &str, no: Node) -> Vec<String> {
    let fichas = fichas(texto, no, 0);
    let caminho = |f: &[(usize, Ficha)]| match (f[0].1, f[1].1, f[2].1) {
        (Ficha::Nome("path"), Ficha::Sinal('='), Ficha::Cadeia(caminho)) => Some(caminho.to_string()),
        _ => None,
    };
    fichas.windows(3).filter_map(caminho).collect()
}

fn de_nome(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// As folhas sob `no`, sem os comentários e com cada literal inteiro, com o byte em que cada uma começa. A árvore é a de
/// `texto` depois de `antes` bytes: o que está fora dele não conta.
///
/// Uma `"` ou um `/*` que sobram fora de um literal ou comentário são um deles sem fim: dali em diante não há código, e a
/// leitura para.
fn fichas<'a>(texto: &'a str, no: Node, antes: usize) -> Vec<(usize, Ficha<'a>)> {
    let mut saida: Vec<(usize, Ficha)> = Vec::new();
    let mut cursor = no.walk();
    // Até onde o texto já virou folha, e onde começa o nome que a lifetime aberta toma para si.
    let (mut coberto, mut lifetime) = (no.start_byte().saturating_sub(antes), None);
    loop {
        let atual = cursor.node();
        let literal = matches!(atual.kind(), "string_literal" | "raw_string_literal" | "char_literal" | "line_comment" | "block_comment");
        if !literal && cursor.goto_first_child() {
            continue;
        }
        let (inicio, fim) = (atual.start_byte().wrapping_sub(antes), atual.end_byte().wrapping_sub(antes));
        if fim > inicio && fim <= texto.len() {
            // O que a gramática não conseguiu nem transformar em ficha.
            if let Some(pulado) = texto.get(coberto..inicio) {
                if pulado.contains('"') || pulado.contains("/*") {
                    return saida;
                }
            }
            coberto = coberto.max(fim);
            let folha = &texto[inicio..fim];
            match atual.kind() {
                "line_comment" | "block_comment" => {}
                "string_literal" | "raw_string_literal" => saida.push((inicio, conteudo_de_string(folha).map_or(Ficha::Outra, Ficha::Cadeia))),
                "char_literal" | "integer_literal" | "float_literal" => saida.push((inicio, Ficha::Outra)),
                _ if folha.contains('"') || folha.starts_with("/*") || folha == "/" && texto[fim..].starts_with('*') => return saida,
                _ if lifetime == Some(inicio) && folha.starts_with(de_nome) => {}
                _ if folha == "'" => {
                    lifetime = Some(fim);
                    saida.push((inicio, Ficha::Outra));
                }
                _ => partir(folha, inicio, &mut saida),
            }
        }
        while !cursor.goto_next_sibling() {
            // O cursor não sobe além de `no`.
            if !cursor.goto_parent() {
                return saida;
            }
        }
    }
}

/// Uma folha em fichas: quase sempre é uma só, mas `$crate`, `macro_rules!` e a pontuação junta são mais de uma.
fn partir<'a>(folha: &'a str, inicio: usize, saida: &mut Vec<(usize, Ficha<'a>)>) {
    if let Some(cru) = folha.strip_prefix("r#").filter(|cru| cru.starts_with(de_nome)) {
        saida.push((inicio, Ficha::Cru(cru)));
        return;
    }
    let mut pos = 0;
    while let Some(c) = folha[pos..].chars().next() {
        let resto = &folha[pos..];
        let (tamanho, ficha) = if de_nome(c) {
            let fim = resto.find(|c| !de_nome(c)).unwrap_or(resto.len());
            (fim, Some(Ficha::Nome(&resto[..fim])))
        } else if resto.starts_with("::") {
            (2, Some(Ficha::Caminho))
        } else if resto.starts_with("->") || resto.starts_with("=>") {
            (2, Some(Ficha::Seta))
        } else {
            (c.len_utf8(), (!c.is_whitespace()).then_some(Ficha::Sinal(c)))
        };
        if let Some(ficha) = ficha {
            saida.push((inicio + pos, ficha));
        }
        pos += tamanho;
    }
}

/// Palavras que não começam nem continuam um caminho. `crate`, `self`, `super` e `Self` são segmentos.
fn reservada(nome: &str) -> bool {
    matches!(
        nome,
        "as" | "async" | "await" | "break" | "const" | "continue" | "dyn" | "else" | "enum" | "extern" | "false" | "fn" | "for" | "if" | "impl" | "in"
            | "let" | "loop" | "match" | "mod" | "move" | "mut" | "pub" | "ref" | "return" | "static" | "struct" | "trait" | "true" | "type" | "unsafe"
            | "use" | "where" | "while" | "yield"
    )
}

/// O que uma ficha é para quem procura o caminho de uma chamada.
fn peca_de(ficha: Ficha) -> Peca {
    match ficha {
        Ficha::Nome("as") => Peca::As,
        Ficha::Nome("fn" | "struct") => Peca::Declara,
        Ficha::Nome(nome) if !reservada(nome) => Peca::Nome(nome),
        Ficha::Cru(nome) => Peca::Nome(nome),
        Ficha::Caminho => Peca::DoisPontos,
        Ficha::Sinal('<') => Peca::Menor(1),
        Ficha::Sinal('>') => Peca::Maior(1),
        Ficha::Sinal('$') => Peca::Dolar,
        Ficha::Sinal('.') => Peca::Ponto,
        _ => Peca::Outra,
    }
}

struct Leitura<'a, 'c> {
    coletor: &'c mut Coletor<'a>,
    fichas: Vec<(usize, Ficha<'a>)>,
    /// A próxima ficha.
    pos: usize,
    comeca_item: bool,
    /// Antes desta ficha o código é corpo de um `macro_rules!`.
    fim_da_macro: usize,
    /// O nome do último `macro_rules!` e o bloco em que ele está escrito.
    macro_atual: Option<(String, usize)>,
    /// Antes desta ficha o código está dentro de uma `nome!(…)`.
    fim_da_invocacao: usize,
    /// O que a próxima `{` abre.
    proximo: Option<Bloco>,
    /// Anotar as chamadas: só num arquivo com erro de sintaxe.
    chamadas: bool,
    /// Antes desta ficha o código são os argumentos de um atributo.
    fim_do_atributo: usize,
    /// O tipo do `impl` cuja `{` ainda vem, e o bloco de cada um já aberto.
    impl_pendente: Option<&'a str>,
    impls: Vec<(usize, &'a str)>,
}

impl<'a> Leitura<'a, '_> {
    fn ficha(&self, i: usize) -> Option<Ficha<'a>> {
        self.fichas.get(i).map(|f| f.1)
    }

    fn e_sinal(&self, i: usize, sinal: char) -> bool {
        self.ficha(i) == Some(Ficha::Sinal(sinal))
    }

    /// O nome na ficha `i`, se ela pode ser um segmento de caminho.
    fn segmento(&self, i: usize) -> Option<&'a str> {
        match self.ficha(i)? {
            Ficha::Nome(nome) if !reservada(nome) => Some(nome),
            Ficha::Cru(nome) => Some(nome),
            _ => None,
        }
    }

    fn em_macro(&self) -> bool {
        self.pos <= self.fim_da_macro
    }

    /// Se o que se lê agora depende do que uma macro fizer com isto.
    fn talvez_nao_exista(&self) -> bool {
        self.em_macro() || self.pos <= self.fim_da_invocacao
    }

    fn fim_do_item(&mut self) {
        self.coletor.fim_do_item();
        (self.proximo, self.impl_pendente) = (None, None);
    }

    fn ler(mut self) {
        while let Some(&(em, ficha)) = self.fichas.get(self.pos) {
            let i = self.pos;
            self.pos += 1;
            match ficha {
                Ficha::Sinal('{') => {
                    // `nome! { … }`: o que está dentro continua sendo de onde a macro está.
                    if i >= 2 && self.e_sinal(i - 1, '!') && self.segmento(i - 2).is_some() {
                        self.proximo = Some(Bloco::Transparente);
                    }
                    let bloco = self.proximo.take().unwrap_or(Bloco::SemAnuncio);
                    self.coletor.escopo = self.coletor.abrir(bloco);
                    if let Some(tipo) = self.impl_pendente.take() {
                        self.impls.push((self.coletor.escopo, tipo));
                    }
                }
                // O `}` acaba um item como o `;`: o `pub` de um campo não passa para o que vem depois.
                Ficha::Sinal('}') => {
                    self.coletor.escopo = self.coletor.fonte.escopos[self.coletor.escopo].pai;
                    self.fim_do_item();
                }
                Ficha::Sinal(';') => self.fim_do_item(),
                Ficha::Sinal('#') => self.atributo(),
                Ficha::Sinal('!') => self.invocacao(i),
                Ficha::Sinal('(') if self.chamadas && i >= self.fim_do_atributo => self.chamada(i),
                Ficha::Sinal('$') => self.metavariavel(em),
                Ficha::Caminho => self.depois_de_dois_pontos(i, em),
                Ficha::Nome("pub") => self.visibilidade(),
                Ficha::Nome("mod") => self.modulo(em),
                Ficha::Nome("use") => self.uso(),
                Ficha::Nome("extern") => self.extern_crate(),
                Ficha::Nome("macro_rules") => self.macro_rules(),
                Ficha::Nome(nome @ ("include" | "include_str" | "include_bytes")) if self.e_sinal(self.pos, '!') => {
                    // Só o `include!` que está onde vai um item declara nomes.
                    let de_item = nome == "include" && (self.comeca_item(i) || self.ficha(i.wrapping_sub(1)) == Some(Ficha::Caminho));
                    if let Some(dono) = self.coletor.fonte.escopos[self.coletor.escopo].dono.filter(|_| de_item) {
                        self.coletor.fonte.inclusoes.push(dono);
                    }
                    self.inclusao(if nome == "include" { INCLUIDO } else { LIDO_COMO_TEXTO });
                }
                Ficha::Nome("struct" | "enum" | "trait") => self.item(true, Some(Bloco::DeTipo)),
                Ficha::Nome("union") if self.segmento(self.pos).is_some() => self.item(true, Some(Bloco::DeTipo)),
                Ficha::Nome("type") => self.item(true, None),
                Ficha::Nome("fn") => {
                    self.anotar_associada();
                    self.item(false, Some(Bloco::Local));
                }
                Ficha::Nome("const" | "static") => self.valor(),
                // Só o `impl` que começa um item: o de `-> impl Trait` e o dos argumentos não abrem corpo.
                Ficha::Nome("impl") if self.comeca_item(i) => {
                    self.proximo = Some(Bloco::DeTipo);
                    self.impl_pendente = self.chamadas.then(|| self.tipo_do_impl()).flatten();
                }
                _ => {
                    if let Some(primeiro) = self.segmento(i) {
                        let segmentos = self.cadeia(primeiro);
                        if segmentos.len() > 1 {
                            self.citar_no_codigo(em, false, segmentos);
                        }
                    }
                }
            }
        }
    }

    /// O último nome do tipo de um `impl`, a partir da ficha depois dele: o do que vem depois do `for`, se há, fora dos
    /// genéricos.
    fn tipo_do_impl(&self) -> Option<&'a str> {
        let (mut fundo, mut tipo) = (0usize, None);
        for i in self.pos..self.fichas.len() {
            match self.fichas[i].1 {
                Ficha::Sinal('<') => fundo += 1,
                Ficha::Sinal('>') => fundo = fundo.saturating_sub(1),
                Ficha::Sinal('{' | ';') | Ficha::Nome("where") if fundo == 0 => break,
                Ficha::Nome("for") if fundo == 0 => tipo = None,
                _ if fundo == 0 => tipo = self.segmento(i).or(tipo),
                _ => {}
            }
        }
        tipo
    }

    /// Num arquivo com erro, a função de um `impl`: sem ela, o `Tipo::f` do próprio módulo contaria como descartado.
    fn anotar_associada(&mut self) {
        let escopo = self.coletor.escopo;
        let Some(&(_, tipo)) = self.impls.iter().rev().find(|(bloco, _)| *bloco == escopo) else { return };
        let Some(nome) = self.segmento(self.pos) else { return };
        let modulo = self.coletor.fonte.escopos[escopo].modulo;
        self.coletor.fonte.associadas_incertas.insert((modulo, tipo.to_string(), nome.to_string()));
    }

    /// A chamada com muitos argumentos cujos parênteses abrem na ficha `abre`, se ainda se reconhece. Sem a árvore não há
    /// destino certo; o que é padrão ou declaração de variante não é chamada.
    fn chamada(&mut self, abre: usize) {
        // Primeiro o que está atrás, que é barato: sem um caminho ali não há o que medir.
        let Some(escrita) = chamado::caminho_antes(|k| peca_de(self.fichas[k].1), abre) else { return };
        let depois = self.fim_do_grupo(abre);
        if !self.e_sinal(depois - 1, ')') {
            return;
        }
        let (um, dois) = (self.ficha(depois), self.ficha(depois + 1));
        let padrao = match um {
            Some(Ficha::Seta | Ficha::Nome("if" | "in")) => true,
            Some(Ficha::Sinal(sinal @ ('=' | '|'))) => dois != Some(Ficha::Sinal(sinal)),
            _ => false,
        };
        let escopo = self.coletor.escopo;
        let variante = self.coletor.fonte.escopos[escopo].dono.is_none()
            && matches!(escrita.em.checked_sub(1).and_then(|k| self.ficha(k)), Some(Ficha::Sinal('{' | ',' | ']')));
        let parenteses = &self.coletor.texto[self.fichas[abre].0..=self.fichas[depois - 1].0];
        // Sem três vírgulas não há quatro argumentos: nem se lê de novo.
        if padrao || variante || parenteses.matches(',').count() + 1 < MUITOS_ARGUMENTOS {
            return;
        }
        let Some(argumentos) = chamado::argumentos_de(parenteses).filter(|&q| q >= MUITOS_ARGUMENTOS) else { return };
        // O `Self::f` de um `fn` que este arquivo não escreve está no `impl` de outro.
        let de_self = match escrita.caminho.segmentos.as_slice() {
            [proprio, funcao] if proprio == "Self" => {
                let declara = |w: &[(usize, Ficha)]| w[0].1 == Ficha::Nome("fn") && w[1].1 == Ficha::Nome(funcao);
                !self.fichas.windows(2).any(declara)
            }
            _ => false,
        };
        let (linha, coluna) = self.coletor.linhas.posicao(self.fichas[escrita.em].0);
        let (desconhecida, molde) = (escrita.desconhecida || de_self, self.em_macro());
        let (caminho, generico) = (escrita.caminho, false);
        let chamada = Chamada { escopo, caminho, argumentos, linha, coluna, incerta: true, desconhecida, generico, molde };
        self.coletor.fonte.chamadas.push(chamada);
    }

    /// `nome!(…)`, `nome![…]` e `nome!{…}`: anota a invocação e marca até onde vai o que a macro recebe.
    fn invocacao(&mut self, i: usize) {
        let abre = self.pos;
        if i == 0 || !matches!(self.ficha(abre), Some(Ficha::Sinal('(' | '[' | '{'))) {
            return;
        }
        let Some(nome) = self.segmento(i - 1) else { return };
        self.coletor.invocar(nome);
        if self.pos > self.fim_da_invocacao {
            self.fim_da_invocacao = self.fim_do_grupo(abre);
        }
    }

    /// Num `use` do corpo de um `macro_rules!`: se ele está no que a regra devolve, e não num bloco mais para dentro, a
    /// invocação o leva para onde for feita.
    fn anotar_macro_com_use(&mut self) {
        let Some((nome, fora)) = self.macro_atual.as_ref().filter(|_| self.em_macro()) else { return };
        // As chaves da macro e as da regra.
        let escopos = &self.coletor.fonte.escopos;
        let perto = std::iter::successors(Some(self.coletor.escopo), |&e| Some(escopos[e].pai)).take(3).any(|e| e == *fora);
        if perto {
            self.coletor.fonte.macros_com_use.push(nome.clone());
        }
    }

    /// A ficha depois do `)`, `]` ou `}` que fecha o grupo aberto em `abre`.
    fn fim_do_grupo(&self, abre: usize) -> usize {
        let mut fundo = 0usize;
        let fecha = self.fichas[abre..].iter().position(|&(_, f)| {
            match f {
                Ficha::Sinal('(' | '[' | '{') => fundo += 1,
                Ficha::Sinal(')' | ']' | '}') => fundo = fundo.saturating_sub(1),
                _ => {}
            }
            fundo == 0
        });
        fecha.map_or(self.fichas.len(), |i| abre + i + 1)
    }

    fn comeca_item(&self, i: usize) -> bool {
        match i.checked_sub(1) {
            None => self.comeca_item,
            Some(antes) => matches!(self.ficha(antes), Some(Ficha::Sinal('{' | '}' | ';' | ']') | Ficha::Nome("unsafe" | "default"))),
        }
    }

    /// `struct`, `enum`, `union`, `trait`, `type` e `fn`: anota o nome e o que a `{` dele abre.
    fn item(&mut self, tipo: bool, abre: Option<Bloco>) {
        // Sem nome é um tipo escrito (`fn(u8)`), não um item.
        let Some(nome) = self.segmento(self.pos) else { return };
        self.pos += 1;
        self.coletor.declarar_item(nome, tipo);
        // O primeiro item manda: o `fn` de um `where F: Into<fn()>` não troca o corpo do `impl`.
        self.proximo = self.proximo.or(abre);
    }

    /// `const X: …` e `static mut X: …`. Sem o `:` não é item: `*const T`, `const { … }`, `static || …`.
    fn valor(&mut self) {
        let mut p = self.pos;
        while matches!(self.ficha(p), Some(Ficha::Nome("mut" | "ref"))) {
            p += 1;
        }
        let Some(nome) = self.segmento(p) else { return };
        if self.e_sinal(p + 1, ':') {
            self.pos = p + 1;
            self.coletor.declarar_item(nome, false);
        }
    }

    /// Um caminho no código: `::` que não é o de um genérico diz que ele continua (`a::b::$f`).
    fn citar_no_codigo(&mut self, em: usize, global: bool, segmentos: Vec<String>) {
        let continua = self.ficha(self.pos) == Some(Ficha::Caminho) && !self.e_sinal(self.pos + 1, '<');
        let fim = if continua { Fim::Prefixo } else { Fim::Item };
        let em_macro = self.em_macro();
        self.coletor.citar(em, global, segmentos, fim, false, em_macro);
    }

    /// `primeiro` e os `::segmento` que o seguem.
    fn cadeia(&mut self, primeiro: &str) -> Vec<String> {
        let mut segmentos = vec![primeiro.to_string()];
        while self.ficha(self.pos) == Some(Ficha::Caminho) {
            let Some(nome) = self.segmento(self.pos + 1) else { break };
            segmentos.push(nome.to_string());
            self.pos += 2;
        }
        segmentos
    }

    /// Um `::` que não veio de um caminho já lido: começa um caminho global, ou continua o que um genérico interrompeu
    /// (`<T as X>::y`, `Vec::<u8>::new`), e aí não diz nada.
    fn depois_de_dois_pontos(&mut self, i: usize, em: usize) {
        let continua = i > 0 && (self.e_sinal(i - 1, '>') || self.segmento(i - 1).is_some());
        let Some(primeiro) = self.segmento(self.pos) else { return };
        self.pos += 1;
        let segmentos = self.cadeia(primeiro);
        if !continua {
            self.citar_no_codigo(em, true, segmentos);
        }
    }

    /// `$crate::…` é a crate da macro; `$outro::…` não diz nada.
    fn metavariavel(&mut self, em: usize) {
        match self.ficha(self.pos) {
            Some(Ficha::Nome("crate")) => {
                self.pos += 1;
                let segmentos = self.cadeia("$crate");
                if segmentos.len() > 1 {
                    self.citar_no_codigo(em, false, segmentos);
                }
            }
            Some(Ficha::Nome(nome)) => {
                self.pos += 1;
                self.cadeia(nome);
            }
            _ => {}
        }
    }

    /// Guarda o `#[cfg(…)]` (só que há um), o `#[path = "…"]`, os `path` de um `#[cfg_attr(…)]` e o `#[macro_export]`, e
    /// anota o nome `a::b` de um atributo; o resto é lido como código.
    fn atributo(&mut self) {
        let abre = self.pos + usize::from(self.e_sinal(self.pos, '!'));
        if self.chamadas && self.e_sinal(abre, '[') {
            self.fim_do_atributo = self.fim_do_grupo(abre);
        }
        self.nome_de_atributo(abre);
        let p = self.pos;
        if !self.e_sinal(p, '[') {
            return;
        }
        match self.ficha(p + 1) {
            Some(Ficha::Nome("path")) if self.e_sinal(p + 2, '=') => {
                if let (Some(Ficha::Cadeia(caminho)), true) = (self.ficha(p + 3), self.e_sinal(p + 4, ']')) {
                    self.coletor.pendente.atributo = Some(caminho.to_string());
                    self.pos += 5;
                }
            }
            Some(Ficha::Nome("cfg")) => self.coletor.pendente.cfg = true,
            Some(Ficha::Nome("macro_export")) => self.coletor.pendente.exportar = true,
            Some(Ficha::Nome("cfg_attr")) => {
                let mut fundo = 0usize;
                for i in p + 2..self.fichas.len() {
                    match self.fichas[i].1 {
                        Ficha::Sinal('[') => fundo += 1,
                        Ficha::Sinal(']') if fundo == 0 => break,
                        Ficha::Sinal(']') => fundo -= 1,
                        Ficha::Nome("path") if self.e_sinal(i + 1, '=') => {
                            if let Some(Ficha::Cadeia(caminho)) = self.ficha(i + 2) {
                                self.coletor.pendente.condicionais.push(caminho.to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// O nome do atributo cujo `[` está em `abre`, se é um caminho `a::b` (o `::a::b` só pode ser de uma crate). Passa
    /// dele, e o que vem depois são os argumentos.
    fn nome_de_atributo(&mut self, abre: usize) {
        let Some(primeiro) = self.segmento(abre + 1).filter(|_| self.e_sinal(abre, '[') && self.ficha(abre + 2) == Some(Ficha::Caminho)) else { return };
        let em = self.fichas[abre + 1].0;
        self.pos = abre + 2;
        let segmentos = self.cadeia(primeiro);
        let em_macro = self.em_macro();
        self.coletor.citar_atributo(em, false, segmentos, em_macro);
    }

    /// `pub`, `pub(crate)`, `pub(in …)`: o que está nos parênteses é visibilidade, não dependência.
    fn visibilidade(&mut self) {
        self.coletor.pendente.vis = Vis::Publica;
        if !self.e_sinal(self.pos, '(') {
            return;
        }
        match self.ficha(self.pos + 1) {
            Some(Ficha::Nome(ate @ ("crate" | "self" | "super"))) if self.e_sinal(self.pos + 2, ')') => {
                self.coletor.pendente.vis = match ate {
                    "crate" => Vis::Crate,
                    "self" => Vis::Privada,
                    _ => Vis::Em(vec![ate.to_string()]),
                };
                self.pos += 3;
            }
            Some(Ficha::Nome("in")) => {
                let mut caminho = Vec::new();
                self.pos += 2;
                while self.ficha(self.pos).is_some_and(|f| f != Ficha::Sinal(')')) {
                    caminho.extend(self.segmento(self.pos).map(str::to_string));
                    self.pos += 1;
                }
                self.coletor.pendente.vis = Vis::Em(caminho);
            }
            // O `pub (u8, u8)` de um campo.
            _ => {}
        }
    }

    fn modulo(&mut self, em: usize) {
        let Some(nome) = self.segmento(self.pos) else { return };
        let com_corpo = self.e_sinal(self.pos + 1, '{');
        if !(com_corpo || self.e_sinal(self.pos + 1, ';')) {
            return;
        }
        // O de um `macro_rules!` não entra na árvore, mas o nome pode passar a existir: conta como um tipo dali.
        if self.em_macro() {
            self.coletor.declarar_item(nome, true);
            return;
        }
        self.pos += 2;
        self.coletor.declarar_modulo(em, nome, com_corpo);
        self.proximo = None;
    }

    fn uso(&mut self) {
        // `impl Trait + use<'a>` é captura de genéricos, não import.
        if self.e_sinal(self.pos, '<') {
            return;
        }
        self.anotar_macro_com_use();
        let mut folhas = Vec::new();
        self.arvore(&mut Vec::new(), false, None, 0, &mut folhas);
        let (em_macro, de_macro) = (self.em_macro(), self.talvez_nao_exista());
        self.coletor.usar(folhas, em_macro, de_macro);
    }

    /// Lê uma árvore de `use` a partir de `prefixo`, que volta como estava. `em` é o começo do caminho, se já começou.
    fn arvore(&mut self, prefixo: &mut Vec<String>, mut global: bool, mut em: Option<usize>, fundo: usize, folhas: &mut Vec<Folha>) {
        let base = prefixo.len();
        if em.is_none() && self.ficha(self.pos) == Some(Ficha::Caminho) {
            global = true;
            em = Some(self.fichas[self.pos].0);
            self.pos += 1;
        }
        while let Some(&(aqui, ficha)) = self.fichas.get(self.pos) {
            match ficha {
                Ficha::Sinal('{') if fundo < GRUPOS_ANINHADOS => {
                    self.pos += 1;
                    self.grupo(prefixo, global, em, fundo + 1, folhas);
                    break;
                }
                Ficha::Sinal('*') => {
                    self.pos += 1;
                    folhas.push(Folha::glob(prefixo, global, em.unwrap_or(aqui)));
                    break;
                }
                Ficha::Sinal('$') if self.ficha(self.pos + 1) == Some(Ficha::Nome("crate")) => {
                    prefixo.push("$crate".to_string());
                    self.pos += 2;
                }
                _ => {
                    let Some(nome) = self.segmento(self.pos) else { break };
                    prefixo.push(nome.to_string());
                    self.pos += 1;
                }
            }
            let comeco = *em.get_or_insert(aqui);
            if self.ficha(self.pos) != Some(Ficha::Caminho) {
                folhas.push(self.folha(prefixo, global, comeco));
                break;
            }
            self.pos += 1;
        }
        prefixo.truncate(base);
    }

    /// O `{ a, b::c }` de um `use`, já depois da `{`.
    fn grupo(&mut self, prefixo: &mut Vec<String>, global: bool, em: Option<usize>, fundo: usize, folhas: &mut Vec<Folha>) {
        while let Some(ficha) = self.ficha(self.pos) {
            let antes = self.pos;
            match ficha {
                Ficha::Sinal('}') => {
                    self.pos += 1;
                    return;
                }
                Ficha::Sinal(',') => self.pos += 1,
                _ => self.arvore(prefixo, global, em, fundo, folhas),
            }
            // Uma metavariável ou código por terminar: o resto do grupo não se lê.
            if self.pos == antes {
                self.pular_grupo();
                return;
            }
        }
    }

    /// Passa da `}` que fecha o grupo de `use` em que se está: deixada para trás, ela fecharia um bloco a mais. Um `;`
    /// antes dela diz que o `use` acabou sem fechar.
    fn pular_grupo(&mut self) {
        let mut fundo = 0usize;
        while let Some(ficha) = self.ficha(self.pos) {
            match ficha {
                Ficha::Sinal(';') if fundo == 0 => return,
                Ficha::Sinal('(' | '[' | '{') => fundo += 1,
                Ficha::Sinal(')' | ']' | '}') if fundo > 0 => fundo -= 1,
                Ficha::Sinal('}') => {
                    self.pos += 1;
                    return;
                }
                _ => {}
            }
            self.pos += 1;
        }
    }

    /// A ponta de um `use`: `a::b`, `a::b as c` ou `a::b::{self}`.
    fn folha(&mut self, prefixo: &[String], global: bool, em: usize) -> Folha {
        let mut apelido = None;
        if self.ficha(self.pos) == Some(Ficha::Nome("as")) {
            apelido = Some(self.segmento(self.pos + 1));
            self.pos += 2;
        }
        Folha::nomeada(prefixo, global, em, apelido)
    }

    fn extern_crate(&mut self) {
        // `extern "C" { … }`: o que está dentro é do bloco em volta.
        let abre = self.pos + usize::from(matches!(self.ficha(self.pos), Some(Ficha::Cadeia(_))));
        if self.e_sinal(abre, '{') {
            self.proximo = Some(Bloco::Transparente);
            return;
        }
        if self.ficha(self.pos) != Some(Ficha::Nome("crate")) {
            return;
        }
        let Some(&(em, _)) = self.fichas.get(self.pos + 1) else { return };
        let Some(nome) = self.segmento(self.pos + 1) else { return };
        self.pos += 2;
        let mut apelido = Some(nome);
        if self.ficha(self.pos) == Some(Ficha::Nome("as")) {
            apelido = self.segmento(self.pos + 1);
            self.pos += 2;
        }
        let (em_macro, de_macro) = (self.em_macro(), self.talvez_nao_exista());
        self.coletor.extern_crate(em, nome, apelido, em_macro, de_macro);
    }

    /// Marca até onde vai o corpo do `macro_rules! nome { … }`, que o laço principal ainda vai ler.
    fn macro_rules(&mut self) {
        if !self.e_sinal(self.pos, '!') {
            return;
        }
        let Some(nome) = self.segmento(self.pos + 1) else { return };
        self.pos += 2;
        self.coletor.declarar_item(nome, false);
        self.macro_atual = Some((nome.to_string(), self.coletor.escopo));
        // O corpo não abre escopo: o que a macro gerar pode valer aqui mesmo.
        self.proximo = Some(Bloco::Transparente);
        let fim = self.fim_do_grupo(self.pos);
        self.fim_da_macro = self.fim_da_macro.max(fim);
    }

    /// `include!(…)` e as irmãs. O caminho que não se sabe é dúvida no `include!`, que carrega código, e nada nas outras,
    /// que só leem dado.
    fn inclusao(&mut self, forma: &str) {
        let abre = self.pos + 1;
        if !self.abre_grupo(abre) {
            return;
        }
        let Some(&(em, _)) = self.fichas.get(abre + 1) else { return };
        let caminho = self.caminho_escrito(abre);
        // Numa macro o caminho é relativo a quem a usa.
        if !self.em_macro() {
            match &caminho {
                Some(arquivo) => self.coletor.incluir(em, forma, arquivo),
                None if forma == INCLUIDO => self.coletor.incluir(em, forma, MONTADO),
                None => {}
            }
        }
        // O que não se entendeu ainda é lido como código.
        if caminho.is_some() {
            self.pos = self.fim_do_grupo(abre);
        }
    }

    fn abre_grupo(&self, i: usize) -> bool {
        matches!(self.ficha(i), Some(Ficha::Sinal('(' | '[' | '{')))
    }

    /// Se na ficha `i` começa um `nome!(`, com qualquer dos parênteses.
    fn invoca(&self, i: usize, nome: &str) -> bool {
        self.ficha(i) == Some(Ficha::Nome(nome)) && self.e_sinal(i + 1, '!') && self.abre_grupo(i + 2)
    }

    /// O caminho no grupo aberto em `abre`, quando ele se sabe: um pedaço só, ou um `concat!` de pedaços.
    fn caminho_escrito(&self, abre: usize) -> Option<String> {
        match self.invoca(abre + 1, "concat") {
            true => self.so_um(abre, self.fim_do_grupo(abre + 3)).then(|| self.pedacos(abre + 3))?,
            false => self.pedaco(abre + 1).filter(|&(_, depois)| self.so_um(abre, depois)).map(|(caminho, _)| caminho),
        }
    }

    /// Se o argumento que acaba antes da ficha `depois` é o único do grupo aberto em `abre`.
    fn so_um(&self, abre: usize, depois: usize) -> bool {
        depois + usize::from(self.e_sinal(depois, ',')) + 1 == self.fim_do_grupo(abre)
    }

    /// Os pedaços do `concat!` cujo grupo abre em `abre`, juntos; `None` se há outra coisa entre eles.
    fn pedacos(&self, abre: usize) -> Option<String> {
        let fecha = self.fim_do_grupo(abre) - 1;
        let (mut caminho, mut p) = (String::new(), abre + 1);
        while p < fecha {
            let (pedaco, depois) = self.pedaco(p)?;
            if depois < fecha && !self.e_sinal(depois, ',') {
                return None;
            }
            caminho.push_str(&pedaco);
            p = depois + 1;
        }
        Some(caminho)
    }

    /// Um literal, ou o `env!("CARGO_MANIFEST_DIR")` (que fica como `DO_MANIFESTO`), na ficha `i`, e a ficha depois dele.
    fn pedaco(&self, i: usize) -> Option<(String, usize)> {
        if let Some(Ficha::Cadeia(literal)) = self.ficha(i) {
            return Some((literal.to_string(), i + 1));
        }
        let do_manifesto = self.invoca(i, "env") && self.ficha(i + 3) == Some(Ficha::Cadeia("CARGO_MANIFEST_DIR")) && self.so_um(i + 2, i + 4);
        do_manifesto.then(|| (DO_MANIFESTO.to_string(), self.fim_do_grupo(i + 2)))
    }
}
