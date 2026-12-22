//! O leitor de Rust. Depender de um arquivo é citar o módulo dele: num `use` ou num caminho no meio do código, seguido
//! pela árvore de módulos da crate e pelas dependências por caminho dos `Cargo.toml`; ou carregá-lo de onde se escreve,
//! com `include!` ou `#[path] mod x;`. O `include_str!` e o `include_bytes!` leem dado: só ligam os dois arquivos na
//! coesão. O `mod x;` sem `#[path]` não é dependência, só monta a árvore: contando, todo `mod.rs` ligaria os irmãos. Um
//! `pub use` não é seguido: a dependência para no módulo que reexporta. Só a medida crua o segue, até a definição (`cru`).
//!
//! Um módulo com um arquivo por sistema (variantes de `cfg`) é a pasta deles, se é uma só; em pastas diferentes, é dúvida.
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
use super::funcoes::{Gramatica, RUST};
use super::leitor::{Extraido, ImportBruto, Leitor, Ligacao, Preparado, Projeto, Resolucao};
use arvore::{um_alvo, Indice};
use fonte::{Caminho, Citado, Fonte, DO_MANIFESTO, INCLUIDO, LIDO_COMO_TEXTO, MONTADO};
use nomes::Alvo;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use tree_sitter::Node;

const FORA_DA_ARVORE: &str = "o arquivo não está em nenhuma árvore de módulos";
const INCLUI_O_QUE_NAO_SE_SABE: &str = "o caminho do `include!` só se sabe ao compilar";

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

    fn extrair(&self, caminho: &str, texto: &str) -> Extraido {
        let arvore = sintaxe::analisar(texto);
        let funcoes = arvore.as_ref().map(|arvore| Arc::new(RUST.funcoes(caminho, texto, arvore.root_node())));
        let (imports, fonte) = fonte::ler(texto, arvore);
        let com_erro = fonte.com_erro;
        Extraido { imports, dados: Some(Arc::new(fonte)), com_erro, funcoes: funcoes.unwrap_or_default() }
    }

    fn ver_arvore(&self, _caminho: &str, texto: &str, f: &mut dyn FnMut(&Gramatica, Node)) {
        if let Some(arvore) = sintaxe::analisar(texto) {
            f(&RUST, arvore.root_node());
        }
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
            return resolver_incluido(arquivo, incluido, projeto);
        }
        // `extrair` e `indexar` são deste leitor: o resto sempre está lá.
        let Some(indice) = projeto.indice::<Indice>() else { return Resolucao::Externa };
        let Some(fonte) = indice.fonte(arquivo) else { return Resolucao::Externa };
        let Some((bloco, resto)) = import.especificador.split_once(' ') else { return Resolucao::Externa };
        let Ok(bloco) = bloco.parse::<usize>() else { return Resolucao::Externa };
        let modulo = fonte.escopos[bloco].modulo;
        let nos = indice.nos_de(arquivo, modulo);
        if let Some(i) = resto.strip_prefix("mod ").and_then(|i| i.parse().ok()) {
            return resolver_mod(indice, arquivo, fonte, i, projeto);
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
                Alvo::Modulo(alvo) | Alvo::Item(alvo) | Alvo::Oculto(alvo) | Alvo::Incerto(alvo) => Some(indice.alvo_de(alvo, no)),
                Alvo::Externo => None,
                Alvo::Duvida(motivo) => return Resolucao::NaoResolvida(motivo.into()),
            });
        }
        match (alvos.len(), alvos.pop_first()) {
            (1, Some(Some(alvo))) => Resolucao::Interna(alvo),
            (0, _) | (1, Some(None)) => Resolucao::Externa,
            _ => Resolucao::NaoResolvida("o arquivo está em mais de uma árvore de módulos, com alvos diferentes".into()),
        }
    }
}

/// O arquivo de um `include!` ou irmão: parte da pasta de quem inclui ou da do `Cargo.toml` (`DO_MANIFESTO`).
fn resolver_incluido(arquivo: &str, incluido: &str, projeto: &Projeto) -> Resolucao {
    let alvo = match incluido.strip_prefix(DO_MANIFESTO) {
        None if incluido == MONTADO => return Resolucao::NaoResolvida(INCLUI_O_QUE_NAO_SE_SABE.into()),
        None => resolver_relativo(pasta_de(arquivo), incluido),
        Some(resto) => {
            let pasta = projeto.indice::<Indice>().and_then(|indice| indice.pasta_do_manifesto(arquivo, projeto));
            // Sem a barra, o texto continua o nome da pasta do pacote.
            let Some(pasta) = pasta.filter(|_| resto.starts_with(['/', '\\'])) else { return Resolucao::NaoResolvida(INCLUI_O_QUE_NAO_SE_SABE.into()) };
            resolver_relativo(pasta, resto.trim_start_matches(['/', '\\']))
        }
    };
    match alvo {
        None => Resolucao::Externa,
        Some(alvo) if projeto.tem_arquivo(&alvo) => Resolucao::Interna(alvo),
        Some(_) => Resolucao::NaoResolvida("o arquivo incluído não existe".into()),
    }
}

/// O `mod x;` na posição `i` de `Fonte::modulos`: só é dependência quando um atributo diz o arquivo.
fn resolver_mod(indice: &Indice, arquivo: &str, fonte: &Fonte, i: usize, projeto: &Projeto) -> Resolucao {
    let declaracao = &fonte.modulos[i];
    let bloco = fonte.escopos[declaracao.escopo].modulo;
    if indice.nos_de(arquivo, bloco).is_empty() {
        // Sem árvore só se sabe de onde parte o `#[path]` escrito direto no arquivo: da pasta dele.
        let escrito = declaracao.atributo.as_ref().filter(|_| bloco == 0);
        let alvo = escrito.and_then(|caminho| resolver_relativo(pasta_de(arquivo), caminho)).filter(|alvo| projeto.tem_arquivo(alvo));
        return alvo.map_or(Resolucao::Externa, Resolucao::Interna);
    }
    match indice.arquivos_do_mod(arquivo, i) {
        None => Resolucao::NaoResolvida("o `mod` não tem arquivo".into()),
        Some(_) if !declaracao.por_atributo() => Resolucao::Externa,
        Some(achados) => um_alvo(achados.iter().map(String::as_str))
            .map_or(Resolucao::NaoResolvida("o módulo tem um arquivo por `cfg`, em pastas diferentes".into()), Resolucao::Interna),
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
