//! A saúde estrutural de um projeto: acoplamento e coesão de cada pasta, a partir dos imports que o leitor de cada
//! linguagem acha, e a conascência que qualifica o acoplamento. A rota é um crivo: o que ela acusa tem de ser verdade; na
//! dúvida, não acusa. Ela só relata: não sugere correção.
//!
//! O motor lê o disco e não tem interface: quem usa o chama de uma thread de fundo.
mod caminho;
mod conascencia;
mod diagnostico;
mod go;
mod leitor;
mod leitura;
mod medidas;
mod rust;
#[cfg(test)]
mod testes;
#[cfg(test)]
mod testes_chamadas;
#[cfg(test)]
mod testes_conascencia;
mod texto;

pub use conascencia::{Conascencia, Contagem, Dupla, Forma, Localidade, Nome, Par, Posicao};
pub use diagnostico::{Diagnostico, NaoResolvido};
pub use texto::texto_para_chat;

use crate::ide::files;
use crate::ide::search::{self, SkipReason, Skipped};
use caminho::{alfabetica, ate_a_raiz, pasta_de};
use conascencia::Registro;
use leitor::{Extraido, Leitor, Ligacao, Preparado, Projeto, Resolucao};
use leitura::{carimbo, em_paralelo, ler, Carimbo};
use medidas::Aresta;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// O que o usuário ajusta na rota.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// De quantos módulos de fora uma pasta pode depender sem violar o acoplamento.
    pub limite: usize,
    /// Pastas fora da análise, como prefixos terminados em "/".
    pub excluidas: Vec<String>,
}

impl Default for Config {
    fn default() -> Config {
        Config { limite: 10, excluidas: Vec::new() }
    }
}

/// O resultado de uma análise.
#[derive(Clone, Debug, PartialEq)]
pub struct Resultado {
    /// Só os módulos com alguma violação, do que tem mais violações ao que tem menos, empate pelo caminho.
    pub violacoes: Vec<Modulo>,
    /// Falso quando nenhum arquivo do projeto tem extensão de algum leitor: não há o que julgar.
    pub linguagem_suportada: bool,
    pub diagnostico: Diagnostico,
}

/// Uma pasta do projeto com as suas medidas.
#[derive(Clone, Debug, PartialEq)]
pub struct Modulo {
    /// Relativo à raiz do projeto, com "/"; "" é a raiz.
    pub caminho: String,
    pub acoplamento: Acoplamento,
    pub coesao: Coesao,
}

/// Acoplamento eferente: de quantos módulos de fora os arquivos da pasta (e das subpastas) dependem.
#[derive(Clone, Debug, PartialEq)]
pub struct Acoplamento {
    pub valor: usize,
    pub limite: usize,
    pub viola: bool,
    /// Numa violação: outro pacote antes do mesmo; em cada grupo, quem tem Posição, depois o maior grau de Nome, depois o
    /// caminho. Sem violação: do módulo mais citado ao menos, empate pelo caminho.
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
/// Os arquivos de um pacote implícito (Go) estão sempre no mesmo grupo.
#[derive(Clone, Debug, PartialEq)]
pub struct Coesao {
    /// Falso quando há dúvida sobre algum import de dentro da pasta: então não viola e o resto vem vazio.
    pub avaliada: bool,
    /// Quantos componentes.
    pub valor: usize,
    pub viola: bool,
    /// Grupos de dois ou mais itens, do maior ao menor; em cada um, o item mais citado vem primeiro.
    pub componentes: Vec<Vec<Item>>,
    /// Itens que dependem de algo (ou de que algo depende), ou o arquivo único de um pacote implícito, sem ligação com os
    /// irmãos. Não contam.
    pub isolados: Vec<Item>,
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
}

/// Um arquivo a ler nesta rodada: código de um leitor, ou manifesto (`leitor` vazio).
struct Pedido<'a> {
    caminho: &'a str,
    carimbo: Carimbo,
    leitor: Option<usize>,
}

enum Lido {
    Codigo(Result<Extraido, SkipReason>),
    Manifesto(Result<Vec<Preparado>, SkipReason>),
}

/// O analisador de um projeto. Guarde um por projeto: cada análise só relê o que é novo ou mudou de tamanho ou data.
pub struct Analisador {
    dir: PathBuf,
    leitores: Vec<Box<dyn Leitor>>,
    codigo: HashMap<String, Guardado<Extraido>>,
    manifestos: HashMap<String, Guardado<Vec<Preparado>>>,
}

impl Analisador {
    pub fn novo(dir: impl Into<PathBuf>) -> Analisador {
        Analisador::com_leitores(dir, vec![Box::new(go::Go), Box::new(rust::Rust)])
    }

    fn com_leitores(dir: impl Into<PathBuf>, leitores: Vec<Box<dyn Leitor>>) -> Analisador {
        Analisador { dir: dir.into(), leitores, codigo: HashMap::new(), manifestos: HashMap::new() }
    }

    /// Lista o projeto, lê o que mudou e refaz a resolução e as medidas. `progresso(lidos, total)` conta os arquivos a ler
    /// nesta rodada e roda nesta mesma thread. Demora o que o disco demorar: chame de uma thread de fundo.
    pub fn analisar(&mut self, config: &Config, mut progresso: impl FnMut(usize, usize)) -> Result<Resultado, String> {
        let mut relogio = Instant::now();
        let mut fase = |nome: &'static str| -> (&'static str, Duration) {
            let inicio = std::mem::replace(&mut relogio, Instant::now());
            (nome, relogio - inicio)
        };
        let mut diagnostico = Diagnostico::default();

        let listados = search::listar(&self.dir)?;
        let carimbos = em_paralelo(&listados, |rel| carimbo(&self.dir, rel), |_| {})?;
        let presentes: Vec<(&str, Carimbo)> = listados.iter().zip(carimbos).filter_map(|(rel, c)| Some((rel.as_str(), c?))).collect();
        diagnostico.tempos.push(fase("listagem"));

        // A exclusão tira da análise (não é origem, alvo, item, módulo nem manifesto); para resolver, o arquivo continua
        // existindo.
        let excluidas = prefixos(&config.excluidas);
        let excluido = |caminho: &str| excluidas.iter().any(|p| caminho.starts_with(p.as_str()));
        let ativos: Vec<(&str, Carimbo)> = presentes.iter().copied().filter(|(rel, _)| !excluido(rel)).collect();
        let codigo: Vec<(&str, Carimbo, usize)> = ativos.iter().filter_map(|&(rel, c)| Some((rel, c, self.leitor_de(rel)?))).collect();
        let manifestos: Vec<(&str, Carimbo)> = ativos.iter().copied().filter(|(rel, _)| self.eh_manifesto(rel)).collect();
        let (lidos, parte_do_disco) = self.atualizar(&codigo, &manifestos, &mut progresso)?;
        diagnostico.arquivos_lidos = lidos;
        let (_, leitura) = fase("leitura");
        let disco = leitura.mul_f64(parte_do_disco);
        diagnostico.tempos.push(("leitura de disco", disco));
        diagnostico.tempos.push(("parsing", leitura.saturating_sub(disco)));

        let preparados: BTreeMap<String, Vec<Preparado>> = self
            .manifestos
            .iter()
            .filter_map(|(rel, g)| Some((rel.clone(), g.leitura.as_ref().ok()?.clone())))
            .collect();
        let mut projeto = Projeto::novo(presentes.iter().map(|&(rel, _)| rel), preparados);
        for (i, leitor) in self.leitores.iter().enumerate() {
            let dados: Vec<(&str, &Preparado)> = codigo
                .iter()
                .filter(|c| c.2 == i)
                .filter_map(|&(rel, _, _)| Some((rel, self.codigo[rel].leitura.as_ref().ok()?.dados.as_ref()?)))
                .collect();
            if let Some(indice) = leitor.indexar(&dados, &projeto) {
                projeto.guardar_indice(indice);
            }
        }
        // Os arquivos de código da análise por pasta e leitor: é o que um alvo pasta (o pacote) abrange.
        let mut pacotes: HashMap<(&str, usize), Vec<&str>> = HashMap::new();
        for &(rel, _, leitor) in &codigo {
            pacotes.entry((pasta_de(rel), leitor)).or_default().push(rel);
        }
        let mut arestas = Vec::new();
        let mut em_duvida: HashSet<&str> = HashSet::new();
        // Para onde foi cada import de cada arquivo lido, que é de onde a conascência parte.
        let mut resolvidos: Vec<(&str, usize, Vec<Resolucao>)> = Vec::new();
        for &(rel, _, leitor) in &codigo {
            let imports = match &self.codigo[rel].leitura {
                Ok(extraido) => {
                    if extraido.com_erro {
                        diagnostico.com_erro_de_sintaxe.push(rel.to_string());
                    }
                    &extraido.imports
                }
                Err(motivo) => {
                    diagnostico.pulados.push(Skipped { path: rel.to_string(), reason: *motivo });
                    // Os imports dele são desconhecidos (um binário não tem nenhum).
                    if *motivo != SkipReason::Binary {
                        em_duvida.extend(ate_a_raiz(pasta_de(rel)));
                    }
                    continue;
                }
            };
            let mut citados = HashSet::new();
            let mut do_arquivo = Vec::with_capacity(imports.len());
            for import in imports {
                let citacao = || Citacao { arquivo: rel.to_string(), linha: import.linha, coluna: import.coluna, trecho: import.trecho.clone() };
                let resolucao = match self.leitores[leitor].resolver(rel, import, &projeto) {
                    Resolucao::Interna(alvo) if !existe(&projeto, &alvo) => Resolucao::NaoResolvida("o alvo não existe no projeto"),
                    // O que resolve para dentro de pasta excluída some sem virar dúvida.
                    Resolucao::Interna(alvo) if excluido(&alvo) => Resolucao::Externa,
                    Resolucao::Interna(alvo) if alvo.strip_suffix('/').is_some_and(|pasta| !pacotes.contains_key(&(pasta, leitor))) => {
                        Resolucao::NaoResolvida("a pasta importada não tem código")
                    }
                    outra => outra,
                };
                match &resolucao {
                    Resolucao::Externa => {}
                    &Resolucao::NaoResolvida(motivo) => {
                        diagnostico.nao_resolvidos.push(NaoResolvido { citacao: citacao(), motivo });
                        em_duvida.extend(ate_a_raiz(pasta_de(rel)));
                    }
                    Resolucao::Interna(alvo) => {
                        let arquivos = match alvo.strip_suffix('/') {
                            Some(pasta) => pacotes[&(pasta, leitor)].clone(),
                            None => vec![alvo.as_str()],
                        };
                        // Só a dependência de um arquivo para ele mesmo não conta.
                        let alvos: Vec<String> = arquivos.into_iter().filter(|a| *a != rel).map(str::to_string).collect();
                        if !alvos.is_empty() && citados.insert(alvo.clone()) {
                            arestas.push(Aresta { alvos, citacao: citacao() });
                        }
                    }
                }
                do_arquivo.push(resolucao);
            }
            resolvidos.push((rel, leitor, do_arquivo));
        }
        diagnostico.tempos.push(fase("resolução"));

        let com_pacote = self.pastas_de_pacote();
        let localidade = |arquivo: &str, modulo: &str| {
            let manifestos = &com_pacote[self.leitor_de(arquivo).unwrap_or(0)];
            match pacote_de(pasta_de(arquivo), manifestos) == pacote_de(modulo, manifestos) {
                true => Localidade::MesmoPacote,
                false => Localidade::OutroPacote,
            }
        };
        let mut registro = Registro::default();
        for (rel, leitor, resolucoes) in &resolvidos {
            let (rel, leitor) = (*rel, *leitor);
            let Ok(extraido) = &self.codigo[rel].leitura else { continue };
            let origem = pasta_de(rel);
            // O módulo de um alvo que está na análise e do outro lado da fronteira do arquivo.
            let cruza = |alvo: &str| {
                let destino = alvo.strip_suffix('/').unwrap_or_else(|| pasta_de(alvo));
                (existe(&projeto, alvo) && !excluido(alvo) && destino != origem).then(|| destino.to_string())
            };
            for ligacao in self.leitores[leitor].ligacoes(rel, extraido, resolucoes, &projeto) {
                let (destino, forma) = match ligacao {
                    Ligacao::Nome { alvo, nome, usos } => (cruza(&alvo), Forma::Nome(Nome { nome, usos })),
                    Ligacao::Chamada { alvo, funcao, argumentos, linha, coluna } => {
                        (cruza(&alvo), Forma::Posicao(Posicao { funcao, argumentos, arquivo: rel.to_string(), linha, coluna }))
                    }
                    // Sem destino certo não há um lado da fronteira para olhar: basta o nome poder vir do outro, ou não se
                    // saber de onde vem, para ela contar, e o que se descartou não sumir.
                    Ligacao::ChamadaIncerta { alvos } => {
                        diagnostico.chamadas_incertas += usize::from(alvos.is_none_or(|alvos| alvos.iter().any(|alvo| cruza(alvo).is_some())));
                        continue;
                    }
                    Ligacao::Curinga { alvo } => {
                        diagnostico.curingas_sem_nomes += usize::from(cruza(&alvo).is_some());
                        continue;
                    }
                };
                let Some(destino) = destino else { continue };
                let localidade = localidade(rel, &destino);
                registro.anotar(Conascencia { par: Par::orientado(origem, destino), localidade, forma });
            }
        }
        let (_, coleta) = fase("conascência");

        let arquivos: Vec<&str> = ativos.iter().map(|&(rel, _)| rel).collect();
        let implicitos: Vec<&[&str]> = pacotes
            .iter()
            .filter(|((_, leitor), _)| self.leitores[*leitor].pacote_implicito())
            .map(|(_, arquivos)| arquivos.as_slice())
            .collect();
        let mut violacoes = medidas::violacoes(&arquivos, &arestas, &implicitos, &em_duvida, config.limite);
        let medidas = fase("medidas");
        (diagnostico.conascencia_de_nome, diagnostico.conascencia_de_posicao) = conascencia::anexar(&mut violacoes, &registro, localidade);
        // Levar a conascência às violações ainda é dela, mas só se faz depois das medidas.
        let (_, anexo) = fase("conascência");
        diagnostico.tempos.push(("conascência", coleta + anexo));
        diagnostico.tempos.push(medidas);

        diagnostico.arquivos_analisados = codigo.len();
        diagnostico.dependencias_resolvidas = arestas.len();
        diagnostico.coesao_nao_avaliada = em_duvida.iter().map(|p| p.to_string()).collect();
        diagnostico.coesao_nao_avaliada.sort_by(|a, b| alfabetica(a, b));
        diagnostico.pulados.extend(manifestos.iter().filter_map(|&(rel, _)| {
            let motivo = *self.manifestos[rel].leitura.as_ref().err()?;
            Some(Skipped { path: rel.to_string(), reason: motivo })
        }));
        diagnostico.sem_leitor = self.sem_leitor(&arquivos);
        Ok(Resultado { violacoes, linguagem_suportada: !codigo.is_empty(), diagnostico })
    }

    /// Acerta o cache com o que há agora: descarta o que sumiu e lê, em paralelo, o que é novo ou mudou. Devolve quantos leu
    /// e que parte do tempo das threads foi de disco (o resto foi de parsing).
    fn atualizar(&mut self, codigo: &[(&str, Carimbo, usize)], manifestos: &[(&str, Carimbo)], progresso: &mut impl FnMut(usize, usize)) -> Result<(usize, f64), String> {
        let vivos: HashSet<&str> = codigo.iter().map(|c| c.0).collect();
        self.codigo.retain(|rel, _| vivos.contains(rel.as_str()));
        let vivos: HashSet<&str> = manifestos.iter().map(|m| m.0).collect();
        self.manifestos.retain(|rel, _| vivos.contains(rel.as_str()));

        let mut pedidos: Vec<Pedido> = codigo
            .iter()
            .filter(|(rel, c, _)| self.codigo.get(*rel).is_none_or(|g| g.carimbo != Some(*c)))
            .map(|&(caminho, carimbo, leitor)| Pedido { caminho, carimbo, leitor: Some(leitor) })
            .collect();
        pedidos.extend(
            manifestos
                .iter()
                .filter(|(rel, c)| self.manifestos.get(*rel).is_none_or(|g| g.carimbo != Some(*c)))
                .map(|&(caminho, carimbo)| Pedido { caminho, carimbo, leitor: None }),
        );

        let total = pedidos.len();
        progresso(0, total);
        let (dir, leitores) = (&self.dir, &self.leitores);
        let base = files::base_projeto(dir);
        // Em nanossegundos, somados entre as threads.
        let (disco, parsing) = (AtomicU64::new(0), AtomicU64::new(0));
        let somar = |soma: &AtomicU64, tempo: Duration| soma.fetch_add(tempo.as_nanos() as u64, Ordering::Relaxed);
        let lidos = em_paralelo(
            &pedidos,
            |pedido| {
                let inicio = Instant::now();
                let texto = ler(dir, &base, pedido.caminho);
                somar(&disco, inicio.elapsed());
                let inicio = Instant::now();
                let lido = match pedido.leitor {
                    Some(leitor) => Lido::Codigo(texto.map(|t| leitores[leitor].extrair(&t))),
                    None => Lido::Manifesto(texto.map(|t| {
                        let nome = nome_de(pedido.caminho);
                        leitores.iter().filter(|l| l.manifestos().contains(&nome)).filter_map(|l| l.preparar(pedido.caminho, &t)).collect()
                    })),
                };
                somar(&parsing, inicio.elapsed());
                lido
            },
            |feitos| progresso(feitos, total),
        )?;
        for (pedido, lido) in pedidos.iter().zip(lidos) {
            let caminho = pedido.caminho.to_string();
            match lido {
                Lido::Codigo(leitura) => {
                    self.codigo.insert(caminho, Guardado::novo(pedido.carimbo, leitura));
                }
                Lido::Manifesto(leitura) => {
                    self.manifestos.insert(caminho, Guardado::novo(pedido.carimbo, leitura));
                }
            }
        }
        let (disco, parsing) = (disco.into_inner(), parsing.into_inner());
        // Sem nada a ler, a etapa é só de disco.
        Ok((total, if disco + parsing == 0 { 1.0 } else { disco as f64 / (disco + parsing) as f64 }))
    }

    /// Qual leitor lê o arquivo, pela extensão.
    fn leitor_de(&self, caminho: &str) -> Option<usize> {
        let extensao = extensao(caminho);
        self.leitores.iter().position(|l| l.extensoes().contains(&extensao.as_str()))
    }

    fn eh_manifesto(&self, caminho: &str) -> bool {
        self.leitores.iter().any(|l| l.manifestos().contains(&nome_de(caminho)))
    }

    /// Por leitor, as pastas que têm um manifesto dele que descreve um pacote.
    fn pastas_de_pacote(&self) -> Vec<HashSet<&str>> {
        let de = |leitor: &dyn Leitor| {
            let descreve = |g: &Guardado<Vec<Preparado>>| g.leitura.as_ref().is_ok_and(|m| m.iter().any(|m| leitor.define_pacote(m)));
            self.manifestos.iter().filter(|(_, g)| descreve(g)).map(|(rel, _)| pasta_de(rel)).collect()
        };
        self.leitores.iter().map(|leitor| de(leitor.as_ref())).collect()
    }

    /// Quantos arquivos há de cada extensão que nenhum leitor lê (os manifestos são lidos), da mais numerosa à menos.
    fn sem_leitor(&self, arquivos: &[&str]) -> Vec<(String, usize)> {
        let mut contagem: BTreeMap<String, usize> = BTreeMap::new();
        for rel in arquivos.iter().filter(|rel| self.leitor_de(rel).is_none() && !self.eh_manifesto(rel)) {
            *contagem.entry(extensao(rel)).or_default() += 1;
        }
        let mut contagem: Vec<(String, usize)> = contagem.into_iter().collect();
        contagem.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        contagem
    }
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

fn nome_de(caminho: &str) -> &str {
    caminho.rsplit('/').next().unwrap_or(caminho)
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
