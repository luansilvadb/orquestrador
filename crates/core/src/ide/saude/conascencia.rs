//! A conascência (Meilir Page-Jones, 1992) diz qual é a ligação por trás de um acoplamento. Duas formas por ora: a de
//! Nome (o que a origem chama pelo nome no destino) e a de Posição (a chamada que depende da ordem de muitos argumentos).
//! A de Algoritmo virá do código duplicado e pode ligar módulos sem import entre si: por isso o achado é um registro
//! próprio, e não um enfeite da aresta de import.
use super::caminho::{alfabetica, ate_a_raiz};
use super::{Dependencia, Modulo};
use std::cmp::Reverse;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Os dois módulos de um achado.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Par {
    /// De quem usa para quem é usado: Nome e Posição.
    Orientado { origem: String, destino: String },
    /// Sem direção, reservado para Algoritmo: {A, B} é {B, A}.
    SemDirecao(Dupla),
}

/// Dois módulos em ordem fixa, para a troca deles não dar outro par. Só `Par::sem_direcao` a monta.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dupla(String, String);

impl Dupla {
    pub fn modulos(&self) -> (&str, &str) {
        (&self.0, &self.1)
    }
}

impl Par {
    pub fn orientado(origem: impl Into<String>, destino: impl Into<String>) -> Par {
        Par::Orientado { origem: origem.into(), destino: destino.into() }
    }

    pub fn sem_direcao(um: impl Into<String>, outro: impl Into<String>) -> Par {
        let (um, outro) = (um.into(), outro.into());
        Par::SemDirecao(if outro < um { Dupla(outro, um) } else { Dupla(um, outro) })
    }
}

/// Se os dois módulos são do mesmo pacote: a pasta do manifesto mais próximo acima, ou a raiz do projeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Localidade {
    MesmoPacote,
    OutroPacote,
}

/// Um nome do destino que a origem usa, e quantas vezes.
#[derive(Clone, Debug, PartialEq)]
pub struct Nome {
    pub nome: String,
    pub usos: usize,
}

/// Uma chamada que cruza a fronteira com muitos argumentos posicionais.
#[derive(Clone, Debug, PartialEq)]
pub struct Posicao {
    /// `modulo::funcao` ou `modulo::Tipo::funcao` em Rust, `pacote.Funcao` em Go.
    pub funcao: String,
    pub argumentos: usize,
    pub arquivo: String,
    /// A partir de 1.
    pub linha: u32,
    /// A partir de 1, em unidades UTF-16.
    pub coluna: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Forma {
    Nome(Nome),
    Posicao(Posicao),
}

/// Um achado de conascência.
#[derive(Clone, Debug, PartialEq)]
pub struct Conascencia {
    pub par: Par,
    pub localidade: Localidade,
    pub forma: Forma,
}

/// Os casos do projeto inteiro e quantos deles nenhuma violação de acoplamento mostra.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contagem {
    pub total: usize,
    pub fora_das_violacoes: usize,
}

/// O que separa dois achados do mesmo par: o nome, ou o lugar da chamada.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Chave {
    Nome(String),
    Chamada(String, u32, u32),
}

/// Os achados de uma análise: um por par e por aquilo que o liga.
#[derive(Default)]
pub(super) struct Registro(BTreeMap<(Par, Chave), Conascencia>);

impl Registro {
    /// O mesmo nome no mesmo par soma os usos.
    pub(super) fn anotar(&mut self, achado: Conascencia) {
        let chave = match &achado.forma {
            Forma::Nome(n) => Chave::Nome(n.nome.clone()),
            Forma::Posicao(p) => Chave::Chamada(p.arquivo.clone(), p.linha, p.coluna),
        };
        match self.0.entry((achado.par.clone(), chave)) {
            Entry::Vacant(vaga) => {
                vaga.insert(achado);
            }
            Entry::Occupied(mut ja) => {
                if let (Forma::Nome(ja), Forma::Nome(novo)) = (&mut ja.get_mut().forma, achado.forma) {
                    ja.usos += novo.usos;
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn achados(&self) -> impl Iterator<Item = &Conascencia> {
        self.0.values()
    }
}

/// Leva a cada violação de acoplamento a conascência dos arquivos sob ela com cada módulo de fora, e ordena as áreas e esses
/// módulos.
/// `localidade(arquivo, modulo)` diz de que lado da fronteira de pacote o módulo está para o arquivo. Devolve as contagens
/// de Nome e de Posição, em que o exibido é o que de fato chegou a alguma violação.
pub(super) fn anexar(modulos: &mut [Modulo], registro: &Registro, localidade: impl Fn(&str, &str) -> Localidade) -> (Contagem, Contagem) {
    // Os de Nome e de Posição, que são os orientados, por destino.
    let mut por_destino: HashMap<&str, Vec<(usize, &str, &Forma)>> = HashMap::new();
    let orientados = registro.0.values().filter_map(|a| match &a.par {
        Par::Orientado { origem, destino } => Some((origem.as_str(), destino.as_str(), &a.forma)),
        Par::SemDirecao(_) => None,
    });
    for (i, (origem, destino, forma)) in orientados.clone().enumerate() {
        por_destino.entry(destino).or_default().push((i, origem, forma));
    }
    let mut exibidos = HashSet::new();
    for modulo in modulos {
        let violado = modulo.acoplamento.viola;
        for area in &mut modulo.acoplamento.areas {
            for dependencia in &mut area.dependencias {
                // Os arquivos sob a violação podem ser de pacotes diferentes: basta um ser de outro.
                if dependencia.citacoes.iter().any(|c| localidade(&c.arquivo, &dependencia.modulo) == Localidade::OutroPacote) {
                    dependencia.localidade = Localidade::OutroPacote;
                }
                if !violado {
                    continue;
                }
                let mut nomes: BTreeMap<&str, usize> = BTreeMap::new();
                for &(i, origem, forma) in por_destino.get(dependencia.modulo.as_str()).into_iter().flatten() {
                    if !ate_a_raiz(origem).any(|p| p == modulo.caminho) {
                        continue;
                    }
                    exibidos.insert(i);
                    match forma {
                        Forma::Nome(n) => *nomes.entry(&n.nome).or_default() += n.usos,
                        Forma::Posicao(p) => dependencia.posicoes.push(p.clone()),
                    }
                }
                dependencia.nomes = nomes.into_iter().map(|(nome, usos)| Nome { nome: nome.to_string(), usos }).collect();
                dependencia.nomes.sort_by(|a, b| b.usos.cmp(&a.usos).then_with(|| alfabetica(&a.nome, &b.nome)));
                dependencia.posicoes.sort_by(|a, b| {
                    (b.argumentos.cmp(&a.argumentos).then_with(|| alfabetica(&a.funcao, &b.funcao)))
                        .then_with(|| alfabetica(&a.arquivo, &b.arquivo))
                        .then_with(|| (a.linha, a.coluna).cmp(&(b.linha, b.coluna)))
                });
            }
            if violado {
                area.dependencias.sort_by(|a, b| {
                    let de_uma = |d: &Dependencia| ordem(std::slice::from_ref(d));
                    de_uma(a).cmp(&de_uma(b)).then_with(|| alfabetica(&a.modulo, &b.modulo))
                });
            }
        }
        if violado {
            modulo.acoplamento.areas.sort_by(|a, b| {
                ordem(&a.dependencias).cmp(&ordem(&b.dependencias)).then_with(|| alfabetica(&a.caminho, &b.caminho))
            });
        }
    }
    let (mut nome, mut posicao) = (Contagem::default(), Contagem::default());
    for (i, (_, _, forma)) in orientados.enumerate() {
        let contagem = match forma {
            Forma::Nome(_) => &mut nome,
            Forma::Posicao(_) => &mut posicao,
        };
        contagem.total += 1;
        contagem.fora_das_violacoes += usize::from(!exibidos.contains(&i));
    }
    (nome, posicao)
}

/// Por onde se ordenam, numa violação, as áreas e as pastas de cada uma, antes do caminho: outro pacote antes do mesmo;
/// em cada grupo, quem tem Posição, depois o maior grau de Nome. Uma área vale pelo que têm as pastas dela.
fn ordem(dependencias: &[Dependencia]) -> (bool, bool, Reverse<usize>) {
    (
        dependencias.iter().all(|d| d.localidade == Localidade::MesmoPacote),
        dependencias.iter().all(|d| d.posicoes.is_empty()),
        Reverse(dependencias.iter().map(|d| d.nomes.len()).sum()),
    )
}
