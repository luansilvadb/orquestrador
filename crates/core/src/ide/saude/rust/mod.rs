//! O leitor de Rust. Depender de um arquivo é citar o módulo dele: num `use` ou num caminho no meio do código, seguido
//! pela árvore de módulos da crate e pelas dependências por caminho dos `Cargo.toml`; ou incluí-lo com `include!`. O
//! `include_str!` e o `include_bytes!` leem dado: só ligam os dois arquivos na coesão. `mod x;` não é dependência, só monta
//! a árvore: contando, todo `mod.rs` ligaria os irmãos. Um `pub use` não é seguido: a dependência para no módulo que
//! reexporta.
//!
//! Perder uma dependência é aceitável; inventar, não: a política de falhar fechado e os limites dela estão em `nomes`.
mod arvore;
mod chamado;
mod escritos;
mod fichas;
mod fonte;
mod ligacoes;
mod manifesto;
mod nomes;
mod rastro;
mod sintaxe;
#[cfg(test)]
mod testes;

use super::caminho::{pasta_de, resolver_relativo};
use super::leitor::{Extraido, ImportBruto, Leitor, Ligacao, Preparado, Projeto, Resolucao};
use arvore::Indice;
use fonte::{Caminho, Citado, Fonte, INCLUIDO, LIDO_COMO_TEXTO};
use nomes::Alvo;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

const FORA_DA_ARVORE: &str = "o arquivo não está em nenhuma árvore de módulos";

pub(super) struct Rust;

impl Leitor for Rust {
    fn extensoes(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn manifestos(&self) -> &'static [&'static str] {
        &["Cargo.toml"]
    }

    fn preparar(&self, _caminho: &str, texto: &str) -> Option<Preparado> {
        Some(Arc::new(manifesto::ler(texto)))
    }

    fn extrair(&self, _caminho: &str, texto: &str) -> Extraido {
        let (imports, fonte) = fonte::ler(texto);
        let com_erro = fonte.com_erro;
        Extraido { imports, dados: Some(Arc::new(fonte)), com_erro }
    }

    fn indexar(&self, arquivos: &[(&str, &Preparado)], projeto: &Projeto) -> Option<Preparado> {
        let fontes = arquivos.iter().filter_map(|&(rel, dados)| Some((rel.to_string(), dados.clone().downcast::<Fonte>().ok()?))).collect();
        Some(Arc::new(arvore::montar(fontes, projeto)))
    }

    fn consultas(&self) -> Vec<u32> {
        arvore::colher_consultas()
    }

    fn vencidas(&self, antes: Option<&Preparado>, depois: Option<&Preparado>, mudados: &[&str]) -> Option<HashSet<u32>> {
        depois?.downcast_ref::<Indice>()?.vencidas(antes?.downcast_ref::<Indice>()?, mudados)
    }

    fn so_liga(&self, _arquivo: &str, import: &ImportBruto, _alvo: &str) -> bool {
        import.especificador.starts_with(LIDO_COMO_TEXTO)
    }

    fn define_pacote(&self, manifesto: &Preparado) -> bool {
        manifesto.downcast_ref::<manifesto::Manifesto>().is_some_and(|m| m.pacote.is_some())
    }

    fn ligacoes(&self, arquivo: &str, lido: &Extraido, resolvidos: &[Resolucao], projeto: &Projeto) -> Vec<Ligacao> {
        let Some(indice) = projeto.indice::<Indice>() else { return Vec::new() };
        let Some(fonte) = indice.fonte(arquivo) else { return Vec::new() };
        ligacoes::de(indice, arquivo, fonte, &lido.imports, resolvidos)
    }

    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao {
        let incluido = [INCLUIDO, LIDO_COMO_TEXTO].iter().find_map(|forma| import.especificador.strip_prefix(forma));
        if let Some(incluido) = incluido {
            return match resolver_relativo(pasta_de(arquivo), incluido) {
                None => Resolucao::Externa,
                Some(alvo) if projeto.tem_arquivo(&alvo) => Resolucao::Interna(alvo),
                Some(_) => Resolucao::NaoResolvida("o arquivo incluído não existe".into()),
            };
        }
        // `extrair` e `indexar` são deste leitor: o resto sempre está lá.
        let Some(indice) = projeto.indice::<Indice>() else { return Resolucao::Externa };
        let Some(fonte) = indice.fonte(arquivo) else { return Resolucao::Externa };
        let Some((bloco, resto)) = import.especificador.split_once(' ') else { return Resolucao::Externa };
        let Ok(bloco) = bloco.parse::<usize>() else { return Resolucao::Externa };
        let modulo = fonte.escopos[bloco].modulo;
        let nos = indice.nos_de(arquivo, modulo);
        if let Some(nome) = resto.strip_prefix("mod ") {
            // Sem árvore não há onde procurar, e `mod` não é dependência.
            return if nos.is_empty() || indice.mod_com_arquivo(arquivo, bloco, nome) {
                Resolucao::Externa
            } else {
                Resolucao::NaoResolvida("o `mod` não tem arquivo".into())
            };
        }
        let citado = Citado::de(resto);
        if nos.is_empty() {
            return fora_da_arvore(indice, fonte, modulo, &citado.caminho);
        }
        // O que uma macro cita sem `$crate` vale onde ela for usada, e lá um módulo pode ter o nome da crate.
        if citado.solto && indice.tem_modulo(&citado.caminho.segmentos[0]) {
            return Resolucao::Externa;
        }
        // O nome de um atributo só é do projeto com o primeiro pedaço à vista: o `#[case::nome]` do `rstest` não é o
        // módulo `case` que um `use *` poderia trazer.
        if citado.atributo && !nos.iter().any(|&no| indice.a_vista(no, bloco, &citado.caminho)) {
            return Resolucao::Externa;
        }
        // O arquivo pode estar em várias árvores (lib e bin, testes com um `mod comum;`): o alvo tem de ser um só, e ser de
        // fora numa delas também é um alvo.
        let mut alvos = BTreeSet::new();
        for &no in nos {
            alvos.insert(match indice.seguir(no, bloco, &citado.caminho, citado.fim, citado.de_use) {
                Alvo::Modulo(alvo) | Alvo::Item(alvo) | Alvo::Oculto(alvo) | Alvo::Incerto(alvo) => Some(indice.nos[alvo].arquivo.as_str()),
                Alvo::Externo => None,
                Alvo::Duvida(motivo) => return Resolucao::NaoResolvida(motivo.into()),
            });
        }
        match (alvos.len(), alvos.first()) {
            (1, Some(&Some(alvo))) => Resolucao::Interna(alvo.to_string()),
            (0, _) | (1, Some(None)) => Resolucao::Externa,
            _ => Resolucao::NaoResolvida("o arquivo está em mais de uma árvore de módulos, com alvos diferentes".into()),
        }
    }
}

/// Um `.rs` que nenhuma crate alcança: não se sabe o que são `crate`, o `super` que sai do arquivo nem o nome de uma crate
/// do projeto, que depende de quem o compila. O que fica nos módulos escritos nele é dele mesmo, e o resto é de fora.
fn fora_da_arvore(indice: &Indice, fonte: &Fonte, modulo: usize, caminho: &Caminho) -> Resolucao {
    let mut resto = caminho.segmentos.as_slice();
    let declarado = |bloco: usize, nome: &str| fonte.modulos.iter().find(|d| fonte.escopos[d.escopo].modulo == bloco && d.nome == nome);
    if resto.first().is_some_and(|nome| indice.nomes_de_crate.contains(nome) && (caminho.global || declarado(modulo, nome).is_none())) {
        return Resolucao::NaoResolvida(FORA_DA_ARVORE.into());
    }
    if caminho.global {
        return Resolucao::Externa;
    }
    match resto.first().map(String::as_str) {
        Some("crate" | "$crate") => return Resolucao::NaoResolvida(FORA_DA_ARVORE.into()),
        Some("self") => resto = &resto[1..],
        _ => {}
    }
    let mut bloco = modulo;
    while resto.first().is_some_and(|s| s == "super") {
        if bloco == 0 {
            return Resolucao::NaoResolvida(FORA_DA_ARVORE.into());
        }
        bloco = fonte.escopos[fonte.escopos[bloco].pai].modulo;
        resto = &resto[1..];
    }
    for segmento in resto {
        match declarado(bloco, segmento).map(|d| d.corpo) {
            Some(Some(corpo)) => bloco = corpo,
            Some(None) => return Resolucao::NaoResolvida(FORA_DA_ARVORE.into()),
            None => break,
        }
    }
    Resolucao::Externa
}
