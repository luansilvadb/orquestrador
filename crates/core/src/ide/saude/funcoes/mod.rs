//! As funções de um arquivo e quanto cada uma decide. Uma decisão é um caminho a mais: `if`, laço, braço de `match` ou `case`
//! além do primeiro, guarda, `let … else`, `&&` e `||`. A complexidade ciclomática de uma função são as decisões dela mais
//! um. As de uma pasta se somam sem esse um, que cresceria a cada função extraída sem nada ter piorado.
//!
//! A função é a que tem nome: a closure e a função passada adiante são da função em volta, e a função com nome dentro de
//! outra conta à parte. O que cada linguagem chama de função e de decisão está em `linguagens`.
//!
//! **O que não se vê.** O que uma macro recebe chega em fichas soltas: as decisões dali se contam à parte
//! (`Funcoes::em_macros`). Um `if` trocado por um método que faz o mesmo (`bool::then`, `Option::filter`) deixa de ser
//! decisão sem que o código fique mais simples.
mod linguagens;

pub(super) use linguagens::{GO, RUST, TS, TSX};

use super::caminho::{nome_de, pasta_de};
use super::leitor::Leitor;
use std::collections::{BTreeMap, HashSet};
use tree_sitter::{Language, Node};

/// Uma função com nome.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Funcao {
    /// O caminho dela no arquivo (`Tipo<Trait>::nome`), com `#2` na segunda igual.
    pub chave: String,
    /// A partir de 1.
    pub linha: u32,
    pub decisoes: u32,
    /// Só existe na compilação dos testes.
    pub de_teste: bool,
    /// A gramática não a entendeu por inteiro: a conta pode estar errada.
    pub com_erro: bool,
}

impl Funcao {
    pub(crate) fn complexidade(&self) -> u32 {
        self.decisoes + 1
    }
}

/// O que se tira de um arquivo.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Funcoes {
    /// Na ordem do texto.
    pub funcoes: Vec<Funcao>,
    /// As decisões fora de qualquer função.
    pub soltas: u32,
    /// As palavras de decisão no que as macros recebem ou definem.
    pub em_macros: u32,
    /// Os `mod x;` que só existem na compilação dos testes, pelo caminho sem extensão, relativo à raiz do projeto.
    pub modulos_de_teste: Vec<String>,
    /// Da primeira à última linha (a partir de 1) de cada item que só existe na compilação dos testes.
    pub linhas_de_teste: Vec<(u32, u32)>,
}

impl Funcoes {
    /// Se o que está nesta linha só existe na compilação dos testes.
    pub(crate) fn em_teste(&self, linha: u32) -> bool {
        self.linhas_de_teste.iter().any(|&(primeira, ultima)| (primeira..=ultima).contains(&linha))
    }

    /// As decisões do arquivo, sem as dos testes nem as das macros.
    pub(crate) fn decisoes(&self) -> u32 {
        self.soltas + self.funcoes.iter().filter(|f| !f.de_teste).map(|f| f.decisoes).sum::<u32>()
    }
}

/// O texto de uma função, para saber se ela mudou, se ficou mais simples e se é outra com o nome trocado. Comentário, espaço
/// e vírgula não contam: formatar não é mudar.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Corpo {
    pub chave: String,
    pub complexidade: u32,
    pub texto: u64,
    /// Os pares de fichas seguidas, em ordem e sem repetir.
    pares: Vec<u64>,
}

impl Corpo {
    /// O máximo que `semelhanca` pode dar, só pelo tamanho dos dois.
    pub(super) fn proporcao(&self, outro: &Corpo) -> f64 {
        let (a, b) = (self.pares.len(), outro.pares.len());
        a.min(b) as f64 / a.max(b).max(1) as f64
    }

    /// De 0 a 1: que parte dos pares de fichas dos dois é comum a eles.
    pub(super) fn semelhanca(&self, outro: &Corpo) -> f64 {
        let (mut a, mut b, mut comuns) = (self.pares.iter().peekable(), outro.pares.iter().peekable(), 0);
        while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
            match x.cmp(y) {
                std::cmp::Ordering::Less => drop(a.next()),
                std::cmp::Ordering::Greater => drop(b.next()),
                std::cmp::Ordering::Equal => {
                    comuns += 1;
                    a.next();
                    b.next();
                }
            }
        }
        comuns as f64 / (self.pares.len() + outro.pares.len() - comuns).max(1) as f64
    }
}

/// O nome da função pela chave: sem o trait e sem o número da repetida.
pub(crate) fn nome_da_chave(chave: &str) -> String {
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

/// Os textos das funções de um arquivo lido de qualquer lugar, sem as dos testes; vazio se o leitor não faz esta conta.
pub(super) fn corpos(leitor: &dyn Leitor, caminho: &str, texto: &str) -> Vec<Corpo> {
    let mut achados = Vec::new();
    leitor.ver_arvore(caminho, texto, &mut |gramatica, raiz| achados = gramatica.corpos(texto, raiz));
    achados
}

/// O `Gramatica::usos` de um arquivo.
pub(super) fn usos(leitor: &dyn Leitor, caminho: &str, texto: &str, nomes: &HashSet<&str>) -> BTreeMap<String, usize> {
    let mut achados = BTreeMap::new();
    leitor.ver_arvore(caminho, texto, &mut |gramatica, raiz| achados = gramatica.usos(texto, raiz, nomes));
    achados
}

/// O que um tipo de nó é para a conta.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Papel {
    Nada,
    Comentario,
    /// Um caminho a mais por si.
    Decide,
    /// Um caminho a mais só quando o campo está escrito: o `else` de um `let`, a guarda de um braço.
    DecideCom(&'static str),
    /// Os braços de um `match`: um caminho a mais por braço além do primeiro.
    Bracos(&'static str),
    /// `&&` e `||`, que fora de uma `Binaria` são outra coisa (a referência dupla, a closure sem parâmetros).
    Operador,
    Binaria,
    /// As fichas que uma macro recebe.
    Fichas,
    /// O atributo do item seguinte, e o do que está em volta.
    Atributo,
    AtributoDeDentro,
    /// Pode ser uma função ou dar nome ao que tem dentro: quem diz é `Gramatica::nomear`.
    Nomeia,
}

/// O que um nó `Nomeia` é.
enum Nome {
    Funcao(String),
    /// O tipo, o módulo ou a classe do que está dentro.
    Escopo(String),
}

/// O que a conta precisa saber de uma linguagem.
pub(crate) struct Gramatica {
    /// Pelo número do tipo do nó: comparar os nomes em cada nó da árvore custaria mais que lê-la.
    papeis: Vec<Papel>,
    /// Entre o tipo e o nome.
    separador: &'static str,
    /// O nome do nó; o último argumento diz se ele está dentro de uma função.
    nomear: fn(Node, &str, bool) -> Option<Nome>,
}

/// O que numa macro parece uma decisão.
const DECIDEM_NA_MACRO: [&str; 6] = ["if", "while", "for", "=>", "&&", "||"];

impl Gramatica {
    fn nova(lingua: &Language, separador: &'static str, papel: fn(&str) -> Papel, nomear: fn(Node, &str, bool) -> Option<Nome>) -> Gramatica {
        let papeis = (0..lingua.node_kind_count()).map(|id| lingua.node_kind_for_id(id as u16).map_or(Papel::Nada, papel)).collect();
        Gramatica { papeis, separador, nomear }
    }

    fn papel(&self, no: Node) -> Papel {
        self.papeis.get(usize::from(no.kind_id())).copied().unwrap_or(Papel::Nada)
    }

    /// As funções de `texto`, cuja árvore é `raiz`; `caminho` é o do arquivo.
    pub(super) fn funcoes(&self, caminho: &str, texto: &str, raiz: Node) -> Funcoes {
        let mut percurso = Percurso::novo(self, texto, false);
        percurso.percorrer(raiz);
        let dentro = pasta_dos_modulos(caminho);
        for modulo in &mut percurso.achado.modulos_de_teste {
            *modulo = format!("{dentro}{modulo}");
        }
        percurso.achado
    }

    /// Os textos das funções, sem as dos testes.
    pub(super) fn corpos(&self, texto: &str, raiz: Node) -> Vec<Corpo> {
        let mut percurso = Percurso::novo(self, texto, true);
        percurso.percorrer(raiz);
        let corpos = percurso.achado.funcoes.into_iter().zip(percurso.textos);
        corpos.filter(|(f, _)| !f.de_teste).map(|(f, t)| t.corpo(f)).collect()
    }

    /// Quantas vezes o arquivo usa cada um de `nomes` como função, fora dos testes: chamando, ou passando adiante.
    pub(super) fn usos(&self, texto: &str, raiz: Node, nomes: &HashSet<&str>) -> BTreeMap<String, usize> {
        let mut percurso = Percurso::novo(self, texto, false);
        percurso.procurados = Some(nomes);
        percurso.percorrer(raiz);
        percurso.usos
    }
}

/// A pasta em que estão os arquivos dos `mod x;` de `caminho`, com "/" no fim; vazia na raiz.
fn pasta_dos_modulos(caminho: &str) -> String {
    let pasta = pasta_de(caminho);
    let base = nome_de(caminho).trim_end_matches(".rs");
    let partes = [pasta, if matches!(base, "mod" | "lib" | "main") { "" } else { base }];
    partes.iter().filter(|p| !p.is_empty()).map(|p| format!("{p}/")).collect()
}

/// O texto de uma função enquanto se lê.
#[derive(Default)]
struct Texto {
    texto: u64,
    anterior: u64,
    pares: Vec<u64>,
}

impl Texto {
    fn ficha(&mut self, texto: &str) {
        let ficha = fnv(0, texto.as_bytes());
        self.texto = fnv(self.texto, &ficha.to_le_bytes());
        self.pares.push(fnv(self.anterior, &ficha.to_le_bytes()));
        self.anterior = ficha;
    }

    fn corpo(mut self, funcao: Funcao) -> Corpo {
        self.pares.sort_unstable();
        self.pares.dedup();
        Corpo { complexidade: funcao.complexidade(), chave: funcao.chave, texto: self.texto, pares: self.pares }
    }
}

/// O FNV-1a, a partir de `antes`: aqui só se comparam textos da mesma execução do app.
fn fnv(antes: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(antes ^ 0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Um nó em que se desceu, com o que retomar ao sair dele.
struct Quadro {
    papel: Papel,
    funcao: Option<usize>,
    escopo: usize,
    de_teste: bool,
    /// O atributo que vale para o próximo filho é de teste.
    teste_a_seguir: bool,
}

/// A passada pela árvore, por uma pilha própria, como em `rust::sintaxe`: código gerado aninha mais do que a pilha de uma
/// thread aguenta.
struct Percurso<'a> {
    gramatica: &'a Gramatica,
    texto: &'a str,
    pilha: Vec<Quadro>,
    /// A função em que se está.
    funcao: Option<usize>,
    /// O começo da chave do que está aqui dentro, já com o separador.
    escopo: String,
    de_teste: bool,
    achado: Funcoes,
    chaves: HashSet<String>,
    /// Um por função, só para `corpos`.
    textos: Vec<Texto>,
    com_textos: bool,
    procurados: Option<&'a HashSet<&'a str>>,
    usos: BTreeMap<String, usize>,
}

impl<'a> Percurso<'a> {
    fn novo(gramatica: &'a Gramatica, texto: &'a str, com_textos: bool) -> Percurso<'a> {
        Percurso {
            gramatica,
            texto,
            pilha: Vec::new(),
            funcao: None,
            escopo: String::new(),
            de_teste: false,
            achado: Funcoes::default(),
            chaves: HashSet::new(),
            textos: Vec::new(),
            com_textos,
            procurados: None,
            usos: BTreeMap::new(),
        }
    }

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
                if e_de_teste(&self.texto[no.byte_range()]) {
                    match self.pilha.last_mut() {
                        Some(quadro) if papel == Papel::Atributo => quadro.teste_a_seguir = true,
                        _ => self.entrar_em_teste(no.parent().unwrap_or(no)),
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
        let quadro = Quadro { papel, funcao: self.funcao, escopo: self.escopo.len(), de_teste: self.de_teste, teste_a_seguir: false };
        if self.pilha.last_mut().is_some_and(|acima| std::mem::take(&mut acima.teste_a_seguir)) {
            self.entrar_em_teste(no);
        }
        match papel {
            Papel::Decide => self.decidir(1),
            Papel::DecideCom(campo) => self.decidir(u32::from(no.child_by_field_name(campo).is_some())),
            Papel::Bracos(braco) => {
                let mut cursor = no.walk();
                let bracos = no.named_children(&mut cursor).filter(|filho| filho.kind() == braco).count();
                self.decidir(bracos.saturating_sub(1) as u32);
            }
            Papel::Nomeia => self.nomear(no),
            _ => {}
        }
        self.pilha.push(quadro);
        true
    }

    /// O item `no` e tudo o que há nele só existem na compilação dos testes.
    fn entrar_em_teste(&mut self, no: Node) {
        self.de_teste = true;
        self.achado.linhas_de_teste.push((no.start_position().row as u32 + 1, no.end_position().row as u32 + 1));
    }

    fn sair(&mut self) {
        let Some(quadro) = self.pilha.pop() else { return };
        self.funcao = quadro.funcao;
        self.escopo.truncate(quadro.escopo);
        self.de_teste = quadro.de_teste;
    }

    fn folha(&mut self, no: Node, papel: Papel) {
        let acima = self.pilha.last().map_or(Papel::Nada, |quadro| quadro.papel);
        match papel {
            Papel::Decide => self.decidir(1),
            Papel::Operador if acima == Papel::Binaria => self.decidir(1),
            _ if acima == Papel::Fichas && !self.de_teste && DECIDEM_NA_MACRO.contains(&no.kind()) => self.achado.em_macros += 1,
            _ => {}
        }
        if let (true, Some(funcao)) = (self.com_textos, self.funcao) {
            let texto = self.texto[no.byte_range()].trim();
            if !matches!(texto, "" | ",") {
                self.textos[funcao].ficha(texto);
            }
        }
        if let Some(procurados) = self.procurados.filter(|_| !self.de_teste && no.is_named()) {
            let nome = &self.texto[no.byte_range()];
            if procurados.contains(nome) && linguagens::usa_como_funcao(no) {
                *self.usos.entry(nome.to_string()).or_default() += 1;
            }
        }
    }

    fn decidir(&mut self, decisoes: u32) {
        match self.funcao {
            Some(funcao) => self.achado.funcoes[funcao].decisoes += decisoes,
            None if !self.de_teste => self.achado.soltas += decisoes,
            None => {}
        }
    }

    fn nomear(&mut self, no: Node) {
        let nome = match (self.gramatica.nomear)(no, self.texto, self.funcao.is_some()) {
            Some(Nome::Escopo(nome)) => nome,
            Some(Nome::Funcao(nome)) => {
                let chave = self.chave_livre(&nome);
                let linha = no.start_position().row as u32 + 1;
                self.funcao = Some(self.achado.funcoes.len());
                self.achado.funcoes.push(Funcao { chave, linha, decisoes: 0, de_teste: self.de_teste, com_erro: no.has_error() });
                self.textos.push(Texto::default());
                nome
            }
            None => {
                if let Some(modulo) = linguagens::modulo_noutro_arquivo(no).filter(|_| self.de_teste) {
                    self.achado.modulos_de_teste.push(self.texto[modulo.byte_range()].to_string());
                }
                return;
            }
        };
        self.escopo.push_str(&nome);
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

/// Se o atributo de Rust (`#[…]` ou `#![…]`) deixa o item só na compilação dos testes: `#[test]` e os que acabam nele, e um
/// `cfg` que fala de `test` sem o negar. O que está entre aspas (`feature = "test"`) não é ele.
fn e_de_teste(atributo: &str) -> bool {
    let dentro = atributo.trim_start_matches(['#', '!', '[', ' ']);
    let nome = dentro.split(['(', ']', '=', ' ']).next().unwrap_or_default();
    if nome != "cfg" {
        return matches!(nome.rsplit("::").next(), Some("test" | "bench" | "rstest" | "test_case"));
    }
    let sem_aspas: String = dentro.split('"').step_by(2).collect();
    let palavras: Vec<&str> = sem_aspas.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|p| !p.is_empty()).collect();
    palavras.contains(&"test") && !palavras.contains(&"not")
}

#[cfg(test)]
mod testes;
