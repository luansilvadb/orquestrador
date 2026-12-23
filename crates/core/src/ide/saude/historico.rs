//! Quanto cada função complexa muda, pelo Git: complexidade × mudança, a conta de Adam Tornhill para achar onde a
//! complexidade atrapalha o trabalho. O complexo em que ninguém mexe não aparece.
//!
//! Um commit muda uma função quando as fichas dela (a assinatura e o corpo) saem dele diferentes: formatar, comentar ou
//! mexer no resto do arquivo não conta. A função é seguida para trás mesmo quando troca de nome ou de arquivo, pelo quanto
//! o texto se parece com o de uma que sumiu no mesmo commit; por isso mudá-la de lugar não zera a conta. Quando nenhuma se
//! parece, foi ali que ela nasceu.
//!
//! O que cada commit fez é guardado: um commit não muda, e a rodada seguinte só lê os novos. Merges não contam, porque o
//! que trazem já está nos commits deles.
use super::calibragem;
use super::caminho::{excluido, pasta_de};
use super::funcoes::{self, nome_da_chave, ultimo_nome, Corpo};
use super::leitor::Leitor;
use super::leitura::{em_paralelo, ler};
use super::partida::Arquivos;
use super::{leitor_de, leitores, Complexa, Modulo, COMPLEXIDADE_MINIMA};
use crate::ide::{files, git};
use crate::proc::{self, Falha};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Quantos dias para trás se contam as mudanças.
pub const DIAS: u64 = 30;
/// Em quantos commits, no mínimo, uma função mudou para aparecer.
pub const MUDANCAS_MINIMAS: usize = 3;

/// Quanto o texto de duas funções tem de se parecer (`Corpo::semelhanca`) para uma ser a outra, já com o que o mesmo nome
/// soma.
const PARECIDA: f64 = 0.6;
const PELO_MESMO_NOME: f64 = 0.2;
/// Abaixo disto, a função que ficou com o nome é uma casca, e o corpo de antes pode ter ido para outra.
const CASCA: f64 = 0.3;

/// Quantas versões de arquivo um processo do Git entrega por vez, quantas ficam na memória juntas e de quantas em quantas se
/// procura para trás onde uma função surgiu.
const POR_PROCESSO: usize = 16;
const POR_FORNADA: usize = 1024;
const POR_BUSCA: usize = 64;

/// Quantas vezes se segue uma função de um lugar para outro atrás do nascimento: bem mais do que acontece.
const LUGARES: usize = 64;

const SEGUNDOS_DO_DIA: u64 = 86_400;

/// Uma função complexa e que muda.
#[derive(Clone, Debug, PartialEq)]
pub struct Quente {
    pub arquivo: String,
    /// A partir de 1.
    pub linha: u32,
    /// `Tipo::nome`.
    pub nome: String,
    pub complexidade: u32,
    /// Em quantos commits dos últimos `DIAS` ela mudou.
    pub mudancas: usize,
    pub nasceu: Nascimento,
}

impl Quente {
    /// O número que se compara com o corte (`Config::corte`).
    pub fn conta(&self) -> usize {
        self.complexidade as usize * self.mudancas
    }
}

/// Quando uma função apareceu no projeto, como dd/mm/aaaa.
#[derive(Clone, Debug, PartialEq)]
pub enum Nascimento {
    Em(String),
    /// O histórico começa aí, e ela já existia.
    AntesDe(String),
}

impl Nascimento {
    pub fn texto(&self) -> String {
        match self {
            Nascimento::Em(data) => format!("nasceu em {data}"),
            Nascimento::AntesDe(data) => format!("já existia em {data}"),
        }
    }
}

/// O que o histórico mostrou.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mudancas {
    /// Quantos commits do projeto há nos últimos `DIAS`.
    pub commits: usize,
    /// Da maior conta à menor; no empate, pelo caminho e pela linha.
    pub funcoes: Vec<Quente>,
}

/// Por que não há histórico para contar.
#[derive(Clone, Debug, PartialEq)]
pub enum SemHistorico {
    SemGit,
    ForaDeRepositorio,
    SemCommits,
    /// O clone é raso, e o começo dele está dentro dos últimos `DIAS`.
    Raso,
    /// O clone é parcial: os commits estão aqui, e o conteúdo deles não.
    Parcial,
    Falha(String),
}

impl SemHistorico {
    /// O motivo, para completar uma frase.
    pub fn texto(&self) -> String {
        match self {
            SemHistorico::SemGit => "o Git não foi encontrado".into(),
            SemHistorico::ForaDeRepositorio => "a pasta não está num repositório Git".into(),
            SemHistorico::SemCommits => "o repositório ainda não tem commits".into(),
            SemHistorico::Raso => format!("o clone é raso e não traz os últimos {DIAS} dias de histórico"),
            SemHistorico::Parcial => "o clone é parcial e não traz o conteúdo dos commits".into(),
            SemHistorico::Falha(motivo) => motivo.clone(),
        }
    }
}

/// O que o diagnóstico diz desta conta. `complexas` é quantas funções passam da complexidade, mudem ou não.
pub fn diagnostico_das_funcoes(complexas: usize, cruzamento: Result<&Mudancas, &SemHistorico>) -> String {
    let historico = match cruzamento {
        Ok(m) => format!("Commits nos últimos {DIAS} dias: {}\nFunções que passam do limite: {}\n", m.commits, m.funcoes.len()),
        Err(motivo) => format!("Histórico do Git não lido: {}\n", motivo.texto()),
    };
    format!("Funções de complexidade {COMPLEXIDADE_MINIMA} ou mais, mudem ou não: {complexas}\n{historico}")
}

impl From<String> for SemHistorico {
    fn from(motivo: String) -> SemHistorico {
        SemHistorico::Falha(motivo)
    }
}

/// As pastas a mostrar: as de `violacoes`, cada uma com as funções que estão nela (não as das subpastas), e depois as que só
/// aparecem pelas funções, da que tem a maior conta à que tem a menor.
pub fn com_funcoes(violacoes: &[Modulo], funcoes: &[Quente]) -> Vec<Modulo> {
    let mut modulos = violacoes.to_vec();
    for funcao in funcoes {
        let pasta = pasta_de(&funcao.arquivo);
        match modulos.iter_mut().find(|m| m.caminho == pasta) {
            Some(modulo) => modulo.funcoes.push(funcao.clone()),
            None => modulos.push(Modulo::so_com(pasta, funcao.clone())),
        }
    }
    modulos
}

/// O arquivo e a chave de uma função.
pub(super) type Lugar = (String, String);

/// Um arquivo numa ponta de um commit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Versao {
    caminho: String,
    /// `None` é a do disco.
    blob: Option<String>,
}

/// Um arquivo que um commit tocou, antes e depois dele; sem uma das pontas, foi criado ou apagado.
#[derive(Clone, Debug, PartialEq)]
struct Par {
    antes: Option<Versao>,
    depois: Option<Versao>,
}

#[derive(Clone, Debug, PartialEq)]
struct Commit {
    id: String,
    /// dd/mm/aaaa, na hora desta máquina.
    data: String,
    pares: Vec<Par>,
}

/// De onde veio uma função que um commit não deixou igual.
#[derive(Clone, Debug, PartialEq)]
enum Vinda {
    Mudou,
    Nasceu,
    De { lugar: Lugar, mudou: bool },
}

/// Um arquivo depois de um commit.
#[derive(Debug, Default)]
struct Tocado {
    /// O nome de antes, quando o Git diz que ele foi renomeado.
    antes: Option<String>,
    /// Pela chave; as que continuaram iguais não estão aqui.
    funcoes: HashMap<String, Vinda>,
}

/// O que um commit fez às funções, por arquivo, pelo nome depois dele.
type Feito = HashMap<String, Tocado>;

type Corpos<'a> = HashMap<&'a Versao, Vec<Corpo>>;

/// Os commits contados, e até onde.
struct Janela {
    cabeca: String,
    /// Em segundos desde 1970, no começo de um dia: a janela anda uma vez por dia.
    desde: u64,
    commits: Vec<Commit>,
    /// O último commit antes dela; `None` quando o projeto é mais novo que ela.
    base: Option<String>,
    /// Onde um clone raso foi cortado.
    cortes: HashSet<String>,
}

/// O que se pediu na última rodada: igual, a resposta é a mesma.
#[derive(PartialEq)]
struct Pedido {
    cabeca: String,
    desde: u64,
    complexas: Vec<Complexa>,
    corte: Corte,
}

/// A partir de que conta uma função aparece.
#[derive(Clone, PartialEq)]
enum Corte {
    Fixo(usize),
    /// O que deixa a lista no tamanho certo (`calibragem::corte`), já com estas pastas nela.
    Calibrado(BTreeSet<String>),
}

/// O histórico de um projeto. Guarde um por projeto, como o `Analisador`.
pub struct Historico {
    dir: PathBuf,
    leitores: Vec<Box<dyn Leitor>>,
    janela: Option<Janela>,
    /// Pelo id do commit; só os da janela.
    feitos: HashMap<String, Feito>,
    /// Das funções que já existiam na `base` da janela.
    nascimentos: HashMap<Lugar, Nascimento>,
    /// Com o corte usado.
    anterior: Option<(Pedido, usize, Mudancas)>,
}

impl Historico {
    pub fn novo(dir: impl Into<PathBuf>) -> Historico {
        Historico { dir: dir.into(), leitores: leitores(), janela: None, feitos: HashMap::new(), nascimentos: HashMap::new(), anterior: None }
    }

    /// Das funções `complexas` (`Resultado::complexas`), as que mudaram em `MUDANCAS_MINIMAS` commits ou mais e cuja conta
    /// chega a `corte`. A primeira vez lê todos os commits da janela, o que pode levar segundos: chame de uma thread de
    /// fundo, depois de mostrar o que não depende disto.
    pub fn cruzar(&mut self, complexas: &[Complexa], corte: usize) -> Result<Mudancas, SemHistorico> {
        self.cruzar_com(complexas, Corte::Fixo(corte)).map(|(_, mudancas)| mudancas)
    }

    /// `cruzar` com o corte que deixa a lista com até dez pastas, contadas as `mostradas`, que já estão nela. Ele vem junto.
    pub fn cruzar_calibrado(&mut self, complexas: &[Complexa], mostradas: BTreeSet<String>) -> Result<(usize, Mudancas), SemHistorico> {
        self.cruzar_com(complexas, Corte::Calibrado(mostradas))
    }

    fn cruzar_com(&mut self, complexas: &[Complexa], corte: Corte) -> Result<(usize, Mudancas), SemHistorico> {
        let cabeca = self.cabeca()?;
        let hoje = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / SEGUNDOS_DO_DIA);
        let desde = hoje.saturating_sub(DIAS) * SEGUNDOS_DO_DIA;
        let pedido = Pedido { cabeca, desde, complexas: complexas.to_vec(), corte };
        if let Some((_, corte, resposta)) = self.anterior.as_ref().filter(|(antes, ..)| *antes == pedido) {
            return Ok((*corte, resposta.clone()));
        }
        self.atualizar(&pedido.cabeca, desde)?;
        let (corte, funcoes) = self.quentes(complexas, &pedido.corte)?;
        let resposta = Mudancas { commits: self.janela.as_ref().map_or(0, |j| j.commits.len()), funcoes };
        self.anterior = Some((pedido, corte, resposta.clone()));
        Ok((corte, resposta))
    }

    /// O commit atual.
    pub(super) fn cabeca(&self) -> Result<String, SemHistorico> {
        match proc::git_falha(&self.dir, &["rev-parse", "--verify", "HEAD"]) {
            Ok(id) => Ok(id.trim().to_string()),
            Err(Falha::Ausente(_)) => Err(SemHistorico::SemGit),
            Err(Falha::Erro(_)) => Err(match git::modo(&self.dir)? {
                git::Modo::Repo | git::Modo::RepoAbove(_) => SemHistorico::SemCommits,
                git::Modo::NoRepo => SemHistorico::ForaDeRepositorio,
                git::Modo::NoGit => SemHistorico::SemGit,
            }),
        }
    }

    /// Põe a janela e o que cada commit dela fez em dia.
    fn atualizar(&mut self, cabeca: &str, desde: u64) -> Result<(), SemHistorico> {
        if self.janela.as_ref().is_some_and(|j| j.cabeca == cabeca && j.desde == desde) {
            return Ok(());
        }
        let commits = self.log(&[cabeca, &format!("--since=@{desde}"), "--no-merges", "-M"], ".")?;
        let cortes = cortes_do_raso(&self.dir)?;
        if commits.iter().any(|c| cortes.contains(&c.id)) {
            return Err(SemHistorico::Raso);
        }
        // Uma pasta que o repositório de cima não versiona não tem histórico, e não um histórico parado.
        if commits.is_empty() && proc::git_saida(&self.dir, &["ls-files", "--", "."])?.is_empty() {
            return Err(SemHistorico::ForaDeRepositorio);
        }
        let base = proc::git_saida(&self.dir, &["rev-list", "-1", &format!("--until=@{}", desde.saturating_sub(1)), cabeca])?;
        let base = Some(base.trim().to_string()).filter(|b| !b.is_empty());

        let daqui: HashSet<&str> = commits.iter().map(|c| c.id.as_str()).collect();
        self.feitos.retain(|id, _| daqui.contains(id.as_str()));
        let faltam: Vec<&Commit> = commits.iter().filter(|c| !self.feitos.contains_key(&c.id)).collect();
        for fornada in fornadas(&faltam) {
            let corpos = self.corpos(fornada.iter().flat_map(|c| &c.pares))?;
            let feitos = em_paralelo(fornada, |c| (c.id.clone(), feito(&c.pares, &corpos)), |_| {})?;
            self.feitos.extend(feitos);
        }
        if self.janela.as_ref().is_none_or(|j| j.base != base) {
            self.nascimentos.clear();
        }
        self.janela = Some(Janela { cabeca: cabeca.to_string(), desde, commits, base, cortes });
        Ok(())
    }

    /// O corte usado e as funções que chegam a ele.
    fn quentes(&mut self, complexas: &[Complexa], corte: &Corte) -> Result<(usize, Vec<Quente>), SemHistorico> {
        let Some(janela) = &self.janela else { return Ok((calibragem::CORTE_MINIMO, Vec::new())) };
        let no_disco = self.no_disco("HEAD", &complexas.iter().map(|c| c.arquivo.as_str()).collect())?;
        let mut achadas: Vec<(&Complexa, Vivida)> = Vec::new();
        for c in complexas {
            // O que está só no disco ainda não é mudança, mas pode já ter dado outro lugar à função.
            let gravada = viver((c.arquivo.clone(), c.chave.clone()), [(&no_disco, "")]);
            if gravada.nasceu.is_some() {
                continue;
            }
            let commits = janela.commits.iter().filter_map(|c| Some((self.feitos.get(&c.id)?, c.data.as_str())));
            let vivida = viver(gravada.lugar, commits);
            if vivida.mudancas >= MUDANCAS_MINIMAS {
                achadas.push((c, vivida));
            }
        }
        let conta = |(c, vivida): &(&Complexa, Vivida)| c.complexidade as usize * vivida.mudancas;
        let corte = match corte {
            Corte::Fixo(corte) => *corte,
            Corte::Calibrado(mostradas) => calibragem::corte(achadas.iter().map(|a| (pasta_de(&a.0.arquivo), conta(a))).collect(), mostradas),
        };
        achadas.retain(|a| conta(a) >= corte);
        // As que já existiam antes da janela: procurar custa, e o achado vale enquanto a base for a mesma.
        let antigas = achadas.iter().filter(|(_, v)| v.nasceu.is_none()).map(|(_, v)| &v.lugar);
        let faltam: Vec<&Lugar> = antigas.filter(|lugar| !self.nascimentos.contains_key(*lugar)).collect::<HashSet<_>>().into_iter().collect();
        let nascimentos = em_paralelo(&faltam, |lugar| self.nascimento(lugar, janela), |_| {})?;
        for (lugar, nascimento) in faltam.into_iter().zip(nascimentos) {
            self.nascimentos.insert(lugar.clone(), nascimento?);
        }
        let mut quentes = Vec::with_capacity(achadas.len());
        for (c, vivida) in achadas {
            let nasceu = match vivida.nasceu {
                Some(data) => Nascimento::Em(data),
                None => self.nascimentos[&vivida.lugar].clone(),
            };
            quentes.push(Quente {
                arquivo: c.arquivo.clone(),
                linha: c.linha,
                nome: nome_da_chave(&c.chave),
                complexidade: c.complexidade,
                mudancas: vivida.mudancas,
                nasceu,
            });
        }
        quentes.sort_by(|a, b| b.conta().cmp(&a.conta()).then_with(|| (&a.arquivo, a.linha).cmp(&(&b.arquivo, b.linha))));
        Ok((corte, quentes))
    }

    /// O que o disco tem de diferente de `commit`, como se fosse um commit só; vazio quando nenhum dos `arquivos` está
    /// diferente.
    fn no_disco(&self, commit: &str, arquivos: &HashSet<&str>) -> Result<Feito, SemHistorico> {
        self.feito_se_tocam(&self.diferentes(commit)?, arquivos)
    }

    /// O que os `pares`, juntos como um commit só, fizeram às funções; vazio, sem ler as versões, quando nenhum dos
    /// `arquivos` está na ponta de depois deles.
    fn feito_se_tocam(&self, pares: &[Par], arquivos: &HashSet<&str>) -> Result<Feito, SemHistorico> {
        if !pares.iter().any(|p| p.depois.as_ref().is_some_and(|v| arquivos.contains(v.caminho.as_str()))) {
            return Ok(Feito::new());
        }
        let corpos = self.corpos(pares)?;
        Ok(feito(pares, &corpos))
    }

    /// Os arquivos do disco que não são os de `commit`, com os que o Git ainda não acompanha.
    fn diferentes(&self, commit: &str) -> Result<Vec<Par>, SemHistorico> {
        let diferentes = ["diff", "--raw", "-z", "-M", "--no-abbrev", "--relative", "--no-color", commit, "--", "."];
        let mut pares = ler_pares(&mut em_campos(&proc::git_bytes(&self.dir, &diferentes)?).peekable());
        for depois in pares.iter_mut().filter_map(|p| p.depois.as_mut()) {
            depois.blob = None;
        }
        let fora_do_git = proc::git_saida(&self.dir, &["ls-files", "-z", "--others", "--exclude-standard", "--", "."])?;
        pares.extend(fora_do_git.split_terminator('\0').map(|caminho| Par { antes: None, depois: Some(Versao { caminho: caminho.to_string(), blob: None }) }));
        Ok(pares)
    }

    /// Os caminhos, dos dois lados, do que no disco não é o que está em `commit`.
    pub(super) fn mexidos(&self, commit: &str) -> Result<BTreeSet<String>, SemHistorico> {
        let pares = self.diferentes(commit)?;
        Ok(pares.into_iter().flat_map(|p| p.antes.into_iter().chain(p.depois)).map(|v| v.caminho).collect())
    }

    /// Onde estava em `commit` cada uma das funções `lugares` do disco que lá tinha outro nome ou outro arquivo.
    pub(super) fn origens(&self, commit: &str, lugares: &[Lugar]) -> Result<HashMap<Lugar, Lugar>, SemHistorico> {
        let feito = self.no_disco(commit, &lugares.iter().map(|l| l.0.as_str()).collect())?;
        let origem = |lugar: &Lugar| {
            let vivida = viver(lugar.clone(), [(&feito, "")]);
            (vivida.nasceu.is_none() && vivida.lugar != *lugar).then(|| (lugar.clone(), vivida.lugar))
        };
        Ok(lugares.iter().filter_map(origem).collect())
    }

    /// Das funções `lugares` do disco, as que já havia em `commit` dentro das `pastas` (prefixos, como os de `excluido`).
    /// Do que mudou desde ele, o que está fora delas não entra: a que veio de lá conta como nascida depois.
    pub(super) fn ja_havia(&self, commit: &str, pastas: &[String], lugares: &[Lugar]) -> Result<HashSet<Lugar>, SemHistorico> {
        let mut pares = self.diferentes(commit)?;
        for par in &mut pares {
            par.antes.take_if(|v| !excluido(pastas, &v.caminho));
            par.depois.take_if(|v| !excluido(pastas, &v.caminho));
        }
        let feito = self.feito_se_tocam(&pares, &lugares.iter().map(|l| l.0.as_str()).collect())?;
        Ok(lugares.iter().filter(|&lugar| viver(lugar.clone(), [(&feito, "")]).nasceu.is_none()).cloned().collect())
    }

    /// Os arquivos de código que havia em `commit` e o tamanho de cada um.
    pub(super) fn arquivos_em(&self, commit: &str) -> Result<Arquivos, SemHistorico> {
        let saida = proc::git_bytes(&self.dir, &["ls-tree", "-r", "-l", "-z", commit])?;
        // `modo tipo id tamanho<tab>caminho`, com o tamanho alinhado à direita.
        let de = |linha: String| {
            let (dados, caminho) = linha.split_once('\t')?;
            leitor_de(&self.leitores, caminho)?;
            Some((caminho.to_string(), dados.rsplit(' ').next()?.parse().ok()?))
        };
        Ok(em_campos(&saida).filter_map(de).collect::<BTreeMap<_, _>>())
    }

    /// Dos `commits`, os que estão noutra linha da história: fora do passado de `cabeca` e ainda ao alcance de algum branch
    /// ou tag. O que ninguém alcança foi reescrito (`commit --amend`, rebase), e o que ele fez continua no que o substituiu.
    pub(super) fn noutra_linha(&self, cabeca: &str, commits: &BTreeSet<&str>) -> Result<BTreeSet<String>, SemHistorico> {
        let alcancados = |de: &BTreeSet<&str>, fora: &[&str]| -> Result<BTreeSet<String>, SemHistorico> {
            if de.is_empty() {
                return Ok(BTreeSet::new());
            }
            let args = [&["rev-list", "--ignore-missing"], &de.iter().copied().collect::<Vec<_>>()[..], &["--not"], fora].concat();
            let saida = proc::git_saida(&self.dir, &args)?;
            Ok(saida.lines().filter(|id| de.contains(id)).map(String::from).collect())
        };
        let fora = alcancados(commits, &[cabeca])?;
        // O stash guarda o commit em que nasceu, mesmo depois de reescrito.
        let soltos = alcancados(&fora.iter().map(String::as_str).collect(), &["--exclude=refs/stash", "--all"])?;
        Ok(fora.difference(&soltos).cloned().collect())
    }

    /// Se `cabeca` está no passado de algum dos `commits`.
    pub(super) fn e_passado(&self, cabeca: &str, commits: &BTreeSet<String>) -> Result<bool, SemHistorico> {
        let commits: Vec<&str> = commits.iter().map(String::as_str).collect();
        Ok(!commits.is_empty() && proc::git_saida(&self.dir, &[&["rev-list", "-1", cabeca, "--not"], &commits[..]].concat())?.is_empty())
    }

    /// Quando nasceu a função que estava em `lugar` na base da janela.
    fn nascimento(&self, lugar: &Lugar, janela: &Janela) -> Result<Nascimento, SemHistorico> {
        let mut lugar = lugar.clone();
        // O dia mais antigo em que se sabe que ela já existia.
        let mut vista = janela.commits.last().map_or(String::new(), |c| c.data.clone());
        let mut ponta = janela.base.clone();
        for _ in 0..LUGARES {
            let Some(de) = ponta.take() else { break };
            let versoes = self.log(&[&de, "--no-merges", "--no-renames"], &lugar.0)?;
            let Some(surgiu) = self.onde_surgiu(&versoes, &lugar.1, &mut vista)? else { break };
            if janela.cortes.contains(&surgiu.id) {
                break;
            }
            // Ali ela é nova no arquivo: pelo commit inteiro se sabe se veio de outro. Do que ele criou só interessa ela.
            let inteiro = self.log(&["-1", &surgiu.id, "-M"], ".")?;
            let dela = |p: &&Par| p.antes.is_some() || p.depois.as_ref().is_some_and(|v| v.caminho == lugar.0);
            let pares: Vec<Par> = inteiro.iter().flat_map(|c| &c.pares).filter(dela).cloned().collect();
            let corpos = self.corpos(&pares)?;
            let vivida = viver(lugar.clone(), [(&feito(&pares, &corpos), surgiu.data.as_str())]);
            if let Some(data) = vivida.nasceu {
                return Ok(Nascimento::Em(data));
            }
            if vivida.lugar == lugar {
                break;
            }
            lugar = vivida.lugar;
            ponta = Some(format!("{}^", surgiu.id));
        }
        Ok(Nascimento::AntesDe(vista))
    }

    /// A versão mais nova de `versoes` (da mais nova à mais velha, de um arquivo só) em que a função `chave` está e antes da
    /// qual não estava. `vista` fica com o dia da mais velha em que ela está.
    fn onde_surgiu<'a>(&self, versoes: &'a [Commit], chave: &str, vista: &mut String) -> Result<Option<&'a Commit>, SemHistorico> {
        for parte in versoes.chunks(POR_BUSCA) {
            let corpos = self.corpos(parte.iter().flat_map(|c| &c.pares))?;
            let tem = |v: &Option<Versao>| v.as_ref().and_then(|v| corpos.get(v)).is_some_and(|c| c.iter().any(|c| c.chave == chave));
            // A versão sem ela pode ser de outro ramo: não diz que ela ainda não existia.
            for commit in parte.iter().filter(|c| c.pares.iter().any(|p| tem(&p.depois))) {
                vista.clone_from(&commit.data);
                if !commit.pares.iter().any(|p| tem(&p.antes)) {
                    return Ok(Some(commit));
                }
            }
        }
        Ok(None)
    }

    /// Os commits de `args` que tocam `caminho`, do mais novo ao mais velho.
    fn log(&self, args: &[&str], caminho: &str) -> Result<Vec<Commit>, SemHistorico> {
        // O `log.follow` de quem usa trocaria os nomes dos arquivos.
        let sempre = ["--raw", "-z", "--no-follow", "--no-abbrev", "--relative", "--no-color", "--no-show-signature", "--date=format-local:%d/%m/%Y"];
        let args = [&["log"], args, &sempre, &["--format=%x01%H %cd", "--", caminho]].concat();
        Ok(ler_log(&proc::git_bytes(&self.dir, &args)?))
    }

    /// Os textos das funções de cada versão de arquivo de código em `pares`.
    fn corpos<'a>(&self, pares: impl IntoIterator<Item = &'a Par>) -> Result<Corpos<'a>, SemHistorico> {
        let e_codigo = |v: &&Versao| leitor_de(&self.leitores, &v.caminho).is_some_and(|i| !self.leitores[i].ignora(&v.caminho));
        let versoes = pares.into_iter().flat_map(|p| p.antes.iter().chain(&p.depois)).filter(e_codigo);
        let versoes: Vec<&Versao> = versoes.collect::<HashSet<_>>().into_iter().collect();
        let lotes: Vec<&[&Versao]> = versoes.chunks(POR_PROCESSO).collect();
        let mut corpos = Corpos::new();
        for lote in em_paralelo(&lotes, |lote| self.ler_versoes(lote), |_| {})? {
            corpos.extend(lote?);
        }
        Ok(corpos)
    }

    fn ler_versoes<'a>(&self, versoes: &[&'a Versao]) -> Result<Vec<(&'a Versao, Vec<Corpo>)>, SemHistorico> {
        let ids: Vec<&str> = versoes.iter().filter_map(|v| v.blob.as_deref()).collect();
        let mut objetos = proc::git_objetos(&self.dir, &ids)?.into_iter();
        let base = files::base_projeto(&self.dir);
        let mut lidas = Vec::with_capacity(versoes.len());
        for &versao in versoes {
            let Some(leitor) = leitor_de(&self.leitores, &versao.caminho).map(|i| &self.leitores[i]) else { continue };
            let texto = match versao.blob {
                Some(_) => {
                    let bytes = objetos.next().flatten().ok_or(SemHistorico::Parcial)?;
                    String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string()
                }
                None => ler(&self.dir, &base, &versao.caminho, leitor.teto_do_codigo(&versao.caminho)).unwrap_or_default(),
            };
            lidas.push((versao, funcoes::corpos(leitor.as_ref(), &versao.caminho, &texto)));
        }
        Ok(lidas)
    }
}

/// O que se sabe de uma função depois de a seguir por alguns commits.
struct Vivida {
    /// Onde ela estava antes deles, ou onde nasceu.
    lugar: Lugar,
    mudancas: usize,
    /// A data do commit em que nasceu, se foi num deles.
    nasceu: Option<String>,
}

/// Segue a função que está em `lugar` pelos `commits`, cada um com a data, do mais novo ao mais velho.
fn viver<'a>(mut lugar: Lugar, commits: impl IntoIterator<Item = (&'a Feito, &'a str)>) -> Vivida {
    let mut mudancas = 0;
    for (feito, data) in commits {
        let Some(tocado) = feito.get(&lugar.0) else { continue };
        match tocado.funcoes.get(&lugar.1) {
            Some(Vinda::Nasceu) => return Vivida { lugar, mudancas, nasceu: Some(data.to_string()) },
            Some(Vinda::De { lugar: de, mudou }) => {
                mudancas += usize::from(*mudou);
                lugar = de.clone();
            }
            ficou => {
                mudancas += usize::from(ficou.is_some());
                if let Some(antes) = &tocado.antes {
                    lugar.0.clone_from(antes);
                }
            }
        }
    }
    Vivida { lugar, mudancas, nasceu: None }
}

/// O que um commit fez às funções dos arquivos em `pares`.
fn feito(pares: &[Par], corpos: &Corpos) -> Feito {
    let de = |v: &Option<Versao>| v.as_ref().and_then(|v| corpos.get(v)).map_or(&[][..], Vec::as_slice);
    let mut feito = Feito::new();
    let (mut sumidas, mut novas) = (Vec::new(), Vec::new());
    for par in pares {
        let (havia, ha) = (de(&par.antes), de(&par.depois));
        let por_chave = |corpos: &'_ [Corpo]| corpos.iter().enumerate().map(|(i, c)| (c.chave.clone(), i)).collect::<HashMap<_, _>>();
        let (onde_havia, onde_ha) = (por_chave(havia), por_chave(ha));
        if let Some(antes) = &par.antes {
            let saiu = |c: &&Corpo| onde_ha.get(&c.chave).is_none_or(|&i| ha[i].texto != c.texto && ha[i].semelhanca(c) < CASCA);
            sumidas.extend(havia.iter().filter(saiu).map(|c| (antes.caminho.as_str(), c)));
        }
        let Some(depois) = &par.depois else { continue };
        let antes = par.antes.as_ref().map(|v| &v.caminho).filter(|&caminho| *caminho != depois.caminho).cloned();
        let mut tocado = Tocado { antes, funcoes: HashMap::new() };
        for corpo in ha {
            match onde_havia.get(&corpo.chave) {
                None => novas.push((depois.caminho.as_str(), corpo)),
                Some(&i) if havia[i].texto != corpo.texto => {
                    tocado.funcoes.insert(corpo.chave.clone(), Vinda::Mudou);
                }
                Some(_) => {}
            }
        }
        feito.insert(depois.caminho.clone(), tocado);
    }
    for (caminho, nova) in novas {
        let vinda = origem(nova, &sumidas).map_or(Vinda::Nasceu, |(de, velha)| Vinda::De {
            lugar: (de.to_string(), velha.chave.clone()),
            mudou: velha.texto != nova.texto,
        });
        if let Some(tocado) = feito.get_mut(caminho) {
            tocado.funcoes.insert(nova.chave.clone(), vinda);
        }
    }
    feito
}

/// Das funções que sumiram num commit, a mais parecida com `nova`, se for parecida o bastante para ser ela.
fn origem<'a>(nova: &Corpo, sumidas: &[(&'a str, &'a Corpo)]) -> Option<(&'a str, &'a Corpo)> {
    let nome = ultimo_nome(&nova.chave);
    let parecenca = |velha: &Corpo| {
        let bonus = if ultimo_nome(&velha.chave) == nome { PELO_MESMO_NOME } else { 0. };
        // De tamanhos assim diferentes, nem vale comparar.
        let ainda_pode = nova.proporcao(velha) + bonus >= PARECIDA;
        ainda_pode.then(|| nova.semelhanca(velha) + bonus).filter(|&p| p >= PARECIDA)
    };
    let parecidas = sumidas.iter().filter_map(|&(caminho, velha)| Some((parecenca(velha)?, caminho, velha)));
    parecidas.max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, caminho, velha)| (caminho, velha))
}

/// Os commits em grupos seguidos de até `POR_FORNADA` arquivos, ou de um só, se ele passa disso: o que se lê de um grupo sai
/// da memória antes do seguinte, e o que commits seguidos têm em comum se lê uma vez.
fn fornadas<'a, 'b>(commits: &'a [&'b Commit]) -> Vec<&'a [&'b Commit]> {
    let (mut fornadas, mut inicio, mut arquivos) = (Vec::new(), 0, 0);
    for (i, commit) in commits.iter().enumerate() {
        arquivos += commit.pares.len();
        if arquivos > POR_FORNADA && i > inicio {
            fornadas.push(&commits[inicio..i]);
            (inicio, arquivos) = (i, commit.pares.len());
        }
    }
    fornadas.extend((inicio < commits.len()).then(|| &commits[inicio..]));
    fornadas
}

/// Os commits em que um clone raso foi cortado: eles parecem criar tudo o que já existia. Vazio num clone inteiro.
fn cortes_do_raso(dir: &Path) -> Result<HashSet<String>, SemHistorico> {
    let resposta = proc::git_saida(dir, &["rev-parse", "--is-shallow-repository", "--git-path", "shallow"])?;
    let Some(("true", arquivo)) = resposta.trim().split_once('\n').map(|(raso, arquivo)| (raso.trim(), arquivo)) else { return Ok(HashSet::new()) };
    let cortes = std::fs::read_to_string(dir.join(arquivo)).map_err(|e| format!("não foi possível ler onde o clone raso começa: {e}"))?;
    Ok(cortes.lines().map(|l| l.trim().to_string()).collect())
}

/// Os campos de uma saída `-z` do Git.
fn em_campos(saida: &[u8]) -> impl Iterator<Item = String> + '_ {
    saida.split(|&b| b == 0).map(|campo| String::from_utf8_lossy(campo).trim_start_matches('\n').to_string())
}

/// O `git log --raw -z` com `--format=%x01%H %cd`.
fn ler_log(saida: &[u8]) -> Vec<Commit> {
    let mut campos = em_campos(saida).peekable();
    let mut commits = Vec::new();
    while let Some(campo) = campos.next() {
        if let Some((id, data)) = campo.strip_prefix('\u{1}').and_then(|c| c.split_once(' ')) {
            commits.push(Commit { id: id.to_string(), data: data.to_string(), pares: ler_pares(&mut campos) });
        }
    }
    commits
}

/// As linhas `:modo modo blob blob estado` e os caminhos delas, até o que não é uma. Só entram as pontas que são arquivos:
/// link e submódulo não têm código.
fn ler_pares(campos: &mut std::iter::Peekable<impl Iterator<Item = String>>) -> Vec<Par> {
    let mut pares = Vec::new();
    while let Some(linha) = campos.next_if(|campo| campo.starts_with(':')) {
        let partes: Vec<&str> = linha.trim_start_matches(':').split(' ').collect();
        let [modo_antes, modo_depois, blob_antes, blob_depois, estado] = partes[..] else { continue };
        let Some(antes) = campos.next() else { break };
        let depois = if estado.starts_with(['R', 'C']) { campos.next() } else { Some(antes.clone()) };
        let Some(depois) = depois else { break };
        let ponta = |modo: &str, blob: &str, caminho: String| modo.starts_with("100").then(|| Versao { caminho, blob: Some(blob.to_string()) });
        pares.push(Par { antes: ponta(modo_antes, blob_antes, antes), depois: ponta(modo_depois, blob_depois, depois) });
    }
    pares
}

#[cfg(test)]
mod testes;
