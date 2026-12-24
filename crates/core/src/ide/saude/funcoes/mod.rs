//! As funções de um arquivo, numa passada só pela árvore dele: quanto cada uma decide, a impressão do texto dela e, em Rust,
//! os nomes que o arquivo cita.
//!
//! Uma decisão é um caminho a mais: `if`, laço, guarda, `let … else`, `&&` e `||`. Um `match` ou um `switch` inteiro é uma só,
//! tenha quantos braços tiver: lê-se como uma tabela. O que há dentro de cada braço conta. A complexidade de uma função são as
//! decisões dela mais um; as de um projeto se somam sem esse um, que cresceria a cada função extraída.
//!
//! A função é a que tem nome: a closure é da função em volta, e a função com nome dentro de outra conta à parte. O que cada
//! linguagem chama de função e de decisão está em `linguagens`.
mod linguagens;
mod origens;

pub(super) use linguagens::{GO, RUST, TS, TSX};
pub(super) use origens::{Origens, TUDO};

use super::caminho::{juntar, nome_de, pasta_de};
use std::collections::HashSet;
use std::ops::Range;
use tree_sitter::{Language, Node};

/// Uma função com nome.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Funcao {
    /// O caminho dela no arquivo (`Tipo<Trait>::nome`), com `#2` na segunda igual.
    pub chave: String,
    /// A partir de 1.
    pub linha: u32,
    /// Onde ela está no texto, sem os atributos.
    pub trecho: Range<usize>,
    pub decisoes: u32,
    /// O que ela é por dentro: os parâmetros, o retorno e o corpo, sem o nome, a visibilidade, os comentários, os espaços e as
    /// vírgulas. Igual em duas, elas são a mesma função.
    pub impressao: u64,
    /// De quantas fichas é a impressão.
    pub fichas: u32,
    /// A marca de cada nome solto que ela usa, em ordem e sem repetir; os de campo e de método, que são de um valor, não.
    pub usa: Vec<u32>,
    /// Não é de um tipo nem está dentro de outra função: nada do que ela usa vem de onde está escrita, a não ser do módulo.
    pub livre: bool,
    pub alcance: Alcance,
    /// O nome dela não aparece em mais nenhum lugar do arquivo. Só se sabe em Rust.
    pub nome_unico: bool,
    /// Só existe na compilação dos testes.
    pub de_teste: bool,
    /// A gramática não a entendeu por inteiro: a conta e a impressão podem estar erradas.
    pub com_erro: bool,
}

impl Funcao {
    pub(super) fn complexidade(&self) -> u32 {
        self.decisoes + 1
    }
}

/// Quem pode chamar uma função de Rust.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Alcance {
    Projeto,
    /// É `pub`: também quem depende do pacote.
    Publico,
    /// Algo que não cita o nome dela: o trait que ela cumpre, ou o que um atributo faz com ela (`#[no_mangle]`, `#[test]`).
    Incerto,
}

/// O que se tira de um arquivo: é o que fica em cache no lugar do conteúdo.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Funcoes {
    /// Na ordem do texto.
    pub funcoes: Vec<Funcao>,
    /// As decisões fora de qualquer função.
    pub soltas: u32,
    /// Os `mod x;` que só existem na compilação dos testes, pelo caminho sem extensão, relativo à raiz do projeto.
    pub modulos_de_teste: Vec<String>,
    /// Em Rust, a marca (`marca`) de cada palavra que o arquivo tem fora dos comentários, em ordem e sem repetir: os nomes, os
    /// textos e o que há nos atributos e nas macros.
    pub nomes: Vec<u32>,
    pub origens: Origens,
    /// Um gerador o escreveu.
    pub gerado: bool,
}

impl Funcoes {
    /// De um texto que não é código: só as palavras.
    pub(super) fn so_as_palavras(texto: &str) -> Funcoes {
        let mut nomes: Vec<u32> = palavras(texto).map(marca).collect();
        nomes.sort_unstable();
        nomes.dedup();
        nomes.shrink_to_fit();
        Funcoes { nomes, ..Funcoes::default() }
    }

    /// As decisões do arquivo, sem as dos testes.
    pub(super) fn decisoes(&self) -> u32 {
        self.soltas + self.funcoes.iter().filter(|f| !f.de_teste).map(|f| f.decisoes).sum::<u32>()
    }
}

/// O nome da função pela chave: sem o trait e sem o número da repetida.
pub(super) fn nome_da_chave(chave: &str) -> String {
    let chave = chave.split('#').next().unwrap_or(chave);
    let (mut nome, mut dentro) = (String::with_capacity(chave.len()), 0_usize);
    for c in chave.chars() {
        match c {
            '<' => dentro += 1,
            '>' => dentro = dentro.saturating_sub(1),
            _ if dentro == 0 => nome.push(c),
            _ => {}
        }
    }
    nome
}

/// Só o último nome da chave: o que se escreve para chamar a função.
pub(super) fn ultimo_nome(chave: &str) -> &str {
    chave.split('#').next().unwrap_or(chave).rsplit([':', '.']).next().unwrap_or(chave)
}

/// O que um tipo de nó é para a passada.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Papel {
    Nada,
    Comentario,
    /// Um caminho a mais por si.
    Decide,
    /// Um caminho a mais só quando o campo está escrito: o `else` de um `let`, a guarda de um braço.
    DecideCom(&'static str),
    /// `&&` e `||`, que fora de uma `Binaria` são outra coisa (a referência dupla, a closure sem parâmetros).
    Operador,
    Binaria,
    /// O atributo do item seguinte, e o do que está em volta.
    Atributo,
    AtributoDeDentro,
    /// O `pub` de um item.
    Visibilidade,
    /// Um nome solto, que vem de fora do valor em que se está.
    Identificador,
    /// Pode ser uma função ou dar nome ao que tem dentro: quem diz é `Gramatica::nomear`.
    Nomeia,
}

/// O que um nó `Nomeia` é.
enum Nome {
    /// Uma função que se chama só pelo nome.
    Funcao(String),
    /// A que é de um tipo ou de um objeto.
    Metodo(String),
    Modulo(String),
    /// O tipo ou a classe do que está dentro.
    Tipo(String),
    /// O trait, ou o que um tipo faz para cumprir um.
    Contrato(String),
}

/// O que a passada precisa saber de uma linguagem.
pub(super) struct Gramatica {
    /// Pelo número do tipo do nó: comparar os nomes em cada nó da árvore custaria mais que lê-la.
    papeis: Vec<Papel>,
    /// Entre o tipo e o nome.
    separador: &'static str,
    /// O nome do nó; o último argumento diz se ele está dentro de uma função.
    nomear: fn(Node, &str, bool) -> Option<Nome>,
    /// Se guarda as palavras do arquivo (`Funcoes::nomes`).
    com_nomes: bool,
}

impl Gramatica {
    fn nova(lingua: &Language, separador: &'static str, papel: fn(&str) -> Papel, nomear: fn(Node, &str, bool) -> Option<Nome>) -> Gramatica {
        let papeis = (0..lingua.node_kind_count()).map(|id| lingua.node_kind_for_id(id as u16).map_or(Papel::Nada, papel)).collect();
        Gramatica { papeis, separador, nomear, com_nomes: false }
    }

    fn papel(&self, no: Node) -> Papel {
        self.papeis.get(usize::from(no.kind_id())).copied().unwrap_or(Papel::Nada)
    }

    /// As funções de `texto`, cuja árvore é `raiz`; `caminho` é o do arquivo.
    pub(super) fn funcoes(&self, caminho: &str, texto: &str, raiz: Node) -> Funcoes {
        let mut percurso = Percurso {
            gramatica: self,
            texto,
            pilha: Vec::new(),
            aqui: Onde::default(),
            escopo: String::new(),
            achado: Funcoes::default(),
            chaves: HashSet::new(),
            nomes_das_funcoes: Vec::new(),
            anterior: Vec::new(),
        };
        percurso.percorrer(raiz);
        if raiz.has_error() {
            // O que a gramática pulou também é uso.
            percurso.palavras(texto);
        }
        let mut achado = percurso.achado;
        for funcao in &mut achado.funcoes {
            funcao.usa.sort_unstable();
            funcao.usa.dedup();
            funcao.usa.shrink_to_fit();
        }
        achado.origens = origens::de(raiz, texto, caminho);
        let dentro = pasta_dos_modulos(caminho);
        for modulo in &mut achado.modulos_de_teste {
            *modulo = juntar(&dentro, modulo);
        }
        if self.com_nomes {
            achado.nomes.sort_unstable();
            for funcao in &mut achado.funcoes {
                let nome = marca(ultimo_nome(&funcao.chave));
                let primeiro = achado.nomes.partition_point(|&n| n < nome);
                funcao.nome_unico = achado.nomes.get(primeiro + 1) != Some(&nome);
            }
            achado.nomes.dedup();
            achado.nomes.shrink_to_fit();
        }
        achado
    }
}

/// A pasta em que estão os arquivos dos `mod x;` de `caminho`; vazia na raiz.
fn pasta_dos_modulos(caminho: &str) -> String {
    let base = nome_de(caminho).trim_end_matches(".rs");
    match base {
        "mod" | "lib" | "main" => pasta_de(caminho).to_string(),
        _ => juntar(pasta_de(caminho), base),
    }
}

/// O FNV-1a, a partir de `antes`: aqui só se comparam textos da mesma execução do app.
fn fnv(antes: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(antes ^ 0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// As palavras de um texto: letras, números e `_` seguidos.
pub(super) fn palavras(texto: &str) -> impl Iterator<Item = &str> {
    texto.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|p| !p.is_empty())
}

/// O que se guarda de uma palavra. Duas com a mesma marca passam pela mesma palavra, e o erro é para o lado certo: a função
/// parece usada.
pub(super) fn marca(palavra: &str) -> u32 {
    fnv(0, palavra.as_bytes()) as u32
}

/// Em que ponto do arquivo se está.
#[derive(Clone, Copy, Default)]
struct Onde {
    funcao: Option<usize>,
    de_teste: bool,
    /// Dentro de um tipo, de um trait ou do que cumpre um.
    num_tipo: bool,
    /// Num trait ou no que cumpre um, ou num item com um atributo que não se conhece.
    incerto: bool,
}

/// Um nó em que se desceu, com o que retomar ao sair dele.
struct Quadro {
    papel: Papel,
    onde: Onde,
    escopo: usize,
    /// O que os atributos já lidos dizem do próximo filho.
    a_seguir: Atributos,
}

#[derive(Clone, Copy, Default)]
struct Atributos {
    de_teste: bool,
    incerto: bool,
}

/// A passada pela árvore, por uma pilha própria: código gerado aninha mais do que a pilha de uma thread aguenta.
struct Percurso<'a> {
    gramatica: &'a Gramatica,
    texto: &'a str,
    pilha: Vec<Quadro>,
    aqui: Onde,
    /// O começo da chave do que está aqui dentro, já com o separador.
    escopo: String,
    achado: Funcoes,
    chaves: HashSet<String>,
    /// Por função, o nó que é o nome dela: vai para a impressão da que está em volta, e não para a dela.
    nomes_das_funcoes: Vec<usize>,
    /// Por função, a que está em volta dela.
    anterior: Vec<Option<usize>>,
}

impl Percurso<'_> {
    fn percorrer(&mut self, raiz: Node) {
        let mut cursor = raiz.walk();
        loop {
            if self.entrar(cursor.node()) && cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return;
                }
                self.sair();
            }
        }
    }

    /// Conta o que o nó diz e responde se é para descer nele, já com o quadro empilhado.
    fn entrar(&mut self, no: Node) -> bool {
        let papel = self.gramatica.papel(no);
        match papel {
            Papel::Comentario => return false,
            Papel::Atributo | Papel::AtributoDeDentro => {
                self.atributo(no, papel);
                return false;
            }
            Papel::Visibilidade => {
                if let Some(funcao) = self.aqui.funcao.filter(|_| no.parent().is_some_and(|acima| acima.kind() == "function_item")) {
                    let alcance = &mut self.achado.funcoes[funcao].alcance;
                    if *alcance == Alcance::Projeto && &self.texto[no.byte_range()] == "pub" {
                        *alcance = Alcance::Publico;
                    }
                }
                return false;
            }
            _ => {}
        }
        if no.child_count() == 0 {
            self.folha(no, papel);
            return false;
        }
        let quadro = Quadro { papel, onde: self.aqui, escopo: self.escopo.len(), a_seguir: Atributos::default() };
        let dito = self.pilha.last_mut().map(|acima| std::mem::take(&mut acima.a_seguir)).unwrap_or_default();
        self.aqui.de_teste |= dito.de_teste;
        self.aqui.incerto |= dito.incerto;
        match papel {
            Papel::Decide => self.decidir(),
            Papel::DecideCom(campo) if no.child_by_field_name(campo).is_some() => self.decidir(),
            Papel::Nomeia => self.nomear(no),
            _ => {}
        }
        self.pilha.push(quadro);
        true
    }

    fn atributo(&mut self, no: Node, papel: Papel) {
        let texto = &self.texto[no.byte_range()];
        self.palavras(texto);
        let (de_teste, incerto) = (e_de_teste(texto), !conhecido(texto));
        match self.pilha.last_mut() {
            Some(quadro) if papel == Papel::Atributo => {
                quadro.a_seguir.de_teste |= de_teste;
                quadro.a_seguir.incerto |= incerto;
            }
            // O de dentro (`#![windows_subsystem = …]`) configura o arquivo, e não entrega função nenhuma.
            _ => self.aqui.de_teste |= de_teste,
        }
    }

    fn sair(&mut self) {
        let Some(quadro) = self.pilha.pop() else { return };
        if self.aqui.funcao != quadro.onde.funcao {
            // A função de dentro faz parte do que a de fora é.
            if let Some(dentro) = self.aqui.funcao {
                let impressao = self.achado.funcoes[dentro].impressao;
                self.imprimir(quadro.onde.funcao, impressao);
            }
        }
        self.aqui = quadro.onde;
        self.escopo.truncate(quadro.escopo);
    }

    fn folha(&mut self, no: Node, papel: Papel) {
        match papel {
            Papel::Decide => self.decidir(),
            Papel::Operador if self.pilha.last().is_some_and(|acima| acima.papel == Papel::Binaria) => self.decidir(),
            _ => {}
        }
        let texto = &self.texto[no.byte_range()];
        if no.is_named() {
            self.palavras(texto);
        }
        if papel == Papel::Identificador {
            if let Some(funcao) = self.aqui.funcao {
                self.achado.funcoes[funcao].usa.push(marca(texto));
            }
        }
        if self.aqui.funcao.is_some() && !matches!(texto.trim(), "" | ",") {
            let e_o_nome = |&funcao: &usize| self.nomes_das_funcoes[funcao] == no.id();
            let funcao = match self.aqui.funcao.filter(e_o_nome) {
                Some(funcao) => self.anterior[funcao],
                None => self.aqui.funcao,
            };
            self.imprimir(funcao, fnv(0, texto.trim().as_bytes()));
        }
    }

    fn imprimir(&mut self, funcao: Option<usize>, ficha: u64) {
        if let Some(funcao) = funcao {
            let funcao = &mut self.achado.funcoes[funcao];
            funcao.impressao = fnv(funcao.impressao, &ficha.to_le_bytes());
            funcao.fichas += 1;
        }
    }

    /// Guarda as palavras de `texto`: um nome é uma, um texto entre aspas pode ter várias.
    fn palavras(&mut self, texto: &str) {
        if self.gramatica.com_nomes {
            self.achado.nomes.extend(palavras(texto).map(marca));
        }
    }

    fn decidir(&mut self) {
        match self.aqui.funcao {
            Some(funcao) => self.achado.funcoes[funcao].decisoes += 1,
            None if !self.aqui.de_teste => self.achado.soltas += 1,
            None => {}
        }
    }

    fn nomear(&mut self, no: Node) {
        let (nome, metodo) = match (self.gramatica.nomear)(no, self.texto, self.aqui.funcao.is_some()) {
            Some(Nome::Funcao(nome)) => (nome, false),
            Some(Nome::Metodo(nome)) => (nome, true),
            Some(Nome::Modulo(nome)) => return self.abrir_escopo(&nome),
            Some(Nome::Tipo(nome)) => {
                self.aqui.num_tipo = true;
                return self.abrir_escopo(&nome);
            }
            Some(Nome::Contrato(nome)) => {
                (self.aqui.num_tipo, self.aqui.incerto) = (true, true);
                return self.abrir_escopo(&nome);
            }
            None => {
                if let Some(modulo) = linguagens::modulo_noutro_arquivo(no).filter(|_| self.aqui.de_teste) {
                    self.achado.modulos_de_teste.push(self.texto[modulo.byte_range()].to_string());
                }
                return;
            }
        };
        let chave = self.chave_livre(&nome);
        self.achado.funcoes.push(Funcao {
            chave,
            linha: no.start_position().row as u32 + 1,
            trecho: no.byte_range(),
            decisoes: 0,
            impressao: 0,
            fichas: 0,
            usa: Vec::new(),
            livre: !metodo && !self.aqui.num_tipo && self.aqui.funcao.is_none(),
            alcance: if self.aqui.incerto { Alcance::Incerto } else { Alcance::Projeto },
            nome_unico: false,
            de_teste: self.aqui.de_teste,
            com_erro: no.has_error(),
        });
        self.nomes_das_funcoes.push(no.child_by_field_name("name").map_or(0, |nome| nome.id()));
        self.anterior.push(self.aqui.funcao.replace(self.achado.funcoes.len() - 1));
        self.abrir_escopo(&nome);
    }

    fn abrir_escopo(&mut self, nome: &str) {
        self.escopo.push_str(nome);
        self.escopo.push_str(self.gramatica.separador);
    }

    /// A chave da função `nome` neste ponto; a repetida (uma por `cfg`) ganha um número.
    fn chave_livre(&mut self, nome: &str) -> String {
        let chave = format!("{}{nome}", self.escopo);
        let livre = (1..).map(|n| if n == 1 { chave.clone() } else { format!("{chave}#{n}") }).find(|c| !self.chaves.contains(c));
        let livre = livre.unwrap_or(chave);
        self.chaves.insert(livre.clone());
        livre
    }
}

/// O nome de um atributo de Rust (`#[…]` ou `#![…]`).
pub(super) fn nome_do_atributo(atributo: &str) -> &str {
    atributo.trim_start_matches(['#', '!', '[', ' ']).split(['(', ']', '=', ' ']).next().unwrap_or_default()
}

/// Se o atributo deixa o item só na compilação dos testes: `#[test]` e os que acabam nele, e um `cfg` que fala de `test` sem
/// o negar. O que está entre aspas (`feature = "test"`) não é ele.
pub(super) fn e_de_teste(atributo: &str) -> bool {
    let nome = nome_do_atributo(atributo);
    if nome != "cfg" {
        return matches!(nome.rsplit("::").next(), Some("test" | "bench" | "rstest" | "test_case"));
    }
    let sem_aspas: String = atributo.split('"').step_by(2).collect();
    let palavras: Vec<&str> = palavras(&sem_aspas).collect();
    palavras.contains(&"test") && !palavras.contains(&"not")
}

/// Os atributos que não fazem ninguém chamar a função. De qualquer outro não se sabe: `#[no_mangle]`, `#[tauri::command]` e
/// `#[wasm_bindgen]` a entregam a quem não cita o nome dela em Rust.
pub(super) fn conhecido(atributo: &str) -> bool {
    let nome = nome_do_atributo(atributo);
    let conhecidos = [
        "allow", "warn", "deny", "forbid", "expect", "inline", "must_use", "cfg", "doc", "cold", "track_caller", "deprecated", "path",
        "macro_use", "rustfmt::skip",
    ];
    conhecidos.contains(&nome)
}

#[cfg(test)]
mod testes;
