//! O que há num arquivo de TypeScript ou JavaScript: o que se julga, onde cada nome aparece e o que ele traz dos outros.
use crate::ide::files;
use crate::ide::saude::grafo::lsp::Posicao;
use crate::ide::saude::grafo::percorrer;
use crate::ide::saude::leitura::{self, em_paralelo};
use crate::ide::saude::lingua::Lingua;
use crate::ide::saude::{de_terceiros, e_de_teste, extensao, gerado};
use crate::ide::search::{reason_text, SkipReason};
use std::ops::Range;
use std::path::Path;
use tree_sitter::Node;

/// O que faz de uma chamada um teste.
const TESTES: [&str; 4] = ["test", "it", "specify", "bench"];
/// As coleções da linguagem: criar uma não faz mais nada.
const COLECOES: [&str; 4] = ["Map", "Set", "WeakMap", "WeakSet"];

/// O que está escrito no arquivo, fora de tudo: uma função, uma classe, um tipo ou uma constante; ou um teste.
pub(super) struct Ponto {
    pub nome: String,
    pub linha: u32,
    pub trecho: Range<usize>,
    /// Onde está o nome.
    pub nome_em: usize,
    pub papel: Papel,
    pub exportado: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Papel {
    Julgado,
    /// Tirá-lo pode mudar o que o programa faz, ou não se sabe quem o usa.
    Fica,
    Teste,
}

/// Um nome que aparece no texto.
pub(super) struct Citado {
    pub trecho: Range<usize>,
    pub como: Como,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Como {
    /// Um nome do código: o compilador diz de quem é.
    Nome,
    /// Num `export { … }`: passa adiante, sem usar.
    Exporta,
    /// Dentro de um texto: ninguém sabe se é um nome.
    Texto,
}

/// Um arquivo que este traz.
pub(super) struct Modulo {
    /// Onde está o caminho dele.
    pub em: usize,
    /// Onde ele é usado.
    pub onde: usize,
    pub caminho: String,
    pub traz: Traz,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Traz {
    /// Só os nomes que diz: cada um se vê onde é usado.
    Nomes,
    /// Nada: só o roda.
    Nada,
    /// `export * from`: passa adiante tudo o que ele exporta.
    Repassa,
    /// O módulo inteiro, como um valor: qualquer coisa dele pode ser usada.
    Tudo,
}

pub(super) struct Fonte {
    pub caminho: String,
    pub texto: String,
    pub de_teste: bool,
    /// Na ordem do texto; o de dentro vem depois do que está em volta.
    pub pontos: Vec<Ponto>,
    pub citados: Vec<Citado>,
    pub modulos: Vec<Modulo>,
    /// Os trechos que falam do que está escrito noutro lugar: os imports e os `declare`.
    pub de_fora: Vec<Range<usize>>,
    /// Traz um arquivo que só se sabe qual é rodando.
    pub traz_qualquer: bool,
    /// Só declara o que está escrito noutro arquivo (`.d.ts`).
    pub so_declara: bool,
    /// Onde cada linha começa.
    linhas: Vec<usize>,
}

/// Os arquivos de TypeScript e JavaScript do projeto.
pub(super) fn ler(dir: &Path, arquivos: &[String]) -> Result<Vec<Fonte>, String> {
    let codigo: Vec<(&String, Lingua)> =
        arquivos.iter().filter(|a| !de_terceiros(a)).filter_map(|a| Some((a, Lingua::de(a).filter(|l| l.e_ts())?))).collect();
    let base = files::base_projeto(dir);
    let ler_um = |(caminho, lingua): &(&String, Lingua)| match leitura::ler(dir, &base, caminho, lingua.teto()) {
        Ok(texto) => Ok(Fonte::de(caminho, *lingua, texto)),
        // O JavaScript enorme é um pacote já montado: não usa o que está escrito aqui.
        Err(SkipReason::TooLarge) if *lingua == Lingua::Tsx => Ok(None),
        // O uso pode estar justo no que não se leu.
        Err(motivo) => Err(format!("{caminho} não foi lido ({})", reason_text(motivo))),
    };
    let lidas: Result<Vec<Option<Fonte>>, String> = em_paralelo(&codigo, ler_um, |_| {})?.into_iter().collect();
    Ok(lidas?.into_iter().flatten().collect())
}

impl Fonte {
    fn de(caminho: &str, lingua: Lingua, texto: String) -> Option<Fonte> {
        let arvore = lingua.analisar(&texto)?;
        let fonte = Fonte {
            caminho: caminho.into(),
            de_teste: e_de_teste(caminho),
            pontos: Vec::new(),
            citados: Vec::new(),
            modulos: Vec::new(),
            de_fora: Vec::new(),
            traz_qualquer: false,
            so_declara: [".d.ts", ".d.mts", ".d.cts"].iter().any(|fim| caminho.ends_with(fim)),
            linhas: std::iter::once(0).chain(texto.match_indices('\n').map(|(i, _)| i + 1)).collect(),
            texto,
        };
        let raiz = arvore.root_node();
        let modulo = raiz.named_children(&mut raiz.walk()).any(|n| matches!(n.kind(), "import_statement" | "export_statement"));
        let mut leitor = Leitor { julga: !gerado(&fonte.texto) && !raiz.has_error(), modulo, inteiros: Vec::new(), fonte };
        if leitor.fonte.so_declara {
            leitor.fonte.de_fora.push(raiz.byte_range());
        }
        for no in raiz.named_children(&mut raiz.walk()).filter(|n| n.kind() == "import_statement") {
            leitor.importacao(no);
        }
        percorrer(raiz, |no| leitor.ver(no));
        if raiz.has_error() {
            // O que a gramática pulou também é uso.
            leitor.texto(raiz.byte_range());
        }
        Some(leitor.fonte)
    }

    pub(super) fn posicao(&self, byte: usize) -> Posicao {
        let linha = self.linhas.partition_point(|&inicio| inicio <= byte) - 1;
        Posicao { linha: linha as u32, coluna: (byte - self.linhas[linha]) as u32 }
    }

    pub(super) fn byte(&self, em: Posicao) -> Option<usize> {
        Some(self.linhas.get(em.linha as usize)? + em.coluna as usize)
    }

    /// O nome que o protocolo dá à linguagem do arquivo.
    pub(super) fn idioma(&self) -> &'static str {
        match extensao(&self.caminho).as_str() {
            "tsx" => "typescriptreact",
            "ts" | "mts" | "cts" => "typescript",
            "jsx" => "javascriptreact",
            _ => "javascript",
        }
    }
}

struct Leitor {
    fonte: Fonte,
    /// Um gerador escreveu o arquivo, ou a gramática não o entendeu: ele usa o resto, e não se julga.
    julga: bool,
    /// Tem `import` ou `export`. Sem eles, o que ele declara é de todos.
    modulo: bool,
    /// Os `import * as nome`, com o módulo de cada um.
    inteiros: Vec<(String, usize, String)>,
}

impl Leitor {
    /// Guarda o que o nó diz e responde se é para descer nele.
    fn ver(&mut self, no: Node) -> bool {
        match no.kind() {
            "comment" => self.anotacao(no),
            "import_statement" => {}
            "export_statement" => return self.exportacao(no),
            "ambient_declaration" => {
                self.fonte.de_fora.push(no.byte_range());
                return true;
            }
            "call_expression" => {
                self.chamada(no);
                return true;
            }
            "string_fragment" => self.texto(no.byte_range()),
            "identifier" | "type_identifier" | "property_identifier" | "shorthand_property_identifier" | "shorthand_property_identifier_pattern" => {
                self.nome(no);
            }
            _ => {
                self.declaracao(no);
                return true;
            }
        }
        false
    }

    fn escrito(&self, no: Node) -> &str {
        &self.fonte.texto[no.byte_range()]
    }

    fn citar(&mut self, no: Node, como: Como) {
        self.fonte.citados.push(Citado { trecho: no.byte_range(), como });
    }

    /// Cada palavra do trecho pode ser um nome.
    fn texto(&mut self, trecho: Range<usize>) {
        let mut inicio = trecho.start;
        for parte in self.fonte.texto[trecho].split_inclusive(|c: char| !de_nome(c)) {
            let palavra = parte.trim_end_matches(|c: char| !de_nome(c));
            if !palavra.is_empty() {
                self.fonte.citados.push(Citado { trecho: inicio..inicio + palavra.len(), como: Como::Texto });
            }
            inicio += parte.len();
        }
    }

    /// Em JavaScript, os tipos se escrevem nos comentários, entre chaves.
    fn anotacao(&mut self, no: Node) {
        let texto = self.escrito(no);
        if !texto.starts_with("/**") || !matches!(self.fonte.idioma(), "javascript" | "javascriptreact") {
            return;
        }
        let abre: Vec<usize> = texto.match_indices('{').map(|(i, _)| i).collect();
        let trechos = abre.into_iter().map(|i| i..texto[i..].find('}').map_or(texto.len(), |n| i + n));
        for trecho in trechos.collect::<Vec<_>>() {
            self.texto(no.start_byte() + trecho.start..no.start_byte() + trecho.end);
        }
    }

    fn nome(&mut self, no: Node) {
        self.citar(no, Como::Nome);
        let inteiro = self.inteiros.iter().find(|(nome, ..)| no.kind() == "identifier" && nome == self.escrito(no));
        // Em `modulo.nome`, o compilador diz de quem é o nome.
        if let Some((_, em, caminho)) = inteiro.filter(|_| !so_leva_a_um_nome(no)) {
            self.fonte.modulos.push(Modulo { em: *em, onde: no.start_byte(), caminho: caminho.clone(), traz: Traz::Tudo });
        }
    }

    fn trazer(&mut self, caminho: Node, onde: Node, traz: Traz) {
        let modulo = Modulo { em: caminho.start_byte() + 1, onde: onde.start_byte(), caminho: sem_aspas(self.escrito(caminho)).into(), traz };
        self.fonte.modulos.push(modulo);
    }

    fn importacao(&mut self, no: Node) {
        self.fonte.de_fora.push(no.byte_range());
        let clausula = filhos(no).into_iter().find(|n| matches!(n.kind(), "import_clause" | "import_require_clause"));
        let Some(caminho) = no.child_by_field_name("source").or_else(|| clausula?.child_by_field_name("source")) else { return };
        match clausula {
            None => self.trazer(caminho, no, Traz::Nada),
            Some(c) if c.kind() == "import_require_clause" => self.trazer(caminho, no, Traz::Tudo),
            Some(clausula) => {
                self.trazer(caminho, no, Traz::Nomes);
                for parte in filhos(clausula) {
                    match parte.kind() {
                        "namespace_import" => {
                            if let Some(nome) = parte.named_child(0) {
                                self.inteiros.push((self.escrito(nome).into(), caminho.start_byte() + 1, sem_aspas(self.escrito(caminho)).into()));
                            }
                        }
                        // Com outro nome, não se procura onde ele é usado: conta como uso.
                        "named_imports" => filhos(parte).into_iter().filter(|e| e.child_by_field_name("alias").is_some()).for_each(|e| self.especificador(e)),
                        _ => {}
                    }
                }
            }
        }
    }

    /// O nome de um `import { … }` ou de um `export { … }`. Com outro nome, não se segue: conta como uso.
    fn especificador(&mut self, no: Node) {
        let como = if no.kind() == "export_specifier" && no.child_by_field_name("alias").is_none() { Como::Exporta } else { Como::Nome };
        if let Some(nome) = no.child_by_field_name("name") {
            self.citar(nome, como);
        }
    }

    fn exportacao(&mut self, no: Node) -> bool {
        let filho = |tipo: &str| no.named_children(&mut no.walk()).find(|n| n.kind() == tipo);
        let nomes = filho("export_clause");
        if let Some(caminho) = no.child_by_field_name("source") {
            self.fonte.de_fora.push(no.byte_range());
            let traz = match nomes {
                Some(_) => Traz::Nomes,
                None if filho("namespace_export").is_some() => Traz::Tudo,
                None => Traz::Repassa,
            };
            self.trazer(caminho, no, traz);
        }
        for nome in nomes.map_or(Vec::new(), filhos) {
            self.especificador(nome);
        }
        nomes.is_none() && no.child_by_field_name("source").is_none()
    }

    fn chamada(&mut self, no: Node) {
        let Some(chamado) = no.child_by_field_name("function") else { return };
        let argumentos: Vec<Node> = no.child_by_field_name("arguments").map_or(Vec::new(), filhos).into_iter().filter(|n| n.kind() != "comment").collect();
        let funcao = self.escrito(chamado);
        if chamado.kind() == "import" || funcao == "require" {
            match argumentos.first().filter(|a| a.kind() == "string") {
                Some(caminho) => self.trazer(*caminho, no, Traz::Tudo),
                None => self.fonte.traz_qualquer = true,
            }
        } else if funcao == "require.context" || funcao.starts_with("import.meta.glob") {
            self.fonte.traz_qualquer = true;
        } else if self.fonte.de_teste && argumentos.iter().any(|a| e_funcao(a.kind())) && TESTES.contains(&raiz_do_chamado(chamado, &self.fonte.texto)) {
            self.fonte.pontos.push(Ponto {
                nome: String::new(),
                linha: no.start_position().row as u32 + 1,
                trecho: no.byte_range(),
                nome_em: no.start_byte(),
                papel: Papel::Teste,
                exportado: false,
            });
        }
    }

    fn declaracao(&mut self, no: Node) {
        let texto = &self.fonte.texto;
        let sem_efeito = match no.kind() {
            "function_declaration" | "generator_function_declaration" | "enum_declaration" | "type_alias_declaration" => true,
            // Fora de um módulo, a interface se soma à de mesmo nome da linguagem.
            "interface_declaration" => self.modulo,
            "class_declaration" | "abstract_class_declaration" => classe_sem_efeito(no, texto),
            "variable_declarator" if no_topo(no) => no.child_by_field_name("value").is_none_or(|valor| valor_sem_efeito(valor, texto)),
            _ => return,
        };
        let Some(nome) = no.child_by_field_name("name") else { return };
        let mut nomes = Vec::new();
        if nome.kind().ends_with("_pattern") {
            percorrer(nome, |n| {
                nomes.extend(matches!(n.kind(), "identifier" | "shorthand_property_identifier_pattern").then_some(n));
                true
            });
        }
        let desmontado = !nomes.is_empty();
        if !desmontado {
            nomes.push(nome);
        }
        let exportacao = std::iter::successors(no.parent(), |n| n.parent()).take(2).find(|n| n.kind() == "export_statement");
        let padrao = exportacao.is_some_and(|e| e.children(&mut e.walk()).any(|n| n.kind() == "default"));
        let num_outro = |tipo: &str| std::iter::successors(no.parent(), |n| n.parent()).any(|n| n.kind() == tipo);
        let de_fora = self.fonte.de_fora.iter().any(|t| t.contains(&no.start_byte()));
        let julgado = self.julga && sem_efeito && !desmontado && !padrao && !de_fora && !num_outro("internal_module") && !num_outro("module");
        for nome in nomes {
            let escrito = &self.fonte.texto[nome.byte_range()];
            // Quem começa por `_` diz que não é para usar.
            let papel = if julgado && !escrito.starts_with('_') { Papel::Julgado } else { Papel::Fica };
            let linha = no.start_position().row as u32 + 1;
            self.fonte.pontos.push(Ponto { nome: escrito.into(), linha, trecho: no.byte_range(), nome_em: nome.start_byte(), papel, exportado: exportacao.is_some() });
        }
    }
}

fn filhos<'a>(no: Node<'a>) -> Vec<Node<'a>> {
    no.named_children(&mut no.walk()).collect()
}

fn de_nome(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn sem_aspas(texto: &str) -> &str {
    texto.trim_matches(['"', '\'', '`'])
}

/// Se o módulo em `no` só serve para chegar a um nome dele: `modulo.nome`, num valor, num tipo ou numa marca de JSX.
fn so_leva_a_um_nome(no: Node) -> bool {
    let campo = no.parent().and_then(|acima| match acima.kind() {
        "member_expression" | "nested_identifier" => acima.child_by_field_name("object"),
        "nested_type_identifier" => acima.child_by_field_name("module"),
        _ => None,
    });
    campo.is_some_and(|campo| campo.id() == no.id())
}

/// O nome de quem se chama em `it(…)`, `it.only(…)`, `Deno.test(…)` e `it.each(…)(…)`.
fn raiz_do_chamado<'a>(no: Node, texto: &'a str) -> &'a str {
    let campo = |nome: &str| no.child_by_field_name(nome);
    match no.kind() {
        "call_expression" => campo("function").map_or("", |f| raiz_do_chamado(f, texto)),
        "member_expression" => match campo("property").map(|p| &texto[p.byte_range()]) {
            Some(nome) if TESTES.contains(&nome) => nome,
            _ => campo("object").map_or("", |o| raiz_do_chamado(o, texto)),
        },
        _ => &texto[no.byte_range()],
    }
}

fn no_topo(no: Node) -> bool {
    let fora = no.parent().and_then(|lista| lista.parent()).map(|acima| if acima.kind() == "export_statement" { acima.parent() } else { Some(acima) });
    fora.flatten().is_some_and(|n| n.kind() == "program")
}

fn e_funcao(tipo: &str) -> bool {
    matches!(tipo, "arrow_function" | "function_expression" | "generator_function")
}

/// Se calcular o valor não faz mais nada: tirar a constante não muda o que o programa faz.
fn valor_sem_efeito(no: Node, texto: &str) -> bool {
    let de_dentro = |no: Node| no.named_children(&mut no.walk()).all(|n| valor_sem_efeito(n, texto));
    match no.kind() {
        tipo if e_funcao(tipo) => true,
        "string" | "number" | "true" | "false" | "null" | "undefined" | "regex" | "identifier" | "property_identifier" | "shorthand_property_identifier"
        | "private_property_identifier" | "comment" | "string_fragment" | "escape_sequence" | "meta_property" | "method_definition" => true,
        "class" => classe_sem_efeito(no, texto),
        "object" | "array" | "pair" | "computed_property_name" | "spread_element" | "parenthesized_expression" | "template_string" | "template_substitution"
        | "binary_expression" | "ternary_expression" | "member_expression" | "subscript_expression" => de_dentro(no),
        "as_expression" | "satisfies_expression" | "non_null_expression" => no.named_child(0).is_some_and(|valor| valor_sem_efeito(valor, texto)),
        "unary_expression" => !texto[no.byte_range()].starts_with("delete") && de_dentro(no),
        "new_expression" => {
            let da_linguagem = no.child_by_field_name("constructor").is_some_and(|c| COLECOES.contains(&&texto[c.byte_range()]));
            da_linguagem && no.child_by_field_name("arguments").is_none_or(de_dentro)
        }
        _ => false,
    }
}

/// Se declarar a classe não faz mais nada: sem decorador, sem bloco estático e sem campo estático que calcule algo.
fn classe_sem_efeito(no: Node, texto: &str) -> bool {
    let com_decorador = |no: Node| no.children(&mut no.walk()).any(|n| n.kind() == "decorator");
    let decorado = |no: Node| {
        let exportado = no.parent().filter(|acima| acima.kind() == "export_statement");
        com_decorador(no) || exportado.is_some_and(com_decorador) || no.prev_named_sibling().is_some_and(|n| n.kind() == "decorator")
    };
    let herda_de_um_nome = |no: Node| {
        let de_quem: Vec<Node> = no.named_children(&mut no.walk()).filter(|n| n.kind() == "extends_clause").filter_map(|e| e.child_by_field_name("value")).collect();
        de_quem.iter().all(|n| matches!(n.kind(), "identifier" | "member_expression"))
    };
    let membro = |membro: Node| match membro.kind() {
        "class_static_block" => false,
        "public_field_definition" if texto[membro.byte_range()].split_whitespace().take(4).any(|p| p == "static") => {
            membro.child_by_field_name("value").is_none_or(|valor| valor_sem_efeito(valor, texto))
        }
        _ => !decorado(membro),
    };
    let heranca = no.named_children(&mut no.walk()).filter(|n| n.kind() == "class_heritage").all(herda_de_um_nome);
    !decorado(no) && heranca && no.child_by_field_name("body").is_some_and(|corpo| corpo.named_children(&mut corpo.walk()).all(membro))
}
