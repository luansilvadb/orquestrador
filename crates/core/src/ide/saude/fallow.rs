//! Os arquivos de TypeScript e JavaScript que ninguém importa, e aqueles por onde o programa começa, pelo fallow. Ele segue os
//! imports e conhece os frameworks, mas não o que se cita de outro jeito: num script, numa configuração, num endereço. Por isso
//! o que ele aponta só vale se o nome não aparece em mais nenhum texto do projeto, e se não está onde se guarda o que é rodado à
//! mão ou achado pela pasta.
//!
//! O resto do que ele acha não é tarefa: na exportação sem uso pode sobrar só o `export`, e quem diz é o grafo; a dependência sem
//! uso pode ser pedida por outra.
use super::baixado::Pacote;
use super::caminho::{juntar, nome_de, pasta_de};
use super::ferramenta::{executar, Ferramenta};
use super::leitura::{em_paralelo, ler};
use super::{de_terceiros, e_de_teste, gerado, Etapa, Item, Lugar};
use crate::ide::files;
use crate::proc;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

const FALLOW: Pacote = Pacote {
    nome: "fallow",
    versao: "3.59.1",
    endereco: "https://registry.npmjs.org/@fallow-cli/win32-x64-msvc/-/win32-x64-msvc-3.59.1.tgz",
    sha512: "17e64f975c1d483471da44674e2fb45348f05070e28667884d27e6850cdcce9a81f170f62bc89985a31a2d79b807be8c432526c6c8812afee7330863661a6157",
    programa: "fallow.exe",
};

const PRAZO: Duration = Duration::from_secs(5 * 60);

const SEM_COMECO: &str = "o fallow não achou por onde o programa começa";

/// Até quantos bytes de cada arquivo do projeto se procura um nome.
const TETO: u64 = 4 * 1024 * 1024;

/// As pastas cujo conteúdo se roda à mão, ou é achado por estar nelas.
const PASTAS_DE_CONVENCAO: [&str; 16] = [
    "scripts", "script", "bin", "tools", "migrations", "migration", "seeds", "seed", "playground", "demo", "demos", "docs", "public", "static", "templates", "plugins",
];

#[derive(Deserialize)]
struct Relatorio {
    entry_points: Entradas,
    #[serde(default)]
    unused_files: Vec<Arquivo>,
}

#[derive(Deserialize)]
struct Comecos {
    entry_points: Vec<Arquivo>,
}

#[derive(Deserialize)]
struct Exportados {
    unused_exports: Vec<Exportado>,
}

#[derive(Deserialize)]
struct Exportado {
    path: String,
    export_name: String,
    #[serde(default)]
    reachability_caveats: Vec<String>,
}

#[derive(Deserialize)]
struct Entradas {
    total: usize,
}

#[derive(Deserialize)]
struct Arquivo {
    path: String,
    #[serde(default)]
    reachability_caveats: Vec<String>,
}

/// Os arquivos que ninguém importa no projeto do `package.json` de `raiz`.
pub(super) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let relatorio: Relatorio = perguntar(&dir.join(raiz), &["dead-code"])?;
    if relatorio.entry_points.total == 0 {
        return Err(SEM_COMECO.into());
    }
    conferir(dir, raiz, arquivos, relatorio)
}

/// O que ele sabe dos imports, com os atalhos e os costumes de cada framework.
#[derive(Default)]
pub(super) struct Imports {
    /// Os arquivos por onde o programa começa, também os que um framework acha sozinho.
    pub comecos: HashSet<String>,
    /// O que se exporta e ninguém importa: o arquivo e o nome.
    pub sem_uso: HashSet<(String, String)>,
}

/// Os do que há nos projetos dos `package.json` de `raizes`.
pub(super) fn imports(dir: &Path, raizes: &[&str]) -> Result<Imports, String> {
    let mut imports = Imports::default();
    for raiz in raizes {
        let comecos: Comecos = perguntar(&dir.join(raiz), &["list", "--entry-points"])?;
        if comecos.entry_points.is_empty() {
            return Err(SEM_COMECO.into());
        }
        imports.comecos.extend(comecos.entry_points.iter().map(|a| juntar(raiz, &a.path)));
        let exportados: Exportados = perguntar(&dir.join(raiz), &["dead-code", "--unused-exports"])?;
        let certos = exportados.unused_exports.into_iter().filter(|e| certo(&e.reachability_caveats));
        imports.sem_uso.extend(certos.map(|e| (juntar(raiz, &e.path), e.export_name)));
    }
    Ok(imports)
}

fn perguntar<T: DeserializeOwned>(pasta: &Path, args: &[&str]) -> Result<T, String> {
    let mut cmd = proc::quiet(&FALLOW.programa()?.to_string_lossy());
    cmd.args(args).args(["--format", "json", "--quiet", "--no-cache"]).current_dir(pasta);
    cmd.env("DO_NOT_TRACK", "1").env("FALLOW_TELEMETRY_DISABLED", "1");
    let saida = executar(cmd, "fallow", PRAZO)?;
    // Ele sai com 1 quando acha algo.
    serde_json::from_slice(&saida.out).map_err(|_| {
        let erro = String::from_utf8_lossy(&saida.err).lines().next().unwrap_or_default().trim().to_string();
        if erro.is_empty() { "o fallow falhou".to_string() } else { format!("o fallow falhou ({erro})") }
    })
}

/// O alvo de quem cita um arquivo: o nome sem a extensão, ou a pasta do `index`. `None` quando não dá para procurar por ele.
fn alvo(arquivo: &str) -> Option<&str> {
    let nome = nome_de(arquivo);
    let base = nome.rsplit_once('.').map_or(nome, |(antes, _)| antes);
    let alvo = if base == "index" { nome_de(pasta_de(arquivo)) } else { base };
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
        let sem_extensao = nome.rsplit_once('.').filter(|(_, e)| matches!(*e, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"));
        [solto.then_some(nome), sem_extensao.map(|(antes, _)| antes)].into_iter().flatten()
    })
}

fn de_convencao(arquivo: &str) -> bool {
    let nome = nome_de(arquivo);
    let de_pasta = |pasta: &str| pasta.starts_with('.') || PASTAS_DE_CONVENCAO.contains(&pasta.to_ascii_lowercase().as_str());
    nome.starts_with('.') || nome.contains(".config.") || nome.ends_with(".d.ts") || pasta_de(arquivo).split('/').any(de_pasta)
}

/// Se ele não tem dúvida. O import que ele pode não ter visto, por estar numa pasta que ele não lê, quem procura é a Saúde.
fn certo(ressalvas: &[String]) -> bool {
    ressalvas.iter().all(|r| r == "incomplete-import-graph")
}

/// Do que o fallow apontou, o que é certo: do programa, sem ressalva dele, e que nenhum outro arquivo do projeto cita.
fn conferir(dir: &Path, raiz: &str, arquivos: &[String], relatorio: Relatorio) -> Result<Vec<Item>, String> {
    let do_programa = |arquivo: &str| {
        arquivos.binary_search_by(|a| a.as_str().cmp(arquivo)).is_ok() && !de_terceiros(arquivo) && !e_de_teste(arquivo) && !de_convencao(arquivo)
    };
    let sem_import: Vec<String> =
        relatorio.unused_files.iter().filter(|a| certo(&a.reachability_caveats)).map(|a| juntar(raiz, &a.path)).filter(|a| do_programa(a)).collect();
    if sem_import.is_empty() {
        return Ok(Vec::new());
    }
    let ficam = os_que_ficam(dir, arquivos, &sem_import)?;
    let item = |arquivo: &String| Item {
        etapa: Etapa::Apagar,
        nome: nome_de(arquivo).to_string(),
        lugares: vec![Lugar { arquivo: arquivo.clone(), linha: 1 }],
        nota: "ninguém importa".into(),
        ferramenta: Some(Ferramenta::Fallow),
    };
    Ok(sem_import.iter().filter(|a| !ficam.contains(a.as_str())).map(item).collect())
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

#[cfg(test)]
mod testes {
    use super::*;
    use crate::testutil::{write, Tmp};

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

    #[test]
    fn so_sai_o_que_nenhum_texto_do_projeto_cita() {
        let t = Tmp::new("orq-saude", "fallow");
        let mut arquivos = Vec::new();
        for (arquivo, texto) in [
            ("app/.lint/regra.json", "{\"plugins\": [\"../src/regra-nossa.ts\"]}"),
            ("app/package.json", "{\"scripts\": {\"dev\": \"node src/partida.js\"}}"),
            ("app/scripts/limpar.ts", ""),
            ("app/src/dito.ts", ""),
            ("app/src/gerado.ts", "// @generated\nexport const gerado = 1;\n"),
            ("app/src/morto.ts", "// morto.ts\n"),
            ("app/src/partida.js", ""),
            ("app/src/regra-nossa.ts", ""),
            ("app/src/uso.test.ts", ""),
            ("leia.md", "veja src/dito.ts"),
        ] {
            write(&t.0, arquivo, texto);
            arquivos.push(arquivo.to_string());
        }
        let relatorio = r#"{"entry_points": {"total": 1}, "unused_files": [
            {"path": "scripts/limpar.ts"}, {"path": "src/dito.ts"}, {"path": "src/gerado.ts"}, {"path": "src/partida.js"}, {"path": "src/regra-nossa.ts"},
            {"path": "src/uso.test.ts"}, {"path": "src/morto.ts", "reachability_caveats": ["incomplete-import-graph"]}]}"#;
        let itens = conferir(&t.0, "app", &arquivos, serde_json::from_str(relatorio).unwrap()).unwrap();
        let linhas: Vec<String> = itens.iter().map(Item::linha).collect();
        assert_eq!(linhas, ["APAGAR       morto.ts · app/src/morto.ts:1 · ninguém importa"]);
        let com_duvida = r#"{"entry_points": {"total": 1}, "unused_files": [{"path": "src/morto.ts", "reachability_caveats": ["incomplete-file-analysis"]}]}"#;
        assert!(conferir(&t.0, "app", &arquivos, serde_json::from_str(com_duvida).unwrap()).unwrap().is_empty());
    }
}
