//! A interface dos leitores de linguagem. A leitura tem duas etapas para a análise ser incremental: `extrair` acha os
//! imports no texto de um arquivo (o que fica em cache) e `resolver` diz para onde cada um aponta no projeto como ele
//! está agora. Entre as duas, `indexar` junta o que só se sabe olhando vários arquivos, e depois delas `ligacoes` diz o
//! que o arquivo usa de cada alvo, que é a matéria da conascência. O que saiu de um arquivo só se refaz quando ele muda
//! ou quando `vencidas` diz que algo de que dependeu (`consultas`) deixou de valer.
//!
//! **Até onde vai a garantia.** A rota é um crivo: na dúvida o leitor não acusa. O de Go só lê `import`, que diz o caminho
//! por extenso. O de Rust não tem o compilador: vale para código escrito de forma convencional e tem limites conhecidos
//! (macros que geram `mod` e `use` de longe, `cfg` que o leitor não avalia, nomes que só o compilador distingue e um
//! `use *` de fora que traga um nome igual ao de uma crate do projeto), listados no topo de `rust::nomes`. O
//! de TypeScript/JavaScript não tem o compilador nem a configuração do empacotador; os limites dele estão no topo de `ts`.
use super::caminho::{ate_a_raiz, nome_de, pasta_de};
use super::funcoes::{Funcoes, Gramatica};
use crate::ide::files;
use std::any::Any;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use tree_sitter::Node;

/// Um import como está escrito no arquivo, antes de resolver.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImportBruto {
    /// A partir de 1.
    pub linha: u32,
    /// A partir de 1, em unidades UTF-16, como as colunas da pesquisa.
    pub coluna: u32,
    /// O texto da linha, aparado.
    pub trecho: String,
    /// O que o import nomeia, no formato que o `resolver` do próprio leitor entende.
    pub especificador: String,
}

/// As linhas de um texto, para situar cada import sem varrer o arquivo de novo.
pub(crate) struct Linhas<'a> {
    texto: &'a str,
    /// O byte em que cada linha começa.
    inicios: Vec<usize>,
}

impl<'a> Linhas<'a> {
    pub(crate) fn de(texto: &'a str) -> Linhas<'a> {
        Linhas { texto, inicios: std::iter::once(0).chain(texto.match_indices('\n').map(|(i, _)| i + 1)).collect() }
    }

    /// A linha e a coluna do byte `em`, contadas como em `ImportBruto`.
    pub(crate) fn posicao(&self, em: usize) -> (u32, u32) {
        let linha = self.inicios.partition_point(|&i| i <= em);
        (linha as u32, self.texto[self.inicios[linha - 1]..em].encode_utf16().count() as u32 + 1)
    }

    /// O import cujo especificador começa no byte `em`.
    pub(crate) fn import(&self, em: usize, especificador: impl Into<String>) -> ImportBruto {
        let (linha, coluna) = self.posicao(em);
        let inicio = self.inicios[linha as usize - 1];
        let fim = self.inicios.get(linha as usize).map_or(self.texto.len(), |&i| i - 1);
        ImportBruto { linha, coluna, trecho: self.texto[inicio..fim].trim().to_string(), especificador: especificador.into() }
    }
}

/// Até quantos bytes se lê um arquivo de código, se o leitor não disser outro (`Leitor::teto_do_codigo`). É mais que o teto
/// do editor (`files::MAX_FILE`), que um teste grande ou um gerado passa: fora da análise, os imports dele somem sem a tela
/// avisar.
pub(crate) const TETO_DO_CODIGO: u64 = 4 * 1024 * 1024;

/// A partir de quantos argumentos posicionais uma chamada é conascência de posição.
pub(crate) const MUITOS_ARGUMENTOS: usize = 4;

/// Algo que um arquivo usa de outro, já resolvido. `alvo` é como em `Resolucao::Interna`; quem vê se ele cruza a
/// fronteira do módulo (e se está na análise) é o motor. Um `Resolucao::Pacote` vai como a pasta dele, e, de dentro
/// dela, não vai como alvo certo: não se sabe se ele cruza.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ligacao {
    /// O nome de um item do alvo, ou o do próprio módulo, e quantas vezes o arquivo o usa.
    Nome { alvo: String, nome: String, usos: usize },
    /// Uma chamada com `MUITOS_ARGUMENTOS` ou mais e destino certo.
    Chamada { alvo: String, funcao: String, argumentos: usize, linha: u32, coluna: u32 },
    /// Uma chamada dessas sem destino certo; `alvos` são os arquivos (ou pastas) por onde o nome pode passar, e `None`
    /// quando ele pode vir de qualquer lugar. Basta um deles cruzar a fronteira para ela contar como descartada.
    ChamadaIncerta { alvos: Option<Vec<String>> },
    /// Um import curinga do alvo: os nomes que ele traz não se sabem.
    Curinga { alvo: String },
    /// O mesmo que `Nome`, como a medida crua o segue até a definição (`cru`).
    Usado(Ponto),
    /// O mesmo que `Curinga`, para a medida crua: um por import, com o caminho até `TUDO`.
    Tudo(Ponto),
    /// O que o arquivo oferece a quem o usa: é por onde a medida crua segue.
    Oferta(Oferta),
}

/// O fim do caminho de um `use x::*`: tudo o que há ali, sem dizer nome nenhum.
pub(crate) const TUDO: &str = "*";

/// O que se escreve a partir de um lugar: `["m1", "carregar"]` no `m1::carregar()` de quem importou `m1` dali.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Ponto {
    /// Onde se definem nomes: um arquivo, em Rust com o módulo escrito nele (`arquivo::a::b`, que dois podem ter o mesmo
    /// nome no mesmo arquivo), ou um pacote, pela pasta com "/" no fim.
    pub lugar: String,
    /// Vazio é o próprio lugar.
    pub caminho: Vec<String>,
}

impl Ponto {
    /// Tudo o que há em `lugar`.
    pub(crate) fn tudo(lugar: String) -> Ponto {
        Ponto { lugar, caminho: vec![TUDO.to_string()] }
    }
}

/// Um nome que um lugar oferece.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Oferta {
    pub lugar: String,
    /// `None` é tudo o que há em `de`: `export * from`, `pub use x::*`.
    pub nome: Option<String>,
    /// O que ele repassa. `None` quando é definido ali, ou quando não se sabe de onde vem.
    pub de: Option<Ponto>,
    /// Se também passa a quem repassa por inteiro o lugar: não o `default` de um `export *`, nem o que não é `pub`.
    pub aberta: bool,
}

/// Para onde um import aponta.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Resolucao {
    /// Um arquivo do projeto, ou uma pasta escrita com "/" no fim (a raiz é só "/"), que é o pacote dela (ver
    /// `Leitor::resolver`).
    Interna(String),
    /// Um pacote do projeto, pela raiz dele (a pasta do manifesto; "" é a do projeto): sabe-se qual é e não qual
    /// arquivo, porque o que o manifesto aponta não existe (o build que não se fez). Para as pastas que não contêm quem
    /// importa junto com a raiz, o destino é certo no nível do pacote; de dentro dela, o arquivo pode estar em qualquer
    /// lugar, até na pasta de quem importa, e nada se conta (`medidas`).
    Pacote(String),
    /// Uma pasta citada de dentro dela (a de quem cita ou uma acima), como em `path.join(__dirname, '..')`: algo dela é
    /// usado e não se sabe o quê. Só a coesão dela fica em dúvida; não é dependência nem import não resolvido.
    CitadaDeDentro(String),
    /// Biblioteca ou stdlib: não conta.
    Externa,
    /// Pode ser do projeto e não se sabe o alvo: quem está acima do arquivo fica sem coesão avaliada. O texto é o motivo.
    NaoResolvida(Cow<'static, str>),
    /// Um recurso (um estilo, uma imagem) que uma página cita e de cujo nome o projeto não tem arquivo nenhum: não há
    /// ligação com o código a esconder, mas outra página que cite o mesmo nome pode ter em comum com esta o que ele é, e
    /// isso só o motor sabe, depois de resolver todas. O texto é o nome, ou o fim dele quando um marcador esconde o
    /// começo. Só as páginas a devolvem.
    RecursoAusente(String),
}

/// O que um leitor guardou para si: de um manifesto, de um arquivo ou do projeto. O tipo é só dele, e é por ele que volta.
pub(crate) type Preparado = Arc<dyn Any + Send + Sync>;

/// O que um leitor tirou de um arquivo: é o que fica em cache no lugar do conteúdo.
pub(crate) struct Extraido {
    /// Os imports, na ordem em que aparecem.
    pub imports: Vec<ImportBruto>,
    /// O que mais a resolução precisa saber do arquivo; vai para `Leitor::indexar`.
    pub dados: Option<Preparado>,
    /// A gramática não entendeu o arquivo por inteiro: pode haver chamada que não se leu.
    pub com_erro: bool,
    /// As funções dele e quanto cada uma decide.
    pub funcoes: Arc<Funcoes>,
}

impl From<Vec<ImportBruto>> for Extraido {
    fn from(imports: Vec<ImportBruto>) -> Extraido {
        Extraido { imports, dados: None, com_erro: false, funcoes: Arc::default() }
    }
}

/// Um leitor de uma linguagem. `extrair` e `preparar` rodam nas threads de leitura.
pub(crate) trait Leitor: Send + Sync {
    /// Extensões sem o ponto, em minúsculas.
    fn extensoes(&self) -> &'static [&'static str];

    /// Nomes (sem a pasta) dos manifestos que o leitor quer ler, em qualquer pasta.
    fn manifestos(&self) -> &'static [&'static str] {
        &[]
    }

    /// O que guardar do manifesto `caminho`; `None` quando não há nada. Só roda de novo quando o manifesto muda.
    fn preparar(&self, _caminho: &str, _texto: &str) -> Option<Preparado> {
        None
    }

    /// Diz se `caminho` é um manifesto deste leitor. Por padrão, o nome dele está em `manifestos`; quem os reconhece por
    /// um padrão de nome sobrescreve.
    fn e_manifesto(&self, caminho: &str) -> bool {
        self.manifestos().contains(&nome_de(caminho))
    }

    /// Até quantos bytes se lê o arquivo de código `caminho`, sempre em MiB inteiros, como o diagnóstico o mostra. Sobrescreve
    /// quem tem arquivos grandes que custam a ler e não dizem nada do projeto.
    fn teto_do_codigo(&self, _caminho: &str) -> u64 {
        TETO_DO_CODIGO
    }

    /// Até quantos bytes se lê o manifesto `caminho`. O padrão é o teto do editor; quem só tira nomes de um arquivo que
    /// passa dele (um lockfile) sobrescreve.
    fn teto_do_manifesto(&self, _caminho: &str) -> u64 {
        files::MAX_FILE
    }

    /// Os arquivos que os manifestos já lidos mandam ler também, qualquer que seja o nome deles (o `extends` de um
    /// `tsconfig`). O motor os lê, mesmo em pasta excluída, entrega-os ao `preparar` deste leitor e pergunta de novo, até
    /// não faltar nenhum.
    fn manifestos_referidos(&self, _projeto: &Projeto) -> Vec<String> {
        Vec::new()
    }

    /// Diz se um arquivo com a extensão do leitor não é código do projeto (uma biblioteca instalada nele): não é lido nem
    /// analisado.
    fn ignora(&self, _caminho: &str) -> bool {
        false
    }

    /// Os imports do arquivo e o que mais for preciso dele. O `caminho` diz a variante da linguagem (`.ts` e `.tsx`).
    fn extrair(&self, caminho: &str, texto: &str) -> Extraido;

    /// Entrega a `f` a árvore de um arquivo de código, para a conta por função (`funcoes`): a de uma versão antiga, que só
    /// está no Git, ou a de um arquivo que já se extraiu. Sem árvore, não chama `f`.
    fn ver_arvore(&self, _caminho: &str, _texto: &str, _f: &mut dyn FnMut(&Gramatica, Node)) {}

    /// Monta, uma vez por análise e antes de resolver, o que depende de vários arquivos de uma vez; volta em
    /// `Projeto::indice`. `arquivos` são os deste leitor com `dados`: os da análise que puderam ser lidos.
    fn indexar(&self, _arquivos: &[(&str, &Preparado)], _projeto: &Projeto) -> Option<Preparado> {
        None
    }

    /// Para onde aponta um import de `arquivo`.
    ///
    /// Um alvo pasta é o pacote: depender dele é depender dos arquivos de código deste leitor que estão diretamente nela
    /// e na análise, não os das subpastas; sem nenhum, o import fica não resolvido. Só se descarta a dependência do
    /// arquivo para ele mesmo: importar a própria pasta, ou uma acima, conta. Um import que chega a um arquivo de entrada
    /// (`index.ts`, `__init__.py`, `mod.rs`) deve apontar para o arquivo, não para a pasta dele, que acusaria ligação com
    /// os vizinhos. O leitor não precisa olhar as pastas excluídas: o motor descarta o que resolve para dentro delas.
    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao;

    /// O que `arquivo` usa de outros. `resolvidos[i]` é para onde o motor levou `lido.imports[i]`, já com os filtros dele:
    /// a conascência parte do mesmo lugar que o acoplamento. Vale a política de `resolver`: na dúvida, o nome não sai e a
    /// chamada é incerta.
    fn ligacoes(&self, _arquivo: &str, _lido: &Extraido, _resolvidos: &[Resolucao], _projeto: &Projeto) -> Vec<Ligacao> {
        Vec::new()
    }

    /// O que `resolver` e `ligacoes` consultaram de outros arquivos, nesta thread, desde a chamada anterior: senhas que
    /// só o leitor entende, para saber o que refazer quando algo muda.
    fn consultas(&self) -> Vec<u32> {
        Vec::new()
    }

    /// Com o `indexar` da análise anterior e o desta, as senhas que deixaram de valer porque os arquivos `mudados` (deste
    /// leitor) mudaram: quem consultou uma delas é refeito. `None` refaz todos os do leitor, e é a resposta de quem não
    /// sabe dizer. Manifesto mudado, arquivo novo ou apagado e outra configuração o motor já trata refazendo.
    fn vencidas(&self, _antes: Option<&Preparado>, _depois: Option<&Preparado>, _mudados: &[&str]) -> Option<HashSet<u32>> {
        None
    }

    /// Extensões (sem o ponto, em minúsculas) de arquivos que podem citar código da linguagem e que o leitor não lê, como um
    /// componente `.vue`. Havendo código do leitor na análise, a pasta de um deles e as de cima ficam sem coesão
    /// avaliada: o que ele cita pode ligar o que parece solto. O acoplamento não muda.
    fn citam_sem_ler(&self) -> &'static [&'static str] {
        &[]
    }

    /// Extensões (sem o ponto, em minúsculas) das páginas que citam código da linguagem, como o HTML. Havendo código do
    /// leitor na análise, cada uma passa por `extrair` e `resolver` como um arquivo dele, mas só une, nunca acusa: o que
    /// ela cita fica no mesmo grupo nas pastas que o contêm (e, com ele, a subpasta dela que já seja item ali), e um import
    /// seu não resolvido tira a coesão da pasta dela e das de cima. As que citam um mesmo `RecursoAusente` contam como
    /// uma só. Ela não é item de grupo nem conta em arquivos, acoplamento ou conascência; a que o código cita leva quem a
    /// cita ao que ela carrega.
    fn paginas(&self) -> &'static [&'static str] {
        &[]
    }

    /// Se o import de `arquivo` só usa o `alvo` (o de `Resolucao::Interna`) como dado, sem o carregar como código, como o
    /// `include_str!` de Rust: não é dependência, e só liga os dois na coesão, como o que uma página cita.
    fn so_liga(&self, _arquivo: &str, _import: &ImportBruto, _alvo: &str) -> bool {
        false
    }

    /// Diz se o manifesto que `preparar` guardou é o de um pacote, que é a fronteira da localidade.
    fn define_pacote(&self, _manifesto: &Preparado) -> bool {
        false
    }

    /// Diz se os arquivos de código diretamente numa mesma pasta formam um pacote implícito, usando-se sem import (como em
    /// Go). Na coesão da pasta eles contam sempre como ligados; sem isso, todo pacote pareceria um monte de ilhas.
    fn pacote_implicito(&self) -> bool {
        false
    }
}

/// Os arquivos do projeto e as pastas que os contêm, como `Projeto` os tem.
#[derive(Clone)]
pub(crate) struct Listagem {
    pub arquivos: Arc<HashSet<String>>,
    pub pastas: Arc<HashMap<String, Vec<String>>>,
}

/// O projeto como os leitores o veem para resolver: todos os arquivos listados, mesmo os das pastas excluídas (para a
/// exclusão não virar import não resolvido), as pastas e o que saiu dos manifestos.
pub(crate) struct Projeto {
    arquivos: Arc<HashSet<String>>,
    /// Os nomes dos arquivos diretos de cada pasta. Toda pasta que tem algo dentro tem uma entrada.
    pastas: Arc<HashMap<String, Vec<String>>>,
    manifestos: BTreeMap<String, Vec<Preparado>>,
    indices: Vec<Preparado>,
}

impl Projeto {
    pub(crate) fn novo<'a>(arquivos: impl IntoIterator<Item = &'a str>, manifestos: BTreeMap<String, Vec<Preparado>>) -> Projeto {
        let (mut todos, mut pastas) = (HashSet::new(), HashMap::<String, Vec<String>>::new());
        for arquivo in arquivos {
            let pasta = pasta_de(arquivo);
            for acima in ate_a_raiz(pasta) {
                if !pastas.contains_key(acima) {
                    pastas.insert(acima.to_string(), Vec::new());
                }
            }
            pastas.entry(pasta.to_string()).or_default().push(nome_de(arquivo).to_string());
            todos.insert(arquivo.to_string());
        }
        Projeto { arquivos: Arc::new(todos), pastas: Arc::new(pastas), manifestos, indices: Vec::new() }
    }

    /// Os arquivos e as pastas, para o leitor que precisa deles depois de resolver (um sistema de arquivos virtual).
    pub(crate) fn listagem(&self) -> Listagem {
        Listagem { arquivos: self.arquivos.clone(), pastas: self.pastas.clone() }
    }

    pub(crate) fn tem_arquivo(&self, caminho: &str) -> bool {
        self.arquivos.contains(caminho)
    }

    pub(crate) fn tem_pasta(&self, pasta: &str) -> bool {
        self.pastas.contains_key(pasta)
    }

    /// Os nomes dos arquivos diretos da pasta; vazio se ela não existe.
    pub(crate) fn arquivos_de(&self, pasta: &str) -> &[String] {
        self.pastas.get(pasta).map_or(&[], Vec::as_slice)
    }

    /// Os manifestos que o leitor guardou como `T`, com o caminho de cada um, em ordem de caminho.
    pub(crate) fn manifestos<T: 'static>(&self) -> impl Iterator<Item = (&str, &T)> {
        self.manifestos.iter().flat_map(|(caminho, guardados)| guardados.iter().filter_map(move |g| Some((caminho.as_str(), g.downcast_ref::<T>()?))))
    }

    pub(crate) fn guardar_indice(&mut self, indice: Preparado) {
        self.indices.push(indice);
    }

    /// O que um leitor montou em `indexar`.
    pub(crate) fn indice<T: 'static>(&self) -> Option<&T> {
        self.indices.iter().find_map(|i| i.downcast_ref::<T>())
    }
}
