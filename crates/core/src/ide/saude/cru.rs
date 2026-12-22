//! A medida crua de cada pasta: a que a partida e a seção SAÚDE comparam (`partida`). A da tela conta por área, tira o que é
//! comum ao projeto e olha o nome dos arquivos. Isso serve para escolher o que mostrar, mas o número também cai quando
//! alguém só move ou renomeia um arquivo. Aqui não há área, comum nem palavra: um nome usado de fora é ele e o lugar onde
//! está definido, e só deixa de contar quando ninguém na pasta o usa mais.
//!
//! O nome é seguido pelas reexportações até a definição (`Ofertas`): passar 12 módulos por uma fachada, na pasta ou fora
//! dela, não muda a conta. O que se segue é só o repasse escrito (`export … from`, `export { a }` do que se importou,
//! `pub use`). A busca para, e o nome fica com o último lugar certo, onde alguém faz coisa nova do que recebeu (um objeto
//! com os módulos dentro, como o de um `module.exports`, ou uma função que só chama outra) e onde dois repasses discordam.
//!
//! Um import curinga (`use x::*`, `import . "x"`, `export * from`, o módulo inteiro passado como valor) não diz os nomes que
//! traz, e trocar por ele os imports escritos baixa os nomes sem desfazer dependência nenhuma: ele é contado à parte.
use super::caminho::{ate_a_raiz, pasta_de, sob};
use super::julgamento::Julgado;
use super::leitor::{Oferta, Ponto, TUDO};
use super::medidas::Grafo;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Quantos repasses se seguem por nome: bem mais do que se escreve, e um ciclo acaba.
const PASSOS: usize = 256;

/// Os números crus de uma pasta, com as subpastas dela.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Crua {
    /// As pastas de fora em que está algo de que ela depende, também as comuns ao projeto. É só contexto: juntar os
    /// arquivos de fora numa pasta a diminui sem desfazer dependência nenhuma.
    pub pastas: usize,
    /// Pares distintos (lugar onde está definido, nome) dos nomes usados de fora.
    pub nomes: usize,
    /// Os imports curinga do que é de fora, cujos nomes não estão em `nomes`.
    pub curingas: usize,
    /// Os arquivos de código.
    pub arquivos: usize,
    /// `Grafo::grupos_por_import`; `None` quando a coesão está em dúvida.
    pub grupos: Option<usize>,
}

/// Toda pasta com algum arquivo na análise.
pub(super) type Cruas = BTreeMap<String, Crua>;

/// O lugar em que um nome está definido, e o nome, quase sempre de um pedaço só (ver `sem_dono`). Vazio é o próprio lugar (um
/// módulo inteiro).
type Definicao<'a> = (&'a str, Vec<&'a str>);

/// O que um lugar oferece.
#[derive(Default)]
struct Casa<'a> {
    nomes: HashMap<&'a str, Vec<&'a Oferta>>,
    /// Os `export * from` e `pub use x::*`.
    tudo: Vec<&'a Oferta>,
}

/// O que cada lugar do projeto oferece a quem o usa.
struct Ofertas<'a>(HashMap<&'a str, Casa<'a>>);

impl<'a> Ofertas<'a> {
    fn de(ofertas: impl Iterator<Item = &'a Oferta>) -> Ofertas<'a> {
        let mut casas: HashMap<&str, Casa> = HashMap::new();
        for oferta in ofertas {
            let casa = casas.entry(&oferta.lugar).or_default();
            match &oferta.nome {
                Some(nome) => casa.nomes.entry(nome).or_default().push(oferta),
                None => casa.tudo.push(oferta),
            }
        }
        Ofertas(casas)
    }

    /// Onde está definido o que se escreve como `caminho` a partir de `lugar`. O que ninguém diz de onde vem é de `lugar`.
    fn definicao(&self, lugar: &'a str, caminho: &[&'a str], passos: &mut usize) -> Definicao<'a> {
        let Some((&nome, dentro)) = caminho.split_first() else { return (lugar, Vec::new()) };
        self.repassado(lugar, nome, dentro, passos).unwrap_or_else(|| (lugar, sem_dono(lugar, caminho).to_vec()))
    }

    /// A definição de `nome` quando `lugar` diz de onde ele vem, e todos os que o dizem concordam.
    fn repassado(&self, lugar: &'a str, nome: &'a str, dentro: &[&'a str], passos: &mut usize) -> Option<Definicao<'a>> {
        *passos = passos.checked_sub(1)?;
        let mut definicoes = HashSet::new();
        for oferta in self.quem_oferece(lugar, nome, !dentro.is_empty(), passos) {
            definicoes.insert(match &oferta.de {
                None => (oferta.lugar.as_str(), vec![nome]),
                Some(de) => {
                    let caminho: Vec<&str> = de.caminho.iter().map(String::as_str).chain(dentro.iter().copied()).collect();
                    self.definicao(&de.lugar, &caminho, passos)
                }
            });
        }
        let mut definicoes = definicoes.into_iter();
        definicoes.next().filter(|_| definicoes.next().is_none())
    }

    /// Quem dá `nome` a quem o pede a `lugar`: ele mesmo ou, se não o tem, cada um dos que ele repassa por inteiro, em
    /// cadeia. Com `por_dentro`, o nome é só passagem (`nome::x`), e entre um módulo e um item vale o módulo; sem, o item.
    fn quem_oferece(&self, lugar: &'a str, nome: &str, por_dentro: bool, passos: &mut usize) -> Vec<&'a Oferta> {
        let e_modulo = |oferta: &Oferta| oferta.de.as_ref().is_some_and(|de| de.caminho.is_empty());
        let mut achadas = Vec::new();
        let (mut vistos, mut falta) = (HashSet::from([lugar]), vec![lugar]);
        while let Some(atual) = falta.pop() {
            let Some(casa) = self.0.get(atual) else { continue };
            // Do que é repassado por inteiro só passa o que está aberto.
            let serve = |oferta: &&Oferta| atual == lugar || oferta.aberta;
            let dele: Vec<&Oferta> = casa.nomes.get(nome).into_iter().flatten().copied().filter(serve).collect();
            if !dele.is_empty() {
                let ha_do_tipo = dele.iter().any(|o| e_modulo(o) == por_dentro);
                achadas.extend(dele.into_iter().filter(|o| !ha_do_tipo || e_modulo(o) == por_dentro));
                continue;
            }
            for de in casa.tudo.iter().copied().filter(serve).filter_map(|oferta| oferta.de.as_ref()) {
                let caminho: Vec<&str> = de.caminho.iter().map(String::as_str).collect();
                // De um enum (`pub use Erro::*`) saem variantes, e o nome continua daqui.
                let (origem, nome) = self.definicao(&de.lugar, &caminho, passos);
                if nome.is_empty() && vistos.insert(origem) {
                    falta.push(origem);
                }
            }
        }
        achadas
    }
}

/// O nome, no começo de um caminho que ninguém diz de onde vem. Em Rust, antes de um `::` há um módulo ou um tipo, e o módulo
/// pode ser de código gerado, que não se lê: o nome vai até o tipo, ou até o fim, para os 90 de um `gerado::api` não
/// virarem um só. Nas outras, o que vem depois do primeiro é dele (o campo de um objeto).
fn sem_dono<'c, 'a>(lugar: &str, caminho: &'c [&'a str]) -> &'c [&'a str] {
    let rust = lugar.split("::").next().is_some_and(|arquivo| arquivo.ends_with(".rs"));
    let tipo = || caminho.iter().position(|nome| nome.starts_with(char::is_uppercase)).unwrap_or(caminho.len() - 1);
    &caminho[..=if rust { tipo() } else { 0 }]
}

/// `codigo` são os arquivos de código da análise, cada um com o que se concluiu dele.
pub(super) fn medir<'a>(grafo: &Grafo, codigo: impl Iterator<Item = (&'a str, &'a Julgado)> + Clone) -> Cruas {
    let ofertas = Ofertas::de(codigo.clone().flat_map(|(_, julgado)| &julgado.ofertas));
    let mut definicoes: HashMap<&Ponto, Definicao> = HashMap::new();
    let mut nomes: HashMap<&str, HashSet<&Definicao>> = HashMap::new();
    let mut curingas: HashMap<&str, usize> = HashMap::new();
    let mut arquivos: HashMap<&str, usize> = HashMap::new();
    for ponto in codigo.clone().flat_map(|(_, julgado)| julgado.usados.iter().chain(&julgado.abertos)) {
        definicoes.entry(ponto).or_insert_with(|| {
            let caminho: Vec<&str> = ponto.caminho.iter().map(String::as_str).collect();
            ofertas.definicao(&ponto.lugar, &caminho, &mut PASSOS.clone())
        });
    }
    for (arquivo, julgado) in codigo {
        for pasta in ate_a_raiz(pasta_de(arquivo)) {
            *arquivos.entry(pasta).or_default() += 1;
        }
        // Da primeira pasta que contém também o lugar para cima, o que há nele é de dentro.
        let de_fora = |lugar: &'a str| ate_a_raiz(pasta_de(arquivo)).take_while(move |pasta| !sob(lugar, pasta));
        for ponto in &julgado.abertos {
            let (lugar, nome) = &definicoes[ponto];
            // O de um enum que chega por um repasse é um nome, e está entre os usados.
            if nome.last() == Some(&TUDO) {
                for pasta in de_fora(lugar) {
                    *curingas.entry(pasta).or_default() += 1;
                }
            }
        }
        for (i, ponto) in julgado.usados.iter().enumerate() {
            let definicao @ (lugar, nome) = &definicoes[ponto];
            // O módulo inteiro só conta quando nada dele é citado pelo nome. Eles vêm em ordem: o que o arquivo escreve mais
            // para dentro do mesmo caminho é o seguinte.
            let mais_dentro = || julgado.usados.get(i + 1).is_some_and(|p| p.lugar == ponto.lugar && p.caminho.starts_with(&ponto.caminho));
            if nome.last() == Some(&TUDO) || nome.is_empty() && mais_dentro() {
                continue;
            }
            for pasta in de_fora(lugar) {
                nomes.entry(pasta).or_default().insert(definicao);
            }
        }
    }
    // O mesmo vale entre os arquivos da pasta: um importa o módulo para o repassar, e outro usa o que há nele.
    let quantos = |nomes: &HashSet<&Definicao>| {
        let por_fora: HashSet<(&str, &[&str])> = nomes.iter().flat_map(|(lugar, nome)| (0..nome.len()).map(|n| (*lugar, &nome[..n]))).collect();
        nomes.iter().filter(|(lugar, nome)| !por_fora.contains(&(*lugar, nome.as_slice()))).count()
    };
    let de = |pasta: &str| Crua {
        pastas: grafo.externos().get(pasta).map_or(0, HashMap::len),
        nomes: nomes.get(pasta).map_or(0, quantos),
        curingas: curingas.get(pasta).copied().unwrap_or_default(),
        arquivos: arquivos.get(pasta).copied().unwrap_or_default(),
        grupos: grafo.grupos_por_import(pasta),
    };
    grafo.pastas().map(|pasta| (pasta.to_string(), de(pasta))).collect()
}
