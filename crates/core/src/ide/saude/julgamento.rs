//! O julgamento de um arquivo: para onde vão os imports dele e o que isso diz da conascência. Cada um sai sozinho, sem
//! ver o que se concluiu dos outros: por isso rodam em paralelo, e o de quem não mudou vale de uma análise para a outra.
use super::caminho::{excluido, pasta_de};
use super::conascencia::{Conascencia, Forma, Localidade, Nome, Par, Posicao};
use super::diagnostico::NaoResolvido;
use super::leitor::{Extraido, Leitor, Ligacao, Oferta, Ponto, Projeto, Resolucao};
use super::medidas::{Alvo, Aresta};
use super::{existe, pacote_de, Citacao, Guardado};
use crate::ide::search::SkipReason;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

/// O que o julgamento olha além do próprio arquivo: o mesmo para todos numa análise.
pub(super) struct Cena<'a> {
    pub leitores: &'a [Box<dyn Leitor>],
    pub codigo: &'a HashMap<String, Guardado<Extraido>>,
    pub projeto: Projeto,
    /// Os prefixos das pastas excluídas.
    pub excluidas: &'a [String],
    /// Os arquivos de código da análise por pasta e leitor: é o que um alvo pasta (o pacote) abrange.
    pub pacotes: &'a HashMap<(&'a str, usize), Vec<&'a str>>,
    /// Por leitor, as pastas que têm um manifesto dele que descreve um pacote.
    pub com_pacote: &'a [HashSet<&'a str>],
}

/// De que jeito um alvo foi citado: cada par (arquivo, alvo) vira uma aresta por jeito.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Citado {
    Codigo,
    SoLiga,
    Pacote,
}

/// As dependências de um arquivo: uma por alvo e jeito de citar, na ordem em que aparecem.
#[derive(Default)]
struct Citadas {
    arestas: Vec<Aresta>,
    onde: HashMap<(Citado, String), usize>,
}

impl Citadas {
    /// Fica a primeira citação, mas uma de fora dos testes passa na frente da que está neles: é ela que faz contar.
    fn citar(&mut self, como: Citado, alvo: &str, de_teste: bool, nova: impl FnOnce() -> (Alvo, Citacao)) {
        let aresta = |(alvo, citacao)| Aresta { alvo, citacao, de_teste };
        match self.onde.entry((como, alvo.to_string())) {
            Entry::Vacant(vaga) => {
                vaga.insert(self.arestas.len());
                self.arestas.push(aresta(nova()));
            }
            Entry::Occupied(ja) if self.arestas[*ja.get()].de_teste && !de_teste => self.arestas[*ja.get()] = aresta(nova()),
            Entry::Occupied(_) => {}
        }
    }
}

/// O que se guarda de um arquivo julgado.
#[derive(Default)]
pub(super) struct Julgado {
    /// O arquivo não pôde ser lido: o resto vem vazio.
    pub pulado: Option<SkipReason>,
    pub com_erro: bool,
    pub nao_resolvidos: Vec<NaoResolvido>,
    /// Das páginas: os nomes do que citam e o projeto não tem (`Resolucao::RecursoAusente`).
    pub recursos_ausentes: Vec<String>,
    /// Quantos imports se resolveram só até o pacote.
    pub ate_o_pacote: usize,
    /// As pastas que o arquivo cita de dentro delas, cada uma com a primeira citação.
    pub citadas_de_dentro: Vec<(String, Citacao)>,
    pub arestas: Vec<Aresta>,
    /// O que o arquivo usa de outros, em ordem e sem repetir, e o que ele oferece: é disso que sai a medida crua (`cru`). Os
    /// da pasta dele também estão, porque podem ser só o repasse do que é de fora.
    pub usados: Vec<Ponto>,
    pub ofertas: Vec<Oferta>,
    /// Os imports curinga, também para a medida crua, e também com os da pasta dele.
    pub abertos: Vec<Ponto>,
    /// Os de Nome e de Posição, na ordem em que o leitor os deu.
    pub achados: Vec<Conascencia>,
    pub chamadas_incertas: usize,
    /// Os imports curinga de outra pasta, para o diagnóstico.
    pub curingas: usize,
    /// As senhas do leitor que o julgamento consultou: vencida uma, ele é refeito.
    pub consultas: Vec<u32>,
}

impl Cena<'_> {
    fn excluido(&self, caminho: &str) -> bool {
        excluido(self.excluidas, caminho)
    }

    /// Se o alvo existe no projeto e não está numa pasta excluída.
    fn na_analise(&self, alvo: &str) -> bool {
        existe(&self.projeto, alvo) && !self.excluido(alvo)
    }

    /// O módulo de um alvo que está na análise e do outro lado da fronteira da pasta `origem`.
    fn do_outro_lado(&self, origem: &str, alvo: &str) -> Option<String> {
        let destino = alvo.strip_suffix('/').unwrap_or_else(|| pasta_de(alvo));
        (destino != origem && self.na_analise(alvo)).then(|| destino.to_string())
    }

    /// O que vale, nesta análise, da resolução que o leitor deu: ele não sabe das pastas excluídas nem do que existe.
    fn conferir(&self, resolucao: Resolucao, leitor: usize) -> Resolucao {
        match resolucao {
            Resolucao::Interna(alvo) if !existe(&self.projeto, &alvo) => Resolucao::NaoResolvida("o alvo não existe no projeto".into()),
            // O que resolve para dentro de pasta excluída some sem virar dúvida.
            Resolucao::Interna(alvo) if self.excluido(&alvo) => Resolucao::Externa,
            Resolucao::Interna(alvo) if alvo.strip_suffix('/').is_some_and(|pasta| !self.pacotes.contains_key(&(pasta, leitor))) => {
                Resolucao::NaoResolvida("a pasta importada não tem código".into())
            }
            Resolucao::Pacote(raiz) if !self.projeto.tem_pasta(&raiz) => Resolucao::NaoResolvida("o alvo não existe no projeto".into()),
            Resolucao::Pacote(raiz) if self.excluido(&format!("{raiz}/")) => Resolucao::Externa,
            outra => outra,
        }
    }

    /// A primeira metade: os imports. Devolve também para onde foi cada um, que é de onde a conascência parte.
    pub(super) fn resolver(&self, rel: &str, leitor: usize) -> (Julgado, Vec<Resolucao>) {
        let mut julgado = Julgado::default();
        let extraido = match &self.codigo[rel].leitura {
            Ok(extraido) => extraido,
            Err(motivo) => {
                julgado.pulado = Some(*motivo);
                return (julgado, Vec::new());
            }
        };
        julgado.com_erro = extraido.com_erro;
        let ledor = self.leitores[leitor].as_ref();
        // Descarta o que a thread tenha consultado fora de um julgamento.
        ledor.consultas();
        let mut citadas = Citadas::default();
        let mut resolucoes = Vec::with_capacity(extraido.imports.len());
        for import in &extraido.imports {
            let citacao = || Citacao { arquivo: rel.to_string(), linha: import.linha, coluna: import.coluna, trecho: import.trecho.clone() };
            let de_teste = extraido.funcoes.em_teste(import.linha);
            let resolucao = self.conferir(ledor.resolver(rel, import, &self.projeto), leitor);
            match &resolucao {
                Resolucao::Externa => {}
                Resolucao::CitadaDeDentro(pasta) => {
                    if julgado.citadas_de_dentro.iter().all(|(citada, _)| citada != pasta) {
                        julgado.citadas_de_dentro.push((pasta.clone(), citacao()));
                    }
                }
                Resolucao::NaoResolvida(motivo) => julgado.nao_resolvidos.push(NaoResolvido { citacao: citacao(), motivo: motivo.clone() }),
                Resolucao::RecursoAusente(nome) => julgado.recursos_ausentes.push(nome.clone()),
                Resolucao::Pacote(raiz) => {
                    julgado.ate_o_pacote += 1;
                    citadas.citar(Citado::Pacote, raiz, de_teste, || (Alvo::Pacote(raiz.clone()), citacao()));
                }
                Resolucao::Interna(alvo) => {
                    let arquivos = match alvo.strip_suffix('/') {
                        Some(pasta) => self.pacotes[&(pasta, leitor)].as_slice(),
                        None => &[alvo.as_str()],
                    };
                    // Só a dependência de um arquivo para ele mesmo não conta.
                    let alvos = || arquivos.iter().filter(|a| **a != rel);
                    let como = if ledor.so_liga(rel, import, alvo) { Citado::SoLiga } else { Citado::Codigo };
                    if alvos().next().is_some() {
                        let alvos = || alvos().map(|a| a.to_string()).collect();
                        let monta = if como == Citado::SoLiga { Alvo::SoLiga } else { Alvo::Arquivos };
                        citadas.citar(como, alvo, de_teste, || (monta(alvos()), citacao()));
                    }
                }
            }
            resolucoes.push(resolucao);
        }
        julgado.arestas = citadas.arestas;
        julgado.consultas = ledor.consultas();
        (julgado, resolucoes)
    }

    /// A segunda metade: o que o arquivo usa de cada alvo do outro lado da fronteira da pasta dele.
    pub(super) fn ligar(&self, rel: &str, leitor: usize, julgado: &mut Julgado, resolucoes: &[Resolucao]) {
        let Ok(extraido) = &self.codigo[rel].leitura else { return };
        let ledor = self.leitores[leitor].as_ref();
        ledor.consultas();
        let origem = pasta_de(rel);
        let cruza = |alvo: &str| self.do_outro_lado(origem, alvo);
        let na_analise = |ponto: &Ponto| self.na_analise(ponto.lugar.split("::").next().unwrap_or(&ponto.lugar));
        let achado = |alvo: &str, forma: Forma| {
            let destino = cruza(alvo)?;
            let localidade = localidade(self.leitores, self.com_pacote, rel, &destino);
            Some(Conascencia { par: Par::orientado(origem, destino), localidade, forma })
        };
        for ligacao in ledor.ligacoes(rel, extraido, resolucoes, &self.projeto) {
            match ligacao {
                Ligacao::Nome { alvo, nome, usos } => julgado.achados.extend(achado(&alvo, Forma::Nome(Nome { nome, usos }))),
                Ligacao::Chamada { alvo, funcao, argumentos, linha, coluna } => {
                    let posicao = Posicao { funcao, argumentos, arquivo: rel.to_string(), linha, coluna };
                    julgado.achados.extend(achado(&alvo, Forma::Posicao(posicao)));
                }
                // Sem destino certo não há um lado da fronteira para olhar: basta o nome poder vir do outro, ou não se
                // saber de onde vem, para ela contar, e o que se descartou não sumir.
                Ligacao::ChamadaIncerta { alvos } => {
                    julgado.chamadas_incertas += usize::from(alvos.is_none_or(|alvos| alvos.iter().any(|alvo| cruza(alvo).is_some())));
                }
                Ligacao::Curinga { alvo } => julgado.curingas += usize::from(cruza(&alvo).is_some()),
                Ligacao::Usado(ponto) if na_analise(&ponto) => julgado.usados.push(ponto),
                Ligacao::Tudo(ponto) if na_analise(&ponto) => julgado.abertos.push(ponto),
                Ligacao::Usado(_) | Ligacao::Tudo(_) => {}
                Ligacao::Oferta(oferta) => julgado.ofertas.push(Oferta { de: oferta.de.filter(na_analise), ..oferta }),
            }
        }
        julgado.usados.sort_unstable();
        julgado.usados.dedup();
        julgado.usados.shrink_to_fit();
        julgado.ofertas.shrink_to_fit();
        julgado.abertos.shrink_to_fit();
        julgado.consultas.extend(ledor.consultas());
        julgado.consultas.sort_unstable();
        julgado.consultas.dedup();
        julgado.consultas.shrink_to_fit();
    }
}

/// De que lado da fronteira de pacote o `modulo` está para o `arquivo`.
pub(super) fn localidade(leitores: &[Box<dyn Leitor>], com_pacote: &[HashSet<&str>], arquivo: &str, modulo: &str) -> Localidade {
    let manifestos = &com_pacote[super::leitor_de(leitores, arquivo).unwrap_or(0)];
    match pacote_de(pasta_de(arquivo), manifestos) == pacote_de(modulo, manifestos) {
        true => Localidade::MesmoPacote,
        false => Localidade::OutroPacote,
    }
}
