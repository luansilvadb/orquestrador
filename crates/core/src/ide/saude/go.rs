//! O leitor de Go: as declarações `import`, resolvidas pelo caminho de módulo de cada `go.mod` do projeto. A unidade de
//! import do Go é o pacote, que é uma pasta, então todo alvo interno é uma pasta, e os arquivos de um pacote se usam sem
//! import. Para a conascência, o que o arquivo escreve como `pacote.Nome`.
use super::caminho::{nome_de, pasta_de, sob};
use super::funcoes::{Gramatica, GO};
use super::leitor::{Extraido, ImportBruto, Leitor, Ligacao, Linhas, Ponto, Preparado, Projeto, Resolucao, MUITOS_ARGUMENTOS};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tree_sitter::{Node, Parser, Tree, TreeCursor};

pub(super) struct Go;

/// As funções da própria linguagem que aceitam quatro argumentos ou mais.
const PREDECLARADAS: [&str; 5] = ["append", "max", "min", "print", "println"];

/// O que um `go.mod` diz: o caminho de módulo da pasta dele.
struct GoMod {
    modulo: String,
}

/// O que a conascência precisa de um arquivo.
#[derive(Default)]
struct GoFonte {
    /// O nome da cláusula `package`.
    pacote: Option<String>,
    /// Na ordem dos imports, o nome escrito antes do caminho: um apelido, `_` ou `.`.
    apelidos: Vec<Option<String>>,
    usos: Vec<Uso>,
    /// O arquivo não tem erro de sintaxe. Com erro, o que parece um uso pode não ser: não dá nome, e a chamada reconhecida
    /// não tem destino certo.
    por_inteiro: bool,
    /// As funções declaradas no topo, sem os métodos.
    funcoes: Vec<String>,
    /// Os tipos declarados no topo.
    tipos: Vec<String>,
    /// O nome de cada chamada sem qualificador e com muitos argumentos, que um import com ponto pode ter trazido.
    soltas: Vec<String>,
}

/// Um `x.Nome` em que `x` pode ser um pacote importado.
struct Uso {
    qualificador: String,
    nome: String,
    /// Quantos argumentos, quando é a função de uma chamada; senão 0.
    argumentos: usize,
    linha: u32,
    coluna: u32,
    /// A declaração em que está tem um nome local igual ao qualificador: `x` pode não ser o pacote.
    encoberto: bool,
    /// É o `x.T` de um `x.T.M(…)` com muitos argumentos.
    receptor: bool,
}

/// Por pasta, o que um pacote importado oferece.
#[derive(Default, PartialEq)]
struct Pacotes(HashMap<String, Pacote>);

#[derive(Default, PartialEq)]
struct Pacote {
    /// `None` quando os arquivos discordam.
    nome: Option<String>,
    funcoes: HashSet<String>,
    tipos: HashSet<String>,
}

impl Leitor for Go {
    fn extensoes(&self) -> &'static [&'static str] {
        &["go"]
    }

    fn manifestos(&self) -> &'static [&'static str] {
        &["go.mod"]
    }

    /// O que a ferramenta do Go não compila: o que está em `testdata` e o que começa por `_` ou `.`, pasta ou arquivo. São
    /// dados de teste e rascunhos, cujos imports não são do projeto.
    fn ignora(&self, caminho: &str) -> bool {
        ignorada(pasta_de(caminho)) || nome_de(caminho).starts_with(['_', '.'])
    }

    fn preparar(&self, _caminho: &str, texto: &str) -> Option<Preparado> {
        caminho_do_modulo(texto).map(|modulo| Arc::new(GoMod { modulo }) as Preparado)
    }

    fn extrair(&self, caminho: &str, texto: &str) -> Extraido {
        let Some(arvore) = analisar(texto) else { return Extraido { com_erro: true, ..Vec::new().into() } };
        let linhas = Linhas::de(texto);
        let (imports, apelidos) = imports(texto, &arvore, &linhas);
        let raiz = arvore.root_node();
        let mut fonte = GoFonte { pacote: nome_do_pacote(texto, raiz), apelidos, ..GoFonte::default() };
        fonte.por_inteiro = !raiz.has_error();
        usos(texto, raiz, &linhas, &mut fonte);
        let com_erro = !fonte.por_inteiro;
        Extraido { imports, dados: Some(Arc::new(fonte)), com_erro, funcoes: Arc::new(GO.funcoes(caminho, texto, raiz)) }
    }

    fn ver_arvore(&self, _caminho: &str, texto: &str, f: &mut dyn FnMut(&Gramatica, Node)) {
        if let Some(arvore) = analisar(texto) {
            f(&GO, arvore.root_node());
        }
    }

    fn indexar(&self, arquivos: &[(&str, &Preparado)], _projeto: &Projeto) -> Option<Preparado> {
        let mut pacotes = Pacotes::default();
        // O de um `_test.go` pode ser o pacote de teste externo (`x_test`), e o que ele declara ninguém importa.
        for (arquivo, dados) in arquivos.iter().filter(|(arquivo, _)| !arquivo.ends_with("_test.go")) {
            let Some(fonte) = dados.downcast_ref::<GoFonte>() else { continue };
            let Some(nome) = &fonte.pacote else { continue };
            let pacote = pacotes.0.entry(pasta_de(arquivo).to_string()).or_insert_with(|| Pacote { nome: Some(nome.clone()), ..Pacote::default() });
            if pacote.nome.as_ref() != Some(nome) {
                pacote.nome = None;
            }
            pacote.funcoes.extend(fonte.funcoes.iter().cloned());
            pacote.tipos.extend(fonte.tipos.iter().cloned());
        }
        Some(Arc::new(pacotes))
    }

    /// Um arquivo Go só vê dos outros o que os pacotes oferecem: igual isso, só os mudados são refeitos.
    fn vencidas(&self, antes: Option<&Preparado>, depois: Option<&Preparado>, _mudados: &[&str]) -> Option<HashSet<u32>> {
        (antes?.downcast_ref::<Pacotes>()? == depois?.downcast_ref::<Pacotes>()?).then(HashSet::new)
    }

    fn define_pacote(&self, manifesto: &Preparado) -> bool {
        manifesto.downcast_ref::<GoMod>().is_some()
    }

    fn ligacoes(&self, arquivo: &str, lido: &Extraido, resolvidos: &[Resolucao], projeto: &Projeto) -> Vec<Ligacao> {
        let Some(fonte) = lido.dados.as_ref().and_then(|d| d.downcast_ref::<GoFonte>()) else { return Vec::new() };
        let mut ligacoes = Vec::new();
        for ((import, apelido), resolucao) in lido.imports.iter().zip(&fonte.apelidos).zip(resolvidos) {
            let ultimo = import.especificador.rsplit('/').next().unwrap_or(&import.especificador);
            // As chamadas longas por um qualificador que pode ser o deste import, sem se saber para onde.
            let longas = |qualificador: &str| {
                let longa = |u: &&Uso| u.qualificador == qualificador && (u.argumentos >= MUITOS_ARGUMENTOS || u.receptor);
                let quantas = fonte.usos.iter().filter(longa).count();
                std::iter::repeat_n(Ligacao::ChamadaIncerta { alvos: None }, quantas)
            };
            let alvo = match resolucao {
                Resolucao::Interna(alvo) => alvo,
                // Com ponto e sem pacote, a chamada solta que não é daqui nem da linguagem pode ser dele.
                Resolucao::NaoResolvida(_) if apelido.as_deref() == Some(".") => {
                    let daqui = projeto.indice::<Pacotes>().and_then(|p| p.0.get(pasta_de(arquivo)));
                    let dele = fonte.soltas.iter().filter(|nome| {
                        !PREDECLARADAS.contains(&nome.as_str()) && !daqui.is_some_and(|p| p.funcoes.contains(*nome))
                    });
                    ligacoes.extend(dele.map(|_| Ligacao::ChamadaIncerta { alvos: None }));
                    continue;
                }
                Resolucao::NaoResolvida(_) => {
                    ligacoes.extend(longas(apelido.as_deref().unwrap_or(ultimo)));
                    continue;
                }
                // O de Go sempre sabe a pasta: não há pacote sem arquivo, nem pasta citada de dentro, nem página.
                Resolucao::Pacote(_) | Resolucao::CitadaDeDentro(_) | Resolucao::RecursoAusente(_) | Resolucao::Externa => continue,
            };
            let destino = projeto.indice::<Pacotes>().and_then(|p| p.0.get(alvo.trim_end_matches('/')));
            let declarado = destino.and_then(|d| d.nome.clone());
            let pacote = declarado.clone().unwrap_or_else(|| ultimo.to_string());
            let usado = |nome: Option<&String>| Ligacao::Usado(Ponto { lugar: alvo.clone(), caminho: nome.into_iter().cloned().collect() });
            match apelido.as_deref() {
                Some(".") => {
                    ligacoes.push(Ligacao::Curinga { alvo: alvo.clone() });
                    ligacoes.push(Ligacao::Tudo(Ponto::tudo(alvo.clone())));
                    let dele = fonte.soltas.iter().filter(|nome| destino.is_some_and(|d| d.funcoes.contains(*nome)));
                    // Nem a expressão de método `T.M(x, …)` de um tipo dele.
                    let de_tipo = fonte.usos.iter().filter(|u| {
                        u.argumentos >= MUITOS_ARGUMENTOS && !u.encoberto && destino.is_some_and(|d| d.tipos.contains(&u.qualificador))
                    });
                    let quantas = dele.count() + de_tipo.count();
                    ligacoes.extend(std::iter::repeat_n(Ligacao::ChamadaIncerta { alvos: Some(vec![alvo.clone()]) }, quantas));
                }
                // Não usa nome nenhum, só faz o pacote se registrar: a dependência conta, e renomeá-lo não mexe aqui.
                Some("_") => {}
                apelido => {
                    // Sem apelido, o nome no código é o do `package`, que nem sempre é o fim do caminho.
                    let Some(qualificador) = apelido.map(str::to_string).or_else(|| declarado.clone()) else {
                        ligacoes.extend(longas(ultimo));
                        continue;
                    };
                    // Só o pacote é citado quando se leu tudo e nada se escreve pelo nome dele.
                    let mut so_citado = fonte.por_inteiro;
                    for uso in fonte.usos.iter().filter(|u| u.qualificador == qualificador) {
                        let longa = uso.argumentos >= MUITOS_ARGUMENTOS;
                        so_citado = false;
                        let incerta = || Ligacao::ChamadaIncerta { alvos: Some(vec![alvo.clone()]) };
                        // `x.T.M(v, …)` leva o receptor entre os argumentos, e não há função do pacote que a diga: não tem
                        // destino certo. Se `T` não é tipo, é o método de um valor, que não conta.
                        if uso.receptor && destino.is_some_and(|d| d.tipos.contains(&uso.nome)) {
                            ligacoes.push(incerta());
                        }
                        if uso.encoberto || !fonte.por_inteiro {
                            ligacoes.extend(longa.then(incerta));
                            continue;
                        }
                        ligacoes.push(Ligacao::Nome { alvo: alvo.clone(), nome: uso.nome.clone(), usos: 1 });
                        ligacoes.push(usado(Some(&uso.nome)));
                        if longa {
                            let funcao = format!("{pacote}.{}", uso.nome);
                            let Uso { argumentos, linha, coluna, .. } = *uso;
                            ligacoes.push(Ligacao::Chamada { alvo: alvo.clone(), funcao, argumentos, linha, coluna });
                        }
                    }
                    if so_citado {
                        ligacoes.push(Ligacao::Nome { alvo: alvo.clone(), nome: pacote.clone(), usos: 1 });
                        ligacoes.push(usado(None));
                    }
                }
            }
        }
        ligacoes
    }

    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao {
        // Os módulos de que o caminho importado faz parte: a pasta de cada um e o que sobra do caminho dentro dela.
        let mut candidatos: Vec<(usize, &str, &str)> = projeto
            .manifestos::<GoMod>()
            .filter_map(|(manifesto, go_mod)| {
                let resto = import.especificador.strip_prefix(&go_mod.modulo)?;
                let resto = if resto.is_empty() { resto } else { resto.strip_prefix('/')? };
                Some((go_mod.modulo.len(), pasta_de(manifesto), resto))
            })
            .collect();
        // Nenhum `go.mod` do projeto: stdlib ou módulo de terceiro.
        let Some(maior) = candidatos.iter().map(|c| c.0).max() else { return Resolucao::Externa };
        candidatos.retain(|c| c.0 == maior);
        // Mais de um `go.mod` com o mesmo caminho (exemplos, cópias): vale o do próprio arquivo.
        let escolhido = match candidatos.as_slice() {
            [unico] => Some(unico),
            varios => varios.iter().filter(|c| sob(arquivo, c.1)).max_by_key(|c| c.1.len()),
        };
        let Some(&(_, raiz, resto)) = escolhido else { return Resolucao::NaoResolvida("mais de um go.mod com este caminho de módulo".into()) };
        let pasta = [raiz, resto].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        // Importada por extenso, o Go compila a pasta que ignora, mas ela fica fora da análise, como a excluída: não conta e
        // não é dúvida.
        if ignorada(&pasta) {
            Resolucao::Externa
        } else if projeto.arquivos_de(&pasta).iter().any(|nome| nome.ends_with(".go") && !nome.starts_with(['_', '.'])) {
            Resolucao::Interna(format!("{pasta}/"))
        } else {
            Resolucao::NaoResolvida("pacote não encontrado".into())
        }
    }

    fn pacote_implicito(&self) -> bool {
        true
    }
}

/// Se a ferramenta do Go ignora o que está em `pasta`.
fn ignorada(pasta: &str) -> bool {
    pasta.split('/').any(|parte| parte == "testdata" || parte.starts_with(['_', '.']))
}

/// O caminho de módulo de um `go.mod`: a diretiva `module`, com ou sem aspas ou parênteses.
fn caminho_do_modulo(texto: &str) -> Option<String> {
    let mut linhas = texto.lines().map(|l| l.split("//").next().unwrap_or("").trim());
    let mut valor = linhas.find_map(|l| l.strip_prefix("module").filter(|resto| resto.starts_with([' ', '\t', '('])))?.trim();
    if valor == "(" {
        valor = linhas.find(|l| !l.is_empty())?;
    }
    let valor = valor.trim_matches(['"', '`']);
    (!valor.is_empty() && valor != ")").then(|| valor.to_string())
}

thread_local! {
    /// Um `Parser` por thread, reaproveitado, como o do Rust.
    static PARSER: RefCell<Parser> = RefCell::new({
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_go::LANGUAGE.into()).expect("a gramática de Go é da versão do tree-sitter");
        parser
    });
}

/// A árvore de `texto`. Desde o Go 1.26 o `new` também aceita um valor (`new(500)`, `new(T(x))`), e a gramática só
/// conhece o tipo: o erro tiraria os nomes e as chamadas do arquivo inteiro. Aí vale a árvore de uma cópia em que esses
/// `new` são um identificador comum, do mesmo tamanho para as posições serem as de `texto`, se nela não sobrar erro. A
/// cópia vem antes do texto porque a árvore é o caro: um arquivo grande só se analisa duas vezes se tiver outro erro.
fn analisar(texto: &str) -> Option<Tree> {
    let com_valor = news_com_valor(texto);
    if !com_valor.is_empty() {
        let mut copia = texto.as_bytes().to_vec();
        for em in com_valor {
            copia[em..em + 3].copy_from_slice(b"NEW");
        }
        let corrigida = arvore_de(&copia).filter(|a| !a.root_node().has_error());
        if corrigida.is_some() {
            return corrigida;
        }
    }
    arvore_de(texto.as_bytes())
}

fn arvore_de(texto: &[u8]) -> Option<Tree> {
    PARSER.with_borrow_mut(|parser| parser.parse(texto, None))
}

/// O byte de cada `new` chamado com um valor, ou seja, com o que a gramática não aceita como tipo. Acha os `new(` nos
/// tokens, e não na árvore com erro, em que o trecho errado pode ser o arquivo todo.
fn news_com_valor(texto: &str) -> Vec<usize> {
    let bytes = texto.as_bytes();
    // O fim do que vai até `fim`, inclusive; sem ele, o do texto.
    let ate = |de: usize, fim: &str| texto.get(de..).and_then(|resto| resto.find(fim)).map_or(bytes.len(), |n| de + n + fim.len());
    let mut achados = Vec::new();
    // Os parênteses abertos: o `new` de que cada um é, e se há outro `new(` dentro.
    let mut abertos: Vec<(Option<usize>, bool)> = Vec::new();
    // O token de antes: se é um ponto (`x.new` é um método) e, se é um `new`, onde ele começa.
    let (mut ponto, mut novo) = (false, None);
    let mut i = 0;
    while i < bytes.len() {
        let inicio = i;
        let (era_ponto, era_novo) = (ponto, novo);
        match bytes[i] {
            b if b.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'/' if bytes[i..].starts_with(b"//") => {
                i = ate(i, "\n");
                continue;
            }
            b'/' if bytes[i..].starts_with(b"/*") => {
                i = ate(i + 2, "*/");
                continue;
            }
            b'`' => i = ate(i + 1, "`"),
            aspa @ (b'"' | b'\'') => {
                i += 1;
                // Sem fim, a string acaba com a linha.
                while i < bytes.len() && bytes[i] != aspa && bytes[i] != b'\n' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b if b.is_ascii_alphanumeric() || b == b'_' || !b.is_ascii() => {
                i += bytes[i..].iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || !b.is_ascii()).count();
            }
            _ => i += 1,
        }
        ponto = bytes[inicio] == b'.';
        novo = (!era_ponto && bytes.get(inicio..i) == Some(b"new")).then_some(inicio);
        if bytes[inicio] == b'(' {
            abertos.push((era_novo, false));
        } else if let Some((deste, tem_outro)) = abertos.pop_if(|_| bytes[inicio] == b')') {
            // O que tem outro `new(` dentro é um valor (`new(T{p: new(5)})`): só o mais interno se analisa, e nada se lê
            // duas vezes, por mais fundo que seja.
            achados.extend(deste.filter(|&em| tem_outro || !aceita_tipo(&texto[em..i])));
            if let Some(de_fora) = abertos.last_mut().filter(|_| tem_outro || deste.is_some()) {
                de_fora.1 = true;
            }
        }
    }
    achados
}

/// Se a gramática entende `chamada`, um `new(…)` inteiro.
fn aceita_tipo(chamada: &str) -> bool {
    arvore_de(format!("package p\nvar _ = {chamada}\n").as_bytes()).is_some_and(|a| !a.root_node().has_error())
}

/// Os caminhos importados e o nome escrito antes de cada um. As declarações `import` vêm antes de todas as outras, então
/// a leitura para na primeira delas.
fn imports(texto: &str, arvore: &Tree, linhas: &Linhas) -> (Vec<ImportBruto>, Vec<Option<String>>) {
    let (mut achados, mut apelidos) = (Vec::new(), Vec::new());
    // Em pré-ordem e sem recursão.
    let mut cursor = arvore.walk();
    // A linha em que sobrou uma aspa sem fechar: o resto dela é da string, não código.
    let mut aberta = None;
    loop {
        let no = cursor.node();
        match no.kind() {
            // A primeira das outras declarações, mesmo solta num trecho com erro.
            "func" | "type" | "var" | "const" => break,
            // Uma crase ou um `/*` sem fim: dali em diante não há código.
            "`" => break,
            "/" if texto[no.end_byte()..].starts_with('*') => break,
            "\"" => aberta = Some(no.start_position().row),
            "import_spec" if aberta != Some(no.start_position().row) => {
                if let Some((em, caminho)) = caminho_importado(texto, no) {
                    achados.push(linhas.import(em, caminho));
                    apelidos.push(no.child_by_field_name("name").map(|n| texto[n.byte_range()].to_string()));
                }
            }
            _ => {}
        }
        // Dentro de um literal inteiro, a aspa e a crase são dele.
        if !matches!(no.kind(), "interpreted_string_literal" | "raw_string_literal") && cursor.goto_first_child() {
            continue;
        }
        if !proximo(&mut cursor) {
            break;
        }
    }
    (achados, apelidos)
}

/// Passa ao nó seguinte sem descer; falso quando a árvore acabou.
fn proximo(cursor: &mut TreeCursor) -> bool {
    while !cursor.goto_next_sibling() {
        if !cursor.goto_parent() {
            return false;
        }
    }
    true
}

fn nome_do_pacote(texto: &str, raiz: Node) -> Option<String> {
    let mut cursor = raiz.walk();
    let clausula = raiz.children(&mut cursor).find(|f| f.kind() == "package_clause")?;
    Some(texto[clausula.named_child(0)?.byte_range()].to_string())
}

/// Os `x.Nome` do arquivo, as funções que ele declara e as chamadas longas sem qualificador. Os nomes que uma declaração
/// do topo liga (parâmetro, variável, constante) encobrem um pacote de mesmo nome nela inteira, mesmo que só valham num
/// trecho: na dúvida, o uso não conta.
fn usos(texto: &str, raiz: Node, linhas: &Linhas, fonte: &mut GoFonte) {
    let de = |no: Node| texto[no.byte_range()].to_string();
    let mut cursor = raiz.walk();
    let declaracoes: Vec<Node> = raiz.named_children(&mut cursor).filter(|d| !matches!(d.kind(), "package_clause" | "import_declaration")).collect();
    for declaracao in declaracoes {
        if declaracao.kind() == "function_declaration" {
            fonte.funcoes.extend(declaracao.child_by_field_name("name").map(de));
        }
        if declaracao.kind() == "type_declaration" {
            let mut cursor = declaracao.walk();
            fonte.tipos.extend(declaracao.named_children(&mut cursor).filter_map(|t| t.child_by_field_name("name")).map(de));
        }
        let inicio = fonte.usos.len();
        let mut locais: HashSet<String> = HashSet::new();
        // Quantos argumentos tem a chamada de que cada seletor é a função.
        let mut chamados: HashMap<usize, usize> = HashMap::new();
        // Os `x.T` de um `x.T.M(…)` longo, que a descida só alcança depois da chamada.
        let mut receptores: HashSet<usize> = HashSet::new();
        let mut cursor = declaracao.walk();
        loop {
            let no = cursor.node();
            match no.kind() {
                "call_expression" => {
                    let mut funcao = no.child_by_field_name("function");
                    // `(pkg.F)(…)`
                    while funcao.is_some_and(|f| f.kind() == "parenthesized_expression") {
                        funcao = funcao.and_then(|f| f.named_child(0));
                    }
                    // `pkg.F[x](…)`
                    if funcao.is_some_and(|f| f.kind() == "index_expression") {
                        funcao = funcao.and_then(|f| f.child_by_field_name("operand"));
                    }
                    if let (Some(funcao), Some(argumentos)) = (funcao, no.child_by_field_name("arguments")) {
                        let mut cursor = argumentos.walk();
                        let quantos = argumentos.named_children(&mut cursor).filter(|a| !a.is_extra()).count();
                        if funcao.kind() == "identifier" && quantos >= MUITOS_ARGUMENTOS {
                            fonte.soltas.push(de(funcao));
                        }
                        chamados.insert(funcao.id(), quantos);
                        if quantos >= MUITOS_ARGUMENTOS {
                            receptores.extend(receptor(funcao).map(|r| r.id()));
                        }
                    }
                }
                "selector_expression" => {
                    let operando = no.child_by_field_name("operand").filter(|o| o.kind() == "identifier");
                    if let (Some(operando), Some(campo)) = (operando, no.child_by_field_name("field")) {
                        let (linha, coluna) = linhas.posicao(no.start_byte());
                        let argumentos = chamados.get(&no.id()).copied().unwrap_or(0);
                        let receptor = receptores.contains(&no.id());
                        fonte.usos.push(Uso { qualificador: de(operando), nome: de(campo), argumentos, linha, coluna, encoberto: false, receptor });
                    }
                }
                "qualified_type" => {
                    if let (Some(pacote), Some(nome)) = (no.child_by_field_name("package"), no.child_by_field_name("name")) {
                        let (linha, coluna) = linhas.posicao(no.start_byte());
                        let receptor = receptores.contains(&no.id());
                        fonte.usos.push(Uso { qualificador: de(pacote), nome: de(nome), argumentos: 0, linha, coluna, encoberto: false, receptor });
                    }
                }
                "parameter_declaration" | "variadic_parameter_declaration" | "var_spec" | "const_spec" | "type_parameter_declaration" | "type_spec" => {
                    let mut cursor = no.walk();
                    locais.extend(no.children_by_field_name("name", &mut cursor).map(de));
                }
                "short_var_declaration" | "range_clause" | "receive_statement" => {
                    if let Some(esquerda) = no.child_by_field_name("left") {
                        let mut cursor = esquerda.walk();
                        locais.extend(esquerda.named_children(&mut cursor).map(de));
                    }
                }
                "type_switch_statement" => {
                    if let Some(apelido) = no.child_by_field_name("alias") {
                        let mut cursor = apelido.walk();
                        locais.extend(apelido.named_children(&mut cursor).map(de));
                    }
                }
                _ => {}
            }
            if cursor.goto_first_child() {
                continue;
            }
            // O cursor não sobe além da declaração.
            if !proximo(&mut cursor) {
                break;
            }
        }
        for uso in &mut fonte.usos[inicio..] {
            uso.encoberto = locais.contains(&uso.qualificador);
        }
    }
}

/// O `x.T` de um `x.T.M(…)`, também escrito `(x.T).M`, `(*x.T).M` ou `x.T[A].M`; `None` no que não é essa forma.
fn receptor(funcao: Node) -> Option<Node> {
    let mut no = funcao.child_by_field_name("operand").filter(|_| funcao.kind() == "selector_expression")?;
    loop {
        no = match no.kind() {
            "selector_expression" | "qualified_type" => return Some(no),
            // Com dois argumentos de tipo, `x.T[A, B]` é lido como tipo.
            "parenthesized_expression" | "type_instantiation_expression" => no.named_child(0)?,
            "unary_expression" | "index_expression" => no.child_by_field_name("operand")?,
            _ => return None,
        };
    }
}

/// O caminho de um `import_spec`, sem as aspas ou as crases, e o byte em que ele começa. Uma string entre aspas não passa
/// de uma linha: a que passa é uma sem fim.
fn caminho_importado<'a>(texto: &'a str, spec: Node) -> Option<(usize, &'a str)> {
    let caminho = spec.child_by_field_name("path")?;
    let literal = &texto[caminho.byte_range()];
    let sem_fim = caminho.kind() == "interpreted_string_literal" && literal.contains('\n');
    let valor = literal.get(1..literal.len().checked_sub(1)?)?;
    (!sem_fim).then_some((caminho.start_byte(), valor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ide::saude::testes::{analisar, caminhos, modulo, nomes};
    use crate::ide::saude::Config;
    use crate::testutil::{write, Tmp};

    /// Projeto com o módulo `ex.com/app` na raiz.
    fn projeto(tag: &str, arquivos: &[(&str, &str)]) -> Tmp {
        let tmp = Tmp::new("orq-saude-go", tag);
        write(&tmp.0, "go.mod", "module ex.com/app\n\ngo 1.22\n");
        for (caminho, texto) in arquivos {
            write(&tmp.0, caminho, texto);
        }
        tmp
    }

    fn especificadores(texto: &str) -> Vec<String> {
        Go.extrair("m.go", texto).imports.into_iter().map(|i| i.especificador).collect()
    }

    #[test]
    fn pacote_com_onze_pacotes_internos_viola_o_acoplamento() {
        let linhas: String = (1..=11).map(|i| format!("\t\"ex.com/app/p{i:02}\"\n")).collect();
        let t = projeto("onze", &[("central/c.go", &format!("package central\n\nimport (\n{linhas})\n"))]);
        for i in 1..=11 {
            write(&t.0, &format!("p{i:02}/p.go"), "package p\n");
        }
        let r = analisar(&t.0, &Config::default());
        assert!(r.linguagem_suportada);
        assert_eq!(caminhos(&r), ["central"]);
        let a = &modulo(&r, "central").acoplamento;
        assert_eq!((a.valor, a.limite, a.viola), (11, 10, true));
        let primeira = &a.areas[0].dependencias[0];
        assert_eq!(primeira.modulo, "p01");
        let c = &primeira.citacoes[0];
        assert_eq!((c.arquivo.as_str(), c.linha, c.coluna, c.trecho.as_str()), ("central/c.go", 4, 2, "\"ex.com/app/p01\""));
        assert!(analisar(&t.0, &Config { limite: 11, ..Config::default() }).violacoes.is_empty());
    }

    #[test]
    fn grupos_que_nao_se_importam_violam_a_coesao() {
        // Os dois lados são subpacotes: arquivos direto em `m` seriam do mesmo pacote e ligariam tudo.
        let t = projeto(
            "grupos",
            &[
                ("m/a_nota/a.go", "package a\nimport \"ex.com/app/m/x_nota\"\n"),
                ("m/b_frete/b.go", "package b\nimport \"ex.com/app/m/y_frete\"\n"),
                ("m/x_nota/x.go", "package x\n"),
                ("m/y_frete/y.go", "package y\n"),
                ("m/c_nota/c.go", "package c\nimport \"ex.com/app/m/x_nota\"\n"),
                ("m/d_frete/d.go", "package d\nimport \"ex.com/app/m/y_frete\"\n"),
            ],
        );
        let r = analisar(&t.0, &Config::default());
        assert_eq!(caminhos(&r), ["m"]);
        let c = &modulo(&r, "m").coesao;
        assert!(c.avaliada && c.viola);
        assert_eq!(c.valor, 2);
        assert_eq!(c.componentes.iter().map(|c| nomes(c)).collect::<Vec<_>>(), [["m/x_nota/", "m/a_nota/", "m/c_nota/"], ["m/y_frete/", "m/b_frete/", "m/d_frete/"]]);
    }

    #[test]
    fn stdlib_e_terceiro_nao_contam() {
        let t = projeto(
            "fora",
            &[("m/a.go", "package m\nimport (\n\t\"fmt\"\n\t\"net/http\"\n\t\"github.com/x/y\"\n\t\"ex.com/appendice/z\"\n\t\"C\"\n)\n")],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        assert!(r.violacoes.is_empty());
        assert_eq!(r.diagnostico.dependencias_resolvidas, 0);
        assert!(r.diagnostico.nao_resolvidos.is_empty());
    }

    #[test]
    fn pacote_inexistente_nao_conta_e_deixa_a_coesao_sem_avaliar() {
        let t = projeto(
            "inexistente",
            &[
                ("m/a.go", "package m\nimport \"ex.com/app/m/x\"\nimport \"ex.com/app/lib\"\n"),
                ("m/b.go", "package m\nimport (\n\t\"ex.com/app/m/y\"\n\t\"ex.com/app/nada\"\n)\n"),
                ("m/x/x.go", "package x\n"),
                ("m/y/y.go", "package y\n"),
                ("lib/lib.go", "package lib\n"),
                ("vazia/leia.txt", "sem .go\n"),
                ("z/z.go", "package z\nimport \"ex.com/app/vazia\"\n"),
            ],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        // O acoplamento segue com o que resolveu; a coesão de `m`, que teria dois grupos, não é acusada.
        let m = modulo(&r, "m");
        assert!(!m.coesao.avaliada && !m.coesao.viola && m.coesao.componentes.is_empty());
        assert_eq!(m.acoplamento.valor, 1);
        assert_eq!(r.diagnostico.dependencias_resolvidas, 3);
        let nao: Vec<(&str, u32, &str)> = r.diagnostico.nao_resolvidos.iter().map(|n| (n.citacao.arquivo.as_str(), n.citacao.linha, &*n.motivo)).collect();
        assert_eq!(nao, [("m/b.go", 4, "pacote não encontrado"), ("z/z.go", 2, "pacote não encontrado")]);
        assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "m", "z"]);
    }

    #[test]
    fn import_em_comentario_ou_string_nao_conta() {
        let texto = concat!(
            "// import \"a\"\n",
            "/* import \"b\"\n",
            "import \"c\" */\n",
            "package m // import \"d\"\n",
            "import \"e\" // \"f\"\n",
            "import ( /* \"g\" */\n",
            "\t// \"h\"\n",
            "\t\"i\"\n",
            ")\n",
            // Strings e rune soltas antes da primeira declaração, onde a leitura ainda não parou.
            "'\"' \"import \\\"m\\\"\" `\nimport \"n\"\n`\n",
            "var s = \"import \\\"j\\\"\"\n",
            "var t = `\nimport \"k\"\n`\n",
            "func f() { _ = '\"'; _ = \"l\" }\n",
        );
        assert_eq!(especificadores(texto), ["e", "i"]);
        assert_eq!(especificadores("package m\n/* import \"a\""), Vec::<String>::new());
        // Grupo por fechar: o que vem da declaração seguinte não é import.
        assert_eq!(especificadores("import (\n\t\"a\"\nfunc f() { g(\"b\") }\n"), ["a"]);
        // Aspas sem fechar não levam o resto do arquivo, nem o que há depois delas na linha vira import.
        assert_eq!(especificadores("package m\nimport \"a\"\nimport \"b\nfunc f() { g(\"c\") }\n"), ["a"]);
        assert_eq!(especificadores("package m\n/\" import \"a\"\nimport \"b\"\n"), ["b"]);
    }

    #[test]
    fn grupo_com_aliases_e_string_crua() {
        let texto = "package m\r\n\r\nimport (\r\n\tn \"a\"\r\n\t_ \"b\"\r\n\t. \"c\"\r\n\t`d`; \"e\"\r\n)\r\nimport apelido `f`\r\nimport . \"g\"\r\n";
        let achados = Go.extrair("m.go", texto).imports;
        assert_eq!(achados.iter().map(|i| i.especificador.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d", "e", "f", "g"]);
        assert_eq!((achados[0].linha, achados[0].coluna, achados[0].trecho.as_str()), (4, 4, "n \"a\""));
        assert_eq!((achados[4].linha, achados[4].coluna, achados[4].trecho.as_str()), (7, 7, "`d`; \"e\""));
    }

    /// O `imports.go` do `caddy`: só registra os módulos.
    #[test]
    fn import_em_branco_conta_como_dependencia_e_nao_da_nome() {
        let t = projeto(
            "em-branco",
            &[
                ("padrao/imports.go", "package padrao\nimport (\n\t_ \"ex.com/app/a\"\n\t_ \"ex.com/app/b\"\n)\n"),
                ("a/a.go", "package a\n"),
                ("b/b.go", "package b\n"),
                ("usa/u.go", "package usa\nimport \"ex.com/app/a\"\nfunc f() { a.F() }\n"),
            ],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        let a = &modulo(&r, "padrao").acoplamento;
        assert_eq!(a.valor, 2);
        assert!(a.dependencias().all(|d| d.nomes.is_empty() && d.citacoes.len() == 1));
        // Só o par que usa o nome.
        assert_eq!(r.diagnostico.conascencia_de_nome.total, 1);
    }

    #[test]
    fn o_que_a_ferramenta_do_go_ignora_nao_se_le() {
        for ignorado in ["testdata/a.go", "m/testdata/x/a.go", "_rascunho/a.go", "m/.oculta/a.go", "m/_a.go", "m/.a.go"] {
            assert!(Go.ignora(ignorado), "{ignorado}");
        }
        // Só a pasta `testdata`, e o nome que só tem o `_` no meio.
        for lido in ["testdata.go", "meutestdata/a.go", "testdata2/a.go", "m/a_test.go", "m_n/a.go"] {
            assert!(!Go.ignora(lido), "{lido}");
        }

        let quebrado = "package x\nimport \"ex.com/app/nada\"\nimport \"ex.com/app/lib\"\nfunc f( {\n";
        let t = projeto(
            "ignorados",
            &[
                ("m/m.go", "package m\n"),
                ("m/testdata/x.go", quebrado),
                ("m/_antigo/y.go", quebrado),
                ("m/_z.go", quebrado),
                ("lib/lib.go", "package lib\n"),
                // Importar por extenso o que se ignora não conta nem vira dúvida.
                ("q/q.go", "package q\nimport \"ex.com/app/m/testdata\"\n"),
                // A pasta que só tem arquivo ignorado não é um pacote.
                ("so/_s.go", "package so\n"),
                ("p/p.go", "package p\nimport \"ex.com/app/so\"\n"),
            ],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        assert!(r.violacoes.is_empty(), "{:?}", caminhos(&r));
        let d = &r.diagnostico;
        assert_eq!((d.arquivos_analisados, d.dependencias_resolvidas), (4, 0));
        assert!(d.com_erro_de_sintaxe.is_empty(), "{:?}", d.com_erro_de_sintaxe);
        let nao: Vec<(&str, &str)> = d.nao_resolvidos.iter().map(|n| (n.citacao.arquivo.as_str(), &*n.motivo)).collect();
        assert_eq!(nao, [("p/p.go", "pacote não encontrado")]);
        assert_eq!(d.coesao_nao_avaliada, ["", "p"]);
    }

    /// O `redactor_config_test.go` do `traefik`: um `new(500)` apagava os nomes e as chamadas do arquivo inteiro.
    #[test]
    fn new_com_um_valor_nao_apaga_o_que_o_arquivo_usa() {
        let ui = "package ui\nimport \"ex.com/app/base\"\nfunc f() {\n\tp := new(500)\n\tq := new(base.Duracao(3)); base.Um(1, 2, 3, p)\n}\n";
        let t = projeto("new-valor", &[("base/b.go", "package base\ntype Duracao int\nfunc Um(a, b, c int, d *int) {}\n"), ("ui/ui.go", ui)]);
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        assert!(r.diagnostico.com_erro_de_sintaxe.is_empty());
        let ui = modulo(&r, "ui").acoplamento.dependencias().next().unwrap();
        assert_eq!(ui.nomes.iter().map(|n| (n.nome.as_str(), n.usos)).collect::<Vec<_>>(), [("Duracao", 1), ("Um", 1)]);
        assert_eq!(ui.posicoes.iter().map(|p| (p.funcao.as_str(), p.argumentos, p.linha, p.coluna)).collect::<Vec<_>>(), [("base.Um", 4, 5, 29)]);
    }

    #[test]
    fn so_o_new_com_valor_e_trocado_e_os_de_tipo_seguem_lidos() {
        let com_erro = |corpo: &str| Go.extrair("m.go", &format!("package m\nvar ação = {corpo}\n")).com_erro;
        // No mesmo arquivo, os de tipo, que trocados dariam erro.
        for tipo in ["new([]int)", "new(map[string]int)", "new(chan int)", "new(struct{ a int })", "new(func(int) string)", "new(*[2]a.T)", "new(a.T[int])"] {
            assert!(!com_erro(&format!("f({tipo}, \"é\", new(500))")), "{tipo}");
        }
        for valor in [
            "\"new(\"",
            "`)`",
            "')'",
            "'\\''",
            "\"\\\")\"",
            "/* ) */ 5",
            "-5",
            "int64(42)",
            "a.F(1)",
            "a.b.c",
            "T{p: new([]int), q: new(5)}",
            "T{p: new([]int)}",
            "[]byte(\"x\")",
            "func() *int { return new(int) }()",
        ] {
            assert!(!com_erro(&format!("[]any{{new([]int), new({valor}), new(T)}}")), "{valor}");
        }
        assert!(!com_erro("new (// )\n\t5)"));
        // O `new` dentro de texto ou de comentário e o de um método não são o da linguagem.
        assert_eq!(news_com_valor("x.new(5); a(\"new(5)\", `new(5)`) // new(5)\n/* new(5) */ renew(5) new(5"), Vec::<usize>::new());
        assert_eq!(news_com_valor("é new(5) + new(T) + new(T{new(int)})"), [3, 21]);
    }

    #[test]
    fn arquivo_com_new_de_valor_e_outro_erro_segue_lido_como_esta() {
        let texto = "package m\nfunc f() { g(new(500)) }\nfunc h( {\n";
        let arvore = super::analisar(texto).unwrap();
        assert!(arvore.root_node().has_error());
        assert_eq!(arvore.root_node().to_sexp(), arvore_de(texto.as_bytes()).unwrap().root_node().to_sexp());
    }

    #[test]
    fn caminho_do_modulo_no_go_mod() {
        assert_eq!(caminho_do_modulo("// module falso\nmodule ex.com/a // nota\n"), Some("ex.com/a".into()));
        assert_eq!(caminho_do_modulo("module \"ex.com/b\"\r\n"), Some("ex.com/b".into()));
        assert_eq!(caminho_do_modulo("module (\n\n\tex.com/c\n)\n"), Some("ex.com/c".into()));
        assert_eq!(caminho_do_modulo("go 1.22\n"), None);
        assert_eq!(caminho_do_modulo("modulex ex.com/d\n"), None);
    }

    #[test]
    fn o_modulo_mais_longo_vence_e_o_do_arquivo_no_empate() {
        let t = projeto(
            "varios",
            &[
                ("sub/go.mod", "module ex.com/app/lib\n"),
                ("sub/p/p.go", "package p\n"),
                ("lib/p/outro.txt", "o módulo da raiz não serve para `ex.com/app/lib`\n"),
                ("cmd/c.go", "package main\nimport \"ex.com/app/lib/p\"\n"),
                // Uma cópia com o mesmo caminho de módulo da raiz: cada lado importa o seu.
                ("copia/go.mod", "module ex.com/app\n"),
                ("copia/util/u.go", "package util\n"),
                ("copia/cmd/c.go", "package main\nimport \"ex.com/app/util\"\n"),
                ("util/u.go", "package util\n"),
                ("raiz/r.go", "package raiz\nimport \"ex.com/app/util\"\n"),
            ],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        let alvos = |caminho: &str| modulo(&r, caminho).acoplamento.dependencias().map(|d| d.modulo.clone()).collect::<Vec<_>>();
        assert_eq!(alvos("cmd"), ["sub/p"]);
        assert_eq!(alvos("copia/cmd"), ["copia/util"]);
        assert_eq!(alvos("raiz"), ["util"]);
        assert!(r.diagnostico.nao_resolvidos.is_empty());
    }
}
