//! Os arquivos que ninguém importa. Quem segue os imports pode não ver o que se cita de outro jeito: num script, numa
//! configuração, num endereço. Por isso o arquivo só sai se o nome dele não aparece em mais nenhum texto do projeto.
use super::caminho::{nome_de, pasta_de};
use super::ferramenta::Ferramenta;
use super::leitura::{em_paralelo, ler};
use super::{gerado, Etapa, Item, Lugar};
use crate::ide::files;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Até quantos bytes de cada arquivo do projeto se procura um nome.
const TETO: u64 = 4 * 1024 * 1024;

/// As tarefas dos de `sem_import` que nenhum outro arquivo do projeto cita.
pub(super) fn itens(dir: &Path, arquivos: &[String], sem_import: Vec<String>, ferramenta: Ferramenta) -> Result<Vec<Item>, String> {
    if sem_import.is_empty() {
        return Ok(Vec::new());
    }
    let ficam = os_que_ficam(dir, arquivos, &sem_import)?;
    Ok(sem_import.iter().filter(|a| !ficam.contains(a.as_str())).map(|a| item(a, ferramenta)).collect())
}

pub(super) fn item(arquivo: &str, ferramenta: Ferramenta) -> Item {
    Item {
        etapa: Etapa::Apagar,
        nome: nome_de(arquivo).to_string(),
        lugares: vec![Lugar { arquivo: arquivo.into(), linha: 1 }],
        nota: "ninguém importa".into(),
        ferramenta: Some(ferramenta),
    }
}

/// De `sem_import`, os que outro arquivo cita, os que um gerador escreveu e os que não se sabe procurar.
fn os_que_ficam<'a>(dir: &Path, arquivos: &[String], sem_import: &'a [String]) -> Result<HashSet<&'a str>, String> {
    let mut por_alvo: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut ficam = HashSet::new();
    for arquivo in sem_import {
        match alvo(arquivo) {
            Some(alvo) => por_alvo.entry(alvo).or_default().push(arquivo),
            None => drop(ficam.insert(arquivo.as_str())),
        }
    }
    let base = files::base_projeto(dir);
    let deste = |arquivo: &String| {
        let Ok(texto) = ler(dir, &base, arquivo, TETO) else { return Vec::new() };
        let citados = citados(&texto).filter_map(|c| por_alvo.get(c)).flatten().copied().filter(|citado| citado != arquivo);
        let gerado = sem_import.iter().map(String::as_str).filter(|a| a == arquivo && gerado(&texto));
        citados.chain(gerado).collect::<Vec<_>>()
    };
    ficam.extend(em_paralelo(arquivos, deste, |_| {})?.into_iter().flatten());
    Ok(ficam)
}

/// O alvo de quem cita um arquivo: o nome sem a extensão, ou a pasta do `index` e do `mod`. `None` quando não dá para procurar por ele.
pub(super) fn alvo(arquivo: &str) -> Option<&str> {
    let nome = nome_de(arquivo);
    let base = nome.rsplit_once('.').map_or(nome, |(antes, _)| antes);
    let alvo = if matches!(base, "index" | "mod") { nome_de(pasta_de(arquivo)) } else { base };
    (!alvo.is_empty() && alvo.chars().all(de_nome)).then_some(alvo)
}

fn de_nome(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Os nomes de arquivo que `texto` cita: com a extensão, em qualquer lugar; sem ela, só entre aspas ou barras.
fn citados(texto: &str) -> impl Iterator<Item = &str> {
    let mut resto = 0;
    std::iter::from_fn(move || {
        let inicio = resto + texto[resto..].find(de_nome)?;
        let fim = texto[inicio..].find(|c| !de_nome(c)).map_or(texto.len(), |n| inicio + n);
        resto = fim;
        Some((inicio, fim))
    })
    .flat_map(move |(inicio, fim)| {
        let nome = &texto[inicio..fim];
        let (antes, depois) = (texto[..inicio].chars().next_back(), texto[fim..].chars().next());
        let solto = matches!(antes, Some('"' | '\'' | '`' | '/')) && matches!(depois, Some('"' | '\'' | '`' | '/' | '?' | '#'));
        let sem_extensao = nome.rsplit_once('.').filter(|(_, e)| matches!(*e, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "rs"));
        [solto.then_some(nome), sem_extensao.map(|(antes, _)| antes)].into_iter().flatten()
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn um_arquivo_e_citado_com_a_extensao_ou_entre_aspas_e_barras() {
        let de = |texto| citados(texto).collect::<Vec<_>>();
        assert_eq!(de("import a from './x/botao-novo'; // botao"), [".", "x", "botao-novo"]);
        assert_eq!(de("node server/main.js"), ["main"]);
        assert_eq!(de("import './ação.js'"), [".", "ação.js", "ação"]);
        assert_eq!(alvo("src/ui/index.ts"), Some("ui"));
        assert_eq!(alvo("src/a.b.tsx"), Some("a.b"));
        assert_eq!(alvo("index.ts"), None);
        assert_eq!(alvo("app/[id].tsx"), None);
    }
}
