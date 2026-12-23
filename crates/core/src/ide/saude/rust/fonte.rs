//! O que o leitor tira de um arquivo Rust: os caminhos que ele cita (no código, não só nos `use`), os `mod`, os `use`, o
//! que se declara com nome e em que bloco cada um está, que é o que decide o que um nome quer dizer ali.
//!
//! Quem lê o texto é o tree-sitter: `sintaxe` percorre a árvore dele e `fichas` lê o que ele deixa em fichas soltas, como
//! o que as macros recebem. Os dois anotam aqui, no `Coletor`. Numa árvore sem erro, `escritos` passa de novo e anota o
//! que só a conascência usa; numa com erro, `fichas` anota as chamadas que ainda reconhece.
//!
//! O especificador de cada import é `<escopo> <citado>`, `<escopo> mod <posição em Fonte::modulos>`, `include <arquivo>`
//! (o `include!`, que traz código) ou `texto <arquivo>` (o `include_str!` e o `include_bytes!`, que leem dado); o
//! `<citado>` é o de `Citado`, e o `<arquivo>` pode partir de `DO_MANIFESTO` ou ser `MONTADO`.
use super::super::leitor::{ImportBruto, Linhas};
use super::{escritos, fichas, sintaxe};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use tree_sitter::Tree;

/// Como começa o especificador de um `include!`, e o do que é lido como dado.
pub(super) const INCLUIDO: &str = "include ";
pub(super) const LIDO_COMO_TEXTO: &str = "texto ";
/// Como começa o arquivo de um `include!` que parte do `env!("CARGO_MANIFEST_DIR")`, e não da pasta de quem inclui.
pub(super) const DO_MANIFESTO: &str = "$CARGO_MANIFEST_DIR";
/// O arquivo de um `include!` que só o compilador sabe (`OUT_DIR`, o que uma macro devolve).
pub(super) const MONTADO: &str = "?";

/// O quanto um grupo de `use` pode aninhar: bem além do que se escreve, e sem estourar a pilha num arquivo malfeito.
pub(super) const GRUPOS_ANINHADOS: usize = 64;

#[derive(Default)]
pub(super) struct Fonte {
    /// Os blocos `{ … }`; o 0 é o do arquivo.
    pub escopos: Vec<Escopo>,
    pub modulos: Vec<Declaracao>,
    pub usos: Vec<Uso>,
    pub itens: Vec<Item>,
    /// Os blocos com um `include!` em posição de item: o que ele declara ali não se sabe.
    pub inclusoes: Vec<usize>,
    /// (bloco do módulo, primeiro nome) de cada caminho `a::b` escrito no código: o nome é usado ali como módulo ou tipo.
    pub caminhos: HashSet<(usize, String)>,
    /// Os `macro_rules!` com um `use` que a expansão deixa onde a macro é invocada.
    pub macros_com_use: Vec<String>,
    /// (bloco em que vale, nome) de cada `nome!` invocada.
    pub invocacoes: HashSet<(usize, String)>,
    /// Os `use … as _`, que não trazem nome mas usam o item: (bloco, caminho).
    pub anonimos: Vec<(usize, Caminho)>,
    /// Quantas vezes cada nome que um `use` traz é escrito solto no código, sem um nome local que o encubra, por bloco.
    pub referencias: BTreeMap<(usize, String), usize>,
    /// As chamadas com muitos argumentos posicionais.
    pub chamadas: Vec<Chamada>,
    /// (bloco do módulo, tipo, nome): as funções de cada `impl` e as variantes de tupla de cada `enum`.
    pub associadas: HashSet<(usize, String, String)>,
    /// (bloco do módulo, trait, nome): as funções que cada `trait` declara.
    pub de_trait: HashSet<(usize, String, String)>,
    /// (bloco do módulo, tipo, nome) do que se vê num `impl` mas não dá destino certo: o lido por fichas e a assinatura sem
    /// corpo (que uma macro completa). Só o rastro olha.
    pub associadas_incertas: HashSet<(usize, String, String)>,
    /// Os `type A = B<…>;`, como (bloco do módulo, `A`, caminho de `B`): as funções de `A` são as de `B`.
    pub tipos_apelidados: Vec<(usize, String, Caminho)>,
    /// A gramática não entendeu o arquivo por inteiro.
    pub com_erro: bool,
}

impl Fonte {
    /// Se o nome que o `use` traz vale em `bloco`: está escrito nele, ou numa macro dentro dele (`Escopo::dono`).
    pub(super) fn vale_em(&self, uso: &Uso, bloco: usize) -> bool {
        self.escopos[uso.escopo].dono == Some(bloco)
    }

    /// Os itens que valem em `bloco` com este nome.
    pub(super) fn itens_com<'a>(&'a self, bloco: usize, nome: &'a str) -> impl Iterator<Item = &'a Item> + 'a {
        self.itens.iter().filter(move |i| i.dono == bloco && i.nome == nome)
    }

    /// Os `use` que trazem este nome a `bloco`.
    pub(super) fn usos_com<'a>(&'a self, bloco: usize, nome: &'a str) -> impl Iterator<Item = &'a Uso> + 'a {
        self.usos.iter().filter(move |u| u.nome.as_deref() == Some(nome) && self.vale_em(u, bloco))
    }
}

/// Uma chamada com muitos argumentos posicionais, como está escrita.
pub(super) struct Chamada {
    pub escopo: usize,
    /// Sem os argumentos genéricos.
    pub caminho: Caminho,
    pub argumentos: usize,
    /// A partir de 1.
    pub linha: u32,
    /// A partir de 1, em unidades UTF-16.
    pub coluna: u32,
    /// Está numa macro que pode reescrever o que recebe, um nome local pode estar no lugar, ou o que se leu não basta:
    /// não há destino certo.
    pub incerta: bool,
    /// Um `$x` no caminho, ou um `Self::` que o leitor não segue: o que se chama pode ser de qualquer lugar.
    pub desconhecida: bool,
    /// `T::f` de um genérico: a função é de um trait.
    pub generico: bool,
    /// Está no corpo de um `macro_rules!`: um nome solto se procura também onde a macro for usada.
    pub molde: bool,
}

pub(super) struct Escopo {
    /// O bloco em volta; o do arquivo é o seu próprio.
    pub pai: usize,
    /// O bloco que abre o módulo em que este está; o de um módulo é ele mesmo.
    pub modulo: usize,
    /// O bloco em que vale o nome declarado aqui: este; o de fora, num `extern` ou no `{ … }` de uma macro, que não
    /// abrem escopo; e nenhum no corpo de um `impl` ou `trait`, onde o nome é do tipo.
    pub dono: Option<usize>,
}

/// O que uma `{` abre.
#[derive(Clone, Copy)]
pub(super) enum Bloco {
    /// Corpo de módulo.
    Modulo,
    /// Corpo de função e bloco de código: o que se declara nele é local.
    Local,
    /// `impl`, `trait` (e, lidos por fichas, `struct`, `enum` e `union`): o que se declara é do tipo.
    DeTipo,
    /// `extern` e o `{ … }` de uma macro: o que se declara é do bloco em volta.
    Transparente,
    /// Uma `{` que nada anuncia: dentro de um transparente continua sendo.
    SemAnuncio,
}

/// Até onde um nome se vê.
#[derive(Clone, Default, PartialEq)]
pub(super) enum Vis {
    /// Sem `pub`, ou `pub(self)`: no módulo e nos de dentro.
    #[default]
    Privada,
    Publica,
    Crate,
    /// `pub(super)` e `pub(in …)`: dentro do módulo do caminho.
    Em(Vec<String>),
}

/// Um `mod nome;` ou `mod nome { … }`.
pub(super) struct Declaracao {
    pub escopo: usize,
    pub nome: String,
    /// O bloco do corpo, quando o módulo é escrito ali mesmo.
    pub corpo: Option<usize>,
    /// O `#[path = "…"]`.
    pub atributo: Option<String>,
    /// Os `path` dos `#[cfg_attr(…)]`: o arquivo do módulo passa a depender de como se compila.
    pub condicionais: Vec<String>,
    pub vis: Vis,
    /// Tem um `#[cfg(…)]`, que o leitor não avalia: pode não estar lá.
    pub cfg: bool,
}

impl Declaracao {
    /// Se é um atributo que diz o arquivo, e não o nome do módulo.
    pub(super) fn por_atributo(&self) -> bool {
        self.atributo.is_some() || !self.condicionais.is_empty()
    }
}

/// Um nome que um `use` (ou `extern crate`) traz para um bloco.
pub(super) struct Uso {
    pub escopo: usize,
    /// `None` é o glob.
    pub nome: Option<String>,
    pub caminho: Caminho,
    pub vis: Vis,
    /// Um `extern crate`, que na raiz vale na crate inteira.
    pub de_crate: bool,
    pub cfg: bool,
    /// Escrito numa macro, que o leitor não expande: pode valer ou não.
    pub de_macro: bool,
}

/// Um `fn`, `const`, `static`, `macro_rules!` ou tipo: o que pode ter o mesmo nome de um submódulo ou de uma crate.
pub(super) struct Item {
    /// O bloco em que o nome vale.
    pub dono: usize,
    pub nome: String,
    /// `struct`, `enum`, `union`, `trait` ou `type`, que disputam o nome com um módulo.
    pub tipo: bool,
    pub vis: Vis,
    /// Um `macro_rules!` com `#[macro_export]`, que vale como item da raiz da crate.
    pub exportado: bool,
    pub cfg: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Caminho {
    /// Começa em `::`: o primeiro segmento é uma crate.
    pub global: bool,
    pub segmentos: Vec<String>,
}

impl Caminho {
    pub(super) fn de(texto: &str) -> Caminho {
        let (global, resto) = texto.strip_prefix("::").map_or((false, texto), |resto| (true, resto));
        Caminho { global, segmentos: resto.split("::").map(str::to_string).collect() }
    }
}

impl fmt::Display for Caminho {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.global {
            f.write_str("::")?;
        }
        f.write_str(&self.segmentos.join("::"))
    }
}

/// Onde está o último segmento de um caminho, que decide o que ele pode ser.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fim {
    /// No código: um item, nunca um submódulo.
    Item,
    /// Num `use`, que traz o nome em todos os namespaces.
    Use,
    /// Seguido de `::`: um módulo ou um tipo.
    Prefixo,
}

/// Um caminho como vai no especificador de um import: `[solto ][atributo |use |use-prefixo |prefixo ]a::b`.
pub(super) struct Citado {
    /// Relativo, no corpo de um `macro_rules!`: vale onde a macro for usada.
    pub solto: bool,
    pub fim: Fim,
    /// Escrito num `use` (ou `extern crate`), onde o compilador não deixa um `use *` esconder uma crate.
    pub de_use: bool,
    /// O nome de um atributo (`#[a::b]`): muitas vezes é de quem a macro quiser, como o `#[case::nome]` do `rstest`.
    pub atributo: bool,
    pub caminho: Caminho,
}

impl Citado {
    pub(super) fn de(texto: &str) -> Citado {
        let (solto, texto) = texto.strip_prefix("solto ").map_or((false, texto), |resto| (true, resto));
        let (atributo, texto) = texto.strip_prefix("atributo ").map_or((false, texto), |resto| (true, resto));
        let (fim, de_use, texto) = match texto.split_once(' ') {
            Some(("use", resto)) => (Fim::Use, true, resto),
            Some(("use-prefixo", resto)) => (Fim::Prefixo, true, resto),
            Some(("prefixo", resto)) => (Fim::Prefixo, false, resto),
            _ => (Fim::Item, false, texto),
        };
        Citado { solto, fim, de_use, atributo, caminho: Caminho::de(texto) }
    }
}

impl fmt::Display for Citado {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.solto {
            f.write_str("solto ")?;
        }
        if self.atributo {
            f.write_str("atributo ")?;
        }
        f.write_str(match (self.fim, self.de_use) {
            (Fim::Item, _) => "",
            (Fim::Use, _) => "use ",
            (Fim::Prefixo, true) => "use-prefixo ",
            (Fim::Prefixo, false) => "prefixo ",
        })?;
        self.caminho.fmt(f)
    }
}

/// Uma ponta da árvore de um `use`.
pub(super) struct Folha {
    /// Sem o `*` e sem o `self` final.
    segmentos: Vec<String>,
    global: bool,
    /// O byte em que o caminho começa.
    em: usize,
    traz: Traz,
    /// Terminou em `::{self}`, que só traz o módulo ou o tipo.
    so_modulo: bool,
}

enum Traz {
    Nome(String),
    Glob,
    /// `as _`.
    Nada,
}

impl Folha {
    pub(super) fn glob(segmentos: &[String], global: bool, em: usize) -> Folha {
        Folha { segmentos: segmentos.to_vec(), global, em, traz: Traz::Glob, so_modulo: false }
    }

    /// A ponta `a::b`, `a::b as c` (o `apelido`) ou `a::b::{self}`.
    pub(super) fn nomeada(segmentos: &[String], global: bool, em: usize, apelido: Option<Option<&str>>) -> Folha {
        let mut segmentos = segmentos.to_vec();
        let so_modulo = segmentos.len() > 1 && segmentos.last().is_some_and(|s| s == "self");
        if so_modulo {
            segmentos.pop();
        }
        let nome = match apelido {
            Some(apelido) => apelido.map(str::to_string),
            None => segmentos.last().cloned(),
        };
        let traz = nome.filter(|n| n != "_").map_or(Traz::Nada, Traz::Nome);
        Folha { segmentos, global, em, traz, so_modulo }
    }
}

/// Os atributos e a visibilidade do item que vem.
#[derive(Default)]
pub(super) struct Pendente {
    pub cfg: bool,
    pub vis: Vis,
    /// O `#[path = "…"]`.
    pub atributo: Option<String>,
    pub condicionais: Vec<String>,
    /// Há um `#[macro_export]`.
    pub exportar: bool,
}

/// O que se vai anotando de um arquivo, no bloco em que a leitura está.
pub(super) struct Coletor<'a> {
    pub texto: &'a str,
    pub linhas: Linhas<'a>,
    pub imports: Vec<ImportBruto>,
    pub fonte: Fonte,
    pub escopo: usize,
    pub pendente: Pendente,
    /// O bloco que cada nó da árvore abre, pelo `id` dele.
    pub blocos: HashMap<usize, usize>,
}

impl<'a> Coletor<'a> {
    /// Abre um bloco dentro do atual e devolve o número dele; quem chama é que entra nele.
    pub(super) fn abrir(&mut self, bloco: Bloco) -> usize {
        self.fim_do_item();
        let novo = self.fonte.escopos.len();
        let atual = &self.fonte.escopos[self.escopo];
        let dono = match bloco {
            Bloco::Modulo | Bloco::Local => Some(novo),
            Bloco::DeTipo => None,
            Bloco::Transparente => atual.dono,
            Bloco::SemAnuncio if atual.dono != Some(self.escopo) => atual.dono,
            Bloco::SemAnuncio => Some(novo),
        };
        let modulo = if matches!(bloco, Bloco::Modulo) { novo } else { atual.modulo };
        self.fonte.escopos.push(Escopo { pai: self.escopo, modulo, dono });
        novo
    }

    pub(super) fn fim_do_item(&mut self) {
        self.pendente = Pendente::default();
    }

    pub(super) fn declarar_item(&mut self, nome: &str, tipo: bool) {
        let vis = std::mem::take(&mut self.pendente.vis);
        if let Some(dono) = self.fonte.escopos[self.escopo].dono {
            let (exportado, cfg) = (self.pendente.exportar, self.pendente.cfg);
            self.fonte.itens.push(Item { dono, nome: nome.to_string(), tipo, vis, exportado, cfg });
        }
    }

    /// `mod nome;` ou, com corpo, `mod nome {`, que passa a ser o bloco atual. `em` é o byte do `mod`.
    pub(super) fn declarar_modulo(&mut self, em: usize, nome: &str, com_corpo: bool) {
        let Pendente { cfg, vis, atributo, condicionais, .. } = std::mem::take(&mut self.pendente);
        let escopo = self.escopo;
        let corpo = com_corpo.then(|| self.abrir(Bloco::Modulo));
        match corpo {
            Some(corpo) => self.escopo = corpo,
            None => self.imports.push(self.linhas.import(em, format!("{escopo} mod {}", self.fonte.modulos.len()))),
        }
        self.fonte.modulos.push(Declaracao { escopo, nome: nome.to_string(), corpo, atributo, condicionais, vis, cfg });
    }

    /// Guarda um caminho escrito no código. No corpo de um `macro_rules!`, um caminho relativo vale onde a macro for
    /// usada: só `$crate`, `crate` e nomes de crate querem dizer o mesmo em todo lugar.
    pub(super) fn citar(&mut self, em: usize, global: bool, segmentos: Vec<String>, fim: Fim, de_use: bool, em_macro: bool) {
        if let Some(citado) = self.citado(global, segmentos, fim, de_use, em_macro) {
            self.imports.push(self.linhas.import(em, format!("{} {citado}", self.escopo)));
        }
    }

    /// O mesmo para o nome de um atributo, que se resolve com mais rigor (`Citado::atributo`).
    pub(super) fn citar_atributo(&mut self, em: usize, global: bool, segmentos: Vec<String>, em_macro: bool) {
        if let Some(citado) = self.citado(global, segmentos, Fim::Item, false, em_macro) {
            let citado = Citado { atributo: true, ..citado };
            self.imports.push(self.linhas.import(em, format!("{} {citado}", self.escopo)));
        }
    }

    /// Como o caminho vale onde está escrito; `None` quando não diz nada.
    fn citado(&mut self, global: bool, segmentos: Vec<String>, fim: Fim, de_use: bool, em_macro: bool) -> Option<Citado> {
        if !de_use && !global && !em_macro {
            self.fonte.caminhos.insert((self.fonte.escopos[self.escopo].modulo, segmentos[0].clone()));
        }
        let mut caminho = Caminho { global, segmentos };
        let mut solto = false;
        if em_macro && !caminho.global && !matches!(caminho.segmentos[0].as_str(), "crate" | "$crate") {
            if matches!(caminho.segmentos[0].as_str(), "self" | "super" | "Self") {
                return None;
            }
            caminho.global = true;
            solto = true;
        }
        Some(Citado { solto, fim, de_use, atributo: false, caminho })
    }

    /// As pontas de um `use`; `de_macro`, quando o que se lê depende do que uma macro fizer com isto.
    pub(super) fn usar(&mut self, folhas: Vec<Folha>, em_macro: bool, de_macro: bool) {
        let vis = std::mem::take(&mut self.pendente.vis);
        for folha in folhas {
            if folha.segmentos.is_empty() {
                continue;
            }
            let fim = if folha.so_modulo || matches!(folha.traz, Traz::Glob) { Fim::Prefixo } else { Fim::Use };
            self.citar(folha.em, folha.global, folha.segmentos.clone(), fim, true, em_macro);
            let caminho = Caminho { global: folha.global, segmentos: folha.segmentos };
            let nome = match folha.traz {
                Traz::Nome(nome) => Some(nome),
                Traz::Glob => None,
                Traz::Nada => {
                    if !de_macro {
                        self.fonte.anonimos.push((self.escopo, caminho));
                    }
                    continue;
                }
            };
            let cfg = self.pendente.cfg;
            self.fonte.usos.push(Uso { escopo: self.escopo, nome, caminho, vis: vis.clone(), de_crate: false, cfg, de_macro });
        }
    }

    /// `extern crate x as y;`: um `use ::x as y` que, na raiz, vale na crate inteira. `em` é o byte do `x`.
    pub(super) fn extern_crate(&mut self, em: usize, nome: &str, apelido: Option<&str>, em_macro: bool, de_macro: bool) {
        let proprio = nome == "self";
        let caminho = Caminho { global: !proprio, segmentos: vec![if proprio { "crate" } else { nome }.to_string()] };
        if !proprio {
            self.citar(em, true, caminho.segmentos.clone(), Fim::Use, true, em_macro);
        }
        if let Some(apelido) = apelido.filter(|a| *a != "_" && !em_macro) {
            let vis = std::mem::take(&mut self.pendente.vis);
            let cfg = self.pendente.cfg;
            self.fonte.usos.push(Uso { escopo: self.escopo, nome: Some(apelido.to_string()), caminho, vis, de_crate: true, cfg, de_macro });
        }
    }

    pub(super) fn invocar(&mut self, nome: &str) {
        if let Some(dono) = self.fonte.escopos[self.escopo].dono {
            self.fonte.invocacoes.insert((dono, nome.to_string()));
        }
    }

    /// O `include!` e as irmãs; `em` é o byte do caminho e `forma`, `INCLUIDO` ou `LIDO_COMO_TEXTO`.
    pub(super) fn incluir(&mut self, em: usize, forma: &str, arquivo: &str) {
        self.imports.push(self.linhas.import(em, format!("{forma}{arquivo}")));
    }
}

/// A árvore só vale para um arquivo que a gramática entende por inteiro: com um erro, ela pode tomar o conteúdo de um
/// literal sem fim por código ou desmontar os blocos, e o arquivo todo é lido por fichas.
pub(super) fn ler(texto: &str, arvore: Option<Tree>) -> (Vec<ImportBruto>, Fonte) {
    let fonte = Fonte { escopos: vec![Escopo { pai: 0, modulo: 0, dono: Some(0) }], ..Fonte::default() };
    let linhas = Linhas::de(texto);
    let mut coletor = Coletor { texto, linhas, imports: Vec::new(), fonte, escopo: 0, pendente: Pendente::default(), blocos: HashMap::new() };
    match arvore {
        Some(arvore) if !arvore.root_node().has_error() => {
            sintaxe::percorrer(&mut coletor, arvore.root_node());
            escritos::coletar(&mut coletor, arvore.root_node());
        }
        arvore => {
            coletor.fonte.com_erro = true;
            if let Some(arvore) = arvore {
                fichas::ler_arquivo(&mut coletor, arvore.root_node());
            }
        }
    }
    (coletor.imports, coletor.fonte)
}
