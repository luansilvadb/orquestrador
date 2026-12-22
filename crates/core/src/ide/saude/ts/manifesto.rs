//! O que se tira dos manifestos: o texto, que o resolvedor lê, o que o leitor precisa saber de cada `package.json` e
//! `pnpm-workspace.yaml` para montar os pacotes do projeto, e os nomes que um lockfile diz instalados (`lockfile`).
use super::lockfile;
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) enum Manifesto {
    Pacote(Pacote),
    /// Um `tsconfig` ou `jsconfig`, como está escrito.
    Config(Arc<str>),
    /// Os padrões dos pacotes, de um `pnpm-workspace.yaml` ou de um `lerna.json`.
    Workspace(Vec<String>),
    /// Os nomes dos pacotes instalados, de um lockfile.
    Lockfile(Arc<HashSet<String>>),
}

pub(super) struct Pacote {
    /// `{}` quando o JSON não se lê: o resolvedor não pode tropeçar num pacote de teste quebrado.
    pub texto: Arc<str>,
    pub nome: Option<String>,
    pub workspaces: Vec<String>,
    /// Nome e especificação de `dependencies`, `devDependencies`, `peerDependencies` e `optionalDependencies`.
    pub dependencias: HashMap<String, String>,
    /// Se tem o campo `imports`, que é o que dá sentido a um `#x`.
    pub tem_imports: bool,
}

pub(super) fn ler(nome: &str, texto: &str) -> Manifesto {
    match nome {
        "package.json" => Manifesto::Pacote(pacote(texto)),
        "pnpm-workspace.yaml" => Manifesto::Workspace(padroes_do_pnpm(texto)),
        "lerna.json" => Manifesto::Workspace(padroes_do_lerna(texto)),
        _ if lockfile::ARQUIVOS.contains(&nome) => Manifesto::Lockfile(Arc::new(lockfile::nomes(nome, texto))),
        _ => Manifesto::Config(texto.into()),
    }
}

fn pacote(texto: &str) -> Pacote {
    let Ok(json @ Value::Object(_)) = serde_json::from_str::<Value>(texto) else {
        return Pacote { texto: "{}".into(), nome: None, workspaces: Vec::new(), dependencias: HashMap::new(), tem_imports: false };
    };
    let textos = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    // `workspaces` é a lista, ou um objeto com ela em `packages` (yarn).
    let workspaces = json.get("workspaces").and_then(|w| textos(w).or_else(|| w.get("packages").and_then(textos)));
    let mut dependencias = HashMap::new();
    for campo in ["peerDependencies", "optionalDependencies", "devDependencies", "dependencies"] {
        for (nome, versao) in json.get(campo).and_then(Value::as_object).into_iter().flatten() {
            dependencias.insert(nome.clone(), versao.as_str().unwrap_or_default().to_string());
        }
    }
    let nome = json.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
    let tem_imports = json.get("imports").is_some();
    Pacote { texto: texto.into(), nome, workspaces: workspaces.unwrap_or_default(), dependencias, tem_imports }
}

/// A lista `packages` de um `lerna.json`, que sem ela é `packages/*`.
fn padroes_do_lerna(texto: &str) -> Vec<String> {
    let Ok(json @ Value::Object(_)) = serde_json::from_str::<Value>(texto) else { return Vec::new() };
    match json.get("packages").and_then(Value::as_array) {
        Some(lista) => lista.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        None => vec!["packages/*".to_string()],
    }
}

/// A lista de `packages:` de um `pnpm-workspace.yaml`, em bloco (`- x`) ou entre colchetes. É só o que se lê dele: o
/// resto do arquivo não muda quais são os pacotes.
fn padroes_do_pnpm(texto: &str) -> Vec<String> {
    let mut linhas = texto.lines().map(sem_comentario);
    let Some(resto) = linhas.find_map(|l| l.strip_prefix("packages:")) else { return Vec::new() };
    let item = |s: &str| s.trim().trim_matches(['"', '\'']).to_string();
    if let Some(comeco) = resto.trim().strip_prefix('[') {
        // A lista entre colchetes pode passar de uma linha.
        let mut lista = comeco.to_string();
        while !lista.contains(']') {
            let Some(linha) = linhas.next() else { break };
            lista.push_str(linha);
        }
        let dentro = lista.split(']').next().unwrap_or_default();
        return dentro.split(',').map(item).filter(|s| !s.is_empty()).collect();
    }
    linhas
        .filter(|l| !l.trim().is_empty())
        .map_while(|l| l.trim_start().strip_prefix("- "))
        .map(item)
        .collect()
}

/// Um `#` fora de aspas começa um comentário.
fn sem_comentario(linha: &str) -> &str {
    let mut aspas = None;
    for (i, c) in linha.char_indices() {
        match (c, aspas) {
            ('"' | '\'', None) => aspas = Some(c),
            (c, Some(a)) if c == a => aspas = None,
            ('#', None) => return linha[..i].trim_end(),
            _ => {}
        }
    }
    linha.trim_end()
}

/// Os padrões de um workspace, que dizem quais pastas com `package.json` são pacotes dele.
pub(super) struct Padroes {
    sim: Vec<Regex>,
    nao: Vec<Regex>,
}

impl Padroes {
    pub(super) fn novo<'a>(padroes: impl IntoIterator<Item = &'a str>) -> Padroes {
        let (mut sim, mut nao) = (Vec::new(), Vec::new());
        for padrao in padroes {
            let (lista, padrao) = match padrao.strip_prefix('!') {
                Some(resto) => (&mut nao, resto),
                None => (&mut sim, padrao),
            };
            lista.extend(glob(padrao.trim_start_matches("./").trim_end_matches('/')));
        }
        Padroes { sim, nao }
    }

    /// `pasta` é relativa à raiz do workspace.
    pub(super) fn casa(&self, pasta: &str) -> bool {
        self.sim.iter().any(|r| r.is_match(pasta)) && !self.nao.iter().any(|r| r.is_match(pasta))
    }
}

/// `*` é um pedaço de um segmento, `**` são segmentos inteiros, ou nenhum, e `{a,b}` é um ou outro.
fn glob(padrao: &str) -> Option<Regex> {
    let mut regex = String::from("^");
    let mut chaves = 0;
    let mut resto = padrao;
    while let Some(c) = resto.chars().next() {
        let mut usou = c.len_utf8();
        if resto.starts_with("/**") {
            regex.push_str("(?:/[^/]+)*");
            usou = 3;
        } else if resto.starts_with("**/") {
            regex.push_str("(?:[^/]+/)*");
            usou = 3;
        } else if resto.starts_with("**") {
            regex.push_str(".*");
            usou = 2;
        } else {
            match c {
                '*' => regex.push_str("[^/]*"),
                '?' => regex.push_str("[^/]"),
                '{' => {
                    chaves += 1;
                    regex.push_str("(?:");
                }
                '}' if chaves > 0 => {
                    chaves -= 1;
                    regex.push(')');
                }
                ',' if chaves > 0 => regex.push('|'),
                c => regex.push_str(&regex::escape(&c.to_string())),
            }
        }
        resto = &resto[usou..];
    }
    regex.push('$');
    Regex::new(&regex).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lista_de_pacotes_do_pnpm() {
        let texto = "# pacotes\npackages:\n  - 'packages/*' # um nível\n  - \"apps/**\"\n\n  # fora\n  - '!**/test/**'\n  - docs\n\ncatalog:\n  - nada\n";
        assert_eq!(padroes_do_pnpm(texto), ["packages/*", "apps/**", "!**/test/**", "docs"]);
        assert_eq!(padroes_do_pnpm("packages: ['a', \"b/*\"]\n"), ["a", "b/*"]);
        assert!(padroes_do_pnpm("catalog:\n  x: 1\n").is_empty());
    }

    #[test]
    fn padroes_de_workspace() {
        let p = Padroes::novo(["packages/*", "playground/**", "apps/{web,api}", "!**/__tests__/**", "./docs/"]);
        for sim in ["packages/a", "playground", "playground/a/b", "apps/web", "docs"] {
            assert!(p.casa(sim), "{sim}");
        }
        for nao in ["packages", "packages/a/b", "apps/x", "playground/__tests__/a", "outro"] {
            assert!(!p.casa(nao), "{nao}");
        }
    }

    #[test]
    fn package_json_com_workspaces_do_yarn_e_quebrado() {
        let Manifesto::Pacote(p) = ler("package.json", r#"{"name":"r","workspaces":{"packages":["a/*"]},"devDependencies":{"b":"workspace:*"}}"#) else {
            panic!()
        };
        assert_eq!((p.nome.as_deref(), p.workspaces.as_slice()), (Some("r"), &["a/*".to_string()][..]));
        assert_eq!(p.dependencias["b"], "workspace:*");
        let Manifesto::Pacote(p) = ler("package.json", "{ quebrado") else { panic!() };
        assert_eq!((&*p.texto, p.nome), ("{}", None));
    }
}
