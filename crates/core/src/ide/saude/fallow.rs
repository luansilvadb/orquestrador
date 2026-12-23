//! APAGAR em TypeScript e JavaScript: o arquivo que ninguém importa e o que se exporta sem ninguém usar, pelo fallow. Ele segue
//! os imports e conhece os frameworks, mas não o que se cita de outro jeito: num script, numa configuração, num endereço. Por
//! isso o que ele aponta só vale se o nome não aparece em mais nenhum texto do projeto, e se não está onde se guarda o que é
//! rodado à mão ou achado pela pasta. As dependências sem uso ficam de fora: quem as pede pode ser outra dependência.
use super::apagar::NINGUEM_USA;
use super::caminho::{juntar, nome_de, pasta_de};
use super::ferramenta::{executar, Ferramenta};
use super::funcoes::palavras;
use super::leitura::{em_paralelo, ler};
use super::{de_terceiros, e_de_teste, gerado, Etapa, Item, Lugar};
use crate::ide::files;
use crate::{platform, proc};
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const VERSAO: &str = "3.59.1";
const ENDERECO: &str = "https://registry.npmjs.org/@fallow-cli/win32-x64-msvc/-/win32-x64-msvc-3.59.1.tgz";
/// O SHA-512 do pacote, o que o npm publica dele. Outro conteúdo não é instalado.
const SHA512: &str = "17e64f975c1d483471da44674e2fb45348f05070e28667884d27e6850cdcce9a81f170f62bc89985a31a2d79b807be8c432526c6c8812afee7330863661a6157";

const PRAZO: Duration = Duration::from_secs(5 * 60);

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
    #[serde(default)]
    unused_exports: Vec<Exportado>,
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

#[derive(Deserialize)]
struct Exportado {
    path: String,
    export_name: String,
    line: u32,
    #[serde(default)]
    reachability_caveats: Vec<String>,
}

/// O que ninguém usa no projeto do `package.json` de `raiz`.
pub(super) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let mut cmd = proc::quiet(&programa()?.to_string_lossy());
    cmd.args(["dead-code", "--format", "json", "--quiet", "--no-cache"]).current_dir(dir.join(raiz));
    cmd.env("DO_NOT_TRACK", "1").env("FALLOW_TELEMETRY_DISABLED", "1");
    let saida = executar(cmd, "fallow", PRAZO)?;
    // Ele sai com 1 quando acha algo.
    let relatorio: Relatorio = serde_json::from_slice(&saida.out).map_err(|_| {
        let erro = String::from_utf8_lossy(&saida.err).lines().next().unwrap_or_default().trim().to_string();
        if erro.is_empty() { "o fallow falhou".to_string() } else { format!("o fallow falhou ({erro})") }
    })?;
    if relatorio.entry_points.total == 0 {
        return Err("o fallow não achou por onde o programa começa".into());
    }
    conferir(dir, raiz, arquivos, relatorio)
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

/// Do que o fallow apontou, o que é certo: do programa, sem ressalva dele, e que nenhum texto do projeto cita.
fn conferir(dir: &Path, raiz: &str, arquivos: &[String], relatorio: Relatorio) -> Result<Vec<Item>, String> {
    // O import que ele pode não ter visto, por estar numa pasta que ele não lê, é o que se procura aqui.
    let certo = |ressalvas: &[String]| ressalvas.iter().all(|r| r == "incomplete-import-graph");
    let do_programa = |arquivo: &str| {
        arquivos.binary_search_by(|a| a.as_str().cmp(arquivo)).is_ok() && !de_terceiros(arquivo) && !e_de_teste(arquivo) && !de_convencao(arquivo)
    };
    let sem_import: Vec<String> =
        relatorio.unused_files.iter().filter(|a| certo(&a.reachability_caveats)).map(|a| juntar(raiz, &a.path)).filter(|a| do_programa(a)).collect();
    let sem_uso: Vec<(String, &str, u32)> = relatorio
        .unused_exports
        .iter()
        .filter(|e| certo(&e.reachability_caveats) && e.export_name != "default" && palavras(&e.export_name).eq([e.export_name.as_str()]))
        .map(|e| (juntar(raiz, &e.path), e.export_name.as_str(), e.line))
        .filter(|(arquivo, ..)| do_programa(arquivo))
        .collect();
    if sem_import.is_empty() && sem_uso.is_empty() {
        return Ok(Vec::new());
    }

    let citacoes = Citacoes::procurar(dir, arquivos, &sem_import, sem_uso.iter().map(|(_, nome, _)| *nome).collect())?;
    let item = |nome: &str, arquivo: &str, linha: u32, nota: &str| Item {
        etapa: Etapa::Apagar,
        nome: nome.to_string(),
        lugares: vec![Lugar { arquivo: arquivo.to_string(), linha }],
        nota: nota.to_string(),
        ferramenta: Some(Ferramenta::Fallow),
    };
    let soltos = sem_import.iter().filter(|a| citacoes.so_ele_se_cita(a)).map(|a| item(nome_de(a), a, 1, "ninguém importa"));
    let sozinhos = sem_uso.iter().filter(|(arquivo, nome, _)| citacoes.uma_vez_so(arquivo, nome));
    Ok(soltos.chain(sozinhos.map(|(arquivo, nome, linha)| item(nome, arquivo, *linha, NINGUEM_USA))).collect())
}

/// Onde os textos do projeto citam o que o fallow apontou.
#[derive(Default)]
struct Citacoes<'a> {
    /// Por alvo, os arquivos que o citam.
    citam: HashMap<&'a str, Vec<&'a str>>,
    /// Quantas vezes cada nome exportado aparece no projeto.
    vezes: HashMap<&'a str, usize>,
    /// Os arquivos que um gerador escreveu.
    gerados: HashSet<&'a str>,
}

impl<'a> Citacoes<'a> {
    fn procurar(dir: &Path, arquivos: &'a [String], sem_import: &'a [String], nomes: HashSet<&'a str>) -> Result<Citacoes<'a>, String> {
        let alvos: HashSet<&str> = sem_import.iter().filter_map(|a| alvo(a)).collect();
        let base = files::base_projeto(dir);
        let num_arquivo = |arquivo: &String| {
            let texto = ler(dir, &base, arquivo, TETO).ok()?;
            let citados: HashSet<&str> = citados(&texto).filter_map(|c| alvos.get(c).copied()).collect();
            let achados: Vec<&str> = palavras(&texto).filter_map(|p| nomes.get(p).copied()).collect();
            Some((citados, achados, gerado(&texto)))
        };
        let mut citacoes = Citacoes::default();
        for (arquivo, lido) in arquivos.iter().zip(em_paralelo(arquivos, num_arquivo, |_| {})?) {
            let Some((citados, achados, gerado)) = lido else { continue };
            citados.into_iter().for_each(|alvo| citacoes.citam.entry(alvo).or_default().push(arquivo));
            achados.into_iter().for_each(|nome| *citacoes.vezes.entry(nome).or_default() += 1);
            citacoes.gerados.extend(gerado.then_some(arquivo.as_str()));
        }
        Ok(citacoes)
    }

    /// Se nenhum outro arquivo cita este.
    fn so_ele_se_cita(&self, arquivo: &str) -> bool {
        let ninguem = |alvo| self.citam.get(alvo).is_none_or(|quem| quem.iter().all(|q| *q == arquivo));
        !self.gerados.contains(arquivo) && alvo(arquivo).is_some_and(ninguem)
    }

    /// Se o nome só aparece onde é escrito.
    fn uma_vez_so(&self, arquivo: &str, nome: &str) -> bool {
        !self.gerados.contains(arquivo) && self.vezes.get(nome) == Some(&1)
    }
}

/// O programa, na pasta de dados do app. Na primeira vez, baixa-o do npm.
fn programa() -> Result<PathBuf, String> {
    // Um download por vez: dois projetos abertos pedem o mesmo programa.
    static BAIXANDO: Mutex<()> = Mutex::new(());
    let _baixando = BAIXANDO.lock().unwrap_or_else(PoisonError::into_inner);
    let ferramentas = platform::pasta_local_do_usuario().ok_or("a variável LOCALAPPDATA não está definida")?.join("orquestrador").join("ferramentas");
    let pasta = ferramentas.join(format!("fallow-{VERSAO}"));
    let programa = pasta.join("fallow.exe");
    if programa.is_file() {
        return Ok(programa);
    }
    let espera = ferramentas.join(format!("fallow-{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&espera);
    let instalado = baixar(&espera, &pasta);
    let _ = std::fs::remove_dir_all(&espera);
    // Outro processo do app pode ter chegado antes.
    if !programa.is_file() {
        instalado.map_err(|e| format!("não deu para baixar o fallow ({e})"))?;
    }
    let versoes = std::fs::read_dir(&ferramentas).into_iter().flatten().flatten().map(|e| e.path());
    let velha = |p: &PathBuf| *p != pasta && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("fallow-") && !n.ends_with(".tmp"));
    for velha in versoes.filter(velha) {
        let _ = std::fs::remove_dir_all(velha);
    }
    Ok(programa)
}

/// Baixa o pacote em `espera`, confere-o e põe a pasta dele em `pasta`, com o `curl` e o `tar` do Windows.
fn baixar(espera: &Path, pasta: &Path) -> Result<(), String> {
    let do_windows = |nome: &str| proc::quiet(&format!(r"{}\System32\{nome}", std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())));
    std::fs::create_dir_all(espera).map_err(|e| e.to_string())?;
    let pacote = espera.join("pacote.tgz");
    let mut curl = do_windows("curl.exe");
    curl.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--output"]).arg(&pacote).arg(ENDERECO);
    let concluir = |cmd, nome: &str| {
        let saida = executar(cmd, nome, PRAZO)?;
        if saida.status.success() { Ok(()) } else { Err(saida.texto().trim().to_string()) }
    };
    concluir(curl, "curl")?;
    let bytes = std::fs::read(&pacote).map_err(|e| e.to_string())?;
    let conta: String = Sha512::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if conta != SHA512 {
        return Err("o arquivo que veio não é o esperado".into());
    }
    let mut tar = do_windows("tar.exe");
    tar.arg("-xf").arg(&pacote).arg("-C").arg(espera).arg("package");
    concluir(tar, "tar")?;
    std::fs::rename(espera.join("package"), pasta).map_err(|e| e.to_string())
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
    fn so_fica_o_que_nenhum_texto_do_projeto_cita() {
        let t = Tmp::new("orq-saude", "fallow");
        let mut arquivos = Vec::new();
        for (arquivo, texto) in [
            ("app/.lint/regra.json", "{\"plugins\": [\"../src/regra-nossa.ts\"]}"),
            ("app/package.json", "{\"scripts\": {\"dev\": \"node src/partida.js\"}}"),
            ("app/scripts/limpar.ts", ""),
            ("app/src/gerado.ts", "// @generated\nexport const gerado = 1;\n"),
            ("app/src/morto.ts", "// morto.ts\n"),
            ("app/src/partida.js", ""),
            ("app/src/regra-nossa.ts", ""),
            ("app/src/uso.test.ts", ""),
            ("app/src/usos.ts", "export function sozinha() {}\nexport function daqui() {}\ndaqui();\nexport function dita() {}\n"),
            ("leia.md", "use a `dita`"),
        ] {
            write(&t.0, arquivo, texto);
            arquivos.push(arquivo.to_string());
        }
        let relatorio = r#"{"entry_points": {"total": 1}, "unused_files": [
            {"path": "scripts/limpar.ts"}, {"path": "src/gerado.ts"}, {"path": "src/partida.js"}, {"path": "src/regra-nossa.ts"}, {"path": "src/uso.test.ts"},
            {"path": "src/morto.ts", "reachability_caveats": ["incomplete-import-graph"]}],
            "unused_exports": [{"path": "src/usos.ts", "export_name": "sozinha", "line": 1}, {"path": "src/usos.ts", "export_name": "daqui", "line": 2},
            {"path": "src/usos.ts", "export_name": "dita", "line": 4}, {"path": "src/usos.ts", "export_name": "default", "line": 4},
            {"path": "src/gerado.ts", "export_name": "gerado", "line": 2}]}"#;
        let itens = conferir(&t.0, "app", &arquivos, serde_json::from_str(relatorio).unwrap()).unwrap();
        let linhas: Vec<String> = itens.iter().map(Item::linha).collect();
        assert_eq!(linhas, ["APAGAR       morto.ts · app/src/morto.ts:1 · ninguém importa", "APAGAR       sozinha · app/src/usos.ts:1 · ninguém usa"]);
        let com_duvida = r#"{"entry_points": {"total": 1}, "unused_files": [{"path": "src/morto.ts", "reachability_caveats": ["incomplete-file-analysis"]}]}"#;
        assert!(conferir(&t.0, "app", &arquivos, serde_json::from_str(com_duvida).unwrap()).unwrap().is_empty());
    }
}
