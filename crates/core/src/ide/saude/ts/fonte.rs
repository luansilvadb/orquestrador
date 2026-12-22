//! O que se tira de um arquivo TS/JS: os imports, o que o arquivo faz com o que cada um traz (conascência de Nome) e as
//! chamadas longas (Posição). Só olha o próprio arquivo, e é o que fica em cache; para onde cada import aponta é outra
//! etapa. Tudo aqui fala dos imports pelo índice.
//!
//! Para não inventar, o que um nome é vale pelo escopo: um parâmetro ou uma variável de mesmo nome encobre o import.
//! Numa declaração de topo que a gramática não entendeu por inteiro, nada do que nela se usa dá nome nem destino certo.
//! A travessia não é recursiva: código gerado aninha mais do que a pilha de uma thread aguenta.
use super::super::caminho::{pasta_de, resolver_relativo, sob};
use super::super::funcoes::{self, Gramatica};
use super::super::leitor::{ImportBruto, Linhas, MUITOS_ARGUMENTOS};
use regex::Regex;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;
use tree_sitter::{Node, Parser, Tree};

/// Como o import foi escrito, o que decide as condições de `exports` e se há caminho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tipo {
    /// `import … from` e `export … from`.
    Estatico,
    /// `require()` e `import x = require()`.
    Require,
    /// `import()`.
    Dinamico,
    /// `require(x)` ou `import(x)` com um caminho que não é literal.
    NaoLiteral,
    /// `require()` criado por `createRequire` para resolver de outro lugar.
    RequireDeFora,
    /// `new URL("x", import.meta.url)`, como se carrega um worker ou um asset: um caminho de URL, e não um especificador.
    Url,
    /// `import.meta.glob()` e `require.context()`: os arquivos vêm por um padrão, e quem os escolhe é o empacotador.
    Padrao,
    /// `path.resolve(__dirname, "x")` e `path.join`: um caminho de arquivo ou de pasta a partir da pasta deste.
    Caminho,
    /// O mesmo, de que só se sabe o começo (`path.join(__dirname, nome)`).
    CaminhoEmParte,
}

impl Tipo {
    pub(super) fn codificar(self, caminho: &str) -> String {
        let letra = match self {
            Tipo::Estatico => 'i',
            Tipo::Require => 'r',
            Tipo::Dinamico => 'd',
            Tipo::NaoLiteral => 'n',
            Tipo::RequireDeFora => 'o',
            Tipo::Url => 'u',
            Tipo::Padrao => 'g',
            Tipo::Caminho => 'c',
            Tipo::CaminhoEmParte => 'p',
        };
        format!("{letra} {caminho}")
    }

    pub(super) fn decodificar(especificador: &str) -> (Tipo, &str) {
        let tipo = match especificador.as_bytes().first() {
            Some(b'r') => Tipo::Require,
            Some(b'd') => Tipo::Dinamico,
            Some(b'n') => Tipo::NaoLiteral,
            Some(b'o') => Tipo::RequireDeFora,
            Some(b'u') => Tipo::Url,
            Some(b'g') => Tipo::Padrao,
            Some(b'c') => Tipo::Caminho,
            Some(b'p') => Tipo::CaminhoEmParte,
            _ => Tipo::Estatico,
        };
        (tipo, especificador.get(2..).unwrap_or(""))
    }
}

/// O que mais se sabe de um caminho além do tipo, para quem decide se ele é dependência. Vai no segundo byte do
/// especificador, que sem isso é um espaço.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Marca {
    Nenhuma,
    /// `require.resolve`: pede o caminho do módulo, sem o carregar ali.
    SoCaminho,
    /// O caminho vai para quem lê o arquivo ou entra na pasta (`readFile`, `chdir`).
    Lido,
    /// O caminho de um `require` ou `import()` montado (`path.resolve(__dirname, "x")`): carrega o arquivo, mas, como
    /// ninguém o escreveu como módulo, só conta se levar a código.
    Montado,
}

impl Marca {
    pub(super) fn de(especificador: &str) -> Marca {
        match especificador.as_bytes().get(1) {
            Some(b'!') => Marca::SoCaminho,
            Some(b'?') => Marca::Lido,
            Some(b'+') => Marca::Montado,
            _ => Marca::Nenhuma,
        }
    }

    fn marcar(self, mut codificado: String) -> String {
        let letra = match self {
            Marca::Nenhuma => return codificado,
            Marca::SoCaminho => "!",
            Marca::Lido => "?",
            Marca::Montado => "+",
        };
        codificado.replace_range(1..2, letra);
        codificado
    }
}

/// As funções do `fs` e do `process` que leem um arquivo ou entram numa pasta: o que recebem não é carregado como código.
const LEITURAS: [&str; 6] = ["readFile", "readFileSync", "createReadStream", "readdir", "readdirSync", "chdir"];

/// Um nome que o arquivo usa de um import; `None` é o próprio módulo.
pub(super) struct Uso {
    pub import: usize,
    pub nome: Option<String>,
    pub vezes: usize,
    /// O que se escreve a partir do nome, sem repetir: `["carregar"]` num `m1.carregar()`, e vazio onde ele é usado sozinho.
    /// Nenhum quando só é usado sozinho.
    pub dentro: Vec<Vec<String>>,
}

/// Quantos nomes se guardam para dentro de um importado. Só interessam os que passam por um módulo, e ninguém reexporta
/// módulo dentro de módulo além disto.
const PARA_DENTRO: usize = 3;

/// Um nome que o arquivo exporta; `None` é o `export * from`.
pub(super) struct Exportado {
    pub nome: Option<String>,
    /// O que ele repassa: o import e o caminho nele, vazio no `export * as x`. `None` quando é do próprio arquivo.
    pub de: Option<(usize, Vec<String>)>,
}

/// Para onde pode ir uma chamada.
#[derive(Debug)]
pub(super) enum Destino {
    /// A função ou a classe `nome` do import; `None` é o próprio módulo, chamado.
    Certo { import: usize, nome: Option<String> },
    /// Passa por algum destes imports, sem se saber por onde.
    Incerto(Vec<usize>),
}

pub(super) struct Chamada {
    pub destino: Destino,
    pub argumentos: usize,
    pub linha: u32,
    pub coluna: u32,
}

/// O que a conascência precisa do arquivo.
#[derive(Default)]
pub(super) struct Fonte {
    pub nomes: Vec<Uso>,
    /// Os imports cujos usos não se conhecem por inteiro, um por vez que isso acontece.
    pub curingas: Vec<usize>,
    pub chamadas: Vec<Chamada>,
    pub exportados: Vec<Exportado>,
}

thread_local! {
    /// Um `Parser` por thread e por gramática, reaproveitado, como os do Rust e do Go.
    static TS: RefCell<Parser> = RefCell::new(parser(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()));
    static TSX: RefCell<Parser> = RefCell::new(parser(&tree_sitter_typescript::LANGUAGE_TSX.into()));
}

fn parser(gramatica: &tree_sitter::Language) -> Parser {
    let mut parser = Parser::new();
    parser.set_language(gramatica).expect("a gramática de TypeScript é da versão do tree-sitter");
    parser
}

/// `.ts`, `.mts` e `.cts` têm `<T>x`, que a gramática com JSX não lê; o resto, JavaScript inclusive, é TSX.
fn sem_jsx(caminho: &str) -> bool {
    let extensao = caminho.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
    matches!(extensao.as_str(), "ts" | "mts" | "cts")
}

/// A da árvore de `analisar`.
pub(super) fn gramatica(caminho: &str) -> &'static Gramatica {
    if sem_jsx(caminho) { &funcoes::TS } else { &funcoes::TSX }
}

pub(super) fn analisar(caminho: &str, texto: &str) -> Option<Tree> {
    if sem_jsx(caminho) {
        return TS.with_borrow_mut(|parser| parser.parse(texto, None));
    }
    TSX.with_borrow_mut(|parser| {
        let arvore = parser.parse(texto, None)?;
        let refeita = arvore.root_node().has_error().then(|| sem_e_comercial(parser, texto)).flatten();
        Some(refeita.unwrap_or(arvore))
    })
}

/// A árvore do texto com cada `&` de um atributo (`href="?x=1&y=2"`) trocado por uma letra. Ali o `&` solto é texto, mas a
/// gramática o toma pelo começo de um `&amp;`, e o erro se espalha pela declaração em volta. A troca não muda posição
/// nenhuma, e só vale se todo `&` trocado caiu mesmo num texto: num código (`a = "x" & b`), a árvore seria de outro
/// programa.
fn sem_e_comercial(parser: &mut Parser, texto: &str) -> Option<Tree> {
    static ATRIBUTO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"=\s*(?:"[^"]*"|'[^']*')"#).expect("a expressão é fixa"));
    let mut bytes = texto.as_bytes().to_vec();
    let mut trocados = Vec::new();
    for atributo in ATRIBUTO.find_iter(texto) {
        trocados.extend(atributo.range().filter(|&i| bytes[i] == b'&'));
    }
    if trocados.is_empty() {
        return None;
    }
    for &i in &trocados {
        bytes[i] = b'_';
    }
    let arvore = parser.parse(&bytes, None)?;
    let e_texto = |&i: &usize| {
        let no = arvore.root_node().descendant_for_byte_range(i, i + 1);
        no.is_some_and(|no| matches!(no.kind(), "string_fragment" | "jsx_text" | "comment" | "regex_pattern"))
    };
    trocados.iter().all(e_texto).then_some(arvore)
}

/// Os imports do arquivo, o que ele usa deles e se a gramática o entendeu por inteiro.
pub(super) fn ler(caminho: &str, texto: &str, raiz: Node) -> (Vec<ImportBruto>, Fonte) {
    let linhas = Linhas::de(texto);
    let mut declaracoes = Declaracoes::de(texto, raiz);
    declaracoes.classificar_requires();
    declaracoes.ler_caminhos(caminho);
    declaracoes.julgar_guardados(raiz);
    // Só agora os imports têm índice: o `require` de um parâmetro não é o do módulo. Os caminhos se leram depois dos
    // outros, e a ordem é a do texto.
    let mut indices = vec![None; declaracoes.imports.len()];
    let mut imports = Vec::new();
    let mut validos: Vec<usize> = (0..declaracoes.imports.len()).filter(|&i| declaracoes.imports[i].vale).collect();
    validos.sort_by_key(|&i| declaracoes.imports[i].em);
    for i in validos {
        let achado = &declaracoes.imports[i];
        indices[i] = Some(imports.len());
        imports.push(linhas.import(achado.em, achado.marca.marcar(achado.tipo.codificar(&achado.caminho))));
    }
    let fonte = Usos { texto, linhas: &linhas, d: declaracoes, indices, fonte: Fonte::default(), chamadas: Vec::new() }.colher(raiz);
    (imports, fonte)
}

/// O que um nome de um escopo é.
#[derive(Clone, Debug, PartialEq)]
enum Ligado {
    Local,
    /// `import { nome }` e o que é igual a isso: o import e o nome que ele exporta.
    Nomeado(usize, String),
    Padrao(usize),
    /// `import * as x`: chamá-lo é erro.
    Espaco(usize),
    /// `const x = require()`, `await import()` e `import x = require()`: o módulo inteiro, que se pode chamar.
    Modulo(usize),
    /// Um valor que vem de imports (`const g = f`).
    Derivado(Vec<usize>),
}

struct Declaracao {
    ligado: Ligado,
    vezes: usize,
    /// Usado de um jeito que não diz que nome: `x` passado adiante, `x[k]`.
    solto: bool,
    /// `x.nome`, com as vezes.
    nomes: BTreeMap<String, usize>,
    /// De um import: o que se escreve a partir de `x`. O `x` sozinho de um nome é o vazio; o de um módulo já está em `solto`
    /// e em `vezes`.
    dentro: BTreeSet<Vec<String>>,
    reatribuido: bool,
    /// Guarda um `require` de `createRequire`: chamar este nome é carregar um módulo.
    require: Option<Require>,
}

struct Escopo {
    pai: Option<usize>,
    /// Onde um `var` fica: o próprio escopo, se é de função ou de módulo, senão o do pai.
    funcao: usize,
    nomes: HashMap<String, usize>,
    /// De uma classe: os imports da classe de que ela herda, que é quem o `super(…)` chama.
    pai_de_classe: Vec<usize>,
    /// O `require` que o escopo declara, se declara um.
    require: Option<Require>,
}

/// O que um `require` declarado no arquivo é.
#[derive(Clone, Copy)]
enum Require {
    /// Qualquer outra coisa que não o do Node.
    Local,
    /// O de `createRequire`, para o próprio arquivo.
    DoNode,
    /// O de `createRequire`, para outro lugar.
    DeOutroLugar,
}

struct ImportAchado {
    em: usize,
    tipo: Tipo,
    caminho: String,
    /// Falso quando o `require` chamado não é o do Node.
    vale: bool,
    /// É uma chamada a `require`, que o arquivo pode ter trocado; `import` é palavra da linguagem.
    do_require: bool,
    marca: Marca,
    /// O escopo em que está.
    escopo: usize,
}

/// Um `require`, `import()` ou `require.resolve` de um caminho que não é literal, guardado até todos os nomes estarem
/// declarados, que é quando se sabe se ele é um caminho montado.
struct Montado<'a> {
    /// O import não literal que ele já é; o `require.resolve` não é nenhum até o caminho se saber.
    import: Option<usize>,
    tipo: Tipo,
    /// O `require` chamado é o global, que o arquivo pode ter trocado.
    do_require: bool,
    chamada: Node<'a>,
    /// Os nós de cima dela até onde se diz o que se faz com o que ela traz.
    acima: Vec<Node<'a>>,
    argumento: Node<'a>,
    escopo: usize,
}

/// Para onde vai um valor, subindo pelo que não troca o arquivo de que ele fala.
enum Vai<'a> {
    /// Uma das `LEITURAS`.
    Leitura,
    /// O valor de um declarador: quem diz são os usos do nome.
    Guardado(Node<'a>),
    Outro,
}

/// Quantos valores se olham, ao todo, para saber um caminho: as constantes podem dar voltas, e o código gerado aninha
/// muito.
const PASSOS: u32 = 64;

/// Um caminho que o código escreve, visto da pasta do arquivo ("." é ela).
enum Sabido {
    Todo(String),
    /// Só o começo: algo a partir dele é usado, não se sabe o quê.
    Comeco(String),
}

/// A primeira passada: os escopos, o que cada um declara e os imports.
struct Declaracoes<'a> {
    texto: &'a str,
    escopos: Vec<Escopo>,
    /// O valor de cada `const` (e do `__dirname` e do `__filename` declarados) e o escopo em que se escreve, por
    /// declaração; `None` quando há dois.
    constantes: HashMap<usize, Option<(Node<'a>, usize)>>,
    /// O que pode escrever um caminho, com o escopo, na ordem em que aparece.
    caminhos: Vec<(Node<'a>, usize)>,
    montados: Vec<Montado<'a>>,
    /// O import de cada `new URL` guardado numa variável, com o declarador dela e o escopo.
    guardados: Vec<(usize, Node<'a>, usize)>,
    declaracoes: Vec<Declaracao>,
    imports: Vec<ImportAchado>,
    /// O escopo que cada nó abre.
    abre: HashMap<usize, usize>,
    /// Os nós que dão um nome, e por isso não são uso de nenhum.
    nomeiam: HashSet<usize>,
    /// O import de cada chamada a `require` ou `import()`, e o de cada `export … from`.
    chamadas: HashMap<usize, usize>,
    /// As funções passadas a um `.then` de um `import()`, cujo primeiro parâmetro recebe o módulo quando se abrirem.
    retornos: HashMap<usize, usize>,
    /// O que se usa sem passar por um nome local (`export { a } from`, `require("x").a`).
    diretos: Vec<(usize, Option<String>)>,
    curingas: Vec<usize>,
}

/// Os nós em volta de um valor que não mudam qual é ele.
fn casca(tipo: &str) -> bool {
    matches!(tipo, "parenthesized_expression" | "as_expression" | "satisfies_expression" | "non_null_expression" | "type_assertion" | "instantiation_expression")
}

/// O valor dentro das cascas e, com `espera`, dentro dos `await`.
fn sem_casca(mut no: Node, espera: bool) -> Node {
    loop {
        if !casca(no.kind()) && !(espera && no.kind() == "await_expression") {
            return no;
        }
        let mut cursor = no.walk();
        let filhos: Vec<Node> = no.named_children(&mut cursor).filter(|f| !f.is_extra()).collect();
        // `<T>x` escreve o tipo antes do valor; nas outras cascas o valor vem primeiro.
        let dentro = if no.kind() == "type_assertion" { filhos.last() } else { filhos.first() };
        match dentro {
            Some(&dentro) => no = dentro,
            None => return no,
        }
    }
}

/// Percorre a árvore sem recursão: `entra` vê cada nó antes dos filhos, com os de cima dele, e `sai`, depois deles.
fn percorrer<'t, E>(raiz: Node<'t>, estado: &mut E, mut entra: impl FnMut(&mut E, Node<'t>, &[Node<'t>]), mut sai: impl FnMut(&mut E, Node<'t>)) {
    let mut cursor = raiz.walk();
    let mut acima: Vec<Node> = Vec::new();
    loop {
        let no = cursor.node();
        entra(estado, no, &acima);
        if cursor.goto_first_child() {
            acima.push(no);
            continue;
        }
        loop {
            sai(estado, cursor.node());
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
            acima.pop();
        }
    }
}

impl<'a> Declaracoes<'a> {
    fn de(texto: &'a str, raiz: Node<'a>) -> Declaracoes<'a> {
        let mut d = Declaracoes {
            texto,
            constantes: HashMap::new(),
            caminhos: Vec::new(),
            montados: Vec::new(),
            guardados: Vec::new(),
            escopos: vec![Escopo { pai: None, funcao: 0, nomes: HashMap::new(), pai_de_classe: Vec::new(), require: None }],
            declaracoes: Vec::new(),
            imports: Vec::new(),
            abre: HashMap::new(),
            nomeiam: HashSet::new(),
            chamadas: HashMap::new(),
            retornos: HashMap::new(),
            diretos: Vec::new(),
            curingas: Vec::new(),
        };
        let mut pilha = vec![0usize];
        percorrer(
            raiz,
            &mut (&mut d, &mut pilha),
            |(d, pilha), no, acima| {
                if no.is_named() {
                    d.entrar(no, acima, pilha);
                }
            },
            |(d, pilha), no| {
                if d.abre.contains_key(&no.id()) {
                    pilha.pop();
                }
            },
        );
        d
    }

    fn de_texto(&self, no: Node) -> &'a str {
        &self.texto[no.byte_range()]
    }

    fn declarar(&mut self, escopo: usize, no: Node, ligado: Ligado) {
        self.nomeiam.insert(no.id());
        let nome = self.de_texto(no).to_string();
        if nome == "require" {
            if let Some(require) = self.que_require(escopo, no) {
                self.escopos[escopo].require = Some(require);
            }
        }
        // Uma declaração que se repete (sobrecarga, `var` de novo, interface e valor de mesmo nome) não desfaz a anterior
        // de import.
        match self.escopos[escopo].nomes.get(&nome) {
            Some(&i) if self.declaracoes[i].ligado == Ligado::Local => self.declaracoes[i].ligado = ligado,
            Some(_) => {}
            None => {
                let i = self.declaracoes.len();
                let nova =
                    Declaracao { ligado, vezes: 0, solto: false, nomes: BTreeMap::new(), dentro: BTreeSet::new(), reatribuido: false, require: None };
                self.declaracoes.push(nova);
                self.escopos[escopo].nomes.insert(nome, i);
            }
        }
    }

    /// O que a declaração de um `require` faz dele; `None` quando só lhe dá tipo (`declare const require: any`).
    fn que_require(&self, escopo: usize, nome: Node) -> Option<Require> {
        let pai = nome.parent()?;
        match pai.kind() {
            "function_signature" | "interface_declaration" | "type_alias_declaration" => None,
            // Subir a árvore custa; só um declarador pode estar num `declare`.
            "variable_declarator" if std::iter::successors(pai.parent(), Node::parent).any(|no| no.kind() == "ambient_declaration") => None,
            "variable_declarator" if pai.child_by_field_name("name") == Some(nome) => {
                let criado = pai.child_by_field_name("value").and_then(|v| self.de_create_require(escopo, sem_casca(v, true)));
                Some(criado.unwrap_or(Require::Local))
            }
            _ => Some(Require::Local),
        }
    }

    /// `createRequire(…)`, `module.createRequire(…)` ou o nome que se deu a ele, e de onde o `require` que sai dali
    /// resolve.
    fn de_create_require(&self, escopo: usize, chamada: Node) -> Option<Require> {
        let funcao = chamada.child_by_field_name("function").filter(|_| chamada.kind() == "call_expression")?;
        let nome = match funcao.kind() {
            "member_expression" => funcao.child_by_field_name("property")?,
            _ => funcao,
        };
        let renomeado = || match self.ver(escopo, self.de_texto(nome)).map(|d| &d.ligado) {
            Some(Ligado::Nomeado(i, exportado)) => {
                exportado == "createRequire" && matches!(self.imports[*i].caminho.as_str(), "module" | "node:module")
            }
            _ => false,
        };
        if self.de_texto(nome) != "createRequire" && !renomeado() {
            return None;
        }
        let argumentos = chamada.child_by_field_name("arguments")?;
        let mut cursor = argumentos.walk();
        let de = argumentos.named_children(&mut cursor).find(|a| !a.is_extra())?;
        let daqui = matches!(self.de_texto(de), "import.meta.url" | "import.meta.filename" | "__filename");
        Some(if daqui { Require::DoNode } else { Require::DeOutroLugar })
    }

    /// `const _require = createRequire(…)`: o nome novo também é um `require`. O próprio nome `require` é do escopo.
    fn guardar_require(&mut self, onde: usize, escopo: usize, nome: Node, valor: Option<Node>) {
        if nome.kind() != "identifier" || self.de_texto(nome) == "require" {
            return;
        }
        let Some(criado) = valor.and_then(|v| self.de_create_require(escopo, sem_casca(v, true))) else { return };
        if let Some(&i) = self.escopos[onde].nomes.get(self.de_texto(nome)) {
            self.declaracoes[i].require = Some(criado);
        }
    }

    /// Os nomes que um padrão de declaração dá (`a`, `{ b: c, ...d }`, `[e]`).
    fn declarar_padrao(&mut self, escopo: usize, padrao: Node, ligado: &Ligado) {
        let mut falta = vec![padrao];
        while let Some(no) = falta.pop() {
            match no.kind() {
                "identifier" | "shorthand_property_identifier_pattern" => self.declarar(escopo, no, ligado.clone()),
                "pair_pattern" => falta.extend(no.child_by_field_name("value")),
                "assignment_pattern" | "object_assignment_pattern" => falta.extend(no.child_by_field_name("left")),
                "object_pattern" | "array_pattern" | "rest_pattern" => {
                    let mut cursor = no.walk();
                    falta.extend(no.named_children(&mut cursor));
                }
                _ => {}
            }
        }
    }

    fn novo_escopo(&mut self, no: Node, pilha: &mut Vec<usize>, de_funcao: bool) -> usize {
        let pai = pilha[pilha.len() - 1];
        let i = self.escopos.len();
        let funcao = if de_funcao { i } else { self.escopos[pai].funcao };
        let pai_de_classe = self.escopos[pai].pai_de_classe.clone();
        self.escopos.push(Escopo { pai: Some(pai), funcao, nomes: HashMap::new(), pai_de_classe, require: None });
        self.abre.insert(no.id(), i);
        pilha.push(i);
        if let Some(&import) = self.retornos.get(&no.id()) {
            // Declarado antes dos parâmetros, que então não o desfazem.
            match primeiro_parametro(no) {
                Some(parametro) => self.ligar_padrao(i, parametro, import),
                None => self.diretos.push((import, None)),
            }
        }
        i
    }

    fn entrar(&mut self, no: Node<'a>, acima: &[Node<'a>], pilha: &mut Vec<usize>) {
        let atual = pilha[pilha.len() - 1];
        let nome = no.child_by_field_name("name");
        match no.kind() {
            // O nome da declaração é do escopo de fora; os parâmetros, do de dentro.
            "function_declaration" | "generator_function_declaration" | "function_signature" => {
                if let Some(nome) = nome {
                    self.declarar(atual, nome, Ligado::Local);
                }
                self.novo_escopo(no, pilha, true);
            }
            "class_declaration" | "abstract_class_declaration" => {
                if let Some(nome) = nome {
                    self.declarar(atual, nome, Ligado::Local);
                }
                self.novo_escopo(no, pilha, false);
            }
            "interface_declaration" | "type_alias_declaration" => {
                if let Some(nome) = nome {
                    self.declarar(atual, nome, Ligado::Local);
                }
                self.novo_escopo(no, pilha, false);
            }
            "enum_declaration" => {
                if let Some(nome) = nome {
                    self.declarar(atual, nome, Ligado::Local);
                }
            }
            // O nome de uma expressão só vale dentro dela.
            "function_expression" | "generator_function" | "class" => {
                let dentro = self.novo_escopo(no, pilha, true);
                if let Some(nome) = nome {
                    self.declarar(dentro, nome, Ligado::Local);
                }
            }
            "arrow_function" => {
                let dentro = self.novo_escopo(no, pilha, true);
                if let Some(parametro) = no.child_by_field_name("parameter") {
                    self.declarar_padrao(dentro, parametro, &Ligado::Local);
                }
            }
            "method_definition" | "method_signature" | "function_type" | "constructor_type" | "call_signature" | "construct_signature" | "abstract_method_signature" => {
                self.novo_escopo(no, pilha, true);
            }
            "statement_block" | "switch_body" | "for_statement" => {
                self.novo_escopo(no, pilha, false);
            }
            "for_in_statement" => {
                let dentro = self.novo_escopo(no, pilha, false);
                if let (Some(tipo), Some(esquerda)) = (no.child_by_field_name("kind"), no.child_by_field_name("left")) {
                    let onde = if self.de_texto(tipo) == "var" { self.escopos[dentro].funcao } else { dentro };
                    self.declarar_padrao(onde, esquerda, &Ligado::Local);
                }
            }
            "catch_clause" => {
                let dentro = self.novo_escopo(no, pilha, false);
                if let Some(parametro) = no.child_by_field_name("parameter") {
                    self.declarar_padrao(dentro, parametro, &Ligado::Local);
                }
            }
            "internal_module" | "module" => {
                if let Some(nome) = nome.filter(|n| n.kind() == "identifier") {
                    self.declarar(atual, nome, Ligado::Local);
                }
                self.novo_escopo(no, pilha, true);
            }
            "required_parameter" | "optional_parameter" => {
                if let Some(padrao) = no.child_by_field_name("pattern") {
                    self.declarar_padrao(atual, padrao, &Ligado::Local);
                }
            }
            "type_parameter" | "mapped_type_clause" => {
                if let Some(nome) = nome {
                    self.declarar(atual, nome, Ligado::Local);
                }
            }
            "infer_type" => {
                if let Some(nome) = no.named_child(0) {
                    self.declarar(atual, nome, Ligado::Local);
                }
            }
            "variable_declarator" => {
                let de_var = acima.last().is_some_and(|p| p.kind() == "variable_declaration");
                let onde = if de_var { self.escopos[atual].funcao } else { atual };
                if let Some(padrao) = nome {
                    self.declarar_padrao(onde, padrao, &Ligado::Local);
                    self.guardar_require(onde, atual, padrao, no.child_by_field_name("value"));
                    self.guardar_constante(onde, atual, padrao, no, acima.last());
                }
            }
            "import_alias" => {
                if let Some(nome) = no.named_child(0) {
                    self.declarar(atual, nome, Ligado::Local);
                }
            }
            "import_statement" => self.import(no, atual),
            "export_statement" => self.reexport(no, atual),
            "call_expression" => {
                if !self.por_padrao(no, atual) {
                    if pode_juntar(self.texto, no) {
                        self.caminhos.push((no, atual));
                    }
                    self.chamada_de_import(no, acima, atual);
                }
            }
            "new_expression" => self.caminhos.push((no, atual)),
            "template_string" if self.de_texto(no).starts_with("`${") => self.caminhos.push((no, atual)),
            "extends_clause" => {
                let pai = no.child_by_field_name("value").map(|v| sem_casca(v, false));
                // Os imports já se declararam: vêm antes de qualquer classe que os estenda.
                if let Some(pai) = pai.filter(|p| p.kind() == "identifier") {
                    if let Some(ligado) = self.ver(atual, self.de_texto(pai)) {
                        self.escopos[atual].pai_de_classe = imports_de(&ligado.ligado);
                    }
                }
            }
            _ => {}
        }
    }

    fn ver(&self, escopo: usize, nome: &str) -> Option<&Declaracao> {
        self.procurar(escopo, nome).map(|i| &self.declaracoes[i])
    }

    /// A declaração que o nome alcança a partir do escopo.
    fn procurar(&self, mut escopo: usize, nome: &str) -> Option<usize> {
        loop {
            if let Some(&i) = self.escopos[escopo].nomes.get(nome) {
                return Some(i);
            }
            escopo = self.escopos[escopo].pai?;
        }
    }

    /// O texto de um literal que é o caminho: uma string, ou um template sem `${}`. Uma string que passa de uma linha é
    /// uma sem fim.
    fn literal(&self, no: Node) -> Option<&'a str> {
        self.texto_fixo(no).filter(|valor| !valor.is_empty())
    }

    /// O mesmo, com o vazio.
    fn texto_fixo(&self, no: Node) -> Option<&'a str> {
        let mut cursor = no.walk();
        let serve = match no.kind() {
            "string" => true,
            "template_string" => !no.named_children(&mut cursor).any(|f| f.kind() == "template_substitution"),
            _ => false,
        };
        let texto = self.de_texto(no);
        let valor = texto.get(1..texto.len().checked_sub(1)?)?;
        (serve && !valor.contains('\n')).then_some(valor)
    }

    fn achar(&mut self, origem: Node, tipo: Tipo, escopo: usize) -> Option<usize> {
        let caminho = self.literal(origem)?.to_string();
        self.imports.push(ImportAchado { em: origem.start_byte(), tipo, caminho, vale: true, do_require: false, marca: Marca::Nenhuma, escopo });
        Some(self.imports.len() - 1)
    }

    fn import(&mut self, no: Node, escopo: usize) {
        let mut cursor = no.walk();
        let filhos: Vec<Node> = no.named_children(&mut cursor).collect();
        // `import x = require("y")`.
        if let Some(clausula) = filhos.iter().find(|f| f.kind() == "import_require_clause") {
            let (Some(nome), Some(origem)) = (clausula.named_child(0), clausula.child_by_field_name("source")) else { return };
            if let Some(i) = self.achar(origem, Tipo::Require, escopo) {
                self.declarar(escopo, nome, Ligado::Modulo(i));
            }
            return;
        }
        let Some(origem) = no.child_by_field_name("source") else { return };
        let Some(i) = self.achar(origem, Tipo::Estatico, escopo) else { return };
        // Com erro no próprio `import`, pode haver nome que não se leu.
        if no.has_error() {
            self.curingas.push(i);
        }
        let Some(clausula) = filhos.iter().find(|f| f.kind() == "import_clause") else {
            if !no.has_error() {
                self.diretos.push((i, None));
            }
            return;
        };
        let mut falta: Vec<Node> = {
            let mut cursor = clausula.walk();
            clausula.named_children(&mut cursor).collect()
        };
        falta.reverse();
        while let Some(parte) = falta.pop() {
            match parte.kind() {
                "identifier" => self.declarar(escopo, parte, Ligado::Padrao(i)),
                "namespace_import" => {
                    if let Some(nome) = parte.named_child(0) {
                        self.declarar(escopo, nome, Ligado::Espaco(i));
                    }
                }
                "named_imports" => {
                    let mut cursor = parte.walk();
                    for especificador in parte.named_children(&mut cursor).filter(|e| e.kind() == "import_specifier") {
                        let Some(exportado) = especificador.child_by_field_name("name") else { continue };
                        let local = especificador.child_by_field_name("alias").unwrap_or(exportado);
                        self.nomeiam.insert(exportado.id());
                        let exportado = self.de_texto(exportado).trim_matches(['"', '\'']).to_string();
                        let ligado = if exportado == "default" { Ligado::Padrao(i) } else { Ligado::Nomeado(i, exportado) };
                        self.declarar(escopo, local, ligado);
                    }
                }
                _ => {}
            }
        }
    }

    /// O `require` de `createRequire`, quando é ele que se chama: pelo nome que o guardou, ou direto.
    fn require_criado(&self, escopo: usize, funcao: Node) -> Option<Tipo> {
        let criado = match funcao.kind() {
            "identifier" => self.ver(escopo, self.de_texto(funcao))?.require,
            "call_expression" => self.de_create_require(escopo, funcao),
            _ => None,
        };
        match criado? {
            Require::DoNode => Some(Tipo::Require),
            Require::DeOutroLugar => Some(Tipo::RequireDeFora),
            Require::Local => None,
        }
    }

    /// `new URL("x", import.meta.url)` cita o arquivo `x`, a partir deste. Só com essa base: com outra, ou sem, o endereço
    /// não diz nada do projeto.
    fn url(&mut self, no: Node<'a>, escopo: usize) {
        let Some(caminho) = self.url_daqui(no) else { return };
        // A própria pasta escrita assim é o `__dirname` de um módulo: a base dos caminhos, que não cita nada.
        if matches!(self.literal(caminho), Some("." | "./")) {
            return;
        }
        match self.achar(caminho, Tipo::Url, escopo) {
            // Como num `import './x'`, o que se usa é o próprio módulo.
            Some(i) => {
                match self.vai(no) {
                    Vai::Leitura => self.imports[i].marca = Marca::Lido,
                    Vai::Guardado(declarador) => self.guardados.push((i, declarador, escopo)),
                    Vai::Outro => {}
                }
                self.diretos.push((i, None))
            }
            None => {
                let escrito = self.de_texto(caminho).lines().next().unwrap_or("").to_string();
                let achado = ImportAchado { em: caminho.start_byte(), tipo: Tipo::NaoLiteral, caminho: escrito, vale: true, do_require: false, marca: Marca::Nenhuma, escopo };
                self.imports.push(achado);
            }
        }
    }

    /// Para onde vai o valor, direto ou por `fileURLToPath`, `.pathname` e `await`.
    fn vai(&self, mut no: Node<'a>) -> Vai<'a> {
        while let Some(pai) = no.parent() {
            no = match pai.kind() {
                "member_expression" | "await_expression" => pai,
                tipo if casca(tipo) => pai,
                "variable_declarator" if pai.child_by_field_name("value") == Some(no) => return Vai::Guardado(pai),
                "arguments" => {
                    let Some(chamada) = pai.parent() else { break };
                    let Some(funcao) = chamada.child_by_field_name("function") else { break };
                    match self.de_texto(funcao.child_by_field_name("property").unwrap_or(funcao)) {
                        "fileURLToPath" => chamada,
                        nome if LEITURAS.contains(&nome) => return Vai::Leitura,
                        _ => break,
                    }
                }
                _ => break,
            };
        }
        Vai::Outro
    }

    /// O `new URL` guardado numa `const` que só se lê (`const u = new URL(…); readFileSync(u)`) é leitura, como o passado
    /// direto. Basta um outro uso (`new Worker(u)`, `import(u)`, um `export`) para continuar contando.
    fn julgar_guardados(&mut self, raiz: Node<'a>) {
        if self.guardados.is_empty() {
            return;
        }
        let usos = self.usos_das_constantes(raiz);
        for (import, declarador, escopo) in std::mem::take(&mut self.guardados) {
            if self.so_lida(declarador, escopo, &usos, &mut { PASSOS }) {
                self.imports[import].marca = Marca::Lido;
            }
        }
    }

    /// Onde cada `const` do arquivo é usada, com o escopo de cada uso.
    fn usos_das_constantes(&self, raiz: Node<'a>) -> HashMap<usize, Vec<(Node<'a>, usize)>> {
        let mut usos: HashMap<usize, Vec<(Node<'a>, usize)>> = HashMap::new();
        let mut pilha = vec![0usize];
        percorrer(
            raiz,
            &mut (&mut usos, &mut pilha),
            |(usos, pilha), no, _| {
                if let Some(&escopo) = self.abre.get(&no.id()) {
                    pilha.push(escopo);
                }
                if !matches!(no.kind(), "identifier" | "shorthand_property_identifier") || self.nomeiam.contains(&no.id()) {
                    return;
                }
                let escopo = pilha[pilha.len() - 1];
                if let Some(i) = self.procurar(escopo, self.de_texto(no)).filter(|i| self.constantes.contains_key(i)) {
                    usos.entry(i).or_default().push((no, escopo));
                }
            },
            |(_, pilha), no| {
                if self.abre.contains_key(&no.id()) {
                    pilha.pop();
                }
            },
        );
        usos
    }

    /// Se o nome que o declarador dá, uma `const` que não se exporta, tem usos e todos são leitura, direto ou por outra
    /// `const` igual.
    fn so_lida(&self, declarador: Node<'a>, escopo: usize, usos: &HashMap<usize, Vec<(Node<'a>, usize)>>, passos: &mut u32) -> bool {
        let exportada = declarador.parent().and_then(|p| p.parent()).is_some_and(|p| p.kind() == "export_statement");
        let nome = declarador.child_by_field_name("name").filter(|n| n.kind() == "identifier" && !exportada);
        let Some(i) = nome.and_then(|n| self.procurar(escopo, self.de_texto(n))) else { return false };
        if self.constantes.get(&i).copied().flatten().is_none() {
            return false;
        }
        usos.get(&i).is_some_and(|destes| {
            destes.iter().all(|&(uso, escopo)| {
                let Some(resta) = passos.checked_sub(1) else { return false };
                *passos = resta;
                match self.vai(uso) {
                    Vai::Leitura => true,
                    Vai::Guardado(outro) => self.so_lida(outro, escopo, usos, passos),
                    Vai::Outro => false,
                }
            })
        })
    }

    /// `require.resolve("x")`, também o de um `createRequire`, com o caminho por extenso ou montado. Com as opções
    /// (`paths`) ele procura em outro lugar, e não se lê.
    fn require_resolve(&mut self, chamada: Node<'a>, escopo: usize) -> bool {
        let Some(funcao) = chamada.child_by_field_name("function").filter(|f| f.kind() == "member_expression") else { return false };
        let (Some(objeto), Some(metodo)) = (funcao.child_by_field_name("object"), funcao.child_by_field_name("property")) else { return false };
        if self.de_texto(metodo) != "resolve" {
            return false;
        }
        let do_require = objeto.kind() == "identifier" && self.de_texto(objeto) == "require";
        if !do_require && !matches!(self.require_criado(escopo, objeto), Some(Tipo::Require)) {
            return false;
        }
        let [argumento] = argumentos_de(chamada)[..] else { return true };
        match self.achar(argumento, Tipo::Require, escopo) {
            Some(i) => self.resolvido_so_o_caminho(i, chamada, do_require),
            None => self.montados.push(Montado { import: None, tipo: Tipo::Require, do_require, chamada, acima: Vec::new(), argumento, escopo }),
        }
        true
    }

    /// O que o import de um `require.resolve` tem a mais: pede o caminho, e o que ele é se usa sem nome local.
    fn resolvido_so_o_caminho(&mut self, i: usize, chamada: Node<'a>, do_require: bool) {
        let marca = if matches!(self.vai(chamada), Vai::Leitura) { Marca::Lido } else { Marca::SoCaminho };
        (self.imports[i].do_require, self.imports[i].marca) = (do_require, marca);
        self.diretos.push((i, None));
    }

    /// O `x` de um `new URL(x, import.meta.url)`, também de `globalThis.URL` e `url.URL`.
    fn url_daqui(&self, no: Node<'a>) -> Option<Node<'a>> {
        let construtor = no.child_by_field_name("constructor").filter(|_| no.kind() == "new_expression")?;
        let nome = construtor.child_by_field_name("property").unwrap_or(construtor);
        let [caminho, base, ..] = argumentos_de(no)[..] else { return None };
        (self.de_texto(nome) == "URL" && self.de_texto(sem_casca(base, false)) == "import.meta.url").then(|| sem_casca(caminho, false))
    }

    /// `import.meta.glob(…)` (Vite, e o `webpackContext` do webpack) e `require.context(…)`: dizem se `chamada` é um.
    fn por_padrao(&mut self, chamada: Node, escopo: usize) -> bool {
        let Some(funcao) = chamada.child_by_field_name("function").filter(|f| f.kind() == "member_expression") else { return false };
        let (Some(objeto), Some(nome)) = (funcao.child_by_field_name("object"), funcao.child_by_field_name("property")) else { return false };
        let do_require = match (self.de_texto(objeto), self.de_texto(nome)) {
            ("import.meta", "glob" | "globEager" | "webpackContext") => false,
            // O `require` que o arquivo declara não é o do empacotador (`classificar_requires`).
            ("require", "context") => true,
            _ => return false,
        };
        let primeiro = chamada.child_by_field_name("arguments").and_then(|a| a.named_child(0)).unwrap_or(funcao);
        let escrito = self.de_texto(primeiro).lines().next().unwrap_or("").to_string();
        self.imports.push(ImportAchado { em: primeiro.start_byte(), tipo: Tipo::Padrao, caminho: escrito, vale: true, do_require, marca: Marca::Nenhuma, escopo });
        true
    }

    /// O valor de um `const`, por onde se segue um caminho. O `__dirname` e o `__filename` que um módulo ES declara, por
    /// não os ter, valem com `var` também.
    fn guardar_constante(&mut self, onde: usize, escopo: usize, nome: Node, declarador: Node<'a>, pai: Option<&Node>) {
        if nome.kind() != "identifier" {
            return;
        }
        let nome = self.de_texto(nome);
        let de_const = pai.and_then(|p| p.child_by_field_name("kind")).is_some_and(|k| self.de_texto(k) == "const");
        if !de_const && !matches!(nome, "__dirname" | "__filename") {
            return;
        }
        let Some(valor) = declarador.child_by_field_name("value") else { return };
        let Some(&i) = self.escopos[onde].nomes.get(nome) else { return };
        // Com dois valores, não se sabe qual vale.
        self.constantes.entry(i).and_modify(|c| *c = None).or_insert(Some((valor, escopo)));
    }

    /// O `require`, o `import()` e o `require.resolve` de um caminho montado carregam o arquivo: o caminho que se sabe por
    /// inteiro passa a ser o do import, resolvido como o Node resolve um caminho. `escritos` são os nós que o montam, que
    /// não o citam de novo.
    fn carregar_montados(&mut self, escritos: &mut HashSet<usize>) {
        for montado in std::mem::take(&mut self.montados) {
            let Montado { import, tipo, do_require, chamada, acima, argumento, escopo } = montado;
            let e_o_do_node = !(do_require && matches!(self.require_do(escopo), Some(Require::Local)));
            let mut nos = Vec::new();
            let Some(Sabido::Todo(caminho)) = e_o_do_node.then(|| self.sabido(argumento, escopo, &mut { PASSOS }, &mut nos)).flatten() else {
                continue;
            };
            escritos.extend(nos);
            // O caminho montado é absoluto: tanto faz de onde o `require` resolveria um nome.
            let tipo = if tipo == Tipo::RequireDeFora { Tipo::Require } else { tipo };
            // Relativo como num `require('./x')`: sem o "./", um nome seria o de um pacote.
            let caminho = limpo(&caminho);
            let caminho = if caminho == "." || caminho == ".." || caminho.starts_with("../") { caminho } else { format!("./{caminho}") };
            match import {
                Some(i) => {
                    (self.imports[i].tipo, self.imports[i].caminho, self.imports[i].marca) = (tipo, caminho, Marca::Montado);
                    self.chamadas.insert(chamada.id(), i);
                    self.destino_do_modulo(chamada, &acima, escopo, i);
                }
                None => {
                    self.imports.push(ImportAchado { em: argumento.start_byte(), tipo, caminho, vale: true, do_require, marca: Marca::Nenhuma, escopo });
                    self.resolvido_so_o_caminho(self.imports.len() - 1, chamada, do_require);
                }
            }
        }
    }

    /// Os caminhos de arquivo que o código escreve. Só agora, com todos os nomes declarados: uma constante pode vir depois
    /// de quem a usa, e o nome de dentro encobre o de fora.
    fn ler_caminhos(&mut self, arquivo: &str) {
        // O que está escrito como base de um caminho que se leu: quem cita é o caminho. O de fora vem antes do de dentro.
        let mut bases = HashSet::new();
        self.carregar_montados(&mut bases);
        for (no, escopo) in std::mem::take(&mut self.caminhos) {
            if bases.contains(&no.id()) {
                continue;
            }
            match no.kind() {
                "call_expression" => self.por_caminho(no, escopo, &mut bases),
                "new_expression" => self.url(no, escopo),
                _ => self.template_acima(no, escopo, arquivo),
            }
        }
    }

    /// `path.resolve` e `path.join` a partir de um caminho que se sabe: com o resto de literais, citam um arquivo ou uma
    /// pasta; com algo que não se sabe, algo a partir do começo. De outra forma, é um caminho como outro texto qualquer.
    fn por_caminho(&mut self, chamada: Node<'a>, escopo: usize, bases: &mut HashSet<usize>) {
        if self.metodo_do_path(chamada, escopo).is_none() {
            return;
        }
        let argumentos = argumentos_de(chamada);
        let em = match argumentos[..] {
            [] => return,
            // Com um argumento só, é a própria base; só um template traz um caminho nele mesmo.
            [unico] if unico.kind() != "template_string" || unico.named_child_count() < 2 => return,
            [unico] => unico.start_byte(),
            [_, segundo, ..] => segundo.start_byte(),
        };
        let mut escritos = Vec::new();
        let Some(sabido) = self.juntado(chamada, escopo, &mut { PASSOS }, &mut escritos) else { return };
        bases.extend(escritos);
        match sabido {
            Sabido::Todo(caminho) => {
                self.citar(em, Tipo::Caminho, &caminho, escopo);
                // Como num `import './x'`, o que se usa é o próprio módulo.
                self.diretos.push((self.imports.len() - 1, None));
            }
            Sabido::Comeco(caminho) => self.citar(em, Tipo::CaminhoEmParte, &caminho, escopo),
        }
    }

    /// `` `${__dirname}/..` `` passado adiante aponta para uma pasta acima, como o `new URL('..', import.meta.url)`: algo
    /// dela é usado. Para dentro da própria pasta, o template é só texto.
    fn template_acima(&mut self, no: Node<'a>, escopo: usize, arquivo: &str) {
        let Some(Sabido::Todo(caminho)) = self.sabido(no, escopo, &mut { PASSOS }, &mut Vec::new()) else { return };
        let pasta = pasta_de(arquivo);
        if resolver_relativo(pasta, &caminho).is_some_and(|alvo| alvo != pasta && sob(pasta, &alvo)) {
            self.citar(no.start_byte(), Tipo::Url, &caminho, escopo);
        }
    }

    fn citar(&mut self, em: usize, tipo: Tipo, caminho: &str, escopo: usize) {
        let caminho = limpo(caminho);
        self.imports.push(ImportAchado { em, tipo, caminho, vale: true, do_require: false, marca: Marca::Nenhuma, escopo });
    }

    /// `resolve` ou `join`, quando a chamada é do `path` do Node.
    fn metodo_do_path(&self, chamada: Node, escopo: usize) -> Option<&'static str> {
        let funcao = chamada.child_by_field_name("function")?;
        ["resolve", "join"].into_iter().find(|metodo| self.do_node(funcao, escopo, "path", metodo, false))
    }

    /// Se `funcao` é o `nome` do módulo `modulo` do Node: trazido dele com o nome que for, ou `x.nome` com `x` o módulo.
    /// Com `solto`, o nome que o arquivo não declara também passa; o que ele declara como outra coisa, nunca.
    fn do_node(&self, funcao: Node, escopo: usize, modulo: &str, nome: &str, solto: bool) -> bool {
        let do_modulo = |i: usize| {
            let caminho = self.imports[i].caminho.as_str();
            caminho.strip_prefix("node:").unwrap_or(caminho) == modulo
        };
        match funcao.kind() {
            "identifier" => match self.ver(escopo, self.de_texto(funcao)).map(|d| &d.ligado) {
                Some(Ligado::Nomeado(i, exportado)) => exportado == nome && do_modulo(*i),
                Some(_) => false,
                None => solto && self.de_texto(funcao) == nome,
            },
            "member_expression" => {
                let (Some(objeto), Some(metodo)) = (funcao.child_by_field_name("object"), funcao.child_by_field_name("property")) else { return false };
                self.de_texto(metodo) == nome
                    && match self.ver(escopo, self.de_texto(objeto)).map(|d| &d.ligado) {
                        Some(&(Ligado::Padrao(i) | Ligado::Espaco(i) | Ligado::Modulo(i))) => do_modulo(i),
                        Some(_) => false,
                        None => solto && self.de_texto(objeto) == modulo,
                    }
            }
            _ => false,
        }
    }

    /// O que um `path.resolve`/`join` escreve, quando a base dele se sabe. `escritos` recebe o que a base tem escrito no
    /// próprio argumento.
    fn juntado(&self, chamada: Node<'a>, escopo: usize, passos: &mut u32, escritos: &mut Vec<usize>) -> Option<Sabido> {
        let metodo = self.metodo_do_path(chamada, escopo)?;
        let argumentos = argumentos_de(chamada);
        let (&primeiro, resto) = argumentos.split_first()?;
        let textos: Vec<Option<&str>> = resto.iter().map(|&a| self.texto_de(a, escopo, passos)).collect();
        // No `resolve`, um pedaço absoluto recomeça o caminho, fora do projeto; no `join`, é só mais um.
        if metodo == "resolve" && textos.iter().flatten().any(|p| p.starts_with(['/', '\\'])) {
            return None;
        }
        let mut caminho = self.sabido(primeiro, escopo, passos, escritos)?;
        for (&pedaco, texto) in resto.iter().zip(textos) {
            let Sabido::Todo(ate) = &caminho else { break };
            caminho = match texto {
                Some(p) => Sabido::Todo(format!("{ate}/{}", p.trim_start_matches(['/', '\\']))),
                // No `resolve`, um caminho que se sabe é absoluto, e recomeça dele.
                None => match (metodo == "resolve").then(|| self.sabido(pedaco, escopo, passos, escritos)).flatten() {
                    Some(outro) => outro,
                    None => Sabido::Comeco(format!("{ate}/{}", self.pastas_no_comeco(pedaco))),
                },
            };
        }
        Some(caminho)
    }

    /// O texto de um pedaço do caminho: o literal escrito no lugar, ou o que a constante que ele nomeia guarda.
    fn texto_de(&self, no: Node<'a>, escopo: usize, passos: &mut u32) -> Option<&'a str> {
        let no = sem_casca(no, false);
        if no.kind() != "identifier" {
            return self.texto_fixo(no);
        }
        *passos = passos.checked_sub(1)?;
        let (valor, onde) = (*self.constantes.get(&self.procurar(escopo, self.de_texto(no))?)?)?;
        self.texto_de(valor, onde, passos)
    }

    /// Do pedaço que não se sabe, as pastas que o texto dele já diz: `dados` em `` `dados/${nome}` ``.
    fn pastas_no_comeco(&self, no: Node) -> &'a str {
        let texto = (no.kind() == "template_string").then(|| self.de_texto(no));
        let antes = texto.and_then(|t| t.get(1..)?.split_once("${")).map_or("", |(antes, _)| antes);
        antes.rsplit_once('/').map_or("", |(pastas, _)| pastas.trim_start_matches('/'))
    }

    /// O caminho que o valor escreve: a pasta do arquivo, um `new URL` daqui, o `path` e o template a partir delas, e a
    /// constante que guarda um desses.
    fn sabido(&self, no: Node<'a>, escopo: usize, passos: &mut u32, escritos: &mut Vec<usize>) -> Option<Sabido> {
        *passos = passos.checked_sub(1)?;
        let no = sem_casca(no, false);
        escritos.push(no.id());
        let a_pasta = |e: bool| e.then(|| Sabido::Todo(".".into()));
        match no.kind() {
            "identifier" => match self.procurar(escopo, self.de_texto(no)) {
                // O valor vale no escopo em que se escreve, e não é do argumento: a declaração cita por si.
                Some(i) => {
                    let (valor, onde) = (*self.constantes.get(&i)?)?;
                    self.sabido(valor, onde, passos, &mut Vec::new())
                }
                None => a_pasta(self.de_texto(no) == "__dirname"),
            },
            "member_expression" => a_pasta(self.escrito(no) == "import.meta.dirname"),
            "template_string" => self.de_template(no, escopo, passos, escritos),
            "call_expression" => {
                let funcao = no.child_by_field_name("function")?;
                let primeiro = argumentos_de(no).first().copied();
                if self.do_node(funcao, escopo, "url", "fileURLToPath", true) {
                    self.de_url(primeiro?, escritos)
                } else if self.do_node(funcao, escopo, "path", "dirname", true) {
                    a_pasta(self.e_o_arquivo(primeiro?, escopo, passos))
                } else {
                    self.juntado(no, escopo, passos, escritos)
                }
            }
            _ => None,
        }
    }

    /// O texto de um valor sem os espaços.
    fn escrito(&self, no: Node) -> String {
        self.de_texto(no).split_whitespace().collect()
    }

    /// Um template que começa por um caminho que se sabe: o texto depois dele o continua, se começa com "/".
    fn de_template(&self, no: Node<'a>, escopo: usize, passos: &mut u32, escritos: &mut Vec<usize>) -> Option<Sabido> {
        let mut cursor = no.walk();
        let mut substituicoes = no.named_children(&mut cursor).filter(|f| f.kind() == "template_substitution");
        // Logo depois da crase.
        let primeira = substituicoes.next().filter(|s| s.start_byte() == no.start_byte() + 1)?;
        let seguinte = substituicoes.next();
        let base = match self.sabido(primeira.named_child(0)?, escopo, passos, escritos)? {
            Sabido::Todo(base) => base,
            comeco => return Some(comeco),
        };
        let depois = &self.texto[primeira.end_byte()..seguinte.map_or(no.end_byte() - 1, |s| s.start_byte())];
        // `${pasta}-x` é outro nome, e não um caminho dentro dela.
        if !(depois.is_empty() || depois.starts_with('/')) || depois.contains('\n') {
            return None;
        }
        Some(match seguinte {
            None => Sabido::Todo(format!("{base}{depois}")),
            Some(_) => Sabido::Comeco(format!("{base}{}", depois.rsplit_once('/').map_or("", |(pastas, _)| pastas))),
        })
    }

    /// O `fileURLToPath` de um `new URL(x, import.meta.url)`.
    fn de_url(&self, no: Node<'a>, escritos: &mut Vec<usize>) -> Option<Sabido> {
        let url = sem_casca(no, false);
        let caminho = self.literal(self.url_daqui(url)?)?;
        // Absoluto, com esquema ou com o que se decodifica, não é um caminho que se leia daqui.
        if caminho.starts_with(['/', '\\']) || caminho.contains([':', '%', '?', '#']) {
            return None;
        }
        escritos.push(url.id());
        Some(Sabido::Todo(caminho.to_string()))
    }

    /// Se o valor é o caminho do próprio arquivo: o `__filename`, ou o que um módulo ES faz no lugar dele.
    fn e_o_arquivo(&self, no: Node<'a>, escopo: usize, passos: &mut u32) -> bool {
        let Some(resta) = passos.checked_sub(1) else { return false };
        *passos = resta;
        let no = sem_casca(no, false);
        match no.kind() {
            "identifier" => match self.procurar(escopo, self.de_texto(no)) {
                Some(i) => self.constantes.get(&i).copied().flatten().is_some_and(|(valor, onde)| self.e_o_arquivo(valor, onde, passos)),
                None => self.de_texto(no) == "__filename",
            },
            "member_expression" => self.escrito(no) == "import.meta.filename",
            "call_expression" => {
                let de_url = argumentos_de(no).first().is_some_and(|&a| self.de_texto(sem_casca(a, false)) == "import.meta.url");
                de_url && no.child_by_field_name("function").is_some_and(|f| self.do_node(f, escopo, "url", "fileURLToPath", true))
            }
            _ => false,
        }
    }

    /// `require("x")` e `import("x")`, e o que o arquivo dá de nome ao que eles trazem.
    fn chamada_de_import(&mut self, no: Node<'a>, acima: &[Node<'a>], escopo: usize) {
        if self.require_resolve(no, escopo) {
            return;
        }
        let Some(funcao) = no.child_by_field_name("function") else { return };
        // Só o `require` escrito assim pode ter sido trocado pelo arquivo.
        let do_require = funcao.kind() == "identifier" && self.de_texto(funcao) == "require";
        let tipo = match funcao.kind() {
            "import" => Tipo::Dinamico,
            _ if do_require => Tipo::Require,
            _ => match self.require_criado(escopo, funcao) {
                Some(tipo) => tipo,
                None => return,
            },
        };
        let Some(argumentos) = no.child_by_field_name("arguments").filter(|a| a.kind() == "arguments") else { return };
        let mut cursor = argumentos.walk();
        let Some(primeiro) = argumentos.named_children(&mut cursor).find(|a| !a.is_extra()) else { return };
        let i = match self.achar(primeiro, tipo, escopo) {
            Some(i) => i,
            None => {
                let caminho = self.de_texto(primeiro).lines().next().unwrap_or("").to_string();
                self.imports.push(ImportAchado { em: primeiro.start_byte(), tipo: Tipo::NaoLiteral, caminho, vale: true, do_require, marca: Marca::Nenhuma, escopo });
                let i = self.imports.len() - 1;
                if tipo != Tipo::Dinamico {
                    self.chamadas.insert(no.id(), i);
                }
                // O que `destino_do_modulo` olha acima: o pai, o avô e quem os declara.
                let acima = acima[sem_cascas_acima(no, acima).1.saturating_sub(3)..].to_vec();
                self.montados.push(Montado { import: Some(i), tipo, do_require, chamada: no, acima, argumento: primeiro, escopo });
                return;
            }
        };
        self.imports[i].do_require = do_require;
        self.chamadas.insert(no.id(), i);
        self.destino_do_modulo(no, acima, escopo, i);
    }

    /// O que se faz com o módulo que um `require` ou `import()` traz: o que o nomeia vira binding, o que o usa sem nome
    /// local já é uso, e o resto não diz que nomes são.
    fn destino_do_modulo(&mut self, no: Node<'a>, acima: &[Node<'a>], escopo: usize, i: usize) {
        let (valor, k, esperado) = sem_cascas_acima(no, acima);
        // Sem `await`, o `import()` é uma Promise: o que se guarda dela ou se chama nela não é do módulo.
        let promessa = !esperado && self.imports[i].tipo == Tipo::Dinamico;
        let Some(&pai) = acima.get(k.wrapping_sub(1)) else { return };
        let e = |no: &Node, campo: &str, filho: Node| no.child_by_field_name(campo).map(|f| f.id()) == Some(filho.id());
        // O `var` de um declarador é do escopo de função.
        let onde = |d: &Declaracoes, declarador: usize| {
            let de_var = declarador > 0 && acima[declarador - 1].kind() == "variable_declaration";
            if de_var { d.escopos[escopo].funcao } else { escopo }
        };
        match pai.kind() {
            // `const x = require()`, e `{ a, b: c }` no lugar do `x`.
            "variable_declarator" if e(&pai, "value", valor) && !promessa => {
                if let Some(padrao) = pai.child_by_field_name("name") {
                    let onde = onde(self, k - 1);
                    self.ligar_padrao(onde, padrao, i);
                }
            }
            "member_expression" if e(&pai, "object", valor) => {
                let Some(propriedade) = pai.child_by_field_name("property") else { return self.curingas.push(i) };
                let propriedade = self.de_texto(propriedade).to_string();
                let avo = acima.get(k.wrapping_sub(2)).copied();
                match avo {
                    // `import("x").then(…)`: o parâmetro recebe o módulo.
                    Some(chamada) if propriedade == "then" && chamada.kind() == "call_expression" && e(&chamada, "function", pai) => {
                        match funcao_de_retorno(chamada) {
                            Some(retorno) => {
                                self.retornos.insert(retorno.id(), i);
                            }
                            None => self.curingas.push(i),
                        }
                    }
                    _ if promessa && matches!(propriedade.as_str(), "catch" | "finally") => self.curingas.push(i),
                    // `const f = require("x").f`.
                    Some(declarador) if declarador.kind() == "variable_declarator" && e(&declarador, "value", pai) => {
                        match declarador.child_by_field_name("name").filter(|n| n.kind() == "identifier") {
                            Some(nome) => {
                                let onde = onde(self, k - 2);
                                self.religar(onde, nome, nomeado(i, propriedade));
                            }
                            None => self.diretos.push((i, Some(propriedade))),
                        }
                    }
                    _ => self.diretos.push((i, Some(propriedade))),
                }
            }
            // Só o efeito, ou o módulo chamado.
            "expression_statement" => self.diretos.push((i, None)),
            "call_expression" | "new_expression" if e(&pai, "function", valor) || e(&pai, "constructor", valor) => self.diretos.push((i, None)),
            // Passado adiante, devolvido, atribuído: não se sabe o que dele se usa.
            _ => self.curingas.push(i),
        }
    }

    /// `export { a } from "x"` usa os nomes que repassa; `export * from`, não se sabe quais.
    fn reexport(&mut self, no: Node, escopo: usize) {
        let Some(origem) = no.child_by_field_name("source") else { return };
        let Some(i) = self.achar(origem, Tipo::Estatico, escopo) else { return };
        self.chamadas.insert(no.id(), i);
        let mut cursor = no.walk();
        let clausula = no.named_children(&mut cursor).find(|f| f.kind() == "export_clause");
        let Some(clausula) = clausula.filter(|_| !no.has_error()) else { return self.curingas.push(i) };
        let mut cursor = clausula.walk();
        for especificador in clausula.named_children(&mut cursor).filter(|e| e.kind() == "export_specifier") {
            if let Some(nome) = especificador.child_by_field_name("name") {
                let nome = self.de_texto(nome).trim_matches(['"', '\'']).to_string();
                self.diretos.push((i, Some(nome)));
            }
        }
    }

    /// Dá ao padrão de um `const` o que o import traz: `x` é o módulo, `{ a }` é o nome `a`.
    fn ligar_padrao(&mut self, escopo: usize, padrao: Node, import: usize) {
        match padrao.kind() {
            "identifier" => self.religar(escopo, padrao, Ligado::Modulo(import)),
            "object_pattern" => {
                let mut cursor = padrao.walk();
                let partes: Vec<Node> = padrao.named_children(&mut cursor).collect();
                for parte in partes {
                    match parte.kind() {
                        "shorthand_property_identifier_pattern" => {
                            let nome = self.de_texto(parte).to_string();
                            self.religar(escopo, parte, nomeado(import, nome));
                        }
                        "object_assignment_pattern" => {
                            if let Some(nome) = parte.child_by_field_name("left") {
                                let exportado = self.de_texto(nome).to_string();
                                self.religar(escopo, nome, nomeado(import, exportado));
                            }
                        }
                        "pair_pattern" => {
                            let (Some(chave), Some(valor)) = (parte.child_by_field_name("key"), parte.child_by_field_name("value")) else { continue };
                            let exportado = self.de_texto(chave).trim_matches(['"', '\'']).to_string();
                            if valor.kind() == "identifier" {
                                self.religar(escopo, valor, nomeado(import, exportado));
                            } else {
                                self.curingas.push(import);
                            }
                        }
                        "rest_pattern" => self.curingas.push(import),
                        _ => {}
                    }
                }
            }
            _ => self.curingas.push(import),
        }
    }

    /// Troca o que já se declarou: o declarador passou antes como um nome local.
    fn religar(&mut self, escopo: usize, nome: Node, ligado: Ligado) {
        self.declarar(escopo, nome, Ligado::Local);
        if let Some(&i) = self.escopos[escopo].nomes.get(self.de_texto(nome)) {
            self.declaracoes[i].ligado = ligado;
        }
    }

    /// O `require` que vale no escopo, quando o arquivo declara um.
    fn require_do(&self, escopo: usize) -> Option<Require> {
        std::iter::successors(Some(escopo), |&e| self.escopos[e].pai).find_map(|e| self.escopos[e].require)
    }

    /// Um `require` que o arquivo declara (parâmetro, função, variável, import) não é o do Node: o que se ligou a ele é
    /// local. O de `createRequire` é, e resolve daqui quando é criado para o próprio arquivo.
    fn classificar_requires(&mut self) {
        let mut locais = HashSet::new();
        for i in 0..self.imports.len() {
            if !self.imports[i].do_require {
                continue;
            }
            let require = self.require_do(self.imports[i].escopo);
            let achado = &mut self.imports[i];
            match require {
                Some(Require::Local) => {
                    achado.vale = false;
                    locais.insert(i);
                }
                Some(Require::DeOutroLugar) if achado.tipo == Tipo::Require => achado.tipo = Tipo::RequireDeFora,
                _ => {}
            }
        }
        for declaracao in &mut self.declaracoes {
            if imports_de(&declaracao.ligado).iter().any(|i| locais.contains(i)) {
                declaracao.ligado = Ligado::Local;
            }
        }
    }
}

/// Se a chamada pode ser um `path.join`/`resolve`: `x.join(…)`, ou um nome, que pode ser o deles com outro.
fn pode_juntar(texto: &str, chamada: Node) -> bool {
    chamada.child_by_field_name("function").is_some_and(|funcao| match funcao.kind() {
        "identifier" => true,
        "member_expression" => funcao.child_by_field_name("property").is_some_and(|p| matches!(&texto[p.byte_range()], "join" | "resolve")),
        _ => false,
    })
}

/// Um caminho montado sem os "." e as barras que sobram da montagem.
fn limpo(caminho: &str) -> String {
    let pedacos: Vec<&str> = caminho.split('/').filter(|p| !matches!(*p, "" | ".")).collect();
    if pedacos.is_empty() { ".".to_string() } else { pedacos.join("/") }
}

/// Sobe o que não muda o valor de `no`, até o nó que diz o que se faz com ele: o valor que se vê ali, quantos de `acima`
/// sobram e se houve um `await`.
fn sem_cascas_acima<'t>(no: Node<'t>, acima: &[Node<'t>]) -> (Node<'t>, usize, bool) {
    let (mut valor, mut k, mut esperado) = (no, acima.len(), false);
    while k > 0 && (casca(acima[k - 1].kind()) || acima[k - 1].kind() == "await_expression") {
        k -= 1;
        valor = acima[k];
        esperado |= valor.kind() == "await_expression";
    }
    (valor, k, esperado)
}

/// Os argumentos de uma chamada ou de um `new`, sem os comentários.
fn argumentos_de(chamada: Node) -> Vec<Node> {
    let Some(argumentos) = chamada.child_by_field_name("arguments").filter(|a| a.kind() == "arguments") else { return Vec::new() };
    let mut cursor = argumentos.walk();
    argumentos.named_children(&mut cursor).filter(|a| !a.is_extra()).collect()
}

/// Um nome trazido por `require` ou `import()`: `default` é a exportação padrão.
fn nomeado(import: usize, exportado: String) -> Ligado {
    if exportado == "default" {
        Ligado::Padrao(import)
    } else {
        Ligado::Nomeado(import, exportado)
    }
}

/// Os imports por onde um valor passa.
fn imports_de(ligado: &Ligado) -> Vec<usize> {
    match ligado {
        Ligado::Local => Vec::new(),
        Ligado::Nomeado(i, _) | Ligado::Padrao(i) | Ligado::Espaco(i) | Ligado::Modulo(i) => vec![*i],
        Ligado::Derivado(is) => is.clone(),
    }
}

/// A função passada a um `.then(…)`.
fn funcao_de_retorno(chamada: Node) -> Option<Node> {
    let argumentos = chamada.child_by_field_name("arguments")?;
    let mut cursor = argumentos.walk();
    let retorno = argumentos.named_children(&mut cursor).find(|a| !a.is_extra())?;
    matches!(retorno.kind(), "arrow_function" | "function_expression").then_some(retorno)
}

fn primeiro_parametro(funcao: Node) -> Option<Node> {
    if let Some(parametro) = funcao.child_by_field_name("parameter") {
        return Some(parametro);
    }
    let parametros = funcao.child_by_field_name("parameters")?;
    let mut cursor = parametros.walk();
    let primeiro = parametros.named_children(&mut cursor).find(|p| !p.is_extra())?;
    Some(primeiro.child_by_field_name("pattern").unwrap_or(primeiro))
}

/// Uma chamada vista, antes de se saber se o nome dela foi reatribuído mais adiante.
struct ChamadaVista {
    destino: Destino,
    /// O nome local pelo qual ela passa.
    declaracao: Option<usize>,
    argumentos: usize,
    linha: u32,
    coluna: u32,
}

/// A segunda passada: o que se faz com cada nome e para onde vai cada chamada longa.
struct Usos<'a> {
    texto: &'a str,
    linhas: &'a Linhas<'a>,
    d: Declaracoes<'a>,
    /// O índice final de cada import achado; `None` para o que não vale.
    indices: Vec<Option<usize>>,
    /// Em `exportados`, os imports ainda são os achados.
    fonte: Fonte,
    chamadas: Vec<ChamadaVista>,
}

struct Travessia {
    escopos: Vec<usize>,
    /// A declaração de topo em que se está não foi entendida por inteiro.
    suspeito: bool,
    /// Num fechamento de JSX, que repete o nome da abertura e não é outro uso.
    fechando: bool,
}

impl<'a> Usos<'a> {
    fn colher(mut self, raiz: Node) -> Fonte {
        let travessia = Travessia { escopos: vec![0], suspeito: false, fechando: false };
        percorrer(
            raiz,
            &mut (&mut self, travessia),
            |(usos, t), no, acima| {
                // Com a própria raiz em erro, nenhuma declaração de topo é de confiança.
                if acima.len() == 1 {
                    t.suspeito = no.has_error() || acima[0].is_error();
                }
                if let Some(&escopo) = usos.d.abre.get(&no.id()) {
                    t.escopos.push(escopo);
                }
                t.fechando |= no.kind() == "jsx_closing_element";
                if no.is_named() && !t.fechando {
                    usos.entrar(no, acima, t.escopos[t.escopos.len() - 1], t.suspeito);
                }
            },
            |(usos, t), no| {
                t.fechando &= no.kind() != "jsx_closing_element";
                if usos.d.abre.contains_key(&no.id()) {
                    t.escopos.pop();
                }
            },
        );
        self.terminar()
    }

    fn de_texto(&self, no: Node) -> &'a str {
        &self.texto[no.byte_range()]
    }

    /// A declaração de import que o nome alcança: `x` de `import * as x`, `a` de `import { a }`.
    fn de_import(&self, escopo: usize, nome: &str) -> Option<usize> {
        self.d.procurar(escopo, nome).filter(|&i| !matches!(self.d.declaracoes[i].ligado, Ligado::Local | Ligado::Derivado(_)))
    }

    /// A declaração do módulo inteiro (`import * as x`, `const x = require()`) que o nome alcança.
    fn de_modulo(&self, escopo: usize, nome: &str) -> Option<usize> {
        self.de_import(escopo, nome).filter(|&i| matches!(self.d.declaracoes[i].ligado, Ligado::Espaco(_) | Ligado::Modulo(_)))
    }

    fn entrar(&mut self, no: Node, acima: &[Node], escopo: usize, suspeito: bool) {
        match no.kind() {
            "identifier" | "type_identifier" | "shorthand_property_identifier" => self.referencia(no, acima, escopo, suspeito),
            // `x.nome`: o `x` fica respondido aqui.
            "member_expression" | "nested_identifier" => {
                self.membro(no.child_by_field_name("object"), no.child_by_field_name("property"), (no, acima), escopo, suspeito);
            }
            "nested_type_identifier" => {
                let nome = no.child_by_field_name("name");
                if let Some(nome) = nome {
                    self.d.nomeiam.insert(nome.id());
                }
                self.membro(no.child_by_field_name("module").filter(|m| m.kind() == "identifier"), nome, (no, acima), escopo, suspeito);
            }
            "subscript_expression" => {
                let indice = no.child_by_field_name("index").filter(|i| i.kind() == "string");
                self.membro(no.child_by_field_name("object"), indice, (no, acima), escopo, suspeito);
            }
            // As etiquetas de HTML não são nomes.
            "jsx_opening_element" | "jsx_self_closing_element" => {
                if let Some(nome) = no.child_by_field_name("name").filter(|n| n.kind() == "identifier") {
                    if self.de_texto(nome).starts_with(|c: char| c.is_ascii_lowercase()) {
                        self.d.nomeiam.insert(nome.id());
                    }
                }
            }
            "export_specifier" => {
                if let Some(apelido) = no.child_by_field_name("alias") {
                    self.d.nomeiam.insert(apelido.id());
                }
                let repasse = acima.len() >= 2 && acima[acima.len() - 2].child_by_field_name("source").is_some();
                if let Some(nome) = no.child_by_field_name("name").filter(|_| repasse) {
                    self.d.nomeiam.insert(nome.id());
                }
            }
            "variable_declarator" => self.derivar(no, escopo),
            "assignment_expression" | "augmented_assignment_expression" | "update_expression" => {
                let alvo = no.child_by_field_name("left").or_else(|| no.child_by_field_name("argument"));
                if let Some(alvo) = alvo.filter(|a| a.kind() == "identifier") {
                    if let Some(i) = self.d.procurar(escopo, self.de_texto(alvo)) {
                        self.d.declaracoes[i].reatribuido = true;
                    }
                }
            }
            "call_expression" | "new_expression" => self.chamada(no, escopo, suspeito),
            // O de um `namespace` ou de um `declare module` não é do arquivo.
            "export_statement" if acima.len() == 1 => self.exportar(no, escopo),
            _ => {}
        }
    }

    /// O que um `export` oferece, e o que disso só repassa: `export … from` e o `export { a }` do que se importou.
    fn exportar(&mut self, no: Node, escopo: usize) {
        let texto = |no: Node| self.de_texto(no).trim_matches(['"', '\'']).to_string();
        // O que o nome local traz de outro arquivo.
        let importado = |nome: &str| match &self.d.ver(escopo, nome)?.ligado {
            Ligado::Nomeado(i, nome) => Some((*i, vec![nome.clone()])),
            Ligado::Padrao(i) => Some((*i, vec!["default".to_string()])),
            Ligado::Espaco(i) | Ligado::Modulo(i) => Some((*i, Vec::new())),
            Ligado::Local | Ligado::Derivado(_) => None,
        };
        let com_origem = no.child_by_field_name("source").is_some();
        let origem = self.d.chamadas.get(&no.id()).copied();
        let mut exportados = Vec::new();
        let mut cursor = no.walk();
        let filhos: Vec<Node> = no.children(&mut cursor).collect();
        if let Some(clausula) = filhos.iter().find(|f| f.kind() == "export_clause") {
            let mut cursor = clausula.walk();
            for especificador in clausula.named_children(&mut cursor).filter(|e| e.kind() == "export_specifier") {
                let Some(nome) = especificador.child_by_field_name("name") else { continue };
                let fora = especificador.child_by_field_name("alias").unwrap_or(nome);
                let nome = texto(nome);
                let de = if com_origem { origem.map(|i| (i, vec![nome])) } else { importado(&nome) };
                exportados.push(Exportado { nome: Some(texto(fora)), de });
            }
        } else if com_origem {
            let apelido = filhos.iter().find(|f| f.kind() == "namespace_export").and_then(|f| f.named_child(0));
            exportados.push(Exportado { nome: apelido.map(texto), de: origem.map(|i| (i, Vec::new())) });
        } else if filhos.iter().any(|f| f.kind() == "default") {
            let valor = no.child_by_field_name("value").filter(|v| v.kind() == "identifier");
            exportados.push(Exportado { nome: Some("default".into()), de: valor.and_then(|v| importado(self.de_texto(v))) });
        } else if let Some(declaracao) = no.child_by_field_name("declaration") {
            exportados.extend(nomes_declarados(declaracao).into_iter().map(|nome| Exportado { nome: Some(texto(nome)), de: None }));
        }
        self.fonte.exportados.extend(exportados);
    }

    /// O que se escreve a partir do valor `no`, para dentro dele: `["carregar"]` no `m1` de `m1.carregar()`, e um por nome
    /// num `const { carregar, f } = m1`.
    fn para_dentro(&self, no: Node, acima: &[Node]) -> Vec<Vec<String>> {
        let (mut no, mut acima, mut dentro) = (no, acima, Vec::new());
        while dentro.len() < PARA_DENTRO {
            let (valor, k, _) = sem_cascas_acima(no, acima);
            let Some(&pai) = k.checked_sub(1).and_then(|k| acima.get(k)) else { break };
            if pai.kind() == "variable_declarator" && pai.child_by_field_name("value") == Some(valor) {
                let abertos = pai.child_by_field_name("name").and_then(|padrao| self.abertos(padrao, PARA_DENTRO));
                return abertos.map_or(vec![dentro.clone()], |abertos| {
                    abertos.into_iter().map(|aberto| dentro.iter().cloned().chain(aberto).collect()).collect()
                });
            }
            let (de, campo) = match pai.kind() {
                "member_expression" | "nested_identifier" => ("object", "property"),
                "nested_type_identifier" => ("module", "name"),
                "subscript_expression" => ("object", "index"),
                _ => break,
            };
            let nome = pai.child_by_field_name(campo).filter(|n| campo != "index" || n.kind() == "string");
            let Some(nome) = nome.filter(|_| pai.child_by_field_name(de) == Some(valor)) else { break };
            dentro.push(self.de_texto(nome).trim_matches(['"', '\'']).to_string());
            (no, acima) = (pai, &acima[..k - 1]);
        }
        vec![dentro]
    }

    /// Os caminhos que um `{ a, b: c, d: { e } }` abre, se todas as partes dizem o nome.
    fn abertos(&self, padrao: Node, niveis: usize) -> Option<Vec<Vec<String>>> {
        if padrao.kind() != "object_pattern" || niveis == 0 {
            return None;
        }
        let mut cursor = padrao.walk();
        let mut abertos = Vec::new();
        for parte in padrao.named_children(&mut cursor).filter(|p| !p.is_extra()) {
            let nome = match parte.kind() {
                "shorthand_property_identifier_pattern" => parte,
                "object_assignment_pattern" => parte.child_by_field_name("left")?,
                "pair_pattern" => parte.child_by_field_name("key").filter(|k| k.kind() != "computed_property_name")?,
                _ => return None,
            };
            let nome = self.de_texto(nome).trim_matches(['"', '\'']).to_string();
            let mais = parte.child_by_field_name("value").and_then(|valor| self.abertos(valor, niveis - 1)).unwrap_or_else(|| vec![Vec::new()]);
            abertos.extend(mais.into_iter().map(|mais| std::iter::once(nome.clone()).chain(mais).collect()));
        }
        Some(abertos)
    }

    fn referencia(&mut self, no: Node, acima: &[Node], escopo: usize, suspeito: bool) {
        if self.d.nomeiam.contains(&no.id()) {
            return;
        }
        let Some(i) = self.de_import(escopo, self.de_texto(no)) else { return };
        // Chamado, construído ou estendido (`class A extends x`): do módulo inteiro, é o que ele exporta que se usa.
        let usa_o_export = acima.last().is_some_and(|p| {
            let campos: &[&str] = match p.kind() {
                "call_expression" | "new_expression" => &["function", "constructor"],
                "extends_clause" => &["value"],
                _ => &[],
            };
            campos.iter().any(|campo| p.child_by_field_name(campo) == Some(no))
        });
        let inteiro = matches!(self.d.declaracoes[i].ligado, Ligado::Espaco(_) | Ligado::Modulo(_));
        if !inteiro {
            let dentro = if suspeito { vec![Vec::new()] } else { self.para_dentro(no, acima) };
            self.d.declaracoes[i].dentro.extend(dentro);
        }
        let declaracao = &mut self.d.declaracoes[i];
        if suspeito || (inteiro && !usa_o_export) {
            declaracao.solto = true;
        } else {
            declaracao.vezes += 1;
        }
    }

    /// `objeto.propriedade`, que é o nó `aqui` (com os de cima dele).
    fn membro(&mut self, objeto: Option<Node>, propriedade: Option<Node>, aqui: (Node, &[Node]), escopo: usize, suspeito: bool) {
        let (Some(objeto), Some(propriedade)) = (objeto.filter(|o| o.kind() == "identifier"), propriedade) else { return };
        let Some(i) = self.de_modulo(escopo, self.de_texto(objeto)) else { return };
        self.d.nomeiam.insert(objeto.id());
        let nome = self.de_texto(propriedade).trim_matches(['"', '\'']).to_string();
        let dentro = self.para_dentro(aqui.0, aqui.1).into_iter().map(|d| std::iter::once(nome.clone()).chain(d).collect());
        let dentro: Vec<Vec<String>> = dentro.collect();
        let declaracao = &mut self.d.declaracoes[i];
        if suspeito {
            declaracao.solto = true;
        } else {
            *declaracao.nomes.entry(nome).or_default() += 1;
            declaracao.dentro.extend(dentro);
        }
    }

    /// Os imports por onde passa um valor que se copia: um nome, `x.nome`, ou a escolha entre eles.
    fn origens(&self, valor: Node, escopo: usize) -> Vec<usize> {
        let mut origens = Vec::new();
        let mut falta = vec![valor];
        while let Some(no) = falta.pop() {
            let no = sem_casca(no, true);
            match no.kind() {
                "identifier" => {
                    if let Some(i) = self.d.procurar(escopo, self.de_texto(no)) {
                        origens.extend(imports_de(&self.d.declaracoes[i].ligado));
                    }
                }
                "member_expression" => {
                    let objeto = no.child_by_field_name("object").filter(|o| o.kind() == "identifier");
                    if let Some(i) = objeto.and_then(|o| self.de_modulo(escopo, self.de_texto(o))) {
                        origens.extend(imports_de(&self.d.declaracoes[i].ligado));
                    }
                }
                "ternary_expression" => falta.extend([no.child_by_field_name("consequence"), no.child_by_field_name("alternative")].into_iter().flatten()),
                "binary_expression" => {
                    let operador = no.child_by_field_name("operator").map(|o| self.de_texto(o));
                    if matches!(operador, Some("||" | "&&" | "??")) {
                        falta.extend([no.child_by_field_name("left"), no.child_by_field_name("right")].into_iter().flatten());
                    }
                }
                _ => {}
            }
        }
        origens.sort_unstable();
        origens.dedup();
        origens
    }

    /// `const g = f` e `const { a } = x`: o nome novo passa a vir de onde o valor vem.
    fn derivar(&mut self, declarador: Node, escopo: usize) {
        let (Some(padrao), Some(valor)) = (declarador.child_by_field_name("name"), declarador.child_by_field_name("value")) else { return };
        match padrao.kind() {
            "identifier" => {
                let origens = self.origens(valor, escopo);
                if let Some(i) = self.d.procurar(escopo, self.de_texto(padrao)).filter(|_| !origens.is_empty()) {
                    if matches!(self.d.declaracoes[i].ligado, Ligado::Local) {
                        self.d.declaracoes[i].ligado = Ligado::Derivado(origens);
                    }
                }
            }
            "object_pattern" => {
                let valor = sem_casca(valor, true);
                let Some(i) = Some(valor).filter(|v| v.kind() == "identifier").and_then(|v| self.de_modulo(escopo, self.de_texto(v))) else { return };
                let abertos = self.abertos(padrao, PARA_DENTRO).unwrap_or_default();
                self.d.declaracoes[i].dentro.extend(abertos);
                let origens = imports_de(&self.d.declaracoes[i].ligado);
                self.d.nomeiam.insert(valor.id());
                let mut cursor = padrao.walk();
                for parte in padrao.named_children(&mut cursor) {
                    let (nome, local) = match parte.kind() {
                        "shorthand_property_identifier_pattern" => (Some(parte), Some(parte)),
                        "object_assignment_pattern" => (parte.child_by_field_name("left"), parte.child_by_field_name("left")),
                        "pair_pattern" => (parte.child_by_field_name("key"), parte.child_by_field_name("value")),
                        _ => (None, None),
                    };
                    let Some(nome) = nome else {
                        self.d.declaracoes[i].solto = true;
                        continue;
                    };
                    let nome = self.de_texto(nome).trim_matches(['"', '\'']).to_string();
                    *self.d.declaracoes[i].nomes.entry(nome).or_default() += 1;
                    if let Some(j) = local.filter(|l| l.kind() != "object_pattern").and_then(|l| self.d.procurar(escopo, self.de_texto(l))) {
                        if matches!(self.d.declaracoes[j].ligado, Ligado::Local) {
                            self.d.declaracoes[j].ligado = Ligado::Derivado(origens.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Uma chamada ou um `new` com muitos argumentos.
    fn chamada(&mut self, no: Node, escopo: usize, suspeito: bool) {
        // Um template etiquetado não tem lista de argumentos.
        let Some(argumentos) = no.child_by_field_name("arguments").filter(|a| a.kind() == "arguments") else { return };
        let mut cursor = argumentos.walk();
        let quantos = argumentos.named_children(&mut cursor).filter(|a| !a.is_extra()).count();
        if quantos < MUITOS_ARGUMENTOS {
            return;
        }
        let Some(chamado) = no.child_by_field_name("function").or_else(|| no.child_by_field_name("constructor")) else { return };
        let Some((mut destino, declaracao)) = self.destino(chamado, escopo) else { return };
        if suspeito {
            destino = incerto(destino);
        }
        let (linha, coluna) = self.linhas.posicao(no.start_byte());
        self.chamadas.push(ChamadaVista { destino, declaracao, argumentos: quantos, linha, coluna });
    }

    /// Para onde vai a chamada, e o nome local por que passa; `None` quando ela não é candidata: nada do que se chama vem
    /// de um import. Método sobre um valor não é candidato.
    fn destino(&self, chamado: Node, escopo: usize) -> Option<(Destino, Option<usize>)> {
        let chamado = sem_casca(chamado, true);
        match chamado.kind() {
            "identifier" => {
                let nome = self.de_texto(chamado);
                let i = self.d.procurar(escopo, nome)?;
                let destino = match &self.d.declaracoes[i].ligado {
                    Ligado::Nomeado(import, nome) => Destino::Certo { import: *import, nome: Some(nome.clone()) },
                    Ligado::Padrao(import) => Destino::Certo { import: *import, nome: Some("default".into()) },
                    Ligado::Modulo(import) => Destino::Certo { import: *import, nome: None },
                    Ligado::Espaco(import) => Destino::Incerto(vec![*import]),
                    Ligado::Derivado(imports) => Destino::Incerto(imports.clone()),
                    // Um nome local igual a um import: quem sabe o que ele recebeu?
                    Ligado::Local => {
                        let de_fora = self.d.declaracoes[*self.d.escopos[0].nomes.get(nome)?].ligado.clone();
                        Destino::Incerto(Some(imports_de(&de_fora)).filter(|i| !i.is_empty())?)
                    }
                };
                Some((destino, Some(i)))
            }
            "member_expression" => {
                let escrito = chamado.child_by_field_name("object")?;
                let objeto = sem_casca(escrito, true);
                let nome = self.de_texto(chamado.child_by_field_name("property")?).to_string();
                if let Some(&import) = self.d.chamadas.get(&objeto.id()) {
                    // Sem `await`, é um método da Promise do `import()`, que é um valor.
                    let promessa = self.d.imports[import].tipo == Tipo::Dinamico && sem_casca(escrito, false).kind() != "await_expression";
                    return (!promessa).then_some((Destino::Certo { import, nome: Some(nome) }, None));
                }
                let objeto = self.de_texto(Some(objeto).filter(|o| o.kind() == "identifier")?);
                if let Some(i) = self.de_modulo(escopo, objeto) {
                    let import = *imports_de(&self.d.declaracoes[i].ligado).first()?;
                    return Some((Destino::Certo { import, nome: Some(nome) }, Some(i)));
                }
                // Um nome local que encobre o de um módulo importado.
                let de_fora = *self.d.escopos[0].nomes.get(objeto)?;
                let encobre = matches!(self.d.declaracoes[de_fora].ligado, Ligado::Espaco(_) | Ligado::Modulo(_))
                    && self.d.procurar(escopo, objeto) != Some(de_fora);
                encobre.then(|| (Destino::Incerto(imports_de(&self.d.declaracoes[de_fora].ligado)), None))
            }
            "call_expression" => {
                if let Some(&import) = self.d.chamadas.get(&chamado.id()) {
                    return Some((Destino::Certo { import, nome: None }, None));
                }
                // `f(x)(…)`: chama o que um import devolveu.
                let mut dentro = chamado;
                while dentro.kind() == "call_expression" {
                    dentro = sem_casca(dentro.child_by_field_name("function")?, true);
                }
                let (destino, declaracao) = self.destino(dentro, escopo)?;
                Some((incerto(destino), declaracao))
            }
            "super" => {
                let imports = self.d.escopos[escopo].pai_de_classe.clone();
                (!imports.is_empty()).then_some((Destino::Incerto(imports), None))
            }
            "ternary_expression" | "binary_expression" => {
                let imports = self.origens(chamado, escopo);
                (!imports.is_empty()).then_some((Destino::Incerto(imports), None))
            }
            _ => None,
        }
    }

    /// Junta o que as declarações de import foram usadas e troca os índices pelos finais.
    fn terminar(mut self) -> Fonte {
        let Declaracoes { declaracoes, diretos, curingas, .. } = &self.d;
        let indices = &self.indices;
        let fonte = &mut self.fonte;
        // O que só repassa um import que não vale (o `require` de um parâmetro) é do arquivo.
        for exportado in &mut fonte.exportados {
            exportado.de = exportado.de.take().and_then(|(import, caminho)| Some((indices[import]?, caminho)));
        }
        let mut usar = |import: usize, nome: Option<String>, vezes: usize, mut dentro: Vec<Vec<String>>| {
            if let Some(import) = indices[import] {
                if dentro.iter().all(Vec::is_empty) {
                    dentro = Vec::new();
                }
                fonte.nomes.push(Uso { import, nome, vezes, dentro });
            }
        };
        for (import, nome) in diretos {
            usar(*import, nome.clone(), 1, Vec::new());
        }
        let mut soltos = curingas.clone();
        for declaracao in declaracoes {
            match &declaracao.ligado {
                // O import já é um uso, escreva-se o nome depois ou não.
                Ligado::Nomeado(import, nome) => usar(*import, Some(nome.clone()), declaracao.vezes.max(1), declaracao.dentro.iter().cloned().collect()),
                Ligado::Padrao(import) => usar(*import, Some("default".into()), declaracao.vezes.max(1), declaracao.dentro.iter().cloned().collect()),
                Ligado::Espaco(import) | Ligado::Modulo(import) => {
                    for (nome, vezes) in &declaracao.nomes {
                        let dele = declaracao.dentro.iter().filter(|d| d.first() == Some(nome));
                        usar(*import, Some(nome.clone()), *vezes, dele.map(|d| d[1..].to_vec()).collect());
                    }
                    if declaracao.vezes > 0 {
                        usar(*import, None, declaracao.vezes, Vec::new());
                    }
                    if declaracao.solto {
                        soltos.push(*import);
                    } else if declaracao.nomes.is_empty() && declaracao.vezes == 0 {
                        usar(*import, None, 1, Vec::new());
                    }
                }
                Ligado::Local | Ligado::Derivado(_) => {}
            }
        }
        fonte.curingas = soltos.iter().filter_map(|&i| indices[i]).collect();
        fonte.curingas.sort_unstable();
        for vista in self.chamadas {
            let reatribuido = vista.declaracao.is_some_and(|i| declaracoes[i].reatribuido);
            let destino = match if reatribuido { incerto(vista.destino) } else { vista.destino } {
                Destino::Certo { import, nome } => match indices[import] {
                    Some(import) => Destino::Certo { import, nome },
                    None => continue,
                },
                Destino::Incerto(imports) => {
                    let imports: Vec<usize> = imports.iter().filter_map(|&i| indices[i]).collect();
                    if imports.is_empty() {
                        continue;
                    }
                    Destino::Incerto(imports)
                }
            };
            fonte.chamadas.push(Chamada { destino, argumentos: vista.argumentos, linha: vista.linha, coluna: vista.coluna });
        }
        self.fonte
    }
}

/// Os nomes que uma declaração dá: um, ou os do padrão de um `const { a, b: c } = …`.
fn nomes_declarados(declaracao: Node) -> Vec<Node> {
    let (mut nomes, mut falta) = (Vec::new(), vec![declaracao]);
    while let Some(no) = falta.pop() {
        let mut cursor = no.walk();
        match no.kind() {
            "identifier" | "type_identifier" | "shorthand_property_identifier_pattern" => nomes.push(no),
            "lexical_declaration" | "variable_declaration" | "ambient_declaration" | "object_pattern" | "array_pattern" | "rest_pattern" => {
                falta.extend(no.named_children(&mut cursor));
            }
            "pair_pattern" => falta.extend(no.child_by_field_name("value")),
            "object_assignment_pattern" | "assignment_pattern" => falta.extend(no.child_by_field_name("left")),
            _ => falta.extend(no.child_by_field_name("name")),
        }
    }
    nomes
}

fn incerto(destino: Destino) -> Destino {
    match destino {
        Destino::Certo { import, .. } => Destino::Incerto(vec![import]),
        incerto => incerto,
    }
}
