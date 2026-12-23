//! O que uma rodada da análise vai fazer, decidido antes de fazer: que arquivos entram nela (`escolher`) e quanto da análise
//! anterior ainda vale (`decidir`). Aqui nada lê o disco nem muda o `Analisador`: quem executa é `Analisador::rodar`.
use super::caminho::{excluido, pasta_de};
use super::leitor::Leitor;
use super::leitura::Carimbo;
use super::{extensao, leitor_de, Atualizacao};
use std::collections::{BTreeSet, HashMap};

/// Um arquivo e qual dos leitores o lê.
pub(super) type ComLeitor<'a> = (&'a str, Carimbo, usize);

/// Os arquivos de uma rodada, cada lista na ordem em que eles foram listados.
pub(super) struct Escolhidos<'a> {
    /// Os que há fora das pastas excluídas. A exclusão tira da análise (não é origem, alvo, item, módulo nem manifesto);
    /// para resolver, o arquivo continua existindo.
    pub ativos: Vec<(&'a str, Carimbo)>,
    pub codigo: Vec<ComLeitor<'a>>,
    /// As páginas (`Leitor::paginas`) dos leitores com código na análise.
    pub paginas: Vec<ComLeitor<'a>>,
    pub manifestos: Vec<(&'a str, Carimbo)>,
}

/// Separa os arquivos `presentes`. Os manifestos `referidos` já conhecidos entram desde o começo, para não serem relidos à
/// toa.
pub(super) fn escolher<'a>(
    leitores: &[Box<dyn Leitor>],
    referidos: &HashMap<String, usize>,
    presentes: &[(&'a str, Carimbo)],
    excluidas: &[String],
) -> Escolhidos<'a> {
    let ativos: Vec<(&str, Carimbo)> = presentes.iter().copied().filter(|(rel, _)| !excluido(excluidas, rel)).collect();
    let codigo: Vec<ComLeitor> = (ativos.iter())
        .filter_map(|&(rel, c)| Some((rel, c, leitor_de(leitores, rel)?)))
        .filter(|&(rel, _, leitor)| !leitores[leitor].ignora(rel))
        .collect();
    let paginas = paginas(leitores, &ativos, &codigo);
    let manifestos = presentes.iter().copied().filter(|(rel, _)| entra_como_manifesto(leitores, referidos, excluidas, rel)).collect();
    Escolhidos { ativos, codigo, paginas, manifestos }
}

/// Se `rel` é um manifesto desta análise. O que outro manda ler (`Leitor::manifestos_referidos`) vale mesmo em pasta
/// excluída, porque quem o estende pode não estar nela; o que só o nome faz manifesto, não.
pub(super) fn entra_como_manifesto(leitores: &[Box<dyn Leitor>], referidos: &HashMap<String, usize>, excluidas: &[String], rel: &str) -> bool {
    referidos.contains_key(rel) || (!excluido(excluidas, rel) && leitores.iter().any(|l| l.e_manifesto(rel)))
}

/// As páginas de `arquivos`, cada uma com o leitor dela. As de uma pasta `testdata` são dados de teste, que citam de
/// propósito o que não há: não se leem.
fn paginas<'a>(leitores: &[Box<dyn Leitor>], arquivos: &[(&'a str, Carimbo)], codigo: &[ComLeitor]) -> Vec<ComLeitor<'a>> {
    let com_codigo: BTreeSet<usize> = codigo.iter().map(|c| c.2).collect();
    let de = |rel: &str| {
        if pasta_de(rel).split('/').any(|pasta| pasta == "testdata") {
            return None;
        }
        let extensao = extensao(rel);
        com_codigo.iter().copied().find(|&i| leitores[i].paginas().contains(&extensao.as_str()) && !leitores[i].ignora(rel))
    };
    arquivos.iter().filter_map(|&(rel, c)| Some((rel, c, de(rel)?))).collect()
}

/// O que se pede de uma análise, além dos arquivos.
#[derive(Clone, Copy)]
pub(super) struct Pedida {
    /// `None` é o calibrado pelo próprio projeto.
    pub limite: Option<usize>,
    pub com_cruas: bool,
}

/// Quanto da análise anterior (`A`) ainda vale.
#[derive(Debug, PartialEq)]
pub(super) enum Passo<A> {
    /// Nada mudou, e ela já tem o que se pede: a resposta é a mesma.
    Repetir(A),
    /// Nada mudou nos arquivos, só no que se pede: os julgamentos são os mesmos, e falta medir.
    Medir(A),
    /// Os manifestos são os de antes: julga-se de novo o que o código que mudou alcança.
    Julgar(A),
    /// Os manifestos podem ser outros, ou não há análise que sirva: antes de julgar, leem-se os que eles mandam ler.
    Completar(Option<A>),
}

/// `anterior` só vem se é dos mesmos arquivos e das mesmas pastas excluídas, com o que se pediu nela.
pub(super) fn decidir<A>(anterior: Option<(A, Pedida)>, agora: Pedida, lido: &Atualizacao) -> Passo<A> {
    match anterior {
        None => Passo::Completar(None),
        Some((a, _)) if !lido.manifestos_mudados.is_empty() => Passo::Completar(Some(a)),
        Some((a, _)) if !lido.mudados.is_empty() => Passo::Julgar(a),
        Some((a, antes)) if antes.limite == agora.limite && (antes.com_cruas || !agora.com_cruas) => Passo::Repetir(a),
        Some((a, _)) => Passo::Medir(a),
    }
}

#[cfg(test)]
mod testes;
