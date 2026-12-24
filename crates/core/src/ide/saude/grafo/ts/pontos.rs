//! O que há num arquivo de TypeScript ou JavaScript: o que se julga, onde cada nome aparece e o que ele traz dos outros.
use crate::ide::files;
use crate::ide::saude::grafo::lsp::Posicao;
use crate::ide::saude::grafo::percorrer;
use crate::ide::saude::leitura::{self, em_paralelo};
use crate::ide::saude::lingua::Lingua;
use crate::ide::saude::{de_terceiros, e_de_teste, extensao, gerado};
use crate::ide::search::{reason_text, SkipReason};
use std::collections::HashMap;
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
    /// Só diz a forma de algo: uma `interface` ou um `type`.
    pub so_tipo: bool,
    /// Só no que é de uma classe e se julga à parte dela.
    pub membro: Option<Membro>,
}

/// Um método ou um campo de uma classe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Membro {
    /// A posição da classe em `Fonte::pontos`.
    pub classe: usize,
    /// Guarda um dado. O que guarda uma função é um método.
    pub campo: bool,
    /// Só a própria classe o usa.
    pub privado: bool,
    /// Criar a classe já lhe dá valor.
    pub nasce_preenchido: bool,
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
    /// Só lhe dá valor: `isto.nome = valor`.
    pub preenche: bool,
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

/// `export * as nome from`: quem o recebe usa o módulo como um valor, e chega a tudo o que ele exporta.
const INTEIRO_ADIANTE: [Traz; 2] = [Traz::Tudo, Traz::Repassa];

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
    /// O que os tipos escritos aqui pedem de quem os cumpre.
    pub pedidos: Vec<String>,
    /// O nome de cada membro de cada classe, com o começo dela.
    pub das_classes: Vec<(usize, String)>,
    /// De quem herda cada classe, pela posição dela em `pontos`.
    pub maes: HashMap<usize, Option<String>>,
    /// Onde perguntar o tipo do que se exporta sem ser onde se escreve: `export default …`, `export { … }`, `module.exports = …`.
    pub exportados: Vec<usize>,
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
            pedidos: Vec::new(),
            das_classes: Vec::new(),
            maes: HashMap::new(),
            exportados: Vec::new(),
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
            "assignment_expression" => {
                let recebe = no.child_by_field_name("left").filter(|esquerda| {
                    let escrito = self.escrito(*esquerda);
                    escrito.starts_with("module.exports") || escrito.starts_with("exports.")
                });
                self.fonte.exportados.extend(recebe.and_then(|esquerda| esquerda.child_by_field_name("property")).map(|nome| nome.start_byte()));
                return true;
            }
            "string_fragment" => self.texto(no.byte_range()),
            "identifier" | "type_identifier" | "property_identifier" | "shorthand_property_identifier" | "shorthand_property_identifier_pattern"
            | "private_property_identifier" => {
                self.nome(no);
            }
            "property_signature" | "method_signature" | "abstract_method_signature" => {
                self.fonte.pedidos.extend(no.child_by_field_name("name").map(|nome| self.fonte.texto[nome.byte_range()].to_string()));
                return true;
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
        self.fonte.citados.push(Citado { trecho: no.byte_range(), como, preenche: so_da_valor(no) });
    }

    /// Cada palavra do trecho pode ser um nome.
    fn texto(&mut self, trecho: Range<usize>) {
        let mut inicio = trecho.start;
        for parte in self.fonte.texto[trecho].split_inclusive(|c: char| !de_nome(c)) {
            let palavra = parte.trim_end_matches(|c: char| !de_nome(c));
            if !palavra.is_empty() {
                self.fonte.citados.push(Citado { trecho: inicio..inicio + palavra.len(), como: Como::Texto, preenche: false });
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
        // Em `modulo.nome`, o compilador diz de quem é o nome.
        if no.kind() == "identifier" && !so_leva_a_um_nome(no) {
            self.usar_inteiro(no, &[Traz::Tudo]);
        }
    }

    /// Se `no` é o nome de um módulo inteiro (`import * as nome`), o que se faz com ele.
    fn usar_inteiro(&mut self, no: Node, traz: &[Traz]) {
        let Some((_, em, caminho)) = self.inteiros.iter().find(|(nome, ..)| nome == self.escrito(no)).cloned() else { return };
        self.fonte.modulos.extend(traz.iter().map(|&traz| Modulo { em, onde: no.start_byte(), caminho: caminho.clone(), traz }));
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
        let exporta = no.kind() == "export_specifier";
        let Some(nome) = no.child_by_field_name("name") else { return };
        self.citar(nome, if exporta && no.child_by_field_name("alias").is_none() { Como::Exporta } else { Como::Nome });
        if exporta {
            self.fonte.exportados.push(nome.start_byte());
            self.usar_inteiro(nome, &INTEIRO_ADIANTE);
        }
    }

    fn exportacao(&mut self, no: Node) -> bool {
        let filho = |tipo: &str| no.named_children(&mut no.walk()).find(|n| n.kind() == tipo);
        let nomes = filho("export_clause");
        if let Some(caminho) = no.child_by_field_name("source") {
            self.fonte.de_fora.push(no.byte_range());
            let traz: &[Traz] = match nomes {
                Some(_) => &[Traz::Nomes],
                None if filho("namespace_export").is_some() => &INTEIRO_ADIANTE,
                None => &[Traz::Repassa],
            };
            traz.iter().for_each(|&traz| self.trazer(caminho, no, traz));
        }
        self.fonte.exportados.extend(no.children(&mut no.walk()).find(|n| n.kind() == "default").map(|n| n.start_byte()));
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
                so_tipo: false,
                membro: None,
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
        let nomes = nomes_em(nome);
        let desmontado = nomes[0].id() != nome.id();
        let exportacao = std::iter::successors(no.parent(), |n| n.parent()).take(2).find(|n| n.kind() == "export_statement");
        let padrao = exportacao.is_some_and(|e| e.children(&mut e.walk()).any(|n| n.kind() == "default"));
        let num_modulo = std::iter::successors(no.parent(), |n| n.parent()).any(|n| matches!(n.kind(), "internal_module" | "module"));
        let de_fora = self.fonte.de_fora.iter().any(|t| t.contains(&no.start_byte()));
        let julgado = self.julga && sem_efeito && !desmontado && !padrao && !de_fora && !num_modulo;
        for nome in nomes {
            let escrito = &self.fonte.texto[nome.byte_range()];
            // Quem começa por `_` diz que não é para usar.
            let papel = if julgado && !escrito.starts_with('_') { Papel::Julgado } else { Papel::Fica };
            let linha = no.start_position().row as u32 + 1;
            self.fonte.pontos.push(Ponto {
                nome: escrito.into(),
                linha,
                trecho: no.byte_range(),
                nome_em: nome.start_byte(),
                papel,
                exportado: exportacao.is_some(),
                so_tipo: matches!(no.kind(), "interface_declaration" | "type_alias_declaration"),
                membro: None,
            });
        }
        if let Some(corpo) = no.child_by_field_name("body").filter(|corpo| corpo.kind() == "class_body") {
            self.membros(no, corpo, self.julga && !de_fora);
        }
    }

    /// O que há na classe, que acaba de entrar em `pontos`. O que não vira um ponto faz parte dela. A classe que fica também tem
    /// métodos que ninguém chama.
    fn membros(&mut self, classe: Node, corpo: Node, julga: bool) {
        let texto = &self.fonte.texto;
        let nome_de = |membro: Node| membro.child_by_field_name("name").map(|nome| &texto[nome.byte_range()]);
        let nomes: Vec<&str> = filhos(corpo).into_iter().filter_map(nome_de).collect();
        let indice = self.fonte.pontos.len() - 1;
        let heranca = filhos(classe).into_iter().filter(|n| n.kind() == "class_heritage").flat_map(filhos).find(|n| n.kind() != "implements_clause");
        // `extends Mae` em TypeScript tem um nó em volta; em JavaScript, não.
        let mae = heranca.map(|n| n.child_by_field_name("value").unwrap_or(n)).map(|n| texto[n.byte_range()].to_string());
        let mut novos = Vec::new();
        if julga {
            // Dois com o mesmo nome são um só: as formas de chamar um método, ou ler e escrever um valor.
            let unico = |membro: &Node| nome_de(*membro).is_some_and(|nome| nomes.iter().filter(|outro| **outro == nome).count() == 1);
            for no in filhos(corpo).into_iter().filter(unico) {
                if nome_de(no) == Some("constructor") {
                    let parametros = no.child_by_field_name("parameters").map_or(Vec::new(), filhos);
                    novos.extend(parametros.into_iter().filter_map(|p| do_construtor(p, indice, texto)));
                } else {
                    novos.extend(membro(no, indice, texto));
                }
            }
        }
        let das_classes: Vec<_> = nomes.iter().map(|nome| (classe.start_byte(), nome.to_string())).collect();
        self.fonte.pontos.extend(novos);
        self.fonte.das_classes.extend(das_classes);
        self.fonte.maes.insert(indice, mae);
    }
}

/// Os nomes que uma declaração cria: `nome`, ou os que há nele quando ele desmonta um valor (`const { a, b } = …`).
fn nomes_em(nome: Node) -> Vec<Node> {
    let mut nomes = Vec::new();
    if nome.kind().ends_with("_pattern") {
        percorrer(nome, |n| {
            nomes.extend(matches!(n.kind(), "identifier" | "shorthand_property_identifier_pattern").then_some(n));
            true
        });
    }
    if nomes.is_empty() {
        nomes.push(nome);
    }
    nomes
}

/// O método ou o campo de `no`, se dá para julgá-lo.
fn membro(no: Node, classe: usize, texto: &str) -> Option<Ponto> {
    let nome = no.child_by_field_name("name").filter(|n| matches!(n.kind(), "property_identifier" | "private_property_identifier"))?;
    // O decorador de um campo está nele; o de um método, antes dele.
    let antes = std::iter::successors(no.prev_named_sibling(), |n| n.prev_named_sibling()).find(|n| n.kind() != "comment");
    let decorado = antes.is_some_and(|n| n.kind() == "decorator");
    let de_outro = decorado || no.children(&mut no.walk()).any(|n| matches!(n.kind(), "abstract" | "declare" | "override_modifier" | "decorator"));
    let valor = no.child_by_field_name("value");
    let privado = nome.kind() == "private_property_identifier" || e_privado(no, texto);
    let campo = match no.kind() {
        "method_definition" => false,
        "public_field_definition" => !valor.is_some_and(|v| e_funcao(v.kind())),
        _ => return None,
    };
    // O dado que não é privado pode ser lido sem que ninguém diga o nome dele: `JSON.stringify(x)`, `{ ...x }`.
    let so_quem_cita = !campo || privado && guarda_so_valor(no, texto);
    let julga = so_quem_cita && !de_outro && valor.is_none_or(|v| valor_sem_efeito(v, texto));
    julga.then(|| do_membro(no, nome, texto, Membro { classe, campo, privado, nasce_preenchido: valor.is_some() }))
}

/// O campo que um parâmetro do construtor declara: `constructor(private nome: string)`.
fn do_construtor(no: Node, classe: usize, texto: &str) -> Option<Ponto> {
    let nome = no.child_by_field_name("pattern").filter(|n| n.kind() == "identifier" && e_privado(no, texto) && guarda_so_valor(no, texto))?;
    Some(do_membro(no, nome, texto, Membro { classe, campo: true, privado: true, nasce_preenchido: true }))
}

fn do_membro(no: Node, nome: Node, texto: &str, membro: Membro) -> Ponto {
    Ponto {
        nome: texto[nome.byte_range()].into(),
        linha: no.start_position().row as u32 + 1,
        trecho: no.byte_range(),
        nome_em: nome.start_byte(),
        papel: Papel::Julgado,
        exportado: false,
        so_tipo: false,
        membro: Some(membro),
    }
}

fn e_privado(no: Node, texto: &str) -> bool {
    no.children(&mut no.walk()).any(|n| n.kind() == "accessibility_modifier" && &texto[n.byte_range()] == "private")
}

/// Se o campo guarda só um valor: deixar de guardá-lo não solta nada nem avisa ninguém.
fn guarda_so_valor(no: Node, texto: &str) -> bool {
    fn tipo(no: Node, texto: &str) -> bool {
        match no.kind() {
            "predefined_type" => matches!(&texto[no.byte_range()], "string" | "number" | "boolean" | "bigint"),
            "literal_type" => true,
            "union_type" | "array_type" | "parenthesized_type" | "readonly_type" => filhos(no).into_iter().all(|n| tipo(n, texto)),
            _ => false,
        }
    }
    match (no.child_by_field_name("type"), no.child_by_field_name("value")) {
        (Some(anotacao), _) => filhos(anotacao).into_iter().all(|n| tipo(n, texto)),
        (None, Some(valor)) => matches!(valor.kind(), "string" | "number" | "true" | "false" | "template_string"),
        _ => false,
    }
}

/// Se `no` é o nome em `isto.nome = valor`, que não o lê.
fn so_da_valor(no: Node) -> bool {
    let Some(acesso) = no.parent().filter(|a| a.kind() == "member_expression" && a.child_by_field_name("property").is_some_and(|p| p.id() == no.id())) else { return false };
    let atribuicao = acesso.parent().filter(|a| a.kind() == "assignment_expression");
    atribuicao.and_then(|a| a.child_by_field_name("left")).is_some_and(|esquerda| esquerda.id() == acesso.id())
}

fn filhos<'a>(no: Node<'a>) -> Vec<Node<'a>> {
    no.named_children(&mut no.walk()).collect()
}

pub(super) fn de_nome(c: char) -> bool {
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
