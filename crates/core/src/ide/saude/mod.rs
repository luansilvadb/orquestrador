//! A saúde estrutural de um projeto: acoplamento e coesão de cada pasta, a partir dos imports que o leitor de cada
//! linguagem acha, e a conascência que qualifica o acoplamento. A rota é um crivo: o que ela mostra tem de ser verdade; na
//! dúvida, não mostra. Ela só relata: não julga nem sugere correção.
//!
//! O motor lê o disco e não tem interface: quem usa o chama de uma thread de fundo.
mod acoplamento;
mod assunto;
mod caminho;
mod conascencia;
mod cru;
mod decisoes;
mod diagnostico;
mod funcoes;
mod go;
mod historico;
mod julgamento;
mod leitor;
mod leitura;
mod medidas;
mod partida;
mod rust;
#[cfg(test)]
mod testes;
#[cfg(test)]
mod testes_acoplamento;
#[cfg(test)]
mod testes_assunto;
#[cfg(test)]
mod testes_chamadas;
#[cfg(test)]
mod testes_coesao;
#[cfg(test)]
mod testes_conascencia;
#[cfg(test)]
mod testes_cru;
#[cfg(test)]
mod testes_incremental;
mod texto;
mod ts;

pub use conascencia::{Conascencia, Contagem, Dupla, Forma, Localidade, Nome, Par, Posicao};
pub use decisoes::COMPLEXIDADE_MINIMA;
pub use diagnostico::{Diagnostico, NaoResolvido, Pulado};
pub use historico::{
    com_funcoes, diagnostico_das_funcoes, Historico, Mudancas, Nascimento, Quente, SemHistorico, DIAS, MUDANCAS_MINIMAS,
};
pub(crate) use partida::Acompanhamento;
pub use texto::texto_para_chat;

use crate::ide::files;
use crate::ide::search::{self, reason_text, SkipReason};
use caminho::{alfabetica, ate_a_raiz, nome_de, pasta_de};
use conascencia::Registro;
use cru::Cruas;
use julgamento::{Cena, Julgado};
use leitor::{Extraido, Leitor, Preparado, Projeto};
use leitura::{carimbo, em_paralelo, ler, Carimbo};
use medidas::Aresta;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// O que o usuário ajusta na rota.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// De quantas áreas de fora (`Area`) uma pasta pode depender sem violar o acoplamento.
    pub limite: usize,
    /// A conta (complexidade × mudanças) a partir da qual uma função aparece (`Historico::cruzar`). Como o limite, é uma
    /// escolha do projeto, e não uma medida do que é ruim.
    pub corte: usize,
    /// Pastas fora da análise, como prefixos terminados em "/".
    pub excluidas: Vec<String>,
}

impl Default for Config {
    fn default() -> Config {
        Config { limite: 10, corte: 100, excluidas: Vec::new() }
    }
}

/// O resultado de uma análise.
#[derive(Clone, Debug, PartialEq)]
pub struct Resultado {
    /// Só os módulos que a rota mostra, na ordem dela (`medidas::violacoes`).
    pub violacoes: Vec<Modulo>,
    /// Falso quando nenhum arquivo do projeto tem extensão de algum leitor: não há o que julgar.
    pub linguagem_suportada: bool,
    /// As funções de `COMPLEXIDADE_MINIMA` ou mais, fora dos testes: só aparecem as que também mudam, e isso quem diz é o
    /// `Historico`.
    pub complexas: Vec<Complexa>,
    pub diagnostico: Diagnostico,
}

/// Uma função complexa.
#[derive(Clone, Debug, PartialEq)]
pub struct Complexa {
    pub arquivo: String,
    /// A partir de 1.
    pub linha: u32,
    /// O nome dela no arquivo, com o tipo e o trait.
    pub chave: String,
    pub complexidade: u32,
}

/// Uma pasta do projeto com as suas medidas.
#[derive(Clone, Debug, PartialEq)]
pub struct Modulo {
    /// Relativo à raiz do projeto, com "/"; "" é a raiz.
    pub caminho: String,
    pub acoplamento: Acoplamento,
    pub coesao: Coesao,
    /// As funções complexas que mudam e estão diretamente nela. A análise a deixa vazia: quem a preenche é `com_funcoes`.
    pub funcoes: Vec<Quente>,
}

impl Modulo {
    /// Uma pasta que só aparece pelas funções: as outras medidas vêm zeradas, e não medidas.
    fn so_com(pasta: &str, funcao: Quente) -> Modulo {
        Modulo {
            caminho: pasta.to_string(),
            acoplamento: Acoplamento { valor: 0, limite: 0, viola: false, areas: Vec::new(), comuns: Vec::new() },
            coesao: Coesao::nao_avaliada(),
            funcoes: vec![funcao],
        }
    }
}

/// Acoplamento eferente: de quantas áreas de fora os arquivos da pasta (e das subpastas) dependem. O que é comum ao
/// projeto não conta (`acoplamento`).
#[derive(Clone, Debug, PartialEq)]
pub struct Acoplamento {
    /// Quantas são as `areas`.
    pub valor: usize,
    pub limite: usize,
    pub viola: bool,
    /// As que contam. Numa violação: outro pacote antes do mesmo; em cada grupo, quem tem Posição, depois o maior grau de
    /// Nome, depois o caminho. Sem violação: da mais citada à menos, empate pelo caminho.
    pub areas: Vec<Area>,
    /// As áreas de que a pasta depende e que ficam fora da conta por serem comuns ao projeto, em ordem alfabética.
    pub comuns: Vec<String>,
}

impl Acoplamento {
    /// As pastas de fora das áreas que contam, na ordem delas.
    pub fn dependencias(&self) -> impl Iterator<Item = &Dependencia> + Clone {
        self.areas.iter().flat_map(|a| &a.dependencias)
    }
}

/// Um pedaço do projeto de que se depende: um nível abaixo do que ele tem em comum com a pasta que depende, ou a própria
/// pasta de que se depende quando ela está acima. É o que se conta.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    /// A pasta que a delimita; "" é a raiz.
    pub caminho: String,
    /// As pastas de que se depende dentro dela (ou ela mesma), ordenadas como as áreas.
    pub dependencias: Vec<Dependencia>,
}

/// Um módulo de fora e o que liga a pasta a ele.
#[derive(Clone, Debug, PartialEq)]
pub struct Dependencia {
    /// A pasta de que se depende; "" é a raiz.
    pub modulo: String,
    /// Uma por par (arquivo, alvo), em ordem de arquivo e de posição nele.
    pub citacoes: Vec<Citacao>,
    /// De outro pacote para algum dos arquivos que o citam.
    pub localidade: Localidade,
    /// Só nas violações de acoplamento: as chamadas, da de mais argumentos à de menos.
    pub posicoes: Vec<Posicao>,
    /// Só nas violações de acoplamento: os nomes, do mais usado ao menos usado. O grau é quantos são.
    pub nomes: Vec<Nome>,
}

/// Onde um import está escrito.
#[derive(Clone, Debug, PartialEq)]
pub struct Citacao {
    pub arquivo: String,
    /// A partir de 1.
    pub linha: u32,
    /// A partir de 1, em unidades UTF-16, como as colunas da pesquisa.
    pub coluna: u32,
    /// O texto da linha, aparado.
    pub trecho: String,
}

/// Coesão: quantos grupos de itens (filhos diretos da pasta) que não dependem uns dos outros há nela. Mais de um viola.
/// Os arquivos de um pacote implícito (Go) e os de mesmo nome-base estão sempre no mesmo grupo. Teste, story e o que não é
/// código não formam grupo (`medidas`). Grupos de nome em comum são um só, e o que não tem um não conta (`assunto`).
#[derive(Clone, Debug, PartialEq)]
pub struct Coesao {
    /// Falso quando há dúvida sobre algum import de dentro da pasta: então não viola e o resto vem vazio.
    pub avaliada: bool,
    /// Quantos componentes.
    pub valor: usize,
    pub viola: bool,
    /// Grupos com o mínimo de itens de código que contam (`medidas::MINIMO_DE_ITENS`) e com nome em comum, do maior ao
    /// menor, cada um com os acompanhantes; em cada um, o mais citado dos que contam vem primeiro.
    pub componentes: Vec<Vec<Item>>,
    /// As palavras que dizem o assunto de cada componente, na ordem deles, da mais frequente à menos. Nunca é vazia.
    pub marcas: Vec<Vec<String>>,
    /// Itens que dependem de algo (ou de que algo depende), ou o arquivo único de um pacote implícito, e que não chegam a
    /// grupo (sozinhos, em par, com ou sem os acompanhantes) ou são de um grupo sem nome em comum. Não contam.
    pub isolados: Vec<Item>,
}

impl Coesao {
    fn nao_avaliada() -> Coesao {
        Coesao { avaliada: false, valor: 0, viola: false, componentes: Vec::new(), marcas: Vec::new(), isolados: Vec::new() }
    }
}

/// Um filho direto de um módulo.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Relativo à raiz do projeto, com "/".
    pub caminho: String,
    pub pasta: bool,
}

/// O que se guarda de um arquivo lido: nunca o conteúdo, só o que o leitor tirou dele.
struct Guardado<T> {
    /// `None` faz reler na próxima rodada: o arquivo não pôde ser lido, e isso pode passar sem ele mudar.
    carimbo: Option<Carimbo>,
    leitura: Result<T, SkipReason>,
}

impl<T> Guardado<T> {
    fn novo(carimbo: Carimbo, leitura: Result<T, SkipReason>) -> Guardado<T> {
        Guardado { carimbo: (!matches!(leitura, Err(SkipReason::Unreadable))).then_some(carimbo), leitura }
    }

    /// Se os dois recusaram o arquivo pelo mesmo motivo: relido assim (o ilegível, a cada rodada), nada mudou.
    fn mesma_recusa(&self, outro: &Guardado<T>) -> bool {
        matches!((&self.leitura, &outro.leitura), (Err(a), Err(b)) if a == b)
    }
}

/// Um arquivo a ler nesta rodada: código ou página de um leitor, ou manifesto (`leitor` vazio).
struct Pedido<'a> {
    caminho: &'a str,
    carimbo: Carimbo,
    leitor: Option<usize>,
    pagina: bool,
}

enum Lido {
    Codigo(Result<Extraido, SkipReason>),
    Manifesto(Result<Vec<Preparado>, SkipReason>),
}

/// O que fica de uma análise para a seguinte reaproveitar.
struct Anterior {
    /// Os prefixos das pastas excluídas.
    excluidas: Vec<String>,
    limite: usize,
    /// Todos os arquivos que havia, em ordem. Iguais eles e as excluídas, os de código são os mesmos e na mesma ordem.
    presentes: Vec<String>,
    /// O `indexar` de cada leitor.
    indices: Vec<Option<Preparado>>,
    /// Um por arquivo de código da análise, na ordem deles.
    julgados: Vec<Julgado>,
    /// Um por página (`Leitor::paginas`), na ordem delas.
    paginas: Vec<Julgado>,
    resultado: Resultado,
    /// Só quando pedidas (`analisar_com_cruas`): a tela não as usa.
    cruas: Option<Arc<Cruas>>,
}

/// O que a leitura de uma rodada trouxe.
struct Atualizacao {
    lidos: usize,
    /// Que parte do tempo das threads foi de disco (o resto foi de parsing).
    parte_do_disco: f64,
    /// Os arquivos de código cuja leitura pode não ser a de antes.
    mudados: HashSet<String>,
    /// Os leitores com algum manifesto cuja leitura pode não ser a de antes.
    manifestos_mudados: HashSet<usize>,
}

/// O analisador de um projeto. Guarde um por projeto: cada análise só relê o que é novo ou mudou de tamanho ou data, e
/// só julga de novo o que isso pode ter mudado.
pub struct Analisador {
    dir: PathBuf,
    leitores: Vec<Box<dyn Leitor>>,
    codigo: HashMap<String, Guardado<Extraido>>,
    /// As páginas (`Leitor::paginas`), à parte do código: não são arquivos dele.
    paginas: HashMap<String, Guardado<Extraido>>,
    manifestos: HashMap<String, Guardado<Vec<Preparado>>>,
    /// Os manifestos que outros mandam ler (`Leitor::manifestos_referidos`), e de qual leitor são.
    referidos: HashMap<String, usize>,
    anterior: Option<Anterior>,
}

impl Analisador {
    pub fn novo(dir: impl Into<PathBuf>) -> Analisador {
        Analisador::com_leitores(dir, leitores())
    }

    fn com_leitores(dir: impl Into<PathBuf>, leitores: Vec<Box<dyn Leitor>>) -> Analisador {
        Analisador { dir: dir.into(), leitores, codigo: HashMap::new(), paginas: HashMap::new(), manifestos: HashMap::new(), referidos: HashMap::new(), anterior: None }
    }

    /// Lista o projeto, lê o que mudou e acerta a resolução e as medidas com isso. `progresso(lidos, total)` conta os
    /// arquivos a ler nesta rodada e roda nesta mesma thread. Demora o que o disco demorar: chame de uma thread de fundo.
    pub fn analisar(&mut self, config: &Config, progresso: impl FnMut(usize, usize)) -> Result<Resultado, String> {
        self.rodar(config, false, progresso)
    }

    /// `analisar` e as medidas cruas da mesma leitura.
    fn analisar_com_cruas(&mut self, config: &Config) -> Result<(Resultado, Arc<Cruas>), String> {
        let resultado = self.rodar(config, true, |_, _| {})?;
        // A rodada que deu certo sempre as deixa ali.
        Ok((resultado, self.anterior.as_ref().and_then(|a| a.cruas.clone()).unwrap_or_default()))
    }

    fn rodar(&mut self, config: &Config, com_cruas: bool, mut progresso: impl FnMut(usize, usize)) -> Result<Resultado, String> {
        let mut relogio = Instant::now();
        let mut fase = |nome: &'static str| -> (&'static str, Duration) {
            let inicio = std::mem::replace(&mut relogio, Instant::now());
            (nome, relogio - inicio)
        };
        let mut diagnostico = Diagnostico::default();

        let antes = self.anterior.as_ref().map_or(&[][..], |a| &a.presentes);
        let (listados, carimbos) = listar_e_carimbar(&self.dir, antes)?;
        let presentes: Vec<(&str, Carimbo)> = listados.iter().zip(carimbos).filter_map(|(rel, c)| Some((rel.as_str(), c?))).collect();
        diagnostico.tempos.push(fase("listagem"));

        // A exclusão tira da análise (não é origem, alvo, item, módulo nem manifesto); para resolver, o arquivo continua
        // existindo.
        let excluidas = prefixos(&config.excluidas);
        let excluido = |caminho: &str| excluidas.iter().any(|p| caminho.starts_with(p.as_str()));
        let ativos: Vec<(&str, Carimbo)> = presentes.iter().copied().filter(|(rel, _)| !excluido(rel)).collect();
        let codigo: Vec<(&str, Carimbo, usize)> = (ativos.iter())
            .filter_map(|&(rel, c)| Some((rel, c, self.leitor_de(rel)?)))
            .filter(|&(rel, _, leitor)| !self.leitores[leitor].ignora(rel))
            .collect();
        let paginas = self.paginas_de(&ativos, &codigo);
        // Os referidos já conhecidos entram desde o começo, para não serem relidos à toa; estes valem mesmo em pasta
        // excluída, porque quem os estende pode não estar nela.
        let mut manifestos: Vec<(&str, Carimbo)> = (presentes.iter().copied())
            .filter(|&(rel, _)| self.referidos.contains_key(rel) || (!excluido(rel) && self.eh_manifesto(rel)))
            .collect();
        let mut lido = self.atualizar(&codigo, &paginas, &manifestos, &mut progresso)?;
        let (_, leitura) = fase("leitura");
        let disco = leitura.mul_f64(lido.parte_do_disco);
        diagnostico.tempos.push(("leitura de disco", disco));
        diagnostico.tempos.push(("parsing", leitura.saturating_sub(disco)));

        // Daqui em diante a análise anterior só volta se esta terminar: o cache de leitura já andou. Com outra lista de
        // arquivos ou outras pastas excluídas, ela não serve.
        let anterior = self.anterior.take().filter(|a| a.excluidas == excluidas && a.presentes.iter().eq(presentes.iter().map(|p| p.0)));
        let nada_mudou = lido.mudados.is_empty() && lido.manifestos_mudados.is_empty();
        diagnostico.arquivos_lidos = lido.lidos;
        let responde = |a: &&Anterior| nada_mudou && a.limite == config.limite && (a.cruas.is_some() || !com_cruas);
        if let Some(a) = anterior.as_ref().filter(responde) {
            let mut resultado = a.resultado.clone();
            diagnostico.tempos.extend(["resolução", "conascência", "medidas"].map(&mut fase));
            resultado.diagnostico.arquivos_lidos = diagnostico.arquivos_lidos;
            resultado.diagnostico.tempos = diagnostico.tempos;
            self.anterior = anterior;
            return Ok(resultado);
        }

        // Com os mesmos arquivos e manifestos, os pedidos são os de antes.
        let projeto = match anterior {
            Some(_) if lido.manifestos_mudados.is_empty() => None,
            _ => Some(self.completar_manifestos(&presentes, &excluidas, &codigo, &paginas, &mut manifestos, &mut lido)?),
        };
        diagnostico.arquivos_lidos = lido.lidos;

        // Os arquivos de código da análise por pasta e leitor: é o que um alvo pasta (o pacote) abrange.
        let mut pacotes: HashMap<(&str, usize), Vec<&str>> = HashMap::new();
        for &(rel, _, leitor) in &codigo {
            pacotes.entry((pasta_de(rel), leitor)).or_default().push(rel);
        }
        let com_pacote = self.pastas_de_pacote();
        let mut resolucao = None;
        let (julgados, das_paginas, indices) = match anterior {
            // Só o limite mudou: os julgamentos são os mesmos.
            Some(a) if nada_mudou => (a.julgados, a.paginas, a.indices),
            anterior => {
                let projeto = projeto.unwrap_or_else(|| self.projeto(&presentes, &HashSet::new()));
                let mut cena = Cena { leitores: &self.leitores, codigo: &self.codigo, projeto, excluidas: &excluidas, pacotes: &pacotes, com_pacote: &com_pacote };
                let (julgados, indices) = julgar(&mut cena, anterior, &codigo, &lido, || resolucao = Some(fase("resolução")))?;
                // As páginas, na mesma cena e já com os índices, sempre de novo: são poucas e não têm conascência.
                cena.codigo = &self.paginas;
                let das_paginas = em_paralelo(&paginas, |&(rel, _, leitor)| cena.resolver(rel, leitor).0, |_| {})?;
                (julgados, das_paginas, indices)
            }
        };
        diagnostico.tempos.push(resolucao.unwrap_or_else(|| fase("resolução")));

        let mut arestas: Vec<&Aresta> = Vec::new();
        let mut em_duvida: HashSet<&str> = HashSet::new();
        let mut registro = Registro::default();
        // Por leitor e pasta, os pacotes com código nela ou abaixo: só se monta se uma aresta perguntar.
        let com_codigo = OnceCell::new();
        let pacotes_com_codigo = || {
            let de_cada = codigo.iter().flat_map(|&(rel, _, leitor)| {
                let pacote = pacote_de(pasta_de(rel), &com_pacote[leitor]);
                ate_a_raiz(pasta_de(rel)).map(move |pasta| (leitor, pasta, pacote))
            });
            de_cada.collect::<HashSet<_>>()
        };
        for (&(rel, _, leitor), julgado) in codigo.iter().zip(&julgados) {
            if let Some(motivo) = julgado.pulado {
                diagnostico.pulados.push(Pulado { arquivo: rel.to_string(), motivo: porque_nao_se_leu(motivo, self.leitores[leitor].teto_do_codigo(rel)) });
                // Os imports dele são desconhecidos (um binário não tem nenhum).
                if motivo != SkipReason::Binary {
                    em_duvida.extend(ate_a_raiz(pasta_de(rel)));
                }
                continue;
            }
            if julgado.com_erro {
                diagnostico.com_erro_de_sintaxe.push(rel.to_string());
            }
            if !julgado.nao_resolvidos.is_empty() {
                diagnostico.nao_resolvidos.extend_from_slice(&julgado.nao_resolvidos);
                em_duvida.extend(ate_a_raiz(pasta_de(rel)));
            }
            // Só a pasta citada: para as de cima e as do caminho até o arquivo, a ligação é interna a um filho delas.
            for (pasta, citacao) in &julgado.citadas_de_dentro {
                em_duvida.insert(pasta);
                diagnostico.citadas_de_dentro.entry(pasta.clone()).or_insert_with(|| citacao.clone());
            }
            arestas.extend(&julgado.arestas);
            let em_volta = julgado.arestas.iter().flat_map(Aresta::em_volta);
            // Uma raiz que não é fronteira de pacote (a pasta sem `name` de um `link:`) não tem código "dela" por essa
            // conta: a dúvida vale em todas as pastas.
            let pode_ter_o_alvo = |&(pasta, raiz): &(&str, &str)| {
                !com_pacote[leitor].contains(raiz) || com_codigo.get_or_init(pacotes_com_codigo).contains(&(leitor, pasta, raiz))
            };
            em_duvida.extend(em_volta.filter(pode_ter_o_alvo).map(|(pasta, _)| pasta));
            diagnostico.ate_o_pacote += julgado.ate_o_pacote;
            diagnostico.chamadas_incertas += julgado.chamadas_incertas;
            diagnostico.curingas_sem_nomes += julgado.curingas;
            for achado in &julgado.achados {
                registro.anotar(achado.clone());
            }
        }
        let mut citam_sem_ler = BTreeMap::new();
        for (rel, extensao) in self.citam_sem_ler(&ativos, &codigo) {
            em_duvida.extend(ate_a_raiz(pasta_de(rel)));
            *citam_sem_ler.entry(extensao).or_default() += 1;
        }
        diagnostico.citam_sem_ler = da_mais_numerosa(citam_sem_ler);
        // Uma página só une o que cita (`medidas`); o que dela não se sabe deixa em dúvida a pasta dela e as de cima.
        let mut citados = Vec::with_capacity(paginas.len());
        for (&(rel, _, _), julgada) in paginas.iter().zip(&das_paginas) {
            match julgada.pulado {
                Some(motivo) => diagnostico.paginas_em_duvida.push(pagina_nao_lida(rel, motivo)),
                None => diagnostico.paginas_lidas += 1,
            }
            if julgada.pulado.is_some() || !julgada.nao_resolvidos.is_empty() {
                em_duvida.extend(ate_a_raiz(pasta_de(rel)));
            }
            diagnostico.paginas_em_duvida.extend_from_slice(&julgada.nao_resolvidos);
            let achados = julgada.arestas.iter().flat_map(Aresta::caminhos).map(String::as_str).collect();
            citados.push(medidas::Pagina { caminho: rel, citados: achados, ausentes: &julgada.recursos_ausentes });
        }
        let (_, coleta) = fase("conascência");

        let arquivos: Vec<&str> = ativos.iter().map(|&(rel, _)| rel).collect();
        let de_codigo: Vec<&str> = codigo.iter().map(|&(rel, _, _)| rel).collect();
        let implicitos: Vec<&[&str]> = pacotes
            .iter()
            .filter(|((_, leitor), _)| self.leitores[*leitor].pacote_implicito())
            .map(|(_, arquivos)| arquivos.as_slice())
            .collect();
        let grafo = medidas::grafo(&arquivos, &de_codigo, &arestas, &implicitos, &citados, &em_duvida);
        let mut violacoes = medidas::violacoes(&grafo, config.limite, &mut diagnostico);
        let cruas = com_cruas.then(|| Arc::new(cru::medir(&grafo, de_codigo.iter().copied().zip(&julgados))));
        let medidas = fase("medidas");
        let localidade = |arquivo: &str, modulo: &str| julgamento::localidade(&self.leitores, &com_pacote, arquivo, modulo);
        (diagnostico.conascencia_de_nome, diagnostico.conascencia_de_posicao) = conascencia::anexar(&mut violacoes, &registro, localidade);
        // Levar a conascência às violações ainda é dela, mas só se faz depois das medidas.
        let (_, anexo) = fase("conascência");
        diagnostico.tempos.push(("conascência", coleta + anexo));
        diagnostico.tempos.push(medidas);

        diagnostico.arquivos_analisados = codigo.len();
        diagnostico.dependencias_resolvidas = arestas.iter().filter(|a| a.e_dependencia()).count();
        diagnostico.coesao_nao_avaliada = em_duvida.iter().map(|p| p.to_string()).collect();
        diagnostico.coesao_nao_avaliada.sort_by(|a, b| alfabetica(a, b));
        diagnostico.pulados.extend(manifestos.iter().filter_map(|&(rel, _)| {
            let motivo = *self.manifestos[rel].leitura.as_ref().err()?;
            Some(Pulado { arquivo: rel.to_string(), motivo: reason_text(motivo).into() })
        }));
        diagnostico.sem_leitor = self.sem_leitor(&arquivos);
        let complexas = self.inventario().complexas();
        let resultado = Resultado { violacoes, linguagem_suportada: !codigo.is_empty(), complexas, diagnostico };
        let presentes = presentes.iter().map(|p| p.0.to_string()).collect();
        self.anterior = Some(Anterior { excluidas, limite: config.limite, presentes, indices, julgados, paginas: das_paginas, resultado: resultado.clone(), cruas });
        Ok(resultado)
    }

    /// Lê os manifestos que os já lidos mandam ler (`Leitor::manifestos_referidos`), até não faltar nenhum, e devolve o
    /// projeto com todos. Os que deixaram de ser pedidos saem, como numa análise do zero, que não os leria: o de uma pasta
    /// excluída só vale enquanto alguém o pede, mesmo que o nome o faça manifesto.
    fn completar_manifestos<'a>(
        &mut self,
        presentes: &[(&'a str, Carimbo)],
        excluidas: &[String],
        codigo: &[(&str, Carimbo, usize)],
        paginas: &[(&str, Carimbo, usize)],
        manifestos: &mut Vec<(&'a str, Carimbo)>,
        lido: &mut Atualizacao,
    ) -> Result<Projeto, String> {
        let excluido = |caminho: &str| excluidas.iter().any(|p| caminho.starts_with(p.as_str()));
        // Os de pasta excluída que a rodada anterior pedia só voltam ao projeto se forem pedidos de novo: nele de saída,
        // um que já ninguém pede ainda pediria os seus, e dois que se referenciam se sustentariam.
        let mut a_pedir: HashSet<&str> = manifestos.iter().map(|m| m.0).filter(|rel| excluido(rel)).collect();
        loop {
            let projeto = self.projeto(presentes, &a_pedir);
            let (mut pedidos, mut faltam) = (HashMap::new(), false);
            for (i, leitor) in self.leitores.iter().enumerate() {
                for caminho in leitor.manifestos_referidos(&projeto) {
                    // As duas listas vêm da mesma listagem, em ordem.
                    let Ok(k) = presentes.binary_search_by(|p| p.0.cmp(&caminho)) else { continue };
                    if !manifestos.iter().any(|m| m.0 == caminho) {
                        manifestos.push(presentes[k]);
                        faltam = true;
                    }
                    faltam |= a_pedir.remove(caminho.as_str());
                    pedidos.insert(caminho, i);
                }
            }
            self.referidos = pedidos;
            if !faltam {
                let antes = manifestos.len();
                manifestos.retain(|&(rel, _)| self.referidos.contains_key(rel) || (!excluido(rel) && self.eh_manifesto(rel)));
                if manifestos.len() == antes {
                    return Ok(projeto);
                }
                // O que saiu não pode ficar no que esta rodada vê: uma análise do zero não o teria lido.
                let vivos: HashSet<&str> = manifestos.iter().map(|m| m.0).collect();
                self.manifestos.retain(|rel, _| vivos.contains(rel.as_str()));
                return Ok(self.projeto(presentes, &HashSet::new()));
            }
            let mais = self.atualizar(codigo, paginas, manifestos, &mut |_, _| {})?;
            lido.lidos += mais.lidos;
            lido.manifestos_mudados.extend(mais.manifestos_mudados);
        }
    }

    /// O projeto como os leitores o veem para resolver, ainda sem os índices e sem os manifestos `fora`.
    fn projeto(&self, presentes: &[(&str, Carimbo)], fora: &HashSet<&str>) -> Projeto {
        let preparados: BTreeMap<String, Vec<Preparado>> = self
            .manifestos
            .iter()
            .filter(|(rel, _)| !fora.contains(rel.as_str()))
            .filter_map(|(rel, g)| Some((rel.clone(), g.leitura.as_ref().ok()?.clone())))
            .collect();
        Projeto::novo(presentes.iter().map(|&(rel, _)| rel), preparados)
    }

    /// Acerta o cache com o que há agora: descarta o que sumiu e lê, em paralelo, o que é novo ou mudou.
    fn atualizar(
        &mut self,
        codigo: &[(&str, Carimbo, usize)],
        paginas: &[(&str, Carimbo, usize)],
        manifestos: &[(&str, Carimbo)],
        progresso: &mut impl FnMut(usize, usize),
    ) -> Result<Atualizacao, String> {
        let vivos: HashSet<&str> = codigo.iter().map(|c| c.0).collect();
        self.codigo.retain(|rel, _| vivos.contains(rel.as_str()));
        let vivos: HashSet<&str> = paginas.iter().map(|c| c.0).collect();
        self.paginas.retain(|rel, _| vivos.contains(rel.as_str()));
        let vivos: HashSet<&str> = manifestos.iter().map(|m| m.0).collect();
        self.manifestos.retain(|rel, _| vivos.contains(rel.as_str()));

        let mut pedidos: Vec<Pedido> = Vec::new();
        for (arquivos, cache, pagina) in [(codigo, &self.codigo, false), (paginas, &self.paginas, true)] {
            let novos = arquivos.iter().filter(|(rel, c, _)| cache.get(*rel).is_none_or(|g| g.carimbo != Some(*c)));
            pedidos.extend(novos.map(|&(caminho, carimbo, leitor)| Pedido { caminho, carimbo, leitor: Some(leitor), pagina }));
        }
        pedidos.extend(
            manifestos
                .iter()
                .filter(|(rel, c)| self.manifestos.get(*rel).is_none_or(|g| g.carimbo != Some(*c)))
                .map(|&(caminho, carimbo)| Pedido { caminho, carimbo, leitor: None, pagina: false }),
        );

        // Os maiores primeiro: um grande pego no fim deixaria as outras threads esperando por ele.
        pedidos.sort_by_key(|p| Reverse(p.carimbo.tamanho()));
        let total = pedidos.len();
        progresso(0, total);
        let (dir, leitores, referidos) = (&self.dir, &self.leitores, &self.referidos);
        // De quem é um manifesto: de quem o reconhece pelo nome, e de quem o pediu.
        let e_dele = |i: usize, leitor: &dyn Leitor, rel: &str| leitor.e_manifesto(rel) || referidos.get(rel) == Some(&i);
        let base = files::base_projeto(dir);
        // Em nanossegundos, somados entre as threads.
        let (disco, parsing) = (AtomicU64::new(0), AtomicU64::new(0));
        let somar = |soma: &AtomicU64, tempo: Duration| soma.fetch_add(tempo.as_nanos() as u64, Ordering::Relaxed);
        let lidos = em_paralelo(
            &pedidos,
            |pedido| {
                let inicio = Instant::now();
                // Os donos de um manifesto; o teto dele é o maior entre os deles.
                let donos: Vec<_> = leitores
                    .iter()
                    .enumerate()
                    .filter(|&(i, l)| pedido.leitor.is_none() && e_dele(i, l.as_ref(), pedido.caminho))
                    .map(|(_, l)| l)
                    .collect();
                let teto = match pedido.leitor {
                    Some(leitor) if !pedido.pagina => leitores[leitor].teto_do_codigo(pedido.caminho),
                    _ => donos.iter().map(|l| l.teto_do_manifesto(pedido.caminho)).fold(files::MAX_FILE, u64::max),
                };
                let texto = ler(dir, &base, pedido.caminho, teto);
                somar(&disco, inicio.elapsed());
                let inicio = Instant::now();
                let lido = match pedido.leitor {
                    Some(leitor) => Lido::Codigo(texto.map(|t| leitores[leitor].extrair(pedido.caminho, &t))),
                    None => Lido::Manifesto(texto.map(|t| donos.iter().filter_map(|l| l.preparar(pedido.caminho, &t)).collect())),
                };
                somar(&parsing, inicio.elapsed());
                lido
            },
            |feitos| progresso(feitos, total),
        )?;
        let (mut mudados, mut manifestos_mudados) = (HashSet::new(), HashSet::new());
        for (pedido, lido) in pedidos.iter().zip(lidos) {
            let caminho = pedido.caminho.to_string();
            match lido {
                Lido::Codigo(leitura) => {
                    let novo = Guardado::novo(pedido.carimbo, leitura);
                    let cache = if pedido.pagina { &mut self.paginas } else { &mut self.codigo };
                    if cache.get(&caminho).is_none_or(|g| !g.mesma_recusa(&novo)) {
                        mudados.insert(caminho.clone());
                    }
                    cache.insert(caminho, novo);
                }
                Lido::Manifesto(leitura) => {
                    let novo = Guardado::novo(pedido.carimbo, leitura);
                    if self.manifestos.get(&caminho).is_none_or(|g| !g.mesma_recusa(&novo)) {
                        let donos = self.leitores.iter().enumerate().filter(|(_, l)| l.e_manifesto(&caminho)).map(|(i, _)| i);
                        manifestos_mudados.extend(donos.chain(self.referidos.get(&caminho).copied()));
                    }
                    self.manifestos.insert(caminho, novo);
                }
            }
        }
        let (disco, parsing) = (disco.into_inner(), parsing.into_inner());
        // Sem nada a ler, a etapa é só de disco.
        let parte_do_disco = if disco + parsing == 0 { 1.0 } else { disco as f64 / (disco + parsing) as f64 };
        Ok(Atualizacao { lidos: total, parte_do_disco, mudados, manifestos_mudados })
    }

    /// As páginas (`Leitor::paginas`) dos leitores com código na análise, cada uma com o dela. As de uma pasta `testdata`
    /// são dados de teste, que citam de propósito o que não há: não se leem.
    fn paginas_de<'a>(&self, arquivos: &[(&'a str, Carimbo)], codigo: &[(&str, Carimbo, usize)]) -> Vec<(&'a str, Carimbo, usize)> {
        let com_codigo: BTreeSet<usize> = codigo.iter().map(|c| c.2).collect();
        let de = |rel: &str| {
            if pasta_de(rel).split('/').any(|pasta| pasta == "testdata") {
                return None;
            }
            let extensao = extensao(rel);
            com_codigo.iter().copied().find(|&i| self.leitores[i].paginas().contains(&extensao.as_str()) && !self.leitores[i].ignora(rel))
        };
        arquivos.iter().filter_map(|&(rel, c)| Some((rel, c, de(rel)?))).collect()
    }

    /// Qual leitor lê o arquivo, pela extensão.
    fn leitor_de(&self, caminho: &str) -> Option<usize> {
        leitor_de(&self.leitores, caminho)
    }

    fn eh_manifesto(&self, caminho: &str) -> bool {
        self.leitores.iter().any(|l| l.e_manifesto(caminho))
    }

    /// Por leitor, as pastas que têm um manifesto dele que descreve um pacote.
    fn pastas_de_pacote(&self) -> Vec<HashSet<&str>> {
        let de = |leitor: &dyn Leitor| {
            let descreve = |g: &Guardado<Vec<Preparado>>| g.leitura.as_ref().is_ok_and(|m| m.iter().any(|m| leitor.define_pacote(m)));
            self.manifestos.iter().filter(|(_, g)| descreve(g)).map(|(rel, _)| pasta_de(rel)).collect()
        };
        self.leitores.iter().map(|leitor| de(leitor.as_ref())).collect()
    }

    /// Quantos arquivos há de cada extensão que nenhum leitor lê (os manifestos e as páginas são lidos), da mais numerosa
    /// à menos.
    fn sem_leitor(&self, arquivos: &[&str]) -> Vec<(String, usize)> {
        let mut contagem: BTreeMap<String, usize> = BTreeMap::new();
        let lido = |rel: &str| self.eh_manifesto(rel) || self.referidos.contains_key(rel) || self.paginas.contains_key(rel);
        for rel in arquivos.iter().filter(|rel| self.leitor_de(rel).is_none() && !lido(rel)) {
            *contagem.entry(extensao(rel)).or_default() += 1;
        }
        da_mais_numerosa(contagem)
    }

    /// Os arquivos que podem citar código e não são lidos (`Leitor::citam_sem_ler`), cada um com a extensão: só os que
    /// interessam a um leitor com código na análise, e fora o que está instalado.
    fn citam_sem_ler<'a>(&self, arquivos: &[(&'a str, Carimbo)], codigo: &[(&str, Carimbo, usize)]) -> Vec<(&'a str, String)> {
        let com_codigo: HashSet<usize> = codigo.iter().map(|c| c.2).collect();
        let leitores: Vec<&dyn Leitor> = (self.leitores.iter().enumerate())
            .filter(|(i, leitor)| com_codigo.contains(i) && !leitor.citam_sem_ler().is_empty())
            .map(|(_, leitor)| leitor.as_ref())
            .collect();
        if leitores.is_empty() {
            return Vec::new();
        }
        let cita = |rel: &str, extensao: &str| leitores.iter().any(|l| l.citam_sem_ler().contains(&extensao) && !l.ignora(rel));
        arquivos.iter().filter_map(|&(rel, _)| Some((rel, extensao(rel))).filter(|(_, e)| cita(rel, e))).collect()
    }
}

/// A página que não se leu: o motivo vai com a linha 0.
fn pagina_nao_lida(rel: &str, motivo: SkipReason) -> NaoResolvido {
    let citacao = Citacao { arquivo: rel.to_string(), linha: 0, coluna: 0, trecho: String::new() };
    NaoResolvido { citacao, motivo: format!("o HTML não se leu: {}", reason_text(motivo)).into() }
}

/// Por que um arquivo de código não se leu: o `teto` dele não é o da pesquisa, de quem é o texto dos outros motivos.
fn porque_nao_se_leu(motivo: SkipReason, teto: u64) -> Cow<'static, str> {
    match motivo {
        SkipReason::TooLarge => format!("O arquivo passa de {} MiB.", teto >> 20).into(),
        outro => reason_text(outro).into(),
    }
}

/// As contagens por extensão, da maior à menor; no empate, na ordem das extensões.
fn da_mais_numerosa(contagem: BTreeMap<String, usize>) -> Vec<(String, usize)> {
    let mut contagem: Vec<(String, usize)> = contagem.into_iter().collect();
    contagem.sort_by_key(|&(_, n)| Reverse(n));
    contagem
}

/// Os arquivos do projeto e o carimbo de cada um (`None` para o que não é arquivo). Os de `antes`, a lista da análise
/// anterior, são carimbados enquanto se lista: numa pasta grande, cada coisa é boa parte da rodada em que nada mudou.
fn listar_e_carimbar(dir: &Path, antes: &[String]) -> Result<(Vec<String>, Vec<Option<Carimbo>>), String> {
    let (listados, adiantados) = std::thread::scope(|escopo| {
        let listados = escopo.spawn(|| search::listar(dir));
        let adiantados = em_paralelo(antes, |rel| carimbo(dir, rel), |_| {});
        (listados.join(), adiantados)
    });
    let listados = listados.map_err(|_| "Falha interna ao listar os arquivos do projeto.".to_string())??;
    // As duas listas estão em ordem.
    let mut adiantados = antes.iter().zip(adiantados?).peekable();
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
    Ok((listados, carimbos))
}

/// Julga os arquivos que a análise anterior não responde mais, em paralelo; os outros vêm dela como estão. Devolve um
/// julgamento por arquivo de `codigo` e os índices dos leitores. `resolvido` é chamado entre a resolução e a conascência.
fn julgar(
    cena: &mut Cena,
    anterior: Option<Anterior>,
    codigo: &[(&str, Carimbo, usize)],
    lido: &Atualizacao,
    resolvido: impl FnOnce(),
) -> Result<(Vec<Julgado>, Vec<Option<Preparado>>), String> {
    let mut indices = Vec::new();
    for (i, leitor) in cena.leitores.iter().enumerate() {
        let dados: Vec<(&str, &Preparado)> = codigo
            .iter()
            .filter(|c| c.2 == i)
            .filter_map(|&(rel, _, _)| Some((rel, cena.codigo[rel].leitura.as_ref().ok()?.dados.as_ref()?)))
            .collect();
        let indice = leitor.indexar(&dados, &cena.projeto);
        if let Some(indice) = &indice {
            cena.projeto.guardar_indice(indice.clone());
        }
        indices.push(indice);
    }
    let (mut julgados, mut refazer): (Vec<Julgado>, Vec<usize>) = match anterior {
        None => (codigo.iter().map(|_| Julgado::default()).collect(), (0..codigo.len()).collect()),
        Some(a) => {
            // Por leitor, as senhas vencidas; `None` refaz todos os dele.
            let vencidas: Vec<Option<HashSet<u32>>> = (cena.leitores.iter().enumerate())
                .map(|(i, leitor)| {
                    if lido.manifestos_mudados.contains(&i) {
                        return None;
                    }
                    let mudados: Vec<&str> = codigo.iter().filter(|c| c.2 == i && lido.mudados.contains(c.0)).map(|c| c.0).collect();
                    leitor.vencidas(a.indices[i].as_ref(), indices[i].as_ref(), &mudados)
                })
                .collect();
            let venceu = |k: &usize| {
                let (rel, _, leitor) = codigo[*k];
                lido.mudados.contains(rel) || vencidas[leitor].as_ref().is_none_or(|v| a.julgados[*k].consultas.iter().any(|s| v.contains(s)))
            };
            let refazer = (0..codigo.len()).filter(venceu).collect();
            (a.julgados, refazer)
        }
    };
    // Os de mais imports primeiro, como na leitura.
    refazer.sort_by_cached_key(|&k| Reverse(cena.codigo[codigo[k].0].leitura.as_ref().map_or(0, |e| e.imports.len())));
    let resolvidos = em_paralelo(&refazer, |&k| Mutex::new(cena.resolver(codigo[k].0, codigo[k].2)), |_| {})?;
    resolvido();
    let posicoes: Vec<usize> = (0..refazer.len()).collect();
    em_paralelo(
        &posicoes,
        |&p| {
            let (rel, _, leitor) = codigo[refazer[p]];
            let (julgado, resolucoes) = &mut *resolvidos[p].lock().unwrap_or_else(PoisonError::into_inner);
            cena.ligar(rel, leitor, julgado, resolucoes);
        },
        |_| {},
    )?;
    for (k, resolvido) in refazer.into_iter().zip(resolvidos) {
        julgados[k] = resolvido.into_inner().unwrap_or_else(PoisonError::into_inner).0;
    }
    Ok((julgados, indices))
}

/// Um leitor de cada linguagem suportada.
fn leitores() -> Vec<Box<dyn Leitor>> {
    vec![Box::new(go::Go), Box::new(rust::Rust), Box::new(ts::Ts)]
}

/// Qual dos leitores lê o arquivo, pela extensão.
fn leitor_de(leitores: &[Box<dyn Leitor>], caminho: &str) -> Option<usize> {
    let extensao = extensao(caminho);
    leitores.iter().position(|l| l.extensoes().contains(&extensao.as_str()))
}

/// As pastas excluídas como prefixos de caminho: com "/" no fim, para `gen` não levar `gerado`.
fn prefixos(excluidas: &[String]) -> Vec<String> {
    excluidas
        .iter()
        .map(|p| p.trim().replace('\\', "/"))
        .filter(|p| !p.trim_matches('/').is_empty())
        .map(|p| format!("{}/", p.trim_end_matches('/')))
        .collect()
}

/// A extensão em minúsculas, sem o ponto; "" sem extensão (`.gitignore` não tem).
fn extensao(caminho: &str) -> String {
    nome_de(caminho).rsplit_once('.').filter(|(antes, _)| !antes.is_empty()).map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}

/// A pasta do manifesto de pacote mais próximo acima de `pasta`; sem nenhum, a raiz.
fn pacote_de<'a>(pasta: &'a str, com_manifesto: &HashSet<&str>) -> &'a str {
    ate_a_raiz(pasta).find(|p| com_manifesto.contains(p)).unwrap_or("")
}

/// O alvo de um leitor existe no projeto?
fn existe(projeto: &Projeto, alvo: &str) -> bool {
    match alvo.strip_suffix('/') {
        Some(pasta) => projeto.tem_pasta(pasta),
        None => projeto.tem_arquivo(alvo),
    }
}
