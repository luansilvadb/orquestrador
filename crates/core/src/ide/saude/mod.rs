//! A saúde do código de um projeto: o que dá para tirar sem mudar o que ele faz. Sujeira é todo passo a mais entre o começo e
//! o mesmo resultado: o que ninguém usa, o que está escrito duas vezes, a função que decide demais e a conta que aloca à toa.
//!
//! O que sai daqui é uma lista de tarefas (`Item`), em quatro etapas (`Etapa`). Uma tarefa só entra com três condições: o
//! motor tem certeza (na dúvida, não mostra), há uma ação concreta, e ele mesmo vê quando ela foi feita, relendo o código. Por
//! isso ninguém marca nada como resolvido.
//!
//! O motor (`Analisador`) lê o disco e não tem interface: quem usa o chama de uma thread de fundo. O que outros programas já
//! sabem achar vem deles (`Ferramenta`), à parte, porque demoram mais.
mod apagar;
mod baixado;
mod caminho;
mod cargo;
mod clippy;
mod fallow;
mod ferramenta;
mod funcoes;
mod gofix;
mod grafo;
mod item;
mod leitura;
mod lingua;
mod mudancas;
mod nomes;
mod orfaos;
mod oxlint;
mod partida;
mod polir;
#[cfg(test)]
mod testes;

pub use cargo::largar_compilacao_parada;
pub use ferramenta::{Achados, Ferramenta};
pub use grafo::compilar;
pub use item::{em_ordem, texto_para_chat, Etapa, Item, Lugar};
pub(crate) use partida::Acompanhamento;
pub use partida::Partida;

use crate::ide::files;
use crate::ide::search::{self, reason_text, SkipReason};
use caminho::{ate_a_raiz, extensao, nome_de, pasta_de};
use funcoes::{nome_da_chave, Funcao, Funcoes};
use leitura::{carimbo, em_paralelo, ler, Carimbo};
use lingua::Lingua;
use nomes::Nomes;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A complexidade a partir da qual uma função é tarefa.
pub const COMPLEXIDADE: u32 = 15;

/// De quantas fichas, no mínimo, é uma função repetida: abaixo disto, juntar custa mais do que as cópias.
const FICHAS: u32 = 20;

/// Até quantos bytes se lê o que não é código.
const TETO_DO_TEXTO: u64 = 1024 * 1024;

/// Onde se guarda, na raiz do projeto, o código de terceiros copiado para dentro dele. Só na raiz: mais fundo, o nome pode ser
/// o de uma parte do próprio projeto.
const DE_TERCEIROS: [&str; 2] = ["vendor/", "third_party/"];

/// O que é teste, exemplo ou medição, pelo nome ou pela pasta em que está, sem diferenciar maiúsculas: não é o programa.
const MARCAS_DE_TESTE: [&str; 5] = [".test.", ".spec.", ".cy.", ".stories.", ".story."];
const FINS_DE_TESTE: [&str; 2] = ["_test.go", "_test.rs"];
const PASTAS_DE_TESTE: [&str; 12] = [
    "__tests__", "__mocks__", "__fixtures__", "__snapshots__", "tests", "test", "testdata", "fixtures", "e2e", "examples", "benches", "benchmarks",
];

/// O resultado de uma análise.
#[derive(Clone, Debug, PartialEq)]
pub struct Resultado {
    /// O que o motor achou, na ordem em que se resolve.
    pub itens: Vec<Item>,
    /// As ferramentas que este projeto pede, cada uma com a assinatura do que ela leria: a mesma, ela responderia o mesmo.
    pub ferramentas: Vec<(Ferramenta, u64)>,
    /// O que não se verificou, e por quê.
    pub ressalvas: Vec<String>,
    /// As decisões do projeto inteiro, fora dos testes. Dividir uma função não as diminui.
    pub decisoes: u32,
    pub tem_testes: bool,
    /// Todos os arquivos do projeto, em ordem: é o que as ferramentas recebem.
    pub arquivos: Arc<Vec<String>>,
    pub diagnostico: Diagnostico,
}

impl Resultado {
    /// Falso quando nenhum arquivo do projeto é de uma linguagem que se lê: não há o que julgar.
    pub fn linguagem_suportada(&self) -> bool {
        self.diagnostico.analisados > 0
    }
}

/// O que a análise fez, para o `xtask`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagnostico {
    /// Os arquivos de código, e quantos deles se leram nesta rodada.
    pub analisados: usize,
    pub lidos: usize,
    /// Os que não se puderam ler, com o motivo.
    pub pulados: Vec<(String, &'static str)>,
    pub tempos: Vec<(&'static str, Duration)>,
}

/// O que se guarda de um arquivo lido: nunca o conteúdo.
struct Guardado {
    /// `None` faz reler na próxima rodada: o arquivo não pôde ser lido, e isso pode passar sem ele mudar.
    carimbo: Option<Carimbo>,
    leitura: Result<Funcoes, SkipReason>,
}

/// Um arquivo de código que se leu.
#[derive(Clone, Copy)]
struct Lido<'a> {
    caminho: &'a str,
    lingua: Lingua,
    funcoes: &'a Funcoes,
    /// Só serve aos testes, ou foi escrito por um gerador: não há o que arrumar nele.
    fora: bool,
}

type Presentes = Vec<(String, Carimbo)>;

type Cache = HashMap<String, Guardado>;

/// Um arquivo a ler: o caminho, o carimbo e a linguagem. Sem ela, dele só se guardam as palavras.
type Pedido<'a> = (&'a str, Carimbo, Option<Lingua>);

/// O analisador de um projeto. Guarde um por projeto: cada análise só relê o que é novo ou mudou de tamanho ou data.
pub struct Analisador {
    dir: PathBuf,
    lidos: Cache,
    /// O que não é código, lido só quando é preciso saber se um nome aparece nele.
    textos: Cache,
    anterior: Option<(Presentes, Resultado)>,
}

impl Analisador {
    pub fn novo(dir: impl Into<PathBuf>) -> Analisador {
        Analisador { dir: dir.into(), lidos: Cache::new(), textos: Cache::new(), anterior: None }
    }

    /// Lista o projeto, lê o que mudou e refaz a lista. `progresso(lidos, total)` conta os arquivos a ler nesta rodada e roda
    /// nesta mesma thread. Demora o que o disco demorar: chame de uma thread de fundo.
    pub fn analisar(&mut self, mut progresso: impl FnMut(usize, usize)) -> Result<Resultado, String> {
        let inicio = Instant::now();
        let antes = self.anterior.take();
        let presentes = listar(&self.dir, antes.as_ref().map_or(&[], |(presentes, _)| presentes))?;
        let listagem = ("listagem", inicio.elapsed());
        if let Some((_, resultado)) = antes.filter(|(antes, _)| *antes == presentes && self.lidos.values().chain(self.textos.values()).all(|g| g.carimbo.is_some())) {
            let diagnostico = Diagnostico { lidos: 0, tempos: vec![listagem], ..resultado.diagnostico.clone() };
            self.anterior = Some((presentes, resultado.clone()));
            return Ok(Resultado { diagnostico, ..resultado });
        }

        let inicio = Instant::now();
        let codigo: Vec<Pedido> =
            presentes.iter().filter(|(rel, _)| !de_terceiros(rel)).map(|(rel, c)| (rel.as_str(), *c, Lingua::de(rel))).filter(|p| p.2.is_some()).collect();
        let lidos = atualizar(&self.dir, &mut self.lidos, &codigo, &mut progresso)?;
        let leitura = ("leitura", inicio.elapsed());

        let inicio = Instant::now();
        let mut resultado = self.julgar(&presentes, &codigo)?;
        resultado.diagnostico.lidos = lidos;
        resultado.diagnostico.tempos = vec![listagem, leitura, ("julgamento", inicio.elapsed())];
        self.anterior = Some((presentes, resultado.clone()));
        Ok(resultado)
    }

    fn julgar(&mut self, presentes: &Presentes, codigo: &[Pedido]) -> Result<Resultado, String> {
        let arquivos: Vec<String> = presentes.iter().map(|(rel, _)| rel.clone()).collect();
        let (mut lidos, mut pulados) = (Vec::with_capacity(codigo.len()), Vec::new());
        for &(caminho, _, lingua) in codigo {
            match (self.lidos.get(caminho).map(|g| &g.leitura), lingua) {
                (Some(Ok(funcoes)), Some(lingua)) => lidos.push(Lido { caminho, lingua, funcoes, fora: funcoes.gerado }),
                (Some(Err(motivo)), _) => pulados.push((caminho.to_string(), reason_text(*motivo))),
                _ => {}
            }
        }
        let arquivos_de_teste = marcar_testes(&mut lidos);

        let (mut itens, mut ressalvas) = (Vec::new(), Vec::new());
        // O uso pode estar justo no que não se leu.
        if let Some((rel, motivo)) = pulados.iter().find(|(rel, _)| Lingua::de(rel) == Some(Lingua::Rust)) {
            ressalvas.push(format!("{} não verificado em Rust: {rel} não foi lido ({motivo}).", Etapa::Apagar.nome()));
        } else {
            let candidatas = apagar::candidatas(&self.dir, &arquivos, &lidos);
            if !candidatas.is_empty() {
                let textos: Vec<Pedido> = presentes.iter().filter(|(rel, _)| extensao(rel) != "rs").map(|(rel, c)| (rel.as_str(), *c, None)).collect();
                atualizar(&self.dir, &mut self.textos, &textos, &mut |_, _| {})?;
                itens = apagar::sem_uso(candidatas, self.textos.values().filter_map(|g| g.leitura.as_ref().ok()).map(|f| &f.nomes));
            }
        }
        itens.extend(repetidas(&lidos));
        itens.extend(complexas(&self.dir, &lidos));

        let ha = |de: fn(Lingua) -> bool| lidos.iter().any(|l| !l.fora && de(l.lingua));
        let de_ts = ha(Lingua::e_ts);
        let de_rust = ha(|l| l == Lingua::Rust);
        let de_go = ha(|l| l == Lingua::Go);
        let mut ferramentas = Vec::new();
        let pedidas = [
            (Ferramenta::Fallow, de_ts),
            (Ferramenta::Tsc, de_ts),
            (Ferramenta::Rustc, de_rust),
            (Ferramenta::Go, de_go),
            (Ferramenta::Clippy, de_rust),
            (Ferramenta::GoFix, de_go),
            (Ferramenta::Oxlint, de_ts),
        ];
        for (ferramenta, pedida) in pedidas {
            if !pedida {
                continue;
            }
            if ferramenta.raizes(&arquivos).is_empty() {
                ressalvas.push(ferramenta.nao_verificada(&format!("falta o {}", ferramenta.manifesto())));
            } else {
                ferramentas.push((ferramenta, assinatura(ferramenta, presentes)));
            }
        }
        // Duas ferramentas podem cuidar do mesmo assunto.
        ressalvas.dedup();
        Ok(Resultado {
            itens,
            ferramentas,
            ressalvas,
            decisoes: lidos.iter().filter(|l| !l.fora).map(|l| l.funcoes.decisoes()).sum(),
            tem_testes: arquivos_de_teste || lidos.iter().any(|l| l.funcoes.funcoes.iter().any(|f| f.de_teste)),
            arquivos: Arc::new(arquivos),
            diagnostico: Diagnostico { analisados: codigo.len(), pulados, ..Diagnostico::default() },
        })
    }
}

/// Acerta o cache com os `pedidos`: descarta o que não está neles e lê, em paralelo, o que é novo ou mudou. Devolve quantos leu.
fn atualizar(dir: &Path, cache: &mut Cache, pedidos: &[Pedido], progresso: &mut impl FnMut(usize, usize)) -> Result<usize, String> {
    let vivos: HashSet<&str> = pedidos.iter().map(|p| p.0).collect();
    cache.retain(|rel, _| vivos.contains(rel.as_str()));
    let mut novos: Vec<&Pedido> = pedidos.iter().filter(|(rel, c, _)| cache.get(*rel).is_none_or(|g| g.carimbo != Some(*c))).collect();
    // Os maiores primeiro: um grande pego no fim deixaria as outras threads esperando por ele.
    novos.sort_by_key(|p| Reverse(p.1.tamanho()));
    let total = novos.len();
    progresso(0, total);
    let base = files::base_projeto(dir);
    let ler_um = |&&(rel, _, lingua): &&Pedido| {
        let texto = ler(dir, &base, rel, lingua.map_or(TETO_DO_TEXTO, Lingua::teto))?;
        let Some(lingua) = lingua else { return Ok(Funcoes::so_as_palavras(&texto)) };
        let arvore = lingua.analisar(&texto);
        let funcoes = arvore.map(|arvore| lingua.gramatica().funcoes(rel, &texto, arvore.root_node())).unwrap_or_default();
        Ok(Funcoes { gerado: gerado(&texto), ..funcoes })
    };
    let leituras = em_paralelo(&novos, ler_um, |feitos| progresso(feitos, total))?;
    for (&&(rel, carimbo, _), leitura) in novos.iter().zip(leituras) {
        let carimbo = (!matches!(leitura, Err(SkipReason::Unreadable))).then_some(carimbo);
        cache.insert(rel.to_string(), Guardado { carimbo, leitura });
    }
    Ok(total)
}

/// Se um gerador escreveu o arquivo, pela marca que ele deixa no começo: arrumá-lo não dura até a geração seguinte.
fn gerado(texto: &str) -> bool {
    texto.lines().take(10).any(|linha| linha.contains("@generated") || (linha.contains("generated") && linha.contains("DO NOT EDIT")))
}

fn de_terceiros(caminho: &str) -> bool {
    DE_TERCEIROS.iter().any(|pasta| caminho.starts_with(pasta))
}

/// Se o arquivo é teste, exemplo ou medição, pelo nome dele ou pela pasta em que está.
fn e_de_teste(arquivo: &str) -> bool {
    let nome = nome_de(arquivo).to_ascii_lowercase();
    MARCAS_DE_TESTE.iter().any(|marca| nome.contains(marca))
        || FINS_DE_TESTE.iter().any(|fim| nome.ends_with(fim))
        || nome == "tests.rs"
        || pasta_de(arquivo).split('/').any(|pasta| PASTAS_DE_TESTE.iter().any(|de_teste| pasta.eq_ignore_ascii_case(de_teste)))
}

/// Põe fora os arquivos de teste: pelo nome (`e_de_teste`), ou porque o `mod` que os declara só existe na compilação dos
/// testes. O `mod testes;` é `testes.rs` ou `testes/mod.rs`, e o que está em `testes/`. Diz se há algum.
fn marcar_testes(lidos: &mut [Lido]) -> bool {
    let modulos: HashSet<&str> = lidos.iter().flat_map(|l| &l.funcoes.modulos_de_teste).map(String::as_str).collect();
    let num_modulo = |arquivo: &str| arquivo.strip_suffix(".rs").is_some_and(|m| ate_a_raiz(m).any(|acima| modulos.contains(acima)));
    let mut ha = false;
    for lido in lidos {
        let de_teste = e_de_teste(lido.caminho) || num_modulo(lido.caminho);
        ha |= de_teste;
        lido.fora |= de_teste;
    }
    ha
}

/// As funções do programa que se entenderam por inteiro, cada uma com o arquivo, em ordem de caminho e de linha.
fn do_programa<'a>(lidos: &'a [Lido<'a>]) -> impl Iterator<Item = (&'a Lido<'a>, &'a Funcao)> {
    let inteiras = |l: &'a Lido<'a>| l.funcoes.funcoes.iter().filter(|f| !f.de_teste && !f.com_erro).map(move |f| (l, f));
    lidos.iter().filter(|l| !l.fora).flat_map(inteiras)
}

fn lugar(lido: &Lido, funcao: &Funcao) -> Lugar {
    Lugar { arquivo: lido.caminho.to_string(), linha: funcao.linha }
}

/// As funções escritas mais de uma vez, igual a igual, da que tem mais cópias à que tem menos. Só entram as livres: o método
/// é do tipo dele, e a de dentro de outra usa o que está em volta.
fn repetidas(lidos: &[Lido]) -> Vec<Item> {
    let mut grupos: HashMap<(Lingua, u64), Vec<(&Lido, &Funcao)>> = HashMap::new();
    for (lido, funcao) in do_programa(lidos).filter(|(_, f)| f.livre && f.fichas >= FICHAS) {
        // JavaScript e TypeScript são uma linguagem só para quem os junta.
        let lingua = if lido.lingua.e_ts() { Lingua::Ts } else { lido.lingua };
        grupos.entry((lingua, funcao.impressao)).or_default().push((lido, funcao));
    }
    grupos.retain(|_, copias| copias.len() > 1);
    let nomes = Nomes::de(lidos);
    let item = |copias: Vec<(&Lido, &Funcao)>| Item {
        etapa: Etapa::Juntar,
        nome: nome_da_chave(&copias[0].1.chave),
        lugares: copias.iter().map(|(lido, funcao)| lugar(lido, funcao)).collect(),
        nota: String::new(),
        ferramenta: None,
    };
    let mut itens: Vec<Item> = grupos.into_values().filter(|copias| nomes.os_mesmos(copias)).map(item).collect();
    itens.sort_by(|a, b| {
        let onde = |item: &Item| (item.lugares[0].arquivo.clone(), item.lugares[0].linha);
        b.lugares.len().cmp(&a.lugares.len()).then_with(|| onde(a).cmp(&onde(b)))
    });
    itens
}

/// As funções de `COMPLEXIDADE` ou mais, a começar pelas do arquivo que mais muda.
fn complexas(dir: &Path, lidos: &[Lido]) -> Vec<Item> {
    let mut achadas: Vec<(&Lido, &Funcao)> = do_programa(lidos).filter(|(_, f)| f.complexidade() >= COMPLEXIDADE).collect();
    if achadas.len() > 1 {
        let mudancas = mudancas::por_arquivo(dir);
        achadas.sort_by_key(|(l, f)| Reverse((mudancas.get(l.caminho).copied().unwrap_or(0), f.complexidade())));
    }
    let item = |(lido, funcao): (&Lido, &Funcao)| Item {
        etapa: Etapa::Simplificar,
        nome: nome_da_chave(&funcao.chave),
        lugares: vec![lugar(lido, funcao)],
        nota: format!("complexidade {}, meta abaixo de {COMPLEXIDADE}", funcao.complexidade()),
        ferramenta: None,
    };
    achadas.into_iter().map(item).collect()
}

/// O que muda quando muda algo que a ferramenta lê.
fn assinatura(ferramenta: Ferramenta, presentes: &Presentes) -> u64 {
    let mut conta = DefaultHasher::new();
    for arquivo in presentes.iter().filter(|(rel, _)| ferramenta.le(rel)) {
        arquivo.hash(&mut conta);
    }
    conta.finish()
}

/// Os arquivos do projeto e o carimbo de cada um. Os de `antes`, a lista da análise anterior, são carimbados enquanto se lista:
/// numa pasta grande, cada coisa é boa parte da rodada em que nada mudou.
fn listar(dir: &Path, antes: &[(String, Carimbo)]) -> Result<Presentes, String> {
    let (listados, adiantados) = std::thread::scope(|escopo| {
        let listados = escopo.spawn(|| search::listar(dir));
        let adiantados = em_paralelo(antes, |(rel, _)| carimbo(dir, rel), |_| {});
        (listados.join(), adiantados)
    });
    let listados = listados.map_err(|_| "Falha interna ao listar os arquivos do projeto.".to_string())??;
    // As duas listas estão em ordem.
    let mut adiantados = antes.iter().map(|(rel, _)| rel).zip(adiantados?).peekable();
    let mut carimbos: Vec<Option<Carimbo>> = listados
        .iter()
        .map(|rel| {
            while adiantados.next_if(|(a, _)| *a < rel).is_some() {}
            adiantados.next_if(|(a, _)| *a == rel).and_then(|(_, carimbo)| carimbo)
        })
        .collect();
    // O que é novo, e o que não estava lá quando se olhou (um salvamento no meio, por exemplo).
    let faltam: Vec<usize> = (0..listados.len()).filter(|&i| carimbos[i].is_none()).collect();
    for (&i, achado) in faltam.iter().zip(em_paralelo(&faltam, |&i| carimbo(dir, &listados[i]), |_| {})?) {
        carimbos[i] = achado;
    }
    Ok(listados.into_iter().zip(carimbos).filter_map(|(rel, c)| Some((rel, c?))).collect())
}
