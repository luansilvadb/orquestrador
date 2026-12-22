//! Os nomes dos pacotes que um lockfile diz instalados: yarn (o clássico e o berry), npm (`package-lock.json` e
//! `npm-shrinkwrap.json`), pnpm e bun. Só os nomes, que bastam para saber que um import é de biblioteca quando o
//! `package.json` não o declara (pacote içado num monorepo, dependência de outra). O que é código do próprio projeto
//! (`workspace:`, `link:`, `file:`, `portal:`) não entra.
use serde_json::Value;
use std::collections::HashSet;

pub(super) const ARQUIVOS: [&str; 5] = ["yarn.lock", "package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "bun.lock"];

/// Lockfile de monorepo passa fácil do teto dos arquivos de código (1 MiB), e só se guardam os nomes dele.
pub(super) const TETO: u64 = 32 * 1024 * 1024;

/// Os nomes instalados segundo o lockfile de nome `arquivo`; vazio quando ele não se entende.
pub(super) fn nomes(arquivo: &str, texto: &str) -> HashSet<String> {
    let mut nomes = HashSet::new();
    match arquivo {
        "yarn.lock" => do_yarn(texto, &mut nomes),
        "pnpm-lock.yaml" => do_pnpm(texto, &mut nomes),
        "bun.lock" => do_bun(texto, &mut nomes),
        _ => do_npm(texto, &mut nomes),
    }
    nomes
}

fn daqui(versao: &str) -> bool {
    ["workspace:", "link:", "file:", "portal:"].iter().any(|p| versao.starts_with(p))
}

/// `nome@faixa`, com o `@` do escopo no nome.
fn pedido(escrito: &str) -> Option<(&str, &str)> {
    let i = escrito.get(1..)?.find('@')? + 1;
    Some((&escrito[..i], &escrito[i + 1..]))
}

/// As chaves são as linhas sem recuo: `a@^1, a@^2:` (entre aspas, uma por pedido ou a linha toda).
fn do_yarn(texto: &str, nomes: &mut HashSet<String>) {
    for linha in texto.lines().filter(|l| !l.starts_with([' ', '\t', '#'])) {
        let Some(chave) = linha.trim_end().strip_suffix(':') else { continue };
        let pedidos = chave.split(", ").filter_map(|p| pedido(p.trim().trim_matches('"')));
        nomes.extend(pedidos.filter(|(_, faixa)| !daqui(faixa)).map(|(nome, _)| nome.to_string()));
    }
}

/// As chaves de `packages:` e `snapshots:`, com dois espaços: `/a/1.0.0` (v5), `/a@1.0.0` (v6) e `a@1.0.0` (v9).
fn do_pnpm(texto: &str, nomes: &mut HashSet<String>) {
    let mut dentro = false;
    for linha in texto.lines().filter(|l| !l.trim().is_empty()) {
        if !linha.starts_with(' ') {
            dentro = matches!(linha.trim_end(), "packages:" | "snapshots:");
            continue;
        }
        let Some(chave) = linha.strip_prefix("  ").filter(|r| dentro && !r.starts_with(' ')) else { continue };
        // A chave comprida demais vem com `? `.
        let chave = chave.strip_prefix("? ").unwrap_or(chave);
        let chave = match chave.chars().next() {
            Some(aspa @ ('\'' | '"')) => chave[1..].split(aspa).next().unwrap_or(""),
            _ => chave.split(": ").next().unwrap_or("").trim_end().trim_end_matches(':'),
        };
        nomes.extend(da_chave_do_pnpm(chave).map(str::to_string));
    }
}

fn da_chave_do_pnpm(chave: &str) -> Option<&str> {
    let (com_barra, chave) = match chave.strip_prefix('/') {
        Some(resto) => (true, resto),
        None => (false, chave),
    };
    let inicio = if chave.starts_with('@') { chave.find('/')? + 1 } else { 0 };
    // Sem a barra do começo, um `/` é de um endereço (`github.com/x/y`), e o separador é só o `@`.
    let fim = chave[inicio..].find(|c| c == '@' || (com_barra && c == '/'))? + inicio;
    let versao = &chave[fim + 1..];
    (!versao.is_empty() && !daqui(versao) && !daqui(chave)).then_some(&chave[..fim])
}

/// Da v2 em diante, `packages` tem uma chave por pasta instalada; a v1 aninha `dependencies`.
fn do_npm(texto: &str, nomes: &mut HashSet<String>) {
    let Ok(json) = serde_json::from_str::<Value>(texto) else { return };
    if let Some(pacotes) = json.get("packages").and_then(Value::as_object) {
        for (pasta, dados) in pacotes {
            let Some((_, nome)) = pasta.rsplit_once("node_modules/") else { continue };
            // Um `link` é o pacote do próprio projeto.
            if dados.get("link").and_then(Value::as_bool) != Some(true) {
                nomes.insert(nome.to_string());
            }
        }
        return;
    }
    let mut falta: Vec<&Value> = json.get("dependencies").into_iter().collect();
    while let Some(dependencias) = falta.pop() {
        for (nome, dados) in dependencias.as_object().into_iter().flatten() {
            if !dados.get("version").and_then(Value::as_str).is_some_and(daqui) {
                nomes.insert(nome.clone());
            }
            falta.extend(dados.get("dependencies"));
        }
    }
}

/// Cada entrada de `packages` é `"caminho": ["nome@versão", …]`, e o caminho termina no nome com que se instalou.
fn do_bun(texto: &str, nomes: &mut HashSet<String>) {
    let Ok(json) = serde_json::from_str::<Value>(&sem_virgulas_finais(texto)) else { return };
    for (caminho, entrada) in json.get("packages").and_then(Value::as_object).into_iter().flatten() {
        let Some((_, versao)) = entrada.get(0).and_then(Value::as_str).and_then(pedido) else { continue };
        if daqui(versao) {
            continue;
        }
        let mut pedacos = caminho.rsplit('/');
        let ultimo = pedacos.next().unwrap_or(caminho);
        match pedacos.next().filter(|p| p.starts_with('@')) {
            Some(escopo) => nomes.insert(format!("{escopo}/{ultimo}")),
            None => nomes.insert(ultimo.to_string()),
        };
    }
}

/// O `bun.lock` tem vírgula antes de `}` e `]`, que o `serde_json` não lê.
fn sem_virgulas_finais(texto: &str) -> String {
    let mut saida = String::with_capacity(texto.len());
    let (mut em_texto, mut escapado, mut virgula) = (false, false, None);
    for c in texto.chars() {
        if em_texto {
            em_texto = escapado || c != '"';
            escapado = !escapado && c == '\\';
        } else {
            match c {
                '"' => (em_texto, virgula) = (true, None),
                ',' => virgula = Some(saida.len()),
                // Depois da vírgula pendente só há espaço: tirá-la desloca pouco.
                '}' | ']' => {
                    if let Some(i) = virgula.take() {
                        saida.remove(i);
                    }
                }
                c if c.is_whitespace() => {}
                _ => virgula = None,
            }
        }
        saida.push(c);
    }
    saida
}

#[cfg(test)]
mod testes {
    use super::*;

    fn lidos(arquivo: &str, texto: &str) -> Vec<String> {
        let mut nomes: Vec<String> = nomes(arquivo, texto).into_iter().collect();
        nomes.sort();
        nomes
    }

    #[test]
    fn yarn_classico() {
        let texto = "# yarn lockfile v1\n\n\n\"@babel/core@^7.0.0\", \"@babel/core@^7.1.0\":\n  version \"7.1.0\"\n  dependencies:\n    nada \"^1\"\n\n\
                     history@^4.9.0:\n  version \"4.10.1\"\n\n\"string-width-cjs@npm:string-width@^4.2.0\":\n  version \"4.2.3\"\n\n\"local@file:../local\":\n  version \"1\"\n";
        assert_eq!(lidos("yarn.lock", texto), ["@babel/core", "history", "string-width-cjs"]);
    }

    #[test]
    fn yarn_berry() {
        let texto = "__metadata:\n  version: 8\n\n\"@types/express@npm:*, @types/express@npm:^4.17.0\":\n  version: 4.17.21\n  resolution: \"@types/express@npm:4.17.21\"\n\n\
                     \"jszip@npm:^3.7.1\":\n  version: 3.10.1\n\n\"resolve@patch:resolve@npm%3A^1.1.7#optional!builtin<compat/resolve>\":\n  version: 1\n\n\
                     \"@outline/app@workspace:.\":\n  version: 0.0.0-use.local\n\n\"ligado@portal:../ligado::locator=x\":\n  version: 1\n";
        assert_eq!(lidos("yarn.lock", texto), ["@types/express", "jszip", "resolve"]);
    }

    #[test]
    fn npm_da_v2_em_diante_e_da_v1() {
        let v3 = r#"{"lockfileVersion":3,"packages":{"":{"name":"raiz"},"packages/lib":{"name":"@r/lib"},
            "node_modules/@r/lib":{"resolved":"packages/lib","link":true},"node_modules/hono":{"version":"4"},
            "node_modules/a/node_modules/@e/b":{"version":"1"},"packages/lib/node_modules/c":{"version":"1"}}}"#;
        assert_eq!(lidos("package-lock.json", v3), ["@e/b", "c", "hono"]);
        let v1 = r#"{"lockfileVersion":1,"dependencies":{"a":{"version":"1","dependencies":{"b":{"version":"2"}}},"meu":{"version":"file:meu"}}}"#;
        assert_eq!(lidos("npm-shrinkwrap.json", v1), ["a", "b"]);
        assert!(lidos("package-lock.json", "{ quebrado").is_empty());
    }

    #[test]
    fn pnpm_das_tres_formas_de_chave() {
        let v9 = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      nada:\n        version: 1\n\npackages:\n\n  '@babel/core@7.0.0':\n    resolution: {integrity: x}\n\n  lodash@4.17.21:\n    resolution: {integrity: y}\n\n  d@https://codeload.github.com/x/d/tar.gz/abc:\n    version: 1\n\n  meu@file:packages/meu:\n    resolution: {}\n\nsnapshots:\n\n  '@e/f@1.0.0(react@18.0.0)': {}\n\n  react@18.0.0: {}\n";
        assert_eq!(lidos("pnpm-lock.yaml", v9), ["@babel/core", "@e/f", "d", "lodash", "react"]);
        let v5 = "lockfileVersion: 5.4\n\npackages:\n\n  /@babel/core/7.0.0:\n    resolution: {}\n\n  /history/4.10.1_react@18.0.0:\n    dev: false\n\n  github.com/x/y/abc:\n    name: y\n";
        assert_eq!(lidos("pnpm-lock.yaml", v5), ["@babel/core", "history"]);
        let v6 = "packages:\n\n  /@babel/core@7.0.0(supports-color@5.5.0):\n    dev: false\n\n  /jszip@3.10.1:\n    dev: false\n\n  file:packages/meu:\n    name: meu\n";
        assert_eq!(lidos("pnpm-lock.yaml", v6), ["@babel/core", "jszip"]);
    }

    #[test]
    fn bun_com_virgulas_finais() {
        let texto = "{\n  \"lockfileVersion\": 1,\n  \"workspaces\": {\n    \"\": { \"name\": \"r\", \"dependencies\": { \"a\": \"1\", }, },\n  },\n  \"packages\": {\n    \"hono\": [\"hono@4.0.0\", \"\", {}, \"sha, }\"],\n    \"a/@e/b\": [\"@e/b@1.0.0\", \"\", {}, \"s\"],\n    \"apelido\": [\"real@1.0.0\", \"\", {}, \"s\"],\n    \"@r/web\": [\"@r/web@workspace:apps/web\"],\n  },\n}\n";
        assert_eq!(lidos("bun.lock", texto), ["@e/b", "apelido", "hono"]);
    }
}
