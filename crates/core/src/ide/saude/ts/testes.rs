//! Testes do leitor de TypeScript e JavaScript: a extração, a resolução (sobre um projeto em memória) e a conascência
//! (pelo motor inteiro, no disco).
use super::*;
use crate::ide::saude::testes::{analisar, caminhos, modulo, nomes};
use crate::ide::saude::testes_conascencia::{dependencia, posicoes, tudo};
use crate::ide::saude::{texto_para_chat, Analisador, Config, Contagem, Dependencia, Localidade, Resultado};
use crate::testutil::{git, write, Tmp};
use std::collections::BTreeMap;

/// Um projeto no disco, com o prefixo destes testes para não dividir pasta com os de outro módulo.
fn projeto(tag: &str, arquivos: &[(&str, &str)]) -> Tmp {
    let tmp = Tmp::new("orq-saude-ts", tag);
    for (caminho, texto) in arquivos {
        write(&tmp.0, caminho, texto);
    }
    tmp
}

fn especificadores(caminho: &str, texto: &str) -> Vec<String> {
    Ts.extrair(caminho, texto).imports.into_iter().map(|i| i.especificador).collect()
}

/// Os arquivos e o que o leitor disse de cada import deles.
struct Resolvido(BTreeMap<String, Vec<(String, Resolucao)>>);

impl Resolvido {
    /// Os arquivos para onde vão os imports de `arquivo`, na ordem deles.
    fn alvos(&self, arquivo: &str) -> Vec<&str> {
        self.0[arquivo]
            .iter()
            .filter_map(|(_, r)| match r {
                Resolucao::Interna(alvo) => Some(alvo.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Os especificadores de fora, de todos os arquivos.
    fn externos(&self) -> Vec<&str> {
        let todos = self.0.values().flatten();
        todos.filter(|(_, r)| *r == Resolucao::Externa).map(|(e, _)| e.as_str()).collect()
    }

    /// (arquivo, especificador, motivo) do que ficou em dúvida.
    fn duvidas(&self) -> Vec<(&str, &str, &str)> {
        self.0
            .iter()
            .flat_map(|(arquivo, imports)| {
                imports.iter().filter_map(move |(e, r)| match r {
                    Resolucao::NaoResolvida(motivo) => Some((arquivo.as_str(), e.as_str(), motivo.as_ref())),
                    _ => None,
                })
            })
            .collect()
    }
}

/// Resolve os imports de um projeto que só existe na memória, pelas mesmas portas que o motor usa.
fn resolver(arquivos: &[(&str, &str)]) -> Resolvido {
    let manifestos = arquivos
        .iter()
        .filter(|(c, _)| Ts.e_manifesto(c))
        .map(|&(c, t)| (c.to_string(), Ts.preparar(c, t).into_iter().collect()))
        .collect();
    let mut projeto = Projeto::novo(arquivos.iter().map(|&(c, _)| c), manifestos);
    let indice = Ts.indexar(&[], &projeto).unwrap();
    projeto.guardar_indice(indice);
    let do_codigo = arquivos.iter().filter(|(c, _)| c.rsplit_once('.').is_some_and(|(_, e)| EXTENSOES.contains(&e)));
    Resolvido(
        do_codigo
            .map(|&(arquivo, texto)| {
                let imports = Ts.extrair(arquivo, texto).imports;
                let resolvidos = imports.iter().map(|i| (Tipo::decodificar(&i.especificador).1.to_string(), Ts.resolver(arquivo, i, &projeto)));
                (arquivo.to_string(), resolvidos.collect())
            })
            .collect(),
    )
}

#[test]
fn todas_as_formas_de_import_sao_lidas_com_o_tipo_de_cada_uma() {
    let texto = concat!(
        "import a from './a';\n",
        "import './b';\n",
        "import type { C } from './c';\n",
        "export { d } from './d';\n",
        "export * from './e';\n",
        "export * as f from './f';\n",
        "export type * from './g';\n",
        "import h = require('./h');\n",
        "const i = require('./i');\n",
        "const j = await import(`./j`);\n",
        "let k: import('./k').K;\n",
        "import(nome);\n",
        "require(`./${x}`);\n",
    );
    let esperados = ["i ./a", "i ./b", "i ./c", "i ./d", "i ./e", "i ./f", "i ./g", "r ./h", "r ./i", "d ./j", "d ./k", "n nome", "n `./${x}`"];
    assert_eq!(especificadores("m.ts", texto), esperados);
}

#[test]
fn comentario_string_e_require_proprio_nao_sao_import() {
    let texto = concat!(
        "// import 'a'\n",
        "/* require('b') */\n",
        "const s = \"import 'c'; require('d')\";\n",
        "const t = `import 'e'`;\n",
        // O `require` de um carregador de módulos é o parâmetro dele.
        "define(function (require) { require('f'); });\n",
        // Uma string sem fim não leva o resto.
        "import 'g';\n",
        "obj.require('h');\n",
    );
    assert_eq!(especificadores("m.js", texto), ["i g"]);
    assert_eq!(especificadores("m.js", "const require = createRequire(import.meta.url);\nrequire('./a');\n"), ["r ./a"]);
}

#[test]
fn a_posicao_do_import_e_a_do_caminho_em_utf16() {
    let imports = Ts.extrair("m.ts", "const é = 1; import x from './a';\n  export * from \"./b\";\n").imports;
    let lidos: Vec<(u32, u32, &str)> = imports.iter().map(|i| (i.linha, i.coluna, i.trecho.as_str())).collect();
    assert_eq!(lidos, [(1, 28, "const é = 1; import x from './a';"), (2, 17, "export * from \"./b\";")]);
}

#[test]
fn relativos_extensoes_index_e_tsx_com_js() {
    let r = resolver(&[
        (
            "src/main.ts",
            "import './a';\nimport './a.ts';\nimport './a.js';\nimport './pasta';\nimport './botao';\nimport './js';\nimport './mod.mjs';\n\
             import './tipos';\nimport './estilo.css';\nimport './icone.svg?url';\nimport '../pacote.json';\nimport './c.cjs';\n",
        ),
        ("src/a.ts", "export const a = 1;\n"),
        ("src/pasta/index.ts", ""),
        ("src/botao.tsx", "import React from 'react';\nimport { a } from './a';\nexport const B = () => <div>{a}</div>;\n"),
        ("src/js.js", "const { a } = require('./a');\nmodule.exports = require('./botao');\n"),
        ("src/mod.mts", ""),
        ("src/tipos.d.ts", "export type T = number;\n"),
        ("src/estilo.css", ""),
        ("src/icone.svg", ""),
        ("src/c.cts", ""),
        ("pacote.json", "{}"),
        ("package.json", r#"{"dependencies":{"react":"19"}}"#),
    ]);
    let esperados = [
        "src/a.ts",
        "src/a.ts",
        "src/a.ts",
        "src/pasta/index.ts",
        "src/botao.tsx",
        "src/js.js",
        "src/mod.mts",
        "src/tipos.d.ts",
        "src/estilo.css",
        "src/icone.svg",
        "pacote.json",
        "src/c.cts",
    ];
    assert_eq!(r.alvos("src/main.ts"), esperados);
    assert_eq!(r.alvos("src/js.js"), ["src/a.ts", "src/botao.tsx"]);
    assert_eq!(r.alvos("src/botao.tsx"), ["src/a.ts"]);
    assert_eq!((r.externos(), r.duvidas()), (vec!["react"], Vec::new()));
}

#[test]
fn modulo_do_node_e_pacote_de_fora_sao_externos() {
    let r = resolver(&[
        (
            "a.js",
            "require('fs'); require('node:fs'); require('fs/promises'); require('path'); require('node:test');\n\
             import 'react'; import '@types/node'; import 'lodash/fp'; import 'https://x.dev/y.js'; import 'data:text/javascript,1';\n",
        ),
        ("package.json", r#"{"dependencies":{"react":"19","@types/node":"1","lodash":"4"}}"#),
    ]);
    assert_eq!(r.externos().len(), 10, "{:?}", r.duvidas());
    assert!(r.duvidas().is_empty());
}

#[test]
fn o_que_parece_do_projeto_e_nao_se_acha_fica_em_duvida() {
    let r = resolver(&[
        ("a.ts", "import './nada';\nimport '#nada';\nimport '@/componentes/x';\nimport '~util';\nimport 'virtual:x';\nrequire(nome);\nimport(`./${n}`);\n"),
        ("package.json", r#"{"name":"app"}"#),
    ]);
    let motivos: Vec<(&str, &str)> = r.duvidas().into_iter().map(|(_, e, m)| (e, m)).collect();
    assert_eq!(motivos.len(), 7, "{motivos:?}");
    assert_eq!(motivos[0], ("./nada", "o arquivo importado não está entre os analisados"));
    assert_eq!(motivos[1].1, "possível apelido do empacotador");
    assert!(motivos[2..5].iter().all(|(_, m)| *m == NAO_DECLARADO), "{motivos:?}");
    assert!(motivos[5..].iter().all(|(_, m)| m.contains("não é literal")));
}

#[test]
fn imports_do_package_json_que_nao_leva_a_arquivo_tem_o_motivo_dele() {
    let r = resolver(&[("package.json", r##"{"imports":{"#x/*":"./src/*.js"}}"##), ("a.ts", "import '#x/nada';\n")]);
    assert_eq!(r.duvidas(), [("a.ts", "#x/nada", "o `imports` do package.json não leva a um arquivo")]);
}

#[test]
fn nome_nao_declarado_e_duvida_aponte_para_onde_apontar() {
    let r = resolver(&[
        ("docs/package.json", r#"{"name":"docs","dependencies":{"@theme/x":"1"}}"#),
        ("docs/src/a.js", "import '@site/src/b';\nimport '@theme/x/src/b';\nimport '@site/nada';\nimport 'lodash/fp';\n"),
        ("docs/src/b.js", ""),
    ]);
    let esperadas = ["@site/src/b", "@site/nada", "lodash/fp"].map(|e| ("docs/src/a.js", e, NAO_DECLARADO));
    assert_eq!(r.duvidas(), esperadas);
    assert_eq!(r.externos(), ["@theme/x/src/b"]);
}

#[test]
fn nome_sem_declaracao_e_duvida_no_escopo_do_projeto_ou_fora() {
    let r = resolver(&[
        ("package.json", r#"{"workspaces":["p/*"]}"#),
        ("p/a/package.json", r#"{"name":"@m/a","dependencies":{"@m/publicado":"1"}}"#),
        ("p/a/a.ts", "import '@m/env';\nimport '@m/publicado';\nimport '@outro/env';\n"),
    ]);
    assert_eq!(r.duvidas(), [("p/a/a.ts", "@m/env", NAO_DECLARADO), ("p/a/a.ts", "@outro/env", NAO_DECLARADO)]);
    assert_eq!(r.externos(), ["@m/publicado"]);
}

#[test]
fn tsconfig_com_paths_base_url_e_extends() {
    let r = resolver(&[
        // `paths` e `baseUrl` herdados valem a partir do arquivo que os escreve.
        ("config/base.json", ""),
        ("tsconfig.base.json", r#"{ "compilerOptions": { "baseUrl": "./src", "paths": { "@ui/*": ["ui/*"], "@cfg": ["config.ts"] } } }"#),
        ("tsconfig.json", "// comentado\n{ \"extends\": \"./tsconfig.base.json\", \"include\": [\"src\"], }\n"),
        ("src/main.ts", "import '@ui/botao';\nimport '@cfg';\nimport 'lib/x';\nimport 'config';\nimport '@ui/nada';\nimport 'lib/nada';\nimport 'react';\n"),
        ("src/ui/botao.tsx", ""),
        ("src/config.ts", ""),
        ("src/lib/x.ts", ""),
        ("package.json", r#"{"dependencies":{"react":"19"}}"#),
    ]);
    assert_eq!(r.alvos("src/main.ts"), ["src/ui/botao.tsx", "src/config.ts", "src/lib/x.ts", "src/config.ts"]);
    let duvidas: Vec<(&str, &str)> = r.duvidas().into_iter().map(|(_, e, m)| (e, m)).collect();
    assert_eq!(duvidas, [("@ui/nada", "casa com paths de tsconfig.json"), ("lib/nada", NAO_DECLARADO)]);
    assert_eq!(r.externos(), ["react"]);
}

#[test]
fn referencias_de_projeto_e_jsconfig() {
    let r = resolver(&[
        ("tsconfig.json", r#"{ "files": [], "references": [{ "path": "./tsconfig.app.json" }] }"#),
        ("tsconfig.app.json", r#"{ "compilerOptions": { "paths": { "@/*": ["./app/*"] } }, "include": ["app"] }"#),
        ("app/main.ts", "import '@/util';\n"),
        ("app/util.ts", ""),
        ("web/jsconfig.json", r#"{ "compilerOptions": { "baseUrl": "." } }"#),
        ("web/pagina.js", "import 'menu';\n"),
        ("web/menu.js", ""),
    ]);
    assert_eq!(r.alvos("app/main.ts"), ["app/util.ts"]);
    assert_eq!(r.alvos("web/pagina.js"), ["web/menu.js"]);
}

#[test]
fn extends_que_falta_deixa_em_duvida_o_que_ninguem_declara() {
    // Sem a base, do projeto ou de um pacote publicado, não se sabe que `paths` faltam: o que ninguém declara fica em
    // dúvida, e o declarado continua a ser biblioteca.
    let com = |extends: &str| {
        let tsconfig = format!("{{ \"extends\": \"{extends}\" }}");
        let arquivos = [("tsconfig.json", tsconfig.as_str()), ("package.json", r#"{"dependencies":{"declarada":"1"}}"#), ("a.ts", "import 'qualquer';\nimport 'declarada';\n")];
        let r = resolver(&arquivos);
        (r.duvidas().len(), r.externos().len())
    };
    assert_eq!(com("@tsconfig/node20/tsconfig.json"), (1, 1));
    assert_eq!(com("./nada.json"), (1, 1));
}

/// Um monorepo sem `node_modules`: `app` usa `util` (com `exports`), `velho` (só `main`), `puro` (sem nada) e `saida`
/// (que aponta para o build).
const MONOREPO: &[(&str, &str)] = &[
    ("package.json", r#"{"name":"raiz","private":true}"#),
    ("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n"),
    ("packages/app/package.json", r#"{"name":"@m/app","dependencies":{"@m/util":"workspace:*","@m/saida":"workspace:*","react":"19"}}"#),
    (
        "packages/app/src/main.ts",
        "import '@m/util';\nimport '@m/util/texto';\nimport '@m/util/interno';\nimport 'velho';\nimport 'puro';\nimport 'puro/dentro/x';\n\
         import '@m/saida';\nimport '@m/app/src/outro';\nimport '@m/nao-existe';\nimport 'react';\n",
    ),
    ("packages/app/src/outro.ts", ""),
    ("packages/util/package.json", r#"{"name":"@m/util","exports":{".":"./src/index.ts","./texto":{"import":"./src/texto.ts"}}}"#),
    ("packages/util/src/index.ts", ""),
    ("packages/util/src/texto.ts", ""),
    ("packages/util/src/interno.ts", ""),
    ("packages/velho/package.json", r#"{"name":"velho","main":"lib/entrada.js"}"#),
    ("packages/velho/lib/entrada.js", ""),
    ("packages/puro/package.json", r#"{"name":"puro"}"#),
    ("packages/puro/index.js", ""),
    ("packages/puro/dentro/x.ts", ""),
    ("packages/saida/package.json", r#"{"name":"@m/saida","exports":{".":"./dist/index.js"}}"#),
    ("packages/saida/src/index.ts", ""),
];

#[test]
fn pacotes_do_workspace_resolvem_sem_node_modules() {
    let r = resolver(MONOREPO);
    let esperados = [
        "packages/util/src/index.ts",
        "packages/util/src/texto.ts",
        "packages/velho/lib/entrada.js",
        "packages/puro/index.js",
        "packages/puro/dentro/x.ts",
        "packages/app/src/outro.ts",
    ];
    assert_eq!(r.alvos("packages/app/src/main.ts"), esperados);
    let duvidas: Vec<(&str, &str)> = r.duvidas().into_iter().map(|(_, e, m)| (e, m)).collect();
    // `./interno` não está no `exports`. Sem `exports`, o caminho dentro do pacote vale.
    let pacote = "o pacote do projeto não leva a um arquivo (aponta para o build?)";
    assert_eq!(duvidas, [("@m/util/interno", pacote), ("@m/nao-existe", NAO_DECLARADO)]);
    assert_eq!(r.externos(), ["react"]);
    // `@m/saida` só aponta para o build: sabe-se o pacote.
    let ate_o_pacote: Vec<_> = r.0["packages/app/src/main.ts"].iter().filter(|(_, r)| matches!(r, Resolucao::Pacote(_))).collect();
    assert_eq!(ate_o_pacote, [&("@m/saida".to_string(), Resolucao::Pacote("packages/saida".into()))]);
}

#[test]
fn o_fonte_declarado_noutra_condicao_vale_quando_o_build_nao_existe() {
    let caso = |exports: &str, tsconfig: &str| {
        let pacote = format!(r#"{{"name":"lib","exports":{{".":{exports}}}}}"#);
        let r = resolver(&[
            ("package.json", r#"{"workspaces":["p/*"]}"#),
            ("tsconfig.json", tsconfig),
            ("p/lib/package.json", &pacote),
            ("p/lib/src/index.ts", ""),
            ("p/app/package.json", r#"{"name":"app"}"#),
            ("p/app/a.ts", "import 'lib';\n"),
        ]);
        r.alvos("p/app/a.ts").len()
    };
    for condicao in ["types", "source", "development"] {
        let exports = format!(r#"{{"{condicao}":"./src/index.ts","default":"./dist/index.js"}}"#);
        assert_eq!(caso(&exports, "{}"), 1, "{condicao}");
    }
    // Uma condição própria só vale se o tsconfig a pede.
    let exports = r#"{"meu-fonte":"./src/index.ts","default":"./dist/index.js"}"#;
    assert_eq!(caso(exports, "{}"), 0);
    assert_eq!(caso(exports, r#"{"compilerOptions":{"customConditions":["meu-fonte"]}}"#), 1);
}

#[test]
fn require_e_import_seguem_as_suas_condicoes() {
    let r = resolver(&[
        ("package.json", r##"{"name":"a","imports":{"#x/*":"./src/*.js"},"exports":{".":{"import":"./m.mjs","require":"./c.cjs"}}}"##),
        ("m.mjs", ""),
        ("c.cjs", ""),
        ("src/y.ts", ""),
        ("src/a.ts", "import 'a';\nrequire('a');\nimport '#x/y';\n"),
    ]);
    assert_eq!(r.alvos("src/a.ts"), ["m.mjs", "c.cjs", "src/y.ts"]);
}

#[test]
fn link_e_file_apontam_para_a_pasta_e_versao_do_registro_fora_do_workspace_e_de_fora() {
    let r = resolver(&[
        ("package.json", r#"{"name":"raiz","workspaces":["packages/*"]}"#),
        ("packages/vite/package.json", r#"{"name":"vite","main":"index.js"}"#),
        ("packages/vite/index.js", ""),
        // Um modelo de projeto novo: não é do workspace, e usa o `vite` publicado.
        ("modelos/app/package.json", r#"{"name":"modelo","dependencies":{"vite":"^8.0.0"}}"#),
        ("modelos/app/main.ts", "import 'vite';\n"),
        ("teste/package.json", r#"{"name":"teste","dependencies":{"dep":"file:./dep","v":"link:../packages/vite"}}"#),
        ("teste/a.js", "require('dep');\nrequire('v');\n"),
        ("teste/dep/package.json", r#"{"name":"dep"}"#),
        ("teste/dep/index.js", ""),
    ]);
    assert_eq!(r.externos(), ["vite"]);
    assert_eq!(r.alvos("teste/a.js"), ["teste/dep/index.js", "packages/vite/index.js"]);
}

#[test]
fn nome_repetido_no_workspace_e_duvida() {
    let r = resolver(&[
        ("package.json", r#"{"workspaces":["p/*"]}"#),
        ("p/um/package.json", r#"{"name":"dois"}"#),
        ("p/um/index.js", ""),
        ("p/outro/package.json", r#"{"name":"dois"}"#),
        ("p/outro/index.js", ""),
        ("p/app/package.json", r#"{"name":"app"}"#),
        ("p/app/a.js", "require('dois');\n"),
    ]);
    assert_eq!(r.duvidas(), [("p/app/a.js", "dois", "mais de um pacote do projeto com este nome")]);
}

#[test]
fn package_json_e_tsconfig_quebrados_nao_derrubam_o_resto() {
    let r = resolver(&[
        ("package.json", "{ quebrado"),
        ("tsconfig.json", "{ quebrado"),
        ("a.ts", "import './b';\nimport 'fs';\nimport 'algo';\n"),
        ("b.ts", ""),
    ]);
    assert_eq!(r.alvos("a.ts"), ["b.ts"]);
    assert_eq!(r.externos(), ["fs"]);
    assert_eq!(r.duvidas(), [("a.ts", "algo", ILEGIVEL)]);
}

#[test]
fn outros_json_so_sao_manifesto_quando_sao_de_config() {
    let lockfiles = ["yarn.lock", "package-lock.json", "npm-shrinkwrap.json", "apps/a/pnpm-lock.yaml", "bun.lock"];
    for sim in ["package.json", "a/tsconfig.json", "tsconfig.app.json", "x/base.tsconfig.json", "config/tsconfig/base.json", "packages/typescript-config/react.json", "jsconfig.build.json"].into_iter().chain(lockfiles) {
        assert!(Ts.e_manifesto(sim), "{sim}");
    }
    for nao in ["dados.json", "composer.lock", "tsconfig.ts", "node_modules/x/yarn.lock"] {
        assert!(!Ts.e_manifesto(nao), "{nao}");
    }
}

#[test]
fn nome_do_modulo_para_o_que_nao_traz_nome() {
    for (alvo, nome) in [("a/botao.tsx", "botao"), ("a/tipos.d.ts", "tipos"), ("a/x/index.ts", "x"), ("a/util/src/index.ts", "util"), ("src/index.ts", "src"), ("index.ts", "index"), ("a/e.css", "e.css")] {
        assert_eq!(modulo_de(alvo), nome, "{alvo}");
    }
}

/// `ui/tela.ts`, que é o que o teste der, sobre `base/` com um `tema` e um `git`, num pacote só.
fn tela(tag: &str, texto: &str) -> Tmp {
    projeto(
        tag,
        &[
            ("package.json", r#"{"name":"app"}"#),
            ("src/base/tema.ts", "export const LINHA = 1;\nexport function cor() {}\nexport class Borda {}\nexport default function tema() {}\n"),
            ("src/base/git.ts", "export function status() {}\nexport function branch() {}\n"),
            ("src/ui/tela.ts", texto),
        ],
    )
}

fn usos(d: &Dependencia) -> Vec<(&str, usize)> {
    d.nomes.iter().map(|n| (n.nome.as_str(), n.usos)).collect()
}

/// Os nomes de `ui` sobre `base`, e os curingas.
fn nomes_de(tag: &str, texto: &str) -> (Vec<(String, usize)>, usize) {
    let r = tudo(&tela(tag, texto));
    let nomes = usos(dependencia(&r, "src/ui", "src/base")).into_iter().map(|(n, u)| (n.to_string(), u)).collect();
    (nomes, r.diagnostico.curingas_sem_nomes)
}

fn lista(nomes: &[(&str, usize)]) -> Vec<(String, usize)> {
    nomes.iter().map(|&(n, u)| (n.to_string(), u)).collect()
}

#[test]
fn nome_tem_grau_e_vai_do_mais_usado_ao_menos_usado() {
    let (nomes, curingas) = nomes_de(
        "nome",
        "import tema, { cor, Borda, LINHA as ALTURA } from '../base/tema';\n\
         import * as git from '../base/git';\n\
         git.status(); git.status(); git.status(); git.branch();\n\
         cor(); cor();\n\
         const b: Borda = new Borda();\n\
         tema();\n\
         console.log(ALTURA);\n",
    );
    // O apelido conta no nome de verdade, o padrão é `default`, o `x` de `import * as x` não é nome. Empate: alfabética.
    assert_eq!(nomes, lista(&[("status", 3), ("Borda", 2), ("cor", 2), ("branch", 1), ("default", 1), ("LINHA", 1)]));
    assert_eq!(curingas, 0);
}

#[test]
fn nome_local_encobre_o_do_import_que_conta_so_por_si() {
    let (nomes, _) = nomes_de(
        "local",
        "import { cor } from '../base/tema';\n\
         function f(cor: number) { return cor + cor; }\n\
         function g() { const cor = 1; return cor; }\n\
         const h = (cor) => cor;\n\
         try {} catch (cor) { cor; }\n",
    );
    assert_eq!(nomes, lista(&[("cor", 1)]));
}

#[test]
fn namespace_sem_nome_de_certo_e_curinga() {
    // Passado adiante, indexado e reexportado: não se sabe o que se usa. O `x.nome` certo conta mesmo assim.
    let (nomes, curingas) = nomes_de("espaco", "import * as git from '../base/git';\ngit.status();\nregistrar(git);\n");
    assert_eq!((nomes, curingas), (lista(&[("status", 1)]), 1));
    let (nomes, curingas) = nomes_de("indice", "import * as git from '../base/git';\ngit['status']();\ngit[nome]();\n");
    assert_eq!((nomes, curingas), (lista(&[("status", 1)]), 1));
    let (nomes, curingas) = nomes_de("repasse", "export * from '../base/git';\n");
    assert_eq!((nomes, curingas), (Vec::new(), 1));
    let (nomes, curingas) = nomes_de("como", "export * as git from '../base/git';\n");
    assert_eq!((nomes, curingas), (Vec::new(), 1));
    // Repassar por nome usa o nome.
    let (nomes, curingas) = nomes_de("por-nome", "export { status as s, branch } from '../base/git';\n");
    assert_eq!((nomes, curingas), (lista(&[("branch", 1), ("status", 1)]), 0));
}

#[test]
fn so_o_efeito_tem_o_nome_do_modulo() {
    let (nomes, curingas) = nomes_de("efeito", "import '../base/tema';\nrequire('../base/git');\n");
    assert_eq!((nomes, curingas), (lista(&[("git", 1), ("tema", 1)]), 0));
    // O parado numa variável também: o módulo entra inteiro.
    let (nomes, _) = nomes_de("parado", "const git = require('../base/git');\n");
    assert_eq!(nomes, lista(&[("git", 1)]));
}

#[test]
fn a_classe_que_estende_o_modulo_inteiro_usa_o_que_ele_exporta() {
    let (nomes, curingas) = nomes_de("estende", "const Git = require('../base/git');\nclass Tela extends Git {}\n");
    assert_eq!((nomes, curingas), (lista(&[("git", 1)]), 0));
    // O mesmo nome de quando ele se chama ou se constrói, qualquer que seja o arquivo: um por módulo.
    let t = tela("estende-e-chama", "const Git = require('../base/git');\nconst Outra = class extends Git {};\nnew Git();\nGit();\n");
    write(&t.0, "src/ui/outra.ts", "import Base = require('../base/git');\nclass Outra extends Base {}\n");
    let r = tudo(&t);
    assert_eq!((usos(dependencia(&r, "src/ui", "src/base")), r.diagnostico.curingas_sem_nomes), (vec![("git", 4)], 0));
    // Entregue a quem monta a classe, não se sabe o que se usa dele.
    let (nomes, curingas) = nomes_de("mistura", "const Git = require('../base/git');\nclass Tela extends misturar(Git) {}\n");
    assert_eq!((nomes, curingas), (Vec::new(), 1));
}

#[test]
fn require_e_import_dinamico_nomeiam_pelo_que_se_faz_deles() {
    let (nomes, curingas) = nomes_de(
        "require",
        "const { status, branch: b } = require('../base/git');\n\
         const git = require('../base/git');\n\
         git.status(); status(); b();\n\
         require('../base/tema').cor();\n\
         const l = require('../base/tema').LINHA;\n",
    );
    assert_eq!((nomes, curingas), (lista(&[("status", 2), ("branch", 1), ("cor", 1), ("LINHA", 1)]), 0));
    let (nomes, curingas) = nomes_de(
        "dinamico",
        "const { status } = await import('../base/git');\n\
         (await import('../base/tema')).cor();\n\
         import('../base/git').then((g) => g.branch());\n\
         import('../base/tema').then(({ Borda }) => new Borda());\n\
         let t: import('../base/tema').Borda;\n",
    );
    assert_eq!((nomes, curingas), (lista(&[("Borda", 2), ("branch", 1), ("cor", 1), ("status", 1)]), 0));
    // Devolvido, atribuído ou passado adiante: não se sabe o que se usa.
    let (nomes, curingas) = nomes_de("adiante", "export const f = () => import('../base/git');\nmodule.exports = require('../base/git');\n");
    assert_eq!((nomes, curingas), (Vec::new(), 2));
}

#[test]
fn a_promessa_de_um_import_sem_await_nao_e_o_modulo() {
    // Nem `catch` nem `then` são nomes do módulo: o que se guarda ou se chama na Promise não diz o que se usa dele.
    for (tag, texto) in [
        ("catch", "import('../base/git').catch(ignorar);\n"),
        ("guardada", "const p = import('../base/git');\np.then((g) => g.status());\n"),
        ("finally", "import('../base/git').finally(a, b, c, d);\n"),
    ] {
        let t = tela(tag, texto);
        let r = tudo(&t);
        let d = dependencia(&r, "src/ui", "src/base");
        assert_eq!((usos(d), d.posicoes.len()), (Vec::new(), 0), "{tag}");
        assert_eq!((r.diagnostico.curingas_sem_nomes, r.diagnostico.chamadas_incertas), (1, 0), "{tag}");
    }
    // Com `await`, `catch` é um nome como outro.
    let (nomes, _) = nomes_de("esperado", "(await import('../base/git')).catch();\n");
    assert_eq!(nomes, lista(&[("catch", 1)]));
}

#[test]
fn jsx_usa_o_componente_e_as_etiquetas_de_html_nao_usam_nada() {
    let t = projeto(
        "jsx",
        &[
            ("base/botao.tsx", "export function Botao() { return null; }\nexport const div = 1;\n"),
            ("ui/tela.tsx", "import { Botao, div } from '../base/botao';\nimport * as b from '../base/botao';\nexport const T = () => <div><Botao></Botao><Botao /><b.Botao /></div>;\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!(usos(dependencia(&r, "ui", "base")), [("Botao", 3), ("div", 1)]);
    assert_eq!(r.diagnostico.curingas_sem_nomes, 0);
}

/// `ui/tela.ts` chamando o que `base/` oferece; as chamadas de Posição, sem o arquivo, e quantas foram descartadas.
fn chamadas_de(tag: &str, texto: &str) -> (Vec<(String, usize, u32)>, usize) {
    let tela = format!("import alca, {{ barra, Caixa, tres }} from '../base/w';\nimport * as w from '../base/w';\n{texto}");
    let t = projeto(
        tag,
        &[
            ("base/w.ts", "export default function alca() {}\nexport function barra() {}\nexport function tres() {}\nexport class Caixa {}\n"),
            ("ui/tela.ts", &tela),
        ],
    );
    let r = tudo(&t);
    let d = dependencia(&r, "ui", "base");
    let achadas = posicoes(d).into_iter().map(|(funcao, argumentos, _, linha)| (funcao.to_string(), argumentos, linha)).collect();
    (achadas, r.diagnostico.chamadas_incertas)
}

fn chamada(funcao: &str, argumentos: usize, linha: u32) -> (String, usize, u32) {
    (funcao.to_string(), argumentos, linha)
}

#[test]
fn posicao_conta_com_quatro_argumentos_ou_mais_e_destino_certo() {
    let (achadas, incertas) = chamadas_de(
        "posicao",
        "alca(1, 2, 3, 4, 5);\n\
         barra(1, 2, 3, 4);\n\
         new Caixa(1, 2, 3, 4);\n\
         w.barra(1, 2, 3, 4);\n\
         new w.Caixa(1, 2, 3, 4);\n\
         barra(...xs, 2, 3, 4);\n\
         (barra as any)!(1, 2, 3, 4);\n\
         barra?.(1, 2, 3, 4);\n\
         const x = require('../base/w'); x.barra(1, 2, 3, 4);\n\
         require('../base/w').barra(1, 2, 3, 4);\n\
         (await import('../base/w')).barra(1, 2, 3, 4);\n",
    );
    let esperadas = [
        chamada("w.default", 5, 3),
        chamada("w.barra", 4, 4),
        chamada("w.barra", 4, 6),
        chamada("w.barra", 4, 8),
        chamada("w.barra", 4, 9),
        chamada("w.barra", 4, 10),
        chamada("w.barra", 4, 11),
        chamada("w.barra", 4, 12),
        chamada("w.barra", 4, 13),
        chamada("w.Caixa", 4, 5),
        chamada("w.Caixa", 4, 7),
    ];
    assert_eq!((achadas, incertas), (esperadas.to_vec(), 0));
}

#[test]
fn posicao_nao_conta_tres_argumentos_objeto_unico_spread_nem_metodo() {
    let (achadas, incertas) = chamadas_de(
        "nao-conta",
        "tres(1, 2, 3);\n\
         barra({ a: 1, b: 2, c: 3, d: 4 });\n\
         barra(...xs);\n\
         barra(1, 2, /* , , */ 3);\n\
         obj.barra(1, 2, 3, 4);\n\
         Caixa.de(1, 2, 3, 4);\n\
         w.Caixa.de(1, 2, 3, 4);\n\
         alca.call(null, 1, 2, 3);\n\
         local(1, 2, 3, 4);\n\
         console.log(1, 2, 3, 4);\n\
         barra`a${1}b${2}c${3}d${4}`;\n\
         function local(a, b, c, d) {}\n",
    );
    assert_eq!((achadas, incertas), (Vec::new(), 0));
}

#[test]
fn posicao_sem_destino_certo_e_descartada_e_contada() {
    let (achadas, incertas) = chamadas_de(
        "incertas",
        "const apelido = barra; apelido(1, 2, 3, 4);\n\
         const outro = w.barra; outro(1, 2, 3, 4);\n\
         const { barra: desmontada } = w; desmontada(1, 2, 3, 4);\n\
         (cond ? barra : alca)(1, 2, 3, 4);\n\
         barra(1)(1, 2, 3, 4);\n\
         function f(barra) { barra(1, 2, 3, 4); }\n\
         class C extends Caixa { constructor() { super(1, 2, 3, 4); } }\n\
         let r = require('../base/w'); r = 1; r(1, 2, 3, 4);\n\
         w(1, 2, 3, 4);\n",
    );
    assert_eq!((achadas, incertas), (Vec::new(), 9));
}

#[test]
fn chamada_a_import_nao_resolvido_e_descartada_e_a_de_fora_nao_conta() {
    let t = projeto(
        "sem-alvo",
        &[
            ("package.json", r#"{"dependencies":{"react":"19"}}"#),
            ("base/w.ts", ""),
            ("ui/tela.ts", "import { a } from '../base/w';\nimport { b } from './nada';\nimport { c } from 'react';\nb(1, 2, 3, 4);\nc(1, 2, 3, 4);\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!((r.diagnostico.chamadas_incertas, r.diagnostico.conascencia_de_posicao.total), (1, 0));
}

#[test]
fn declaracao_que_a_gramatica_nao_entende_nao_da_destino_certo() {
    let t = projeto(
        "erro",
        &[
            ("base/w.ts", "export function barra() {}\n"),
            ("ui/tela.ts", "import { barra } from '../base/w';\nfunction a() { barra(1, 2, 3, 4); let x: = ; }\nfunction b() { barra(1, 2, 3, 4); }\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!(r.diagnostico.com_erro_de_sintaxe, ["ui/tela.ts"]);
    assert_eq!(posicoes(dependencia(&r, "ui", "base")), [("w.barra", 4, "ui/tela.ts", 3)]);
    assert_eq!((r.diagnostico.chamadas_incertas, usos(dependencia(&r, "ui", "base"))), (1, vec![("barra", 1)]));
}

#[test]
fn e_comercial_solto_num_atributo_nao_apaga_as_chamadas_do_arquivo() {
    let t = projeto(
        "e-comercial",
        &[
            ("base/w.ts", "export function barra() {}\nexport const b = 1;\n"),
            (
                "ui/tela.tsx",
                "import { barra, b } from '../base/w';\n\
                 export function Tela() {\n\
                 \x20 barra(1, 2, 3, 4);\n\
                 \x20 // <a href=\"?c=1&d=2\">\n\
                 \x20 return <a href=\"https://t.io/?x=1&b=2&amp;c=3&z\" title='a&b'>{barra(b & 1, 2, 3, 4)}</a>;\n\
                 }\n",
            ),
        ],
    );
    let r = tudo(&t);
    let d = dependencia(&r, "ui", "base");
    assert_eq!(posicoes(d), [("w.barra", 4, "ui/tela.tsx", 3), ("w.barra", 4, "ui/tela.tsx", 5)]);
    // O `b` do endereço é texto, e não o import.
    assert_eq!((usos(d), r.diagnostico.chamadas_incertas), (vec![("barra", 2), ("b", 1)], 0));
    assert_eq!(r.diagnostico.com_erro_de_sintaxe, Vec::<String>::new());
}

#[test]
fn e_comercial_de_codigo_nao_vira_texto() {
    // O `= '` do texto casa com a aspa seguinte, e no meio há um `&` de código: a árvore fica a que era, com o erro.
    let texto = "import { barra } from '../base/w';\nexport const T = () => <p>x = 'y</p>;\nconst n = barra & 1;\nbarra('a', 2, 3, 4);\nlet x: = ;\n";
    let t = projeto("e-de-codigo", &[("base/w.ts", "export function barra() {}\n"), ("ui/tela.tsx", texto)]);
    let r = tudo(&t);
    let d = dependencia(&r, "ui", "base");
    assert_eq!((posicoes(d), usos(d)), (vec![("w.barra", 4, "ui/tela.tsx", 4)], vec![("barra", 2)]));
    assert_eq!(r.diagnostico.com_erro_de_sintaxe, ["ui/tela.tsx"]);
}

#[test]
fn localidade_e_o_package_json_mais_proximo() {
    let t = projeto(
        "localidade",
        &[
            ("package.json", r#"{"workspaces":["p/*"]}"#),
            ("p/app/package.json", r#"{"name":"app"}"#),
            ("p/app/src/ui/a.ts", "import '../base/b';\nimport 'lib';\n"),
            ("p/app/src/base/b.ts", ""),
            ("p/lib/package.json", r#"{"name":"lib"}"#),
            ("p/lib/index.ts", ""),
        ],
    );
    let r = tudo(&t);
    assert_eq!(dependencia(&r, "p/app/src/ui", "p/app/src/base").localidade, Localidade::MesmoPacote);
    assert_eq!(dependencia(&r, "p/app/src/ui", "p/lib").localidade, Localidade::OutroPacote);
}

#[test]
fn monorepo_pelo_motor_conta_acoplamento_coesao_e_nao_resolvidos() {
    let t = projeto(
        "motor",
        &[
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            ("packages/app/package.json", r#"{"name":"app","dependencies":{"lib":"workspace:*"}}"#),
            ("packages/app/src/a.ts", "import { x } from 'lib';\nimport './b';\nimport fs from 'node:fs';\n"),
            ("packages/app/src/b.ts", ""),
            ("packages/app/src/c.ts", "import './d';\n"),
            ("packages/app/src/d.ts", ""),
            ("packages/app/src/e/f.ts", "import './g';\nimport './nada';\n"),
            ("packages/app/src/e/g.ts", ""),
            ("packages/app/src/h.ts", "import './b';\n"),
            ("packages/app/src/i.ts", "import './d';\n"),
            ("packages/lib/package.json", r#"{"name":"lib","exports":"./index.ts"}"#),
            ("packages/lib/index.ts", "export const x = 1;\n"),
        ],
    );
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert_eq!(r.diagnostico.arquivos_analisados, 9);
    assert_eq!(r.diagnostico.dependencias_resolvidas, 6);
    assert_eq!(r.diagnostico.nao_resolvidos.len(), 1);
    assert_eq!(r.diagnostico.conascencia_de_nome, Contagem { total: 1, fora_das_violacoes: 0 });
    // O import não resolvido em `src/e` desliga a coesão de toda a cadeia acima, que sem isso violaria em `src`.
    let src = modulo(&r, "packages/app/src");
    assert!(!src.coesao.avaliada && !src.coesao.viola);
    assert_eq!(src.acoplamento.areas[0].dependencias[0].modulo, "packages/lib");
    assert!(caminhos(&r).contains(&"packages/app"));
}

#[test]
fn o_que_esta_em_node_modules_e_biblioteca_mesmo_listado() {
    let t = projeto(
        "instalado",
        &[
            ("package.json", r#"{"name":"app","dependencies":{"dep":"1"}}"#),
            ("src/a.js", "require('dep');\nrequire('../node_modules/dep');\n"),
            ("node_modules/dep/package.json", r#"{"name":"dep","main":"index.js"}"#),
            ("node_modules/dep/index.js", "require('./outro');\nrequire(nome);\n"),
            ("node_modules/dep/outro.js", ""),
        ],
    );
    let conferir = || {
        let r = limpo(analisar(&t.0, &Config { limite: 0, ..Config::default() }));
        assert_eq!((r.diagnostico.arquivos_analisados, r.diagnostico.dependencias_resolvidas), (1, 0));
        assert_eq!((r.violacoes, r.diagnostico.nao_resolvidos), (Vec::new(), Vec::new()));
    };
    // Sem repositório a listagem nem desce em `node_modules`; num repositório sem `.gitignore`, o Git o lista.
    conferir();
    git(&t.0, &["init", "-q"]);
    conferir();
}

#[test]
fn codigo_muito_aninhado_nao_estoura_a_pilha() {
    let fundo = 20_000;
    let texto = format!("import {{ f }} from './b';\nconst x = {}1{};\nconst y = 1{};\n", "f(".repeat(fundo), ")".repeat(fundo), " + 1".repeat(fundo));
    let lido = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || Ts.extrair("a.js", &texto).imports.len()).unwrap();
    assert_eq!(lido.join().unwrap(), 1);
}

/// O resultado sem o que só fala da rodada.
fn limpo(mut r: Resultado) -> Resultado {
    r.diagnostico.arquivos_lidos = 0;
    r.diagnostico.tempos.clear();
    r
}

#[test]
fn projeto_sem_nada_de_manifesto_tambem_se_analisa() {
    let t = projeto("sem-manifesto", &[("a.js", "require('./b');\n"), ("b.js", "")]);
    let r = limpo(analisar(&t.0, &Config { limite: 0, ..Config::default() }));
    assert_eq!((r.diagnostico.dependencias_resolvidas, r.diagnostico.nao_resolvidos.len()), (1, 0));
}

/// Dois lados em `src`: `a` e `b` de um, `e` e `core/` do outro. Só o import de `b` os liga: se ele passar por
/// biblioteca, `src` é acusada sem razão.
fn ponte(tag: &str, especificador: &str, extras: &[(&str, &str)]) -> Tmp {
    let b = format!("import '{especificador}';\n");
    // Três itens de cada lado: sem o import de `b.ts`, são dois grupos.
    let mut arquivos = vec![("src/a-nota.ts", "import './b-nota';\n"), ("src/b-nota.ts", b.as_str()), ("src/e-frete.ts", "import './core/c';\n"), ("src/core/c.ts", "")];
    arquivos.extend([("src/g-nota.ts", "import './a-nota';\n"), ("src/h-frete.ts", "import './e-frete';\n")]);
    arquivos.extend_from_slice(extras);
    projeto(tag, &arquivos)
}

/// O import da ponte foi até o arquivo: nada em dúvida, nada acusado.
fn ligada(t: &Tmp, config: &Config) {
    let r = analisar(&t.0, config);
    assert_eq!(r.diagnostico.nao_resolvidos, Vec::new());
    assert_eq!((r.diagnostico.dependencias_resolvidas, r.violacoes), (5, Vec::new()));
}

/// O import da ponte ficou em dúvida, por este motivo: `src` fica sem coesão avaliada, e não é acusada.
fn em_duvida(t: &Tmp, motivo: &str) {
    let r = analisar(&t.0, &Config::default());
    let motivos: Vec<&str> = r.diagnostico.nao_resolvidos.iter().map(|n| &*n.motivo).collect();
    assert_eq!(motivos, [motivo]);
    assert_eq!(r.violacoes, Vec::new());
}


#[test]
fn sem_o_import_a_ponte_e_uma_violacao() {
    // Confere que o cenário dos testes abaixo acusa mesmo quando o import não liga os dois lados.
    let r = analisar(&ponte("ponte-controle", "react", &[("package.json", r#"{"dependencies":{"react":"19"}}"#)]).0, &Config::default());
    assert_eq!(caminhos(&r), ["src"]);
    assert!(modulo(&r, "src").coesao.viola);
}

const APELIDO_CORE: &str = r#"{"compilerOptions":{"paths":{"@core/*":["../src/core/*"]}}}"#;

#[test]
fn a_base_do_tsconfig_vale_com_o_nome_que_tiver() {
    for (tag, extends) in [("base-json", "./config/base.json"), ("base-sem-extensao", "./config/base")] {
        let tsconfig = format!(r#"{{"extends":"{extends}"}}"#);
        ligada(&ponte(tag, "@core/c", &[("tsconfig.json", &tsconfig), ("config/base.json", APELIDO_CORE)]), &Config::default());
    }
    // Em cadeia, com o `paths` só na última.
    let extras = [
        ("tsconfig.json", r#"{"extends":"./config/meio.json"}"#),
        ("config/meio.json", r#"{"extends":"../fundo/raiz.json"}"#),
        ("fundo/raiz.json", APELIDO_CORE),
    ];
    ligada(&ponte("base-em-cadeia", "@core/c", &extras), &Config::default());
    // Excluir a pasta da base tira-a da análise, não da resolução.
    let extras = [("tsconfig.json", r#"{"extends":"./config/base.json"}"#), ("config/base.json", APELIDO_CORE)];
    let excluida = Config { excluidas: vec!["config".into()], ..Config::default() };
    ligada(&ponte("base-excluida", "@core/c", &extras), &excluida);
}

#[test]
fn a_referencia_de_projeto_vale_com_o_nome_que_tiver() {
    let app = r#"{"compilerOptions":{"paths":{"@core/*":["../src/core/*"]}},"include":["../src"]}"#;
    let extras = [("tsconfig.json", r#"{"files":[],"references":[{"path":"./config/app.json"}]}"#), ("config/app.json", app)];
    ligada(&ponte("referencia", "@core/c", &extras), &Config::default());
}

#[test]
fn a_base_de_um_monorepo_vale_de_onde_ela_esta() {
    // O `baseUrl` da base é relativo à pasta dela, seja o `extends` um caminho ou o pacote do workspace.
    let base = r#"{"compilerOptions":{"baseUrl":"../../src"}}"#;
    for (tag, extends) in [("monorepo-caminho", "./tooling/typescript/base.json"), ("monorepo-pacote", "@repo/typescript-config/base.json")] {
        let tsconfig = format!(r#"{{"extends":"{extends}"}}"#);
        let extras = [
            ("package.json", r#"{"workspaces":["tooling/*"]}"#),
            ("tsconfig.json", tsconfig.as_str()),
            ("tooling/typescript/package.json", r#"{"name":"@repo/typescript-config"}"#),
            ("tooling/typescript/base.json", base),
        ];
        ligada(&ponte(tag, "core/c", &extras), &Config::default());
    }
}

#[test]
fn configuracao_que_nao_se_le_deixa_o_import_em_duvida() {
    // De um pacote de fora, sem `node_modules`.
    let extras = [("tsconfig.json", r#"{"extends":"@acme/tsconfig/base.json"}"#)];
    em_duvida(&ponte("base-de-fora", "qualquer", &extras), NAO_DECLARADO);
    // Um arquivo do projeto que não é texto: os `paths` dele são desconhecidos.
    let extras = [("tsconfig.json", r#"{"extends":"./config/base.json"}"#), ("config/base.json", "{\0}")];
    em_duvida(&ponte("base-binaria", "@core/c", &extras), ILEGIVEL);
    // O que o `package.json` declara continua a ser biblioteca.
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"react":"19"}}"#),
        ("tsconfig.json", r#"{"extends":"@acme/tsconfig"}"#),
        ("a.ts", "import 'react';\nimport 'fs';\nimport 'outra';\n"),
    ]);
    assert_eq!(r.externos(), ["react", "fs"]);
    assert_eq!(r.duvidas(), [("a.ts", "outra", NAO_DECLARADO)]);
}

#[test]
fn caminho_do_projeto_sem_tsconfig_fica_em_duvida() {
    em_duvida(&ponte("so-empacotador", "src/core/c", &[]), NAO_DECLARADO);
    for (tag, especificador) in [("arroba-barra", "@/core/c"), ("til", "~/core/c"), ("escopo", "@core/c")] {
        em_duvida(&ponte(tag, especificador, &[("package.json", "{}")]), NAO_DECLARADO);
    }
    em_duvida(&ponte("cerquilha", "#core/c", &[("package.json", "{}")]), "possível apelido do empacotador");
}

#[test]
fn nome_declarado_que_coincide_com_o_que_ha_na_raiz_ou_no_pacote_fica_em_duvida() {
    let r = resolver(&[
        ("package.json", r#"{"workspaces":["p/*"]}"#),
        ("raiz.config.ts", ""),
        ("comum/x.ts", ""),
        (
            "p/app/package.json",
            r#"{"name":"app","dependencies":{"config":"1","comum":"1","raiz.config":"1","componentes":"1","hooks":"1","lodash":"4","@outro/x":"1"}}"#,
        ),
        ("p/app/componentes/botao.ts", ""),
        // Uma pasta sem `index` não é um módulo `hooks`; com ele, é o `config`.
        ("p/app/src/hooks/usar.ts", ""),
        ("p/app/config/index.ts", ""),
        (
            "p/app/src/a.ts",
            "import 'comum/x';\nimport 'raiz.config';\nimport 'componentes/botao';\nimport 'hooks';\nimport '@hooks/usar';\n\
             import 'config';\nimport 'fs';\nimport 'node:path';\nimport 'lodash';\nimport '@outro/x';\n",
        ),
    ]);
    let duvidas: Vec<(&str, &str)> = r.duvidas().into_iter().map(|(_, e, m)| (e, m)).collect();
    let esperadas = [
        ("comum/x", COINCIDE),
        ("raiz.config", COINCIDE),
        ("componentes/botao", COINCIDE),
        ("@hooks/usar", NAO_DECLARADO),
        ("config", COINCIDE),
    ];
    assert_eq!(duvidas, esperadas);
    // Módulo embutido ou declarado que nada no projeto explica: de fora.
    assert_eq!(r.externos(), ["hooks", "fs", "node:path", "lodash", "@outro/x"]);
}

#[test]
fn a_implementacao_vence_a_declaracao_ao_lado() {
    let r = resolver(&[
        ("src/main.js", "require('./a');\nrequire('./so-tipos');\nrequire('./p');\nrequire('./b');\nrequire('./c.js');\n"),
        ("src/main.ts", "import './a';\nimport './b';\nimport './c.js';\nimport './a.d';\n"),
        ("src/a.js", ""),
        ("src/a.d.ts", ""),
        ("src/so-tipos.d.ts", ""),
        ("src/p.d.ts", ""),
        ("src/p/index.js", ""),
        ("src/b.ts", ""),
        ("src/b.js", ""),
        ("src/c.ts", ""),
        ("src/c.js", ""),
    ]);
    // Do JavaScript, o que o Node carrega é o `.js`; do TypeScript, o `.ts`.
    assert_eq!(r.alvos("src/main.js"), ["src/a.js", "src/so-tipos.d.ts", "src/p/index.js", "src/b.js", "src/c.js"]);
    assert_eq!(r.alvos("src/main.ts"), ["src/a.js", "src/b.ts", "src/c.ts", "src/a.d.ts"]);
    let t = projeto(
        "declaracao-ao-lado",
        &[
            // Três itens de cada lado: sem o `main.js` chegar ao `a`, são dois grupos.
            ("src/main.js", "require('./a-frete');\nrequire('./b-nota');\nrequire('./c-nota');\n"),
            ("src/a-frete.js", "require('./x-frete');\nrequire('./y-frete');\n"),
            ("src/a-frete.d.ts", ""),
            ("src/x-frete.js", ""),
            ("src/y-frete.js", ""),
            ("src/b-nota.js", ""),
            ("src/c-nota.js", ""),
        ],
    );
    assert_eq!(analisar(&t.0, &Config::default()).violacoes, Vec::new());
}

#[test]
fn require_declarado_no_arquivo_nao_e_o_do_node() {
    for texto in [
        "function require(id) { return id; }\nrequire('./b');\nrequire('./nada');\nrequire(id);\n",
        // A declaração sobe: vale antes de escrita.
        "require('./b');\nfunction require(id) {}\n",
        "const require = (id) => id;\nrequire('./b');\n",
        "const { require } = carregador;\nrequire('./b');\n",
        "import { require } from './carregador';\nrequire('./b');\n",
        "define(function () { var require = window.require; require('./b'); });\n",
    ] {
        let lidos = especificadores("m.js", texto);
        assert!(lidos.iter().all(|e| e == "i ./carregador"), "{texto}: {lidos:?}");
    }
    // Só vale no escopo dele.
    let texto = "function f() { const require = 1; require('./a'); }\nrequire('./b');\n";
    assert_eq!(especificadores("m.js", texto), ["r ./b"]);
    // O tipo que se dá ao do Node não o troca, e `import()` é palavra da linguagem.
    for texto in ["declare const require: any;\nrequire('./b');\n", "declare function require(id: string): any;\nrequire('./b');\n"] {
        assert_eq!(especificadores("m.ts", texto), ["r ./b"], "{texto}");
    }
    let texto = "function f(require) { import(nome); import('./b'); }\n";
    assert_eq!(especificadores("m.js", texto), ["n nome", "d ./b"]);
}

#[test]
fn require_criado_para_outro_lugar_nao_diz_o_alvo() {
    let r = resolver(&[
        ("a.mjs", "const require = createRequire(import.meta.url);\nrequire('./b');\n"),
        ("c.mjs", "const require = module.createRequire(__filename);\nrequire('./b');\n"),
        ("d.mjs", "const require = createRequire(join(raiz, 'x/package.json'));\nrequire('./b');\nrequire('fs');\n"),
        ("b.js", ""),
    ]);
    assert_eq!((r.alvos("a.mjs"), r.alvos("c.mjs"), r.alvos("d.mjs")), (vec!["b.js"], vec!["b.js"], Vec::new()));
    assert_eq!(r.duvidas(), [("d.mjs", "./b", "o `require` foi criado para resolver de outro lugar")]);
    assert_eq!(r.externos(), ["fs"]);
}

#[test]
fn o_require_de_create_require_vale_com_o_nome_que_tiver() {
    for texto in [
        "const _require = createRequire(import.meta.url);\n_require('./b');\n",
        "var carregar = module.createRequire(__filename);\nfunction f() { carregar('./b'); }\n",
        "createRequire(import.meta.url)('./b');\n",
        "import { createRequire as cr } from 'node:module';\nconst require = cr(import.meta.url);\nrequire('./b');\n",
        "import { createRequire as cr } from 'module';\ncr(import.meta.url)('./b');\n",
    ] {
        let lidos = especificadores("m.mjs", texto);
        let pelo_require: Vec<&String> = lidos.iter().filter(|e| !e.ends_with("module")).collect();
        assert_eq!(pelo_require, ["r ./b"], "{texto}");
    }
    // Criado para outro lugar, o alvo não é certo.
    assert_eq!(especificadores("m.mjs", "const r = createRequire(outro);\nr('./b');\n"), ["o ./b"]);
    // Um parâmetro de mesmo nome encobre, e um `createRequire` que não é o do Node não se segue por outro nome.
    assert!(especificadores("m.mjs", "const r = createRequire(import.meta.url);\nfunction f(r) { r('./b'); }\n").is_empty());
    let de_outro = "import { createRequire as cr } from './meu';\nconst r = cr(import.meta.url);\nr('./b');\n";
    assert_eq!(especificadores("m.mjs", de_outro), ["i ./meu"]);
    // Sem a dependência, `src` seria acusada: só ela liga os dois lados.
    for (tag, b) in [
        ("require-renomeado", "const _require = createRequire(import.meta.url);\n_require('./core/c');\n"),
        ("require-apelido", "import { createRequire as cr } from 'module';\nconst require = cr(import.meta.url);\nrequire('./core/c');\n"),
    ] {
        let t = projeto(
            tag,
            &[
                ("src/a-nota.mjs", "import './b-nota.mjs';\n"),
                ("src/b-nota.mjs", b),
                ("src/e-frete.mjs", "import './core/c.js';\n"),
                ("src/core/c.js", ""),
                ("src/g-nota.mjs", "import './a-nota.mjs';\n"),
                ("src/h-frete.mjs", "import './e-frete.mjs';\n"),
            ],
        );
        assert_eq!(analisar(&t.0, &Config::default()).violacoes, Vec::new(), "{tag}");
    }
}

#[test]
fn a_versao_que_e_um_caminho_e_codigo_daqui() {
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"a":"../fora","b":"./nao-ha","c":"./pacotes/c"}}"#),
        ("pacotes/c/package.json", r#"{"name":"c"}"#),
        ("pacotes/c/index.js", ""),
        ("m.js", "require('a');\nrequire('b');\nrequire('c');\n"),
    ]);
    assert_eq!(r.duvidas(), [("m.js", "b", "o pacote do projeto não leva a um arquivo (aponta para o build?)")]);
    assert_eq!((r.alvos("m.js"), r.externos()), (vec!["pacotes/c/index.js"], vec!["a"]));
}

#[test]
fn nome_de_um_package_json_daqui_que_ninguem_declara_e_duvida() {
    let r = resolver(&[
        ("app/package.json", r#"{"name":"app","dependencies":{"react":"19"}}"#),
        ("pacotes/nucleo/package.json", r#"{"name":"nucleo"}"#),
        ("pacotes/nucleo/index.ts", ""),
        ("app/a.ts", "import 'nucleo';\nimport 'nucleo/x';\nimport 'react';\n"),
    ]);
    assert_eq!(r.duvidas(), [("app/a.ts", "nucleo", NAO_DECLARADO), ("app/a.ts", "nucleo/x", NAO_DECLARADO)]);
    assert_eq!(r.externos(), ["react"]);
}

#[test]
fn o_base_url_vence_a_versao_do_registro() {
    let r = resolver(&[
        ("tsconfig.json", r#"{"compilerOptions":{"baseUrl":"src"}}"#),
        ("package.json", r#"{"dependencies":{"config":"1","react":"19","utils":"1"}}"#),
        ("src/config/index.ts", ""),
        // Uma pasta sem `index` não é um módulo que o import ache.
        ("src/utils/x.ts", ""),
        ("src/a.ts", "import 'config';\nimport 'react';\nimport 'utils';\n"),
    ]);
    assert_eq!((r.alvos("src/a.ts"), r.externos()), (vec!["src/config/index.ts"], vec!["react", "utils"]));
    assert!(r.duvidas().is_empty());
}

#[test]
fn jsx_com_namespace_conta_um_uso_por_elemento() {
    let t = projeto(
        "jsx-namespace",
        &[
            ("base/botao.tsx", "export function Botao() { return null; }\n"),
            ("ui/tela.tsx", "import * as b from '../base/botao';\nexport const T = () => <b.Botao><b.Botao></b.Botao></b.Botao>;\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!((usos(dependencia(&r, "ui", "base")), r.diagnostico.curingas_sem_nomes), (vec![("Botao", 2)], 0));
}

#[test]
fn o_apelido_do_tsconfig_vence_a_versao_do_registro() {
    let r = resolver(&[
        ("tsconfig.json", r#"{"compilerOptions":{"paths":{"comum":["./comum/index.ts"],"react":["./node_modules/@types/react"]}}}"#),
        ("package.json", r#"{"name":"raiz","dependencies":{"comum":"1.0.0","react":"19"}}"#),
        ("app/a.ts", "import 'comum';\nimport 'react';\n"),
        ("comum/index.ts", ""),
    ]);
    assert_eq!((r.alvos("app/a.ts"), r.externos()), (vec!["comum/index.ts"], vec!["react"]));
}

#[test]
fn dependencia_local_sem_o_pacote_no_projeto_e_duvida() {
    let r = resolver(&[
        (
            "package.json",
            r#"{"dependencies":{"a":"workspace:*","b":"link:./nao-ha","c":"file:./vendor/c.tgz","d":"file:../fora","e":"workspace:outro@*"}}"#,
        ),
        ("m.ts", "import 'a';\nimport 'b';\nimport 'c';\nimport 'd';\nimport 'e';\n"),
    ]);
    let pacote = "o pacote do projeto não leva a um arquivo (aponta para o build?)";
    assert_eq!(r.duvidas(), [("m.ts", "a", pacote), ("m.ts", "b", pacote), ("m.ts", "e", pacote)]);
    assert_eq!(r.externos(), ["c", "d"]);
}

#[test]
fn o_carregador_do_webpack_nao_esconde_o_arquivo() {
    let r = resolver(&[
        ("a.js", "require('!!raw-loader!./b.txt');\nimport x from '-!svg-loader?x=1!./b.txt';\nrequire('script-loader!jquery');\nrequire('raw-loader!./nada');\n"),
        ("b.txt", ""),
        ("package.json", r#"{"dependencies":{"jquery":"3"}}"#),
    ]);
    assert_eq!(r.alvos("a.js"), ["b.txt", "b.txt"]);
    assert_eq!(r.externos(), ["script-loader!jquery"]);
    assert_eq!(r.duvidas(), [("a.js", "raw-loader!./nada", "o arquivo importado não está entre os analisados")]);
}

#[test]
fn paths_que_pega_tudo_nao_deixa_o_daqui_passar_por_de_fora() {
    let r = resolver(&[
        ("tsconfig.json", r#"{"compilerOptions":{"paths":{"*":["./fontes/*"]}}}"#),
        ("a.ts", "import 'telas/nada';\nimport 'lodash';\n"),
        ("fontes/telas/x.ts", ""),
        ("package.json", r#"{"dependencies":{"lodash":"4"}}"#),
    ]);
    assert_eq!(r.duvidas().len(), 1, "{:?}", r.duvidas());
    assert_eq!(r.externos(), ["lodash"]);
}

#[test]
fn os_pacotes_do_lerna_e_do_pnpm_em_lista_quebrada_sao_do_projeto() {
    for (tag, manifesto, texto) in [
        ("lerna", "lerna.json", r#"{"packages":["p/*"]}"#),
        ("lerna-padrao", "lerna.json", "{}"),
        ("pnpm", "pnpm-workspace.yaml", "packages: [\n  'packages/*', # um\n  'p/*'\n]\n"),
    ] {
        let pasta = if tag == "lerna-padrao" { "packages" } else { "p" };
        let (app, lib, main) = (format!("{pasta}/app/package.json"), format!("{pasta}/lib/package.json"), format!("{pasta}/app/a.ts"));
        let indice = format!("{pasta}/lib/index.ts");
        let t = projeto(
            tag,
            &[
                (manifesto, texto),
                (&app, r#"{"name":"app","dependencies":{"lib":"^1.0.0"}}"#),
                (&main, "import 'lib';\n"),
                (&lib, r#"{"name":"lib"}"#),
                (&indice, ""),
            ],
        );
        let r = analisar(&t.0, &Config::default());
        assert_eq!((r.diagnostico.dependencias_resolvidas, r.diagnostico.nao_resolvidos.len()), (1, 0), "{tag}");
    }
}

// Um especificador nu só é de fora quando é embutido do Node ou pacote declarado que não se confunde com o projeto.

const NAO_DECLARADO: &str = "pacote não declarado";
const COINCIDE: &str = "pacote declarado e caminho do projeto com o mesmo nome";

/// Nada em dúvida, nada acusado, e a coesão de todas as pastas foi avaliada.
fn sem_duvida_nem_acusacao(t: &Tmp) {
    let r = analisar(&t.0, &Config::default());
    assert_eq!(r.diagnostico.nao_resolvidos, Vec::new());
    assert_eq!((r.diagnostico.coesao_nao_avaliada.len(), r.violacoes), (0, Vec::new()));
}

/// `src` coesa sem contar o import que se testa: `a` usa `b`, que usa o mesmo `core/c` que `e`.
fn coesa(tag: &str, especificador: &str, extras: &[(&str, &str)]) -> Tmp {
    let b = format!("import '{especificador}';\nimport './core/c';\n");
    let mut arquivos = vec![("src/a.ts", "import './b';\n"), ("src/b.ts", b.as_str()), ("src/e.ts", "import './core/c';\n"), ("src/core/c.ts", "")];
    arquivos.extend_from_slice(extras);
    projeto(tag, &arquivos)
}

/// O modelo de projeto do Vite: a raiz só referencia, e o `paths` está no `tsconfig.app.json`.
const SOLUCAO: (&str, &str) = ("tsconfig.json", r#"{"files":[],"references":[{"path":"./tsconfig.app.json"}]}"#);

#[test]
fn apelido_de_tsconfig_referenciado_vale_so_para_o_arquivo_coberto() {
    let app = |filtro: &str| format!(r#"{{"compilerOptions":{{"paths":{{"@app/*":["./src/*"]}}}},{filtro}}}"#);
    // No `exclude`: a reprodução do bug.
    let excluido = app(r#""include":["src"],"exclude":["**/*.test.ts"]"#);
    let t = projeto(
        "ref-exclude",
        &[
            SOLUCAO,
            ("tsconfig.app.json", &excluido),
            ("src/a.ts", "import './b.test';\n"),
            ("src/b.test.ts", "import '@app/core/c';\n"),
            ("src/e.ts", "import './core/c';\n"),
            ("src/core/c.ts", ""),
        ],
    );
    em_duvida(&t, "casa com paths de tsconfig.app.json");
    // Fora do `include`.
    let fora = app(r#""include":["src/a-nota.ts","src/core"]"#);
    em_duvida(&ponte("ref-include", "@app/core/c", &[SOLUCAO, ("tsconfig.app.json", &fora)]), "casa com paths de tsconfig.app.json");
    // Coberto, o apelido resolve.
    let dentro = app(r#""include":["src"]"#);
    ligada(&ponte("ref-coberto", "@app/core/c", &[SOLUCAO, ("tsconfig.app.json", &dentro)]), &Config::default());
}

/// O `tsconfig.json` com `@/*` levando a `src`, e o que mais se escrever nele.
fn com_paths(resto: &str) -> String {
    format!(r#"{{"compilerOptions":{{"paths":{{"@/*":["./src/*"]}}}}{resto}}}"#)
}

const ROTA: &str = "src/app/.well-known/x/route.ts";

/// Os alvos e as dúvidas da `ROTA`, que importa `@/lib/flags`, sob o tsconfig dado.
fn rota_sob(tsconfig: &str) -> (Vec<String>, usize) {
    let r = resolver(&[("tsconfig.json", tsconfig), ("src/lib/flags.ts", ""), (ROTA, "import '@/lib/flags';\n")]);
    (r.alvos(ROTA).iter().map(|a| a.to_string()).collect(), r.duvidas().len())
}

#[test]
fn a_pasta_que_comeca_por_ponto_usa_os_paths_do_tsconfig_mais_proximo() {
    // Nenhum `*` do `include` entra nela, e o que se exclui é outra coisa.
    let filtros = [
        "",
        r#","include":["**/*.ts"],"exclude":["node_modules",".next","src/app/gerado","**/*.test.ts"]"#,
        r#","include":["src"],"exclude":["src/app/.well","src/app/.well-known/y","well-known"]"#,
        r#","include":["src/app/**/*"],"exclude":[]"#,
    ];
    for filtro in filtros {
        assert_eq!(rota_sob(&com_paths(filtro)), (vec!["src/lib/flags.ts".to_string()], 0), "{filtro}");
    }
    // O destino que não existe continua dúvida, e o mais próximo vale mesmo quando só o de cima levaria a um arquivo.
    let tsconfig = com_paths("");
    let r = resolver(&[
        ("tsconfig.json", &tsconfig),
        ("src/lib/so-na-raiz.ts", ""),
        (ROTA, "import '@/lib/nada';\n"),
        ("web/tsconfig.json", &tsconfig),
        ("web/src/lib/flags.ts", ""),
        ("web/.oculta/a.tsx", "import '@/lib/flags';\nimport '@/lib/so-na-raiz';\n"),
    ]);
    assert_eq!((r.alvos(ROTA), r.alvos("web/.oculta/a.tsx")), (Vec::new(), vec!["web/src/lib/flags.ts"]));
    let esperadas = [
        (ROTA, "@/lib/nada", "casa com paths de tsconfig.json"),
        ("web/.oculta/a.tsx", "@/lib/so-na-raiz", "casa com paths de web/tsconfig.json"),
    ];
    assert_eq!(r.duvidas(), esperadas);
}

#[test]
fn a_pasta_que_comeca_por_ponto_e_excluida_continua_em_duvida() {
    // Pela pasta de cima, por ela mesma, por um padrão que pega o ponto e, sem `exclude`, pela pasta de saída.
    for exclude in ["src/app", "**/app", "src/app/.well-known", "src/app/.WELL-known/**/*", "**/.*", "**/*.well-known", "**/.well-*/**", "src/app/.well-known/x/*.ts"] {
        assert_eq!(rota_sob(&com_paths(&format!(r#","exclude":["{exclude}"]"#))), (Vec::new(), 1), "{exclude}");
    }
    let saida = r#"{"compilerOptions":{"outDir":"src/app/.well-known","paths":{"@/*":["./src/*"]}}}"#;
    assert_eq!(rota_sob(saida), (Vec::new(), 1));
}

#[test]
fn a_excecao_do_ponto_nao_vale_quando_ha_outro_motivo() {
    // O `include` e o `files` não chegam à pasta, e uma base que não se acha pode ter um `exclude`.
    for resto in [r#","include":["src/lib"]"#, r#","include":["src/**/*.tsx"]"#, r#","files":["src/lib/flags.ts"]"#, r#","extends":"base-de-fora""#] {
        assert_eq!(rota_sob(&com_paths(resto)), (Vec::new(), 1), "{resto}");
    }
    let tsconfig = com_paths(r#","include":["**/*"]"#);
    let com_js = tsconfig.replace(r#""paths""#, r#""allowJs":true,"paths""#);
    let importa = "import '@/lib/flags';\n";
    // O JavaScript, com `allowJs` ou sem; o arquivo que começa por ponto, que não é uma pasta; e a pasta que o TypeScript
    // também pula por ser de pacotes.
    for (config, arquivo) in [(&tsconfig, ".oculta/a.js"), (&com_js, ".oculta/a.js"), (&tsconfig, "x/.a.ts"), (&tsconfig, ".oculta/bower_components/a.ts")] {
        let r = resolver(&[("tsconfig.json", config), ("src/lib/flags.ts", ""), (arquivo, importa)]);
        assert_eq!((r.alvos(arquivo), r.duvidas().len()), (Vec::new(), 1), "{arquivo}");
    }
    // Numa solução, o mais próximo não lista nada: quem listaria é o que ele referencia.
    let r = resolver(&[SOLUCAO, ("tsconfig.app.json", &tsconfig), ("src/lib/flags.ts", ""), (ROTA, importa)]);
    assert_eq!(r.duvidas(), [(ROTA, "@/lib/flags", "casa com paths de tsconfig.app.json")]);
    // Sob o `web/tsconfig.json`, que não chega a ela, não vale o de cima, que chegaria.
    let web = com_paths(r#","include":["src"]"#);
    let r = resolver(&[("tsconfig.json", &tsconfig), ("web/tsconfig.json", &web), ("web/src/lib/flags.ts", ""), ("web/.oculta/a.ts", importa)]);
    assert_eq!(r.duvidas(), [("web/.oculta/a.ts", "@/lib/flags", "casa com paths de web/tsconfig.json")]);
}

#[test]
fn a_excecao_do_ponto_e_so_do_paths_e_nunca_de_um_modulo_do_node() {
    let resolvido = |opcoes: &str, especificador: &str| {
        let tsconfig = format!(r#"{{"compilerOptions":{{{opcoes}}}}}"#);
        let importa = format!("import '{especificador}';\n");
        let r = resolver(&[("tsconfig.json", &tsconfig), ("src/lib/flags.ts", ""), ("src/platform/crypto.ts", ""), ("src/path.ts", ""), (ROTA, &importa)]);
        r.alvos(ROTA).iter().map(|a| a.to_string()).collect::<Vec<_>>()
    };
    // Do `baseUrl`, sozinho ou depois de um `paths` que casa e não acha.
    assert_eq!(resolvido(r#""baseUrl":"src""#, "lib/flags"), Vec::<String>::new());
    assert_eq!(resolvido(r#""baseUrl":"src","paths":{"*":["./nada/*"]}"#, "lib/flags"), Vec::<String>::new());
    assert_eq!(resolvido(r#""baseUrl":"src","paths":{"lib/*":[]}"#, "lib/flags"), Vec::<String>::new());
    // Com um `baseUrl` ao lado, o que veio do `paths` vale.
    assert_eq!(resolvido(r#""baseUrl":"src","paths":{"@/*":["./*"]}"#, "@/lib/flags"), ["src/lib/flags.ts"]);
    // O nome é o do Node, ainda que um `paths` o leve a um arquivo daqui.
    assert_eq!(resolvido(r#""paths":{"crypto":["./src/platform/crypto.ts"]}"#, "crypto"), Vec::<String>::new());
    assert_eq!(resolvido(r#""paths":{"*":["./src/*"]}"#, "path"), Vec::<String>::new());
}

#[test]
fn o_modulo_do_node_num_script_fora_do_include_nao_vira_dependencia() {
    // O caso do social-app, e o mesmo pelo `baseUrl`: sem `allowJs`, nenhum `include` lista o `.js`.
    let casos = [
        ("crypto", "src/platform/crypto.ts", r#"{"compilerOptions":{"paths":{"crypto":["./src/platform/crypto.ts"]}},"include":["src"]}"#),
        ("crypto", "src/platform/crypto.ts", r#"{"compilerOptions":{"paths":{"crypto":["./src/platform/crypto.ts"]}},"exclude":["dist"]}"#),
        ("path", "src/platform/path.ts", r#"{"compilerOptions":{"baseUrl":"src/platform"},"include":["src"]}"#),
        ("path", "src/platform/path.ts", r#"{"compilerOptions":{"baseUrl":"src/platform"}}"#),
    ];
    for (i, (nome, alvo, tsconfig)) in casos.into_iter().enumerate() {
        let script = format!("const x = require('{nome}');\nx.join();\n");
        let t = projeto(&format!("do-node-{i}"), &[("tsconfig.json", tsconfig), ("scripts/bundle.js", &script), (alvo, "export function join() {}\n")]);
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        assert_eq!((r.diagnostico.dependencias_resolvidas, r.violacoes), (0, Vec::new()), "{tsconfig}");
    }
}

#[test]
fn apelido_de_um_tsconfig_so_tambem_pede_o_arquivo_coberto() {
    for (tag, filtro) in [("so-include", r#""include":["src/a-nota.ts"]"#), ("so-exclude", r#""exclude":["src/b-nota.ts"]"#)] {
        let tsconfig = format!(r#"{{"compilerOptions":{{"paths":{{"@app/*":["./src/*"]}}}},{filtro}}}"#);
        em_duvida(&ponte(tag, "@app/core/c", &[("tsconfig.json", &tsconfig)]), "casa com paths de tsconfig.json");
    }
}

#[test]
fn a_cobertura_vale_para_o_apelido_de_cerquilha_e_para_o_jsconfig() {
    // `#/x` é apelido comum de `paths`: a regra é a mesma dos outros.
    for (tag, filtro, cobre) in [("cerquilha-dentro", r#"["src"]"#, true), ("cerquilha-fora", r#"["src/a-nota.ts"]"#, false)] {
        let tsconfig = format!(r##"{{"compilerOptions":{{"paths":{{"#/*":["./src/*"]}}}},"include":{filtro}}}"##);
        let t = ponte(tag, "#/core/c", &[("tsconfig.json", &tsconfig)]);
        match cobre {
            true => ligada(&t, &Config::default()),
            false => em_duvida(&t, "casa com paths de tsconfig.json"),
        }
    }
    // Um `jsconfig` cobre o JavaScript sem dizer `allowJs`.
    for filtro in ["", r#","include":["src"]"#, r#","include":["src/**/*.js"]"#] {
        let jsconfig = format!(r#"{{"compilerOptions":{{"paths":{{"@/*":["./src/*"]}}}}{filtro}}}"#);
        let r = resolver(&[("jsconfig.json", &jsconfig), ("src/a.js", "import '@/b';\n"), ("src/b.js", "")]);
        assert_eq!((r.alvos("src/a.js"), r.duvidas()), (vec!["src/b.js"], Vec::new()), "{filtro}");
    }
}

#[test]
fn paths_de_qualquer_tsconfig_do_projeto_deixa_em_duvida() {
    let paths = r#"{"compilerOptions":{"paths":{"core/*":["./fontes/core/*"]}}}"#;
    // De outro pacote, e de um tsconfig que ninguém referencia; a declaração não desfaz a dúvida.
    for (tag, onde) in [("paths-outro", "outro/tsconfig.json"), ("paths-solto", "tsconfig.build.json")] {
        let motivo = format!("casa com paths de {onde}");
        em_duvida(&ponte(tag, "core/c", &[(onde, paths), ("package.json", r#"{"dependencies":{"core":"1"}}"#)]), &motivo);
    }
    // O `paths` que só aponta para o `node_modules` diz que é a biblioteca.
    let tipos = r#"{"compilerOptions":{"paths":{"react":["./node_modules/@types/react"]}}}"#;
    let extras = [("outro/tsconfig.json", tipos), ("package.json", r#"{"dependencies":{"react":"19"}}"#)];
    sem_duvida_nem_acusacao(&coesa("paths-de-tipos", "react", &extras));
}

#[test]
fn dependencia_declarada_com_o_nome_de_uma_pasta_fica_em_duvida() {
    for campo in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
        let pacote = format!(r#"{{"{campo}":{{"core":"1"}}}}"#);
        em_duvida(&ponte(campo, "core/c", &[("package.json", &pacote)]), COINCIDE);
    }
    // O caminho inteiro tem de existir: `core/outro` não é daqui.
    let pacote = ("package.json", r#"{"dependencies":{"core":"1"}}"#);
    sem_duvida_nem_acusacao(&coesa("resto-nao-existe", "core/outro", &[pacote]));
}

#[test]
fn a_coincidencia_vale_na_raiz_no_pacote_no_src_e_no_base_url() {
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"da-raiz":"1","no-src":"1","na-base":"1","no-pacote":"1","livre":"1"}}"#),
        ("da-raiz.ts", ""),
        ("src/no-src/index.ts", ""),
        ("web/tsconfig.json", r#"{"compilerOptions":{"baseUrl":"./fontes"}}"#),
        ("web/fontes/na-base/x.ts", ""),
        ("p/package.json", "{}"),
        ("p/no-pacote.ts", ""),
        ("p/a.ts", "import 'da-raiz';\nimport 'no-src';\nimport 'na-base/x';\nimport 'no-pacote';\nimport 'livre';\nimport 'na-base/nada';\n"),
    ]);
    let esperadas = ["da-raiz", "no-src", "na-base/x", "no-pacote"].map(|e| ("p/a.ts", e, COINCIDE));
    assert_eq!(r.duvidas(), esperadas);
    assert_eq!(r.externos(), ["livre", "na-base/nada"]);
}

#[test]
fn apelido_do_empacotador_para_pasta_funda_e_pacote_nao_declarado() {
    let t = projeto(
        "pasta-funda",
        &[
            ("package.json", r#"{"name":"app"}"#),
            ("src/a-nota.ts", "import './b-nota';\n"),
            ("src/b-nota.ts", "import 'core/c';\n"),
            ("src/e-frete.ts", "import './app/core/c';\n"),
            ("src/app/core/c.ts", ""),
            ("src/g-nota.ts", "import './a-nota';\n"),
            ("src/h-frete.ts", "import './e-frete';\n"),
        ],
    );
    em_duvida(&t, NAO_DECLARADO);
}

#[test]
fn pacote_nao_declarado_fica_em_duvida() {
    for (tag, especificador) in [("nao-declarado", "qualquer"), ("nao-declarado-escopo", "@x/y/z")] {
        em_duvida(&ponte(tag, especificador, &[("package.json", "{}")]), NAO_DECLARADO);
    }
}

#[test]
fn declarado_em_qualquer_package_json_acima_e_de_fora() {
    // Como o Node, que sobe as pastas até achar a dependência. O de um irmão não está acima.
    let r = resolver(&[
        ("package.json", r#"{"devDependencies":{"da-raiz":"1"}}"#),
        ("meio/package.json", r#"{"dependencies":{"do-meio":"1"}}"#),
        ("meio/app/package.json", r#"{"dependencies":{"do-app":"1"}}"#),
        ("meio/irmao/package.json", r#"{"dependencies":{"do-irmao":"1"}}"#),
        ("meio/app/src/a.ts", "import 'da-raiz';\nimport 'do-meio';\nimport 'do-app';\nimport 'do-irmao';\n"),
    ]);
    assert_eq!(r.duvidas(), [("meio/app/src/a.ts", "do-irmao", NAO_DECLARADO)]);
    assert_eq!(r.externos(), ["da-raiz", "do-meio", "do-app"]);
}

#[test]
fn pacote_declarado_sem_colisao_continua_externo() {
    let pacote = ("package.json", r#"{"dependencies":{"react":"19","@e/x":"1"}}"#);
    for (tag, especificador) in [("declarado", "react"), ("declarado-escopo", "@e/x/dentro")] {
        sem_duvida_nem_acusacao(&coesa(tag, especificador, &[pacote]));
        let r = resolver(&[pacote, ("a.ts", &format!("import '{especificador}';\n"))]);
        assert_eq!(r.externos(), [especificador]);
    }
}

#[test]
fn modulo_embutido_continua_externo() {
    // Sem `package.json`, e mesmo com uma pasta do mesmo nome.
    for (tag, especificador) in [("fs", "fs"), ("node-path", "node:path"), ("fs-promises", "fs/promises"), ("events", "events")] {
        sem_duvida_nem_acusacao(&coesa(tag, especificador, &[("src/events/x.ts", "")]));
        let r = resolver(&[("a.ts", &format!("import '{especificador}';\n"))]);
        assert_eq!(r.externos(), [especificador]);
    }
    // Um polyfill declarado com nome de embutido continua embutido.
    let r = resolver(&[("package.json", r#"{"dependencies":{"events":"3"}}"#), ("events/x.ts", ""), ("a.ts", "import 'events';\n")]);
    assert_eq!(r.externos(), ["events"]);
}

#[test]
fn pacote_do_workspace_continua_resolvido_mesmo_com_nome_de_pasta() {
    let extras = [
        ("package.json", r#"{"workspaces":["src/core"],"dependencies":{"core":"workspace:*"}}"#),
        ("src/core/package.json", r#"{"name":"core"}"#),
    ];
    ligada(&ponte("do-workspace", "core/c", &extras), &Config::default());
}

const ILEGIVEL: &str = "tsconfig ilegível";

#[test]
fn a_cobertura_do_javascript_e_a_do_arquivo_de_verdade() {
    const PATHS: &str = r#""paths":{"@lib/*":["./lib/*"]}"#;
    // (configuração, opções, filtro, arquivo): o `.ts` de mesmo nome passaria no filtro, o arquivo não.
    let casos = [
        ("tsconfig.json", r#""allowJs":true,"#, r#""exclude":["src/b.js"]"#, "src/b.js"),
        ("tsconfig.json", r#""allowJs":true,"#, r#""exclude":["**/*.test.js"]"#, "src/b.test.js"),
        ("jsconfig.json", "", r#""exclude":["**/*.test.js"]"#, "src/b.test.js"),
        ("tsconfig.json", r#""allowJs":true,"#, r#""include":["src/**/*.tsx"]"#, "src/b.jsx"),
        ("tsconfig.json", r#""allowJs":true,"#, r#""include":["src/**/*.mts"]"#, "src/b.mjs"),
        ("tsconfig.json", r#""allowJs":true,"#, r#""files":["src/b.ts"]"#, "src/b.cjs"),
        // Sem `allowJs`, o TypeScript não põe JavaScript no projeto.
        ("tsconfig.json", "", r#""include":["src"]"#, "src/b.js"),
        ("jsconfig.json", r#""allowJs":false,"#, r#""include":["src"]"#, "src/b.js"),
    ];
    for (config, opcoes, filtro, arquivo) in casos {
        let texto = format!(r#"{{"compilerOptions":{{{opcoes}{PATHS}}},{filtro}}}"#);
        let r = resolver(&[(config, &texto), (arquivo, "import '@lib/c';\n"), ("lib/c.js", "")]);
        let motivo = format!("casa com paths de {config}");
        assert_eq!((r.alvos(arquivo), r.duvidas()), (Vec::new(), vec![(arquivo, "@lib/c", motivo.as_str())]), "{texto}");
    }
    // Coberto pelo caminho dele, o apelido resolve.
    let casos = [
        ("tsconfig.json", r#""allowJs":true,"#, r#""include":["src/**/*.js"]"#),
        ("tsconfig.json", r#""allowJs":true,"#, r#""files":["src/b.js"]"#),
        ("jsconfig.json", "", r#""exclude":["**/*.test.js"]"#),
    ];
    for (config, opcoes, filtro) in casos {
        let texto = format!(r#"{{"compilerOptions":{{{opcoes}{PATHS}}},{filtro}}}"#);
        let r = resolver(&[(config, &texto), ("src/b.js", "import '@lib/c';\n"), ("lib/c.js", "")]);
        assert_eq!((r.alvos("src/b.js"), r.duvidas()), (vec!["lib/c.js"], Vec::new()), "{texto}");
    }
    // Pelo motor: `src` não passa a depender de `lib`.
    let tsconfig = format!(r#"{{"compilerOptions":{{"allowJs":true,{PATHS}}},"exclude":["src/b.js"]}}"#);
    let t = projeto("js-excluido", &[("tsconfig.json", &tsconfig), ("src/b.js", "import '@lib/c';\n"), ("lib/c.js", "")]);
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert_eq!((r.diagnostico.dependencias_resolvidas, r.violacoes), (0, Vec::new()));
}

#[test]
fn o_base_url_tambem_pede_o_arquivo_coberto() {
    let motivo = "resolve pelo baseUrl de tsconfig.json";
    let core = ("package.json", r#"{"dependencies":{"core":"1"}}"#);
    let base = |filtro: &str| format!(r#"{{"compilerOptions":{{"baseUrl":"src"}},{filtro}}}"#);
    for (tag, filtro) in [("base-include", r#""include":["src/a-nota.ts","src/core"]"#), ("base-exclude", r#""exclude":["src/b-nota.ts"]"#)] {
        let tsconfig = base(filtro);
        em_duvida(&ponte(tag, "core/c", &[("tsconfig.json", &tsconfig), core]), motivo);
        // Sem declaração, a mesma regra: o alvo não é certo.
        em_duvida(&ponte(&format!("{tag}-solto"), "core/c", &[("tsconfig.json", &tsconfig)]), motivo);
    }
    let coberto = base(r#""include":["src"]"#);
    ligada(&ponte("base-coberto", "core/c", &[("tsconfig.json", &coberto), core]), &Config::default());
    // O JavaScript sem `allowJs` não é coberto; num `jsconfig`, é.
    for (config, alvos) in [("tsconfig.json", Vec::new()), ("jsconfig.json", vec!["src/core/c.ts"])] {
        let r = resolver(&[(config, r#"{"compilerOptions":{"baseUrl":"src"}}"#), ("src/b.js", "import 'core/c';\n"), ("src/core/c.ts", ""), core]);
        assert_eq!(r.alvos("src/b.js"), alvos, "{config}");
    }
}

#[test]
fn declarado_que_termina_o_caminho_de_um_arquivo_fica_em_duvida() {
    // O apelido do empacotador para uma pasta funda, com o nome de um pacote declarado.
    let t = projeto(
        "sufixo",
        &[
            ("package.json", r#"{"dependencies":{"core":"1"}}"#),
            ("src/a-nota.ts", "import './b-nota';\n"),
            ("src/b-nota.ts", "import 'core/c';\n"),
            ("src/e-frete.ts", "import './app/core/c';\n"),
            ("src/app/core/c.ts", ""),
            ("src/g-nota.ts", "import './a-nota';\n"),
            ("src/h-frete.ts", "import './e-frete';\n"),
        ],
    );
    em_duvida(&t, COINCIDE);
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"a":"1","b":"1","c":"1","d":"1","e":"1","parte":"1","livre":"1"}}"#),
        ("x/y/a/dentro.ts", ""),
        ("x/y/b/index.tsx", ""),
        ("x/y/c/estilo.css", ""),
        // Uma pasta no `src` de outro pacote conta pelo `index` dela. A declaração não é um módulo.
        ("p/outro/package.json", "{}"),
        ("p/outro/src/d/index.ts", ""),
        ("x/e/f.d.ts", ""),
        // O sufixo é de pastas inteiras, e o instalado é biblioteca.
        ("x/outraparte/g.ts", ""),
        ("node_modules/livre/livre.ts", ""),
        (
            "app/a.ts",
            "import 'a/dentro';\nimport 'a/dentro.js';\nimport 'b';\nimport 'c/estilo.css';\nimport 'd';\nimport 'e/f';\nimport 'parte/g';\nimport 'livre';\n",
        ),
    ]);
    // `b` é só o nome do pacote, e `x/y` não é onde se procura.
    let esperadas = ["a/dentro", "a/dentro.js", "c/estilo.css", "d"].map(|e| ("app/a.ts", e, COINCIDE));
    assert_eq!(r.duvidas(), esperadas);
    assert_eq!(r.externos(), ["b", "e/f", "parte/g", "livre"]);
}

#[test]
fn so_o_nome_do_pacote_coincide_apenas_onde_se_procura() {
    // `plugins/esbuild.ts` não é o `esbuild`: o nome de um pacote sozinho é homônimo de muito arquivo. Com um caminho
    // dentro dele (`core/c`), o arquivo conta onde estiver. No pacote com escopo, `@org/ui` é só o nome.
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"esbuild":"1","@org/ui":"1","core":"1","tema":"1"}}"#),
        ("plugins/esbuild.ts", ""),
        ("x/@org/ui.ts", ""),
        ("x/@org/ui/botao.ts", ""),
        ("x/tema/index.ts", ""),
        ("src/app/core/c.ts", ""),
        ("src/a.ts", "import 'esbuild';\nimport '@org/ui';\nimport 'tema';\nimport '@org/ui/botao';\nimport 'core/c';\n"),
    ]);
    assert_eq!(r.duvidas(), [("src/a.ts", "@org/ui/botao", COINCIDE), ("src/a.ts", "core/c", COINCIDE)]);
    assert_eq!(r.externos(), ["esbuild", "@org/ui", "tema"]);
}

#[test]
fn tsconfig_ilegivel_deixa_em_duvida_os_nomes_sob_a_pasta_dele() {
    let pacote = ("package.json", r#"{"dependencies":{"react":"19"}}"#);
    let codigo = "import 'react';\nimport 'fs';\nimport 'node:path';\nimport './b';\nimport '#x';\n";
    for config in ["web/tsconfig.json", "web/jsconfig.json", "web/tsconfig.app.json"] {
        let r = resolver(&[pacote, (config, "{ quebrado"), ("web/src/a.ts", codigo), ("web/src/b.ts", ""), ("fora/c.ts", "import 'react';\n")]);
        // Só os nomes, e só sob a pasta dele: o relativo e o embutido não dependem de `paths`.
        assert_eq!(r.duvidas(), [("web/src/a.ts", "react", ILEGIVEL), ("web/src/a.ts", "#x", ILEGIVEL)], "{config}");
        assert_eq!((r.alvos("web/src/a.ts"), r.externos()), (vec!["web/src/b.ts"], vec!["react", "fs", "node:path"]), "{config}");
    }
    // A base estendida, com o nome que tiver: quem a estende é que fica sem os `paths`.
    let t = projeto(
        "ilegivel-extends",
        &[
            pacote,
            ("web/tsconfig.json", r#"{"extends":"../config/base.json"}"#),
            ("config/base.json", "{ quebrado"),
            ("web/a.ts", "import 'react';\n"),
            ("config/c.ts", "import 'react';\n"),
        ],
    );
    assert_eq!(duvidas_no_motor(&t), [("web/a.ts".to_string(), ILEGIVEL.to_string())]);
}

/// (arquivo, motivo) do que o motor deixou em dúvida.
fn duvidas_no_motor(t: &Tmp) -> Vec<(String, String)> {
    let r = analisar(&t.0, &Config::default());
    r.diagnostico.nao_resolvidos.iter().map(|n| (n.citacao.arquivo.clone(), n.motivo.to_string())).collect()
}

#[test]
fn a_referencia_quebrada_so_poe_em_duvida_a_pasta_dela() {
    let pacote = ("package.json", r#"{"dependencies":{"react":"19"}}"#);
    let codigo = "import 'react';\n";
    // A raiz referencia dois pacotes e só o `x` está quebrado: a raiz e o `y` seguem inteiros.
    let r = resolver(&[
        pacote,
        ("tsconfig.json", r#"{"files":[],"references":[{"path":"./packages/x"},{"path":"./packages/y"}]}"#),
        ("packages/x/tsconfig.json", "{ quebrado"),
        ("packages/x/a.ts", codigo),
        ("packages/y/tsconfig.json", "{}"),
        ("packages/y/a.ts", codigo),
        ("raiz.ts", codigo),
    ]);
    assert_eq!(r.duvidas(), [("packages/x/a.ts", "react", ILEGIVEL)]);
    assert_eq!(r.externos(), ["react", "react"]);
    // Em cadeia e com o nome que tiver: a dúvida é da pasta do referenciado quebrado, seja ele o arquivo ou a base dele.
    for (tag, app, base) in [("arquivo", "{ quebrado", "{}"), ("base", r#"{"extends":"./base.json"}"#, "{ quebrado")] {
        let t = projeto(
            &format!("referencia-{tag}"),
            &[
                pacote,
                ("tsconfig.json", r#"{"files":[],"references":[{"path":"./meio.tsconfig.json"}]}"#),
                ("meio.tsconfig.json", r#"{"files":[],"references":[{"path":"./config/app.json"}]}"#),
                ("config/app.json", app),
                ("config/base.json", base),
                ("config/c.ts", codigo),
                ("src/a.ts", codigo),
            ],
        );
        assert_eq!(duvidas_no_motor(&t), [("config/c.ts".to_string(), ILEGIVEL.to_string())], "{tag}");
    }
}

#[test]
fn a_base_de_todo_tsconfig_e_lida() {
    // Não só a do `tsconfig.json`: a de um `tsconfig.build.json` ou `tsconfig.app.json` que ninguém referencia.
    let pacote = ("package.json", r#"{"dependencies":{"react":"19"}}"#);
    let estende = r#"{"extends":"./config/base.json"}"#;
    let base = ("config/base.json", r#"{"compilerOptions":{"strict":true}}"#);
    let do_build = [("tsconfig.json", r#"{"include":["src"]}"#), ("tsconfig.build.json", estende), pacote, base];
    sem_duvida_nem_acusacao(&coesa("base-do-build", "react", &do_build));
    sem_duvida_nem_acusacao(&coesa("base-do-app", "react", &[("tsconfig.app.json", estende), pacote, base]));
    // E é lida de verdade, em cadeia: o `paths` da última vale.
    let extras = [
        pacote,
        ("tsconfig.app.json", estende),
        ("config/base.json", r#"{"extends":"./fundo.json"}"#),
        ("config/fundo.json", r#"{"compilerOptions":{"paths":{"react":["../src/core/c.ts"]}}}"#),
    ];
    em_duvida(&ponte("base-do-app-em-cadeia", "react", &extras), "casa com paths de tsconfig.app.json");
}

// Um pacote do projeto cujo manifesto aponta para o build, que não há: não se sabe o arquivo, sabe-se o pacote.

/// `app` usa `lib`, que só exporta o `dist/` e não foi compilado.
const SEM_BUILD: &[(&str, &str)] = &[
    ("package.json", r#"{"workspaces":["packages/*"]}"#),
    ("packages/app/package.json", r#"{"name":"@m/app","dependencies":{"@m/lib":"workspace:*","react":"19"}}"#),
    ("packages/app/src/main.ts", "import { f } from '@m/lib';\nimport 'react';\nf(1, 2, 3, 4);\n"),
    ("packages/lib/package.json", r#"{"name":"@m/lib","exports":{".":"./dist/index.js"}}"#),
    ("packages/lib/src/index.ts", "export function f(a, b, c, d) {}\n"),
];

/// A linha do diagnóstico que conta os imports resolvidos só até o pacote.
fn ate_o_pacote(r: &Resultado) -> String {
    let texto = r.diagnostico.texto();
    texto.lines().find_map(|l| l.strip_prefix("Imports resolvidos só até o pacote (sem build): ")).unwrap_or("sem a linha").to_string()
}

#[test]
fn o_pacote_sem_build_e_o_destino_do_acoplamento_do_nome_e_da_posicao() {
    let t = projeto("sem-build", SEM_BUILD);
    let r = tudo(&t);
    assert_eq!((r.diagnostico.nao_resolvidos.len(), ate_o_pacote(&r)), (0, "1".to_string()));
    // Só o `lib`: o `react` continua de fora.
    assert_eq!(r.diagnostico.dependencias_resolvidas, 1);
    assert!(r.diagnostico.coesao_nao_avaliada.is_empty(), "{:?}", r.diagnostico.coesao_nao_avaliada);
    let d = dependencia(&r, "packages/app/src", "packages/lib");
    assert_eq!((d.localidade, usos(d)), (Localidade::OutroPacote, vec![("f", 1)]));
    assert_eq!(posicoes(d), [("lib.f", 4, "packages/app/src/main.ts", 3)]);
    // Sobe até a última pasta que não contém o pacote.
    assert_eq!(caminhos(&r), ["packages/app", "packages/app/src"]);
    let texto = texto_para_chat(&t.0, &Config { limite: 0, ..Config::default() }, [modulo(&r, "packages/app/src")]);
    assert!(texto.contains("- packages/lib (outro pacote): main.ts:1\n"), "{texto}");
}

#[test]
fn o_pacote_sem_build_une_os_filhos_na_pasta_que_os_contem() {
    // Sem a ligação de `app` com `lib`, `packages` teria os grupos {app, x, xa} e {lib, y, ya}; o {v, w, z} é solto de
    // verdade.
    let mut arquivos = SEM_BUILD.to_vec();
    arquivos.extend([
        ("packages/x-nota.ts", "import './app/src/main';\n"),
        ("packages/y-nota.ts", "import './lib/src/index';\n"),
        ("packages/z.ts", "import './w-frete';\n"),
        ("packages/w-frete.ts", ""),
        ("packages/xa.ts", "import './app/src/main';\n"),
        ("packages/ya.ts", "import './lib/src/index';\n"),
        ("packages/v-frete.ts", "import './w-frete';\n"),
    ]);
    let r = analisar(&projeto("sem-build-coesao", &arquivos).0, &Config::default());
    let grupos: Vec<Vec<String>> = modulo(&r, "packages").coesao.componentes.iter().map(|g| nomes(g)).collect();
    let ligado = vec!["packages/lib/", "packages/app/", "packages/x-nota.ts", "packages/xa.ts", "packages/y-nota.ts", "packages/ya.ts"];
    assert_eq!(grupos, [ligado, vec!["packages/w-frete.ts", "packages/v-frete.ts", "packages/z.ts"]]);
}

#[test]
fn auto_import_so_deixa_em_duvida_as_pastas_entre_a_raiz_do_pacote_e_o_arquivo() {
    let t = projeto(
        "auto-import",
        &[
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            ("packages/lib/package.json", r#"{"name":"@m/lib","exports":{".":"./dist/index.js"}}"#),
            ("packages/lib/src/index.ts", ""),
            ("packages/lib/test/unidade/a.ts", "import { f } from '@m/lib';\nf(1, 2, 3, 4);\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!(r.diagnostico.coesao_nao_avaliada, ["packages/lib", "packages/lib/test", "packages/lib/test/unidade"]);
    assert_eq!((r.diagnostico.nao_resolvidos.len(), ate_o_pacote(&r)), (0, "1".to_string()));
    // Não se sabe se o alvo está dentro dessas pastas: não há acoplamento nem nome, e a chamada é incerta.
    let d = &r.diagnostico;
    assert_eq!(r.violacoes, Vec::new());
    assert_eq!((d.conascencia_de_nome.total, d.conascencia_de_posicao.total, d.chamadas_incertas), (0, 0, 1));
    // Na própria raiz do pacote, só ela.
    write(&t.0, "packages/lib/test/unidade/a.ts", "");
    write(&t.0, "packages/lib/fumaca.ts", "import '@m/lib';\n");
    assert_eq!(analisar(&t.0, &Config::default()).diagnostico.coesao_nao_avaliada, ["packages/lib"]);
}

#[test]
fn o_manifesto_que_promete_o_que_falta_leva_ao_pacote() {
    // (o que o `package.json` de `lib` diz, o especificador): o arquivo falta, o pacote é certo.
    let casos = [
        (r#"{"name":"lib","main":"dist/index.js"}"#, "lib"),
        (r#"{"name":"lib","main":"../../dist/lib.js"}"#, "lib"),
        (r#"{"name":"lib","types":"./dist/index.d.ts"}"#, "lib"),
        (r#"{"name":"lib","exports":"./dist/index.js"}"#, "lib"),
        (r#"{"name":"lib","exports":{".":{"import":"./dist/index.js"}}}"#, "lib"),
        (r#"{"name":"lib","exports":{"./*":"./dist/*.js"}}"#, "lib/x"),
        (r#"{"name":"lib","exports":{"./estilo.css":"./dist/estilo.css"}}"#, "lib/estilo.css?inline"),
        (r#"{"name":"lib"}"#, "lib/dist/x"),
    ];
    for (pacote, especificador) in casos {
        let codigo = format!("import '{especificador}';\n");
        let t = projeto(
            "promete",
            &[("package.json", r#"{"workspaces":["p/*"]}"#), ("p/lib/package.json", pacote), ("p/app/a.ts", &codigo)],
        );
        let r = analisar(&t.0, &Config::default());
        assert_eq!((r.diagnostico.nao_resolvidos.len(), ate_o_pacote(&r)), (0, "1".to_string()), "{pacote} {especificador}");
    }
}

#[test]
fn pacote_que_nao_se_sabe_qual_e_continua_em_duvida() {
    let lib = r#"{"name":"lib","exports":{".":"./dist/index.js"}}"#;
    let caso = |tag: &str, arquivo: &str, codigo: &str, extras: &[(&str, &str)]| {
        let mut arquivos = vec![("package.json", r#"{"workspaces":["p/*"]}"#), ("p/lib/package.json", lib), (arquivo, codigo)];
        arquivos.retain(|&(c, _)| !extras.iter().any(|e| e.0 == c));
        arquivos.extend_from_slice(extras);
        let r = analisar(&projeto(tag, &arquivos).0, &Config::default());
        assert_eq!((r.diagnostico.dependencias_resolvidas, ate_o_pacote(&r)), (0, "0".to_string()), "{tag}");
        r.diagnostico.nao_resolvidos.iter().map(|n| n.motivo.to_string()).collect::<Vec<_>>()
    };
    let do_projeto = "o pacote do projeto não leva a um arquivo (aponta para o build?)";
    // O `exports` não oferece o que se pede: quem o entrega é um apelido ou um plugin, sabe-se lá de onde.
    assert_eq!(caso("nao-exportado", "p/app/a.ts", "import 'lib/virtual';\n", &[]), [do_projeto]);
    // Um `paths` que leva o nome para outro lugar, ali um arquivo que também falta.
    let paths = ("tsconfig.json", r#"{"compilerOptions":{"paths":{"lib":["./outro/x"]}}}"#);
    assert_eq!(caso("desviado", "p/app/a.ts", "import 'lib';\n", &[paths]), ["casa com paths de tsconfig.json"]);
    let de_longe = "const require = createRequire(join(raiz, 'x/package.json'));\nrequire('lib');\n";
    assert_eq!(caso("de-longe", "p/app/a.mjs", de_longe, &[]), ["o `require` foi criado para resolver de outro lugar"]);
    // Dentro de um pacote solto com o mesmo nome, o `lib` pode ser ele.
    let solto = ("solto/package.json", r#"{"name":"lib"}"#);
    assert_eq!(caso("homonimo", "solto/a.ts", "import 'lib';\n", &[solto]), [do_projeto]);
    let acima = [solto, ("solto/src/package.json", r#"{"type":"module"}"#)];
    assert_eq!(caso("homonimo-acima", "solto/src/a.ts", "import 'lib';\n", &acima), [do_projeto]);
    // A versão declarada nomeia outro pacote, ou outra pasta.
    for (tag, versao) in [("outro-nome", "workspace:outro@*"), ("outra-pasta", "file:./nao-ha"), ("catalogo", "catalog:")] {
        let app = format!(r#"{{"name":"app","dependencies":{{"lib":"{versao}"}}}}"#);
        assert_eq!(caso(tag, "p/app/a.ts", "import 'lib';\n", &[("p/app/package.json", &app)]), [do_projeto], "{versao}");
    }
}

// O que cita código sem ser um import: sem isso, o que está ligado parece solto.

/// Uma pasta `lib` com dois grupos soltos: a violação que só a dúvida sobre ela própria pode calar.
const SOLTOS: [(&str, &str); 6] = [
    ("lib/x-nota.ts", "import './y-nota';\n"), ("lib/y-nota.ts", ""), ("lib/v-nota.ts", "import './y-nota';\n"),
    ("lib/z-frete.ts", "import './w-frete';\n"), ("lib/w-frete.ts", ""), ("lib/u-frete.ts", "import './w-frete';\n"),
];

const PAGINA: &str = "<script type=\"module\">import '../a'</script>\n";

#[test]
fn arquivo_que_pode_citar_codigo_e_nao_e_lido_deixa_a_pasta_e_as_de_cima_sem_coesao() {
    // O HTML é lido (`testes_html`); estes não.
    for extensao in ["xhtml", "vue", "svelte", "astro", "mdx"] {
        let pagina = format!("src/web/pagina.{extensao}");
        let mut extras = SOLTOS.to_vec();
        extras.extend([
            ("package.json", r#"{"dependencies":{"react":"19"}}"#),
            (pagina.as_str(), PAGINA),
            ("src/web/fora.ts", "import '../../lib/w-frete';\n"),
        ]);
        let t = ponte(&format!("nao-lido-{extensao}"), "react", &extras);
        let mut analisador = Analisador::novo(&t.0);
        let r = analisador.analisar(&Config::default(), |_, _| {}).unwrap();
        // A `lib` não contém o arquivo e continua a ser acusada.
        assert_eq!(caminhos(&r), ["lib"], "{extensao}");
        assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "src", "src/web"], "{extensao}");
        let linha = format!("\n  arquivo que pode citar código e não é lido: .{extensao} (1)\n");
        assert!(r.diagnostico.texto().contains(&linha), "{}", r.diagnostico.texto());
        // O acoplamento continua avaliado.
        assert_eq!(dependencia(&tudo(&t), "src/web", "lib").citacoes.len(), 1, "{extensao}");
        // Apagado o arquivo, a dúvida vai com ele, também na análise incremental.
        std::fs::remove_file(t.0.join(&pagina)).unwrap();
        let r = analisador.analisar(&Config::default(), |_, _| {}).unwrap();
        assert_eq!(caminhos(&r), ["lib", "src"], "{extensao}");
        assert!(!r.diagnostico.texto().contains(&linha), "{}", r.diagnostico.texto());
    }
}

#[test]
fn o_arquivo_nao_lido_so_conta_com_codigo_javascript_na_analise() {
    // Só Go: um componente não cita o código dele por caminho, e a violação fica.
    let t = projeto(
        "nao-lido-go",
        &[
            ("go.mod", "module m\n"),
            ("p/a_nota/a.go", "package a\nimport _ \"m/p/b_nota\"\n"),
            ("p/b_nota/b.go", "package b\n"),
            ("p/c_frete/c.go", "package c\nimport _ \"m/p/d_frete\"\n"),
            ("p/d_frete/d.go", "package d\n"),
            ("p/e_nota/e.go", "package e\nimport _ \"m/p/b_nota\"\n"),
            ("p/f_frete/f.go", "package f\nimport _ \"m/p/d_frete\"\n"),
            ("p/pagina.vue", PAGINA),
        ],
    );
    assert_eq!(caminhos(&analisar(&t.0, &Config::default())), ["p"]);
    // Com um JavaScript no projeto, pode citar.
    write(&t.0, "web/x.js", "");
    assert_eq!(analisar(&t.0, &Config::default()).violacoes, Vec::new());

    // O que está fora da análise (instalado ou em pasta excluída) não conta.
    let extras = [
        ("package.json", r#"{"dependencies":{"react":"19"}}"#),
        ("src/node_modules/x/pagina.vue", PAGINA),
        ("src/gerado/pagina.vue", PAGINA),
    ];
    let t = ponte("nao-lido-fora", "react", &extras);
    git(&t.0, &["init", "-q"]);
    let excluida = Config { excluidas: vec!["src/gerado".into()], ..Config::default() };
    assert_eq!(caminhos(&analisar(&t.0, &excluida)), ["src"]);
}

#[test]
fn new_url_com_import_meta_url_cita_o_arquivo() {
    let r = resolver(&[
        (
            "src/main.js",
            "new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });\n\
             new SharedWorker(new URL(/* @vite-ignore */ 'solto.js', import.meta.url));\n\
             const logo = new globalThis.URL(`./img/logo.png?inline`, import.meta.url).href;\n\
             // Pasta, endereço, o que não existe, outra base e sem base: não citam arquivo.\n\
             new URL('..', import.meta.url); new URL('./img', import.meta.url); new URL('./', import.meta.url);\n\
             new URL('https://x.dev/worker.js', import.meta.url); new URL('/worker.js', import.meta.url);\n\
             new URL('./saida.json', import.meta.url); new URL('./worker.js', document.baseURI); new URL('./worker.js');\n\
             new URL(import.meta.url);\n",
        ),
        ("src/worker.js", ""),
        ("src/solto.js", ""),
        ("src/img/logo.png", ""),
        // Num TypeScript, o `.js` escrito é o fonte que o gera.
        ("src/t.ts", "new URL('./w.js', import.meta.url as string);\nnew URL('./m.mjs', import.meta.url);\n"),
        ("src/w.ts", ""),
        ("src/m.mts", ""),
        // Sem a extensão, quem escolhe o arquivo é o empacotador.
        ("src/u.js", "new URL('./w', import.meta.url);\n"),
        ("src/v.js", "new URL(nome, import.meta.url);\nnew URL(`./${x}.js`, import.meta.url);\n"),
    ]);
    assert_eq!(r.alvos("src/main.js"), ["src/worker.js", "src/solto.js", "src/img/logo.png"]);
    assert_eq!(r.alvos("src/t.ts"), ["src/w.ts", "src/m.mts"]);
    let duvidas: Vec<(&str, &str, bool)> = r.duvidas().into_iter().map(|(a, e, m)| (a, e, m.contains("não é literal"))).collect();
    assert_eq!(duvidas, [("src/u.js", "./w", false), ("src/v.js", "nome", true), ("src/v.js", "`./${x}.js`", true)]);
}

#[test]
fn o_worker_de_um_new_url_une_o_que_ele_importa_e_tem_nome() {
    let t = projeto(
        "worker",
        &[
            // Três itens de cada lado: sem o `new URL`, são dois grupos.
            ("app/main.js", "import './a-nota';\nimport './b-nota';\nnew Worker(new URL('./worker.js', import.meta.url));\n"),
            ("app/a-nota.js", ""),
            ("app/b-nota.js", ""),
            ("app/worker.js", "import './dep-frete';\nimport './util-frete';\n"),
            ("app/dep-frete.js", ""),
            ("app/util-frete.js", ""),
        ],
    );
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.diagnostico.dependencias_resolvidas, r.violacoes), (5, Vec::new()));
    let (nomes, _) = nomes_de("url", "new Worker(new URL('../base/tema.ts', import.meta.url));\n");
    assert_eq!(nomes, lista(&[("tema", 1)]));
}

#[test]
fn glob_e_require_context_trazem_arquivos_por_um_padrao_que_nao_se_le() {
    let r = resolver(&[
        (
            "a.ts",
            "import.meta.glob('./p/*.ts');\n\
             const m = import.meta.glob<{ x: number }>(['./p/*.ts'], { eager: true });\n\
             import.meta.globEager(padrao);\n\
             require.context('./p', true, /\\.ts$/);\n\
             import.meta.webpackContext('./p');\n\
             import.meta.env; meta.glob('./p'); obj.require.context('./p');\n",
        ),
        // O `require` que o arquivo declara não é o do empacotador.
        ("b.js", "function require() {}\nrequire.context('./p');\n"),
    ]);
    let duvidas = r.duvidas();
    assert_eq!(duvidas.len(), 5, "{duvidas:?}");
    assert!(duvidas.iter().all(|(a, _, m)| *a == "a.ts" && m.contains("padrão")), "{duvidas:?}");
    let t = ponte("glob", "react", &[("package.json", r#"{"dependencies":{"react":"19"}}"#), ("src/f.ts", "import.meta.glob('./*.ts');\n")]);
    assert_eq!(analisar(&t.0, &Config::default()).violacoes, Vec::new());
}

// O pacote de quem importa é o do `package.json` com `name` mais próximo acima dele, e não a pasta em que está.

/// De que módulos a pasta depende, em ordem alfabética.
fn externos<'a>(r: &'a Resultado, caminho: &str) -> Vec<&'a str> {
    let dela = r.violacoes.iter().filter(|m| m.caminho == caminho).flat_map(|m| m.acoplamento.dependencias());
    let mut modulos: Vec<&str> = dela.map(|d| d.modulo.as_str()).collect();
    modulos.sort_unstable();
    modulos
}

#[test]
fn de_dentro_da_raiz_do_pacote_a_ligacao_com_ele_nao_conta() {
    // `lib` sem build, com um pacote de teste aninhado em `server` que a usa, como no vite.
    let t = projeto(
        "aninhado",
        &[
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            ("packages/lib/package.json", r#"{"name":"lib","exports":{".":"./dist/index.js"}}"#),
            ("packages/lib/src/index.ts", "export function f(a, b, c, d) {}\n"),
            ("packages/lib/src/server/a.ts", "import '../../../base/b';\n"),
            ("packages/lib/src/server/teste/package.json", r#"{"name":"teste"}"#),
            ("packages/lib/src/server/teste/t.ts", "import { f } from 'lib';\nf(1, 2, 3, 4);\n"),
            ("packages/base/b.ts", ""),
            // De fora da `lib`, ela é um módulo externo como qualquer outro.
            ("packages/app/package.json", r#"{"name":"app","dependencies":{"lib":"workspace:*"}}"#),
            ("packages/app/main.ts", "import { f } from 'lib';\nf(1, 2, 3, 4);\n"),
        ],
    );
    let r = tudo(&t);
    // Estas pastas estão dentro da `lib`: o arquivo que se importa pode estar nelas.
    assert_eq!(externos(&r, "packages/lib/src/server"), ["packages/base"]);
    assert_eq!(externos(&r, "packages/lib/src"), ["packages/base"]);
    assert_eq!(externos(&r, "packages/lib/src/server/teste"), [""; 0]);
    let d = dependencia(&r, "packages/app", "packages/lib");
    assert_eq!((d.localidade, usos(d)), (Localidade::OutroPacote, vec![("f", 1)]));
    assert_eq!(posicoes(d), [("lib.f", 4, "packages/app/main.ts", 2)]);
    // Os nomes de `app` e de `a.ts`, e a chamada de `app`; a de dentro não se sabe se sai da pasta.
    let d = &r.diagnostico;
    assert_eq!((d.conascencia_de_nome.total, d.conascencia_de_posicao.total, d.chamadas_incertas), (2, 1, 1));
    // O arquivo de `lib` que se importa só pode estar onde há código dela.
    assert_eq!(d.coesao_nao_avaliada, ["packages/lib", "packages/lib/src", "packages/lib/src/server"]);
    assert_eq!((d.nao_resolvidos.len(), ate_o_pacote(&r)), (0, "2".to_string()));
}

#[test]
fn o_pacote_da_raiz_do_projeto_envolve_tudo_e_nada_o_conta_como_de_fora() {
    let t = projeto(
        "na-raiz",
        &[
            ("package.json", r#"{"name":"lib","exports":"./dist/index.js","workspaces":["examples/*"]}"#),
            ("src/index.ts", "export function f(a, b, c, d) {}\n"),
            ("src/x.ts", "import 'lib';\n"),
            ("examples/um/package.json", r#"{"name":"um","dependencies":{"lib":"workspace:*"}}"#),
            ("examples/um/main.ts", "import { f } from 'lib';\nimport './a-nota';\nf(1, 2, 3, 4);\n"),
            ("examples/um/a-nota.ts", ""),
            ("examples/um/c-frete.ts", "import './d-frete';\n"),
            ("examples/um/d-frete.ts", ""),
            ("examples/um/b-nota.ts", "import './a-nota';\n"),
            ("examples/um/e-frete.ts", "import './d-frete';\n"),
        ],
    );
    let r = tudo(&t);
    assert_eq!((externos(&r, "examples/um"), externos(&r, "examples"), externos(&r, "src")), (vec![], vec![], vec![]));
    let d = &r.diagnostico;
    assert_eq!((d.conascencia_de_posicao.total, d.chamadas_incertas, ate_o_pacote(&r)), (0, 1, "2".to_string()));
    assert_eq!(d.coesao_nao_avaliada, ["", "src"]);
    assert!(modulo(&r, "examples/um").coesao.viola);
}

#[test]
fn package_json_sem_name_nao_e_fronteira_de_pacote() {
    let t = projeto(
        "sem-name",
        &[
            ("package.json", r#"{"workspaces":["packages/*"]}"#),
            ("packages/lib/package.json", r#"{"name":"lib","exports":"./dist/index.js"}"#),
            ("packages/lib/src/package.json", r#"{"type":"module"}"#),
            ("packages/lib/src/a-nota.js", "import './c-nota.js';\n"),
            ("packages/lib/src/c-nota.js", "import 'lib';\n"),
            ("packages/lib/src/index.js", "import './d-frete.js';\n"),
            ("packages/lib/src/d-frete.js", ""),
            ("packages/lib/src/e-frete/package.json", r#"{"private":true}"#),
            ("packages/lib/src/e-frete/x.js", "import '../d-frete.js';\n"),
            ("packages/lib/src/g-nota.js", "import './a-nota.js';\n"),
        ],
    );
    let r = tudo(&t);
    // `c.js` é da `lib`: o arquivo que ele importa pode ser qualquer um dela, o `index.js` inclusive.
    assert!(!modulo(&r, "packages/lib/src/e-frete").coesao.viola);
    assert!(r.violacoes.iter().all(|m| !m.coesao.viola), "{:?}", r.violacoes);
    assert_eq!(r.diagnostico.coesao_nao_avaliada, ["packages/lib", "packages/lib/src"]);
    assert_eq!(dependencia(&r, "packages/lib/src/e-frete", "packages/lib/src").localidade, Localidade::MesmoPacote);

    // A pasta de um `link:` pode não ter `name`: de dentro dela a dúvida continua a valer.
    let t = projeto(
        "sem-name-no-link",
        &[
            ("package.json", r#"{"name":"raiz","dependencies":{"dep":"link:./dep"}}"#),
            ("dep/package.json", r#"{"main":"dist/x.js"}"#),
            ("dep/a-nota.js", "import './b-nota';\n"),
            ("dep/b-nota.js", ""),
            ("dep/c.js", "import 'dep';\n"),
            ("dep/d-frete.js", "import './e-frete';\n"),
            ("dep/e-frete.js", ""),
            ("dep/f-nota.js", "import './b-nota';\n"),
            ("dep/g-frete.js", "import './e-frete';\n"),
        ],
    );
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, ate_o_pacote_de(&t)), (Vec::new(), "1".to_string()));
}

fn ate_o_pacote_de(t: &Tmp) -> String {
    ate_o_pacote(&analisar(&t.0, &Config::default()))
}

// O caminho de arquivo montado por `path.resolve` ou `path.join` a partir da pasta do próprio arquivo.

#[test]
fn path_resolve_e_join_a_partir_da_pasta_do_arquivo_citam_o_que_ha() {
    let r = resolver(&[
        (
            "app/vite.config.js",
            "import path, { resolve as r } from 'path';\n\
             import * as p from 'node:path';\n\
             import url from 'node:url';\n\
             const { join } = require('node:path');\n\
             path.resolve(__dirname, 'src/main.js');\n\
             path.join(import.meta.dirname, 'src', `dois.js`);\n\
             r(fileURLToPath(new URL('.', import.meta.url)), './src/tres.js');\n\
             join(url.fileURLToPath(new URL('./', import.meta.url)), '/src/quatro.js');\n\
             p.join(__dirname, 'pasta', '../src/pasta');\n\
             path.resolve(__dirname, 'src', '../src/cinco.js');\n\
             // Não são dependência: não literal (só dúvida), outra base, caminho absoluto, o que não existe, pasta sem código, sem caminho, ou não é o `path`.\n\
             path.resolve(__dirname, nome); path.resolve(__dirname, `${x}.js`); path.resolve(raiz, 'src/main.js'); path.resolve('src/main.js');\n\
             path.resolve(__dirname, '/src/main.js'); path.join(__dirname, 'nao-ha.js'); path.join(__dirname, '../fora/x');\n\
             path.join(__dirname, 'estilos'); path.resolve(__dirname); outro.join(__dirname, 'src/main.js'); resolve(__dirname, 'src/main.js');\n\
             function f(__dirname) { return path.join(__dirname, 'src/main.js'); }\n\
             function g(path) { return path.join(__dirname, 'src/main.js'); }\n\
             // A pasta que contém quem a escreve é a base de outros caminhos.\n\
             path.join(__dirname, '.'); path.resolve(__dirname, '..'); path.join(__dirname, 'src', '..');\n",
        ),
        ("raiz.js", ""),
        (
            "app/src/sub/base.js",
            "const path = require('path');\npath.join(__dirname, '..');\npath.join(__dirname, '../../src/main.js');\n",
        ),
        ("app/src/main.js", ""),
        ("app/src/dois.js", ""),
        ("app/src/tres.js", ""),
        ("app/src/quatro.js", ""),
        ("app/src/cinco.js", ""),
        ("app/src/pasta/x.js", ""),
        ("app/estilos/a.css", ""),
        // O `__dirname` declarado é a pasta do arquivo quando o valor diz que é.
        (
            "app/esm.mjs",
            "import { dirname, join } from 'node:path';\nimport { fileURLToPath } from 'node:url';\n\
             const __filename = fileURLToPath(import.meta.url);\nconst __dirname = dirname(__filename);\njoin(__dirname, 'src/main.js');\n",
        ),
        ("app/outro.js", "const path = require('path');\nconst __dirname = process.cwd();\npath.join(__dirname, 'src/main.js');\n"),
        // O `require` que o arquivo declara não traz o `path`.
        ("app/proprio.js", "function require() {}\nconst path = require('path');\npath.join(__dirname, 'src/main.js');\n"),
    ]);
    let esperados = ["app/src/main.js", "app/src/dois.js", "app/src/tres.js", "app/src/quatro.js", "app/src/pasta/", "app/src/cinco.js"];
    assert_eq!(r.alvos("app/vite.config.js"), esperados);
    // Um arquivo acima conta como qualquer outro; a pasta acima, não.
    assert_eq!(r.alvos("app/src/sub/base.js"), ["app/src/main.js"]);
    assert_eq!(r.alvos("app/esm.mjs"), ["app/src/main.js"]);
    assert_eq!((r.alvos("app/outro.js"), r.alvos("app/proprio.js")), (vec![], vec![]));
    // O que não é literal não é import não resolvido: os dois primeiros só deixam a coesão de `app` em dúvida.
    assert_eq!(r.duvidas(), []);
    assert_eq!(r.de_dentro("app/vite.config.js"), ["app", "app", "app", "", "app"]);
}

#[test]
fn o_caminho_montado_liga_o_que_parecia_solto() {
    // Como o `playground/lib` do vite: cada config aponta a sua entrada de um jeito.
    let t = projeto(
        "caminho-montado",
        &[
            (
                "lib/vite.a.config.js",
                "import path from 'node:path';\nimport './comum';\nexport default { entry: path.resolve(import.meta.dirname, 'src/main.js') };\n",
            ),
            ("lib/comum.js", ""),
            ("lib/vite.b.config.js", "new URL('src/estilo.js', import.meta.url);\n"),
            ("lib/src/main.js", "import './estilo.js';\n"),
            ("lib/src/estilo.js", ""),
            // A pasta citada são os arquivos diretos dela.
            ("app/x.js", "const path = require('path');\npath.join(__dirname, '../lib/src');\n"),
        ],
    );
    let r = tudo(&t);
    assert!(r.violacoes.iter().all(|m| !m.coesao.viola), "{:?}", r.violacoes);
    // O caminho escrito em texto liga, mas não é dependência.
    assert!(externos(&r, "app").is_empty(), "{:?}", r.violacoes);
}

#[test]
fn file_e_link_para_fora_vencem_o_pacote_daqui_de_mesmo_nome() {
    for versao in ["file:../../../fora/lib", "link:../../../fora/lib", "file:C:/fora/lib", "link:~/lib", "../../../fora/lib"] {
        let app = format!(r#"{{"name":"app","dependencies":{{"lib":"{versao}"}}}}"#);
        let r = resolver(&[
            ("package.json", r#"{"workspaces":["p/*"]}"#),
            ("p/lib/package.json", r#"{"name":"lib","main":"index.js"}"#),
            ("p/lib/index.js", ""),
            ("p/app/package.json", &app),
            ("p/app/a.js", "require('lib');\nimport 'lib/index.js';\n"),
            // Uma pasta que só configura o tipo dos arquivos não muda o que o pacote declara.
            ("p/app/src/package.json", r#"{"type":"module"}"#),
            ("p/app/src/b.js", "import 'lib';\n"),
        ]);
        assert_eq!(r.externos(), ["lib", "lib/index.js", "lib"], "{versao}");
    }
}

#[test]
fn link_e_file_para_fora_do_projeto_nao_viram_pacote() {
    for versao in ["link:../../../fora/lib", "file:../../../fora/lib", "portal:../../../fora/lib", "../../../fora/lib", "file:C:/fora/lib", "link:/fora/lib", "link:~/lib"] {
        let app = format!(r#"{{"name":"app","dependencies":{{"lib":"{versao}","outra":"{versao}"}}}}"#);
        let t = projeto(
            "para-fora",
            &[
                // A raiz liga `outra` a uma pasta daqui; o `app` declara outra coisa, e é a dele que vale.
                ("package.json", r#"{"workspaces":["p/*"],"dependencies":{"outra":"link:./vendor/outra"}}"#),
                ("vendor/outra/package.json", r#"{"name":"outra","main":"dist/index.js"}"#),
                ("p/app/package.json", &app),
                ("p/app/a.ts", "import 'lib';\nimport 'outra';\n"),
                // Um pacote daqui com o mesmo nome, sem build, não é o que se declarou.
                ("p/lib/package.json", r#"{"name":"lib","exports":"./dist/index.js"}"#),
            ],
        );
        let r = analisar(&t.0, &Config::default());
        assert_eq!((r.diagnostico.dependencias_resolvidas, ate_o_pacote(&r)), (0, "0".to_string()), "{versao}");
    }
}

#[test]
fn a_pasta_citada_de_dentro_dela_fica_sem_coesao_avaliada() {
    // `pacote` tem dois grupos, `{a, b, c}` e `{d, e, meio}`, e um arquivo de `meio/sub` monta o caminho até ela: algo dela é
    // usado, não se sabe o quê. `m`, acima, e `meio`, no caminho, também têm dois grupos e continuam avaliadas.
    let t = projeto(
        "de-dentro",
        &[
            // O terceiro item de cada grupo.
            ("m/quatro-nota.js", "require('./um-nota');\n"),
            ("m/cinco-frete.js", "require('./tres-frete');\n"),
            ("m/pacote/c-nota.js", "require('./b-nota');\n"),
            ("m/pacote/e-frete.js", "require('./d-frete');\n"),
            ("m/pacote/meio/quatro-nota.js", "require('./um-nota');\n"),
            ("m/pacote/meio/cinco-frete.js", "require('./tres-frete');\n"),
            ("m/um-nota.js", "require('./pacote/a-nota');\n"),
            ("m/dois-frete.js", "require('./tres-frete');\n"),
            ("m/tres-frete.js", ""),
            ("m/pacote/a-nota.js", "require('./b-nota');\n"),
            ("m/pacote/b-nota.js", ""),
            ("m/pacote/d-frete.js", ""),
            ("m/pacote/meio/um-nota.js", "require('./sub/y');\n"),
            ("m/pacote/meio/dois-frete.js", "require('./tres-frete');\n"),
            ("m/pacote/meio/tres-frete.js", ""),
            ("m/pacote/meio/sub/x.js", "const path = require('path');\nrequire('./y');\nrequire('../../d-frete');\npath.join(__dirname, '../..');\n"),
            ("m/pacote/meio/sub/y.js", ""),
        ],
    );
    let r = analisar(&t.0, &Config::default());
    assert_eq!(caminhos(&r), ["m", "m/pacote/meio"]);
    // Sem dependência, nome nem import não resolvido por causa da citação: são os treze `require`.
    let d = &r.diagnostico;
    assert_eq!((d.dependencias_resolvidas, d.nao_resolvidos.len()), (13, 0));
    assert_eq!(d.coesao_nao_avaliada, ["m/pacote"]);
    let r = tudo(&t);
    assert_eq!(dependencia(&r, "m/pacote/meio/sub", "m/pacote").citacoes.len(), 1);
    let texto = r.diagnostico.texto();
    let motivo = "\n  m/pacote  (um arquivo de dentro dela a cita por um caminho, e não se sabe o que usa: m/pacote/meio/sub/x.js:4)\n";
    assert!(texto.contains(motivo), "{texto}");
}

#[test]
fn a_propria_pasta_e_a_raiz_citadas_de_dentro_tambem_ficam_em_duvida() {
    // Pasta sem código direto também vale: o que se usa dela pode estar em qualquer filho.
    let t = projeto(
        "de-dentro-raiz",
        &[
            ("so/pastas/um/x.js", "const path = require('path');\npath.join(__dirname, '..');\n"),
            ("app/x.js", "const path = require('path');\npath.join(__dirname, '.');\npath.resolve(__dirname, '..');\n"),
        ],
    );
    let r = analisar(&t.0, &Config::default());
    assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "app", "so/pastas"]);
    assert_eq!((r.diagnostico.dependencias_resolvidas, r.violacoes), (0, Vec::new()));
}

#[test]
fn a_versao_do_registro_e_a_da_declaracao_que_vale_para_o_arquivo() {
    // Um `package.json` que só configura o tipo dos arquivos, no meio do caminho, não muda o que o app declara.
    let r = resolver(&[
        ("package.json", r#"{"workspaces":["p/*"]}"#),
        ("p/lib/package.json", r#"{"name":"lib","main":"index.js"}"#),
        ("p/lib/index.js", ""),
        // Fora dos workspaces, a faixa de versões é a do registro.
        ("app/package.json", r#"{"name":"app","dependencies":{"lib":"^1.0.0"}}"#),
        ("app/a.js", "import 'lib';\n"),
        ("app/src/package.json", r#"{"type":"module"}"#),
        ("app/src/b.js", "import 'lib';\n"),
        // Num pacote do workspace, a mesma faixa é a do pacote daqui, com o `package.json` no meio também.
        ("p/app/package.json", r#"{"name":"outro","dependencies":{"lib":"^1.0.0"}}"#),
        ("p/app/src/package.json", r#"{"type":"module"}"#),
        ("p/app/src/c.js", "import 'lib';\n"),
    ]);
    assert_eq!(r.externos(), ["lib", "lib"]);
    assert_eq!(r.alvos("p/app/src/c.js"), ["p/lib/index.js"]);
}

#[test]
fn o_auto_import_nao_vira_do_registro_por_causa_de_quem_esta_acima() {
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"lib":"^1.0.0"}}"#),
        ("vendor/lib/package.json", r#"{"name":"lib","exports":"./index.js"}"#),
        ("vendor/lib/index.js", ""),
        ("vendor/lib/teste.js", "import 'lib';\n"),
    ]);
    assert_eq!(r.alvos("vendor/lib/teste.js"), ["vendor/lib/index.js"]);
}

// Os caminhos montados por constante, os sabidos só em parte e os que apontam para uma pasta em volta.

impl Resolvido {
    /// As pastas que `arquivo` cita de dentro delas, na ordem dos imports.
    fn de_dentro(&self, arquivo: &str) -> Vec<&str> {
        self.0[arquivo]
            .iter()
            .filter_map(|(_, r)| match r {
                Resolucao::CitadaDeDentro(pasta) => Some(pasta.as_str()),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn o_caminho_montado_por_constante_chega_ao_que_cita() {
    let config = "import path, { dirname } from 'node:path';\n\
        import { fileURLToPath } from 'node:url';\n\
        const __filename = fileURLToPath(import.meta.url);\n\
        const __dirname = dirname(__filename);\n\
        const a = __dirname;\n\
        const b = import.meta.dirname;\n\
        const c = fileURLToPath(new URL('.', import.meta.url));\n\
        const d = path.dirname(fileURLToPath(import.meta.url));\n\
        const e = fileURLToPath(new URL('./x', import.meta.url));\n\
        const f: string = `${d}/x`;\n\
        const g = f as string;\n\
        const raiz = path.resolve(a, 'x');\n\
        const nome = fileURLToPath(import.meta.url);\n\
        const h = dirname(nome);\n\
        path.join(a, 'x/1.js'); path.join(b, 'x/2.js'); path.resolve(c, 'x/3.js'); path.join(d, 'x/4.js');\n\
        path.join(e, '5.js'); path.join(f, '6.js'); path.join(g, '7.js'); path.resolve(raiz, '8.js'); path.join(h, 'x/9.js');\n\
        // As mesmas formas escritas no argumento.\n\
        path.join(dirname(fileURLToPath(import.meta.url)), 'x/10.js');\n\
        path.join(fileURLToPath(new URL('./x', import.meta.url)), '11.js');\n\
        path.join(`${__dirname}/x`, '12.js');\n\
        path.resolve(`${raiz}/13.js`);\n\
        // Quem cita é o caminho de fora: o de dentro é a base dele.\n\
        path.join(path.resolve(__dirname, '..'), 'app/x/14.js');\n\
        // No `resolve`, um caminho sabido recomeça dele.\n\
        path.resolve(__dirname, raiz, '15.js');\n\
        const arquivo = '18.js'; const outro = arquivo; path.join(__dirname, 'x', outro);\n\
        function usa() { path.join(depois, '16.js'); }\n\
        const depois = path.join(__dirname, 'x');\n\
        { const a = raiz; path.join(a, '17.js'); }\n";
    let numerados: Vec<String> = (1..=18).map(|n| format!("app/x/{n}.js")).collect();
    let mut arquivos: Vec<(&str, &str)> = vec![("app/vite.config.ts", config)];
    arquivos.extend(numerados.iter().map(|c| (c.as_str(), "")));
    let r = resolver(&arquivos);
    let mut esperados = vec!["app/x/"];
    esperados.extend(numerados[..15].iter().map(String::as_str));
    esperados.extend([numerados[17].as_str(), numerados[15].as_str(), "app/x/", numerados[16].as_str()]);
    assert_eq!(r.alvos("app/vite.config.ts"), esperados);
    assert_eq!((r.de_dentro("app/vite.config.ts"), r.duvidas()), (vec![], vec![]));
}

#[test]
fn a_constante_que_nao_e_um_caminho_sabido_nao_inventa_o_alvo() {
    let config = "import path from 'node:path';\n\
        import { join as juntar } from './meu';\n\
        const raiz = path.join(__dirname, 'x');\n\
        // O nome de dentro encobre o de fora, e um parâmetro não se sabe o que recebe.\n\
        function f(raiz) { path.join(raiz, 'a.js'); }\n\
        const g = ({ raiz }) => path.join(raiz, 'a.js');\n\
        for (const raiz of lista) path.join(raiz, 'a.js');\n\
        try {} catch (raiz) { path.join(raiz, 'a.js'); }\n\
        { const raiz = outra(); path.join(raiz, 'a.js'); }\n\
        let solta = __dirname; solta = '/tmp'; path.join(solta, 'a.js');\n\
        var velha = __dirname; path.join(velha, 'a.js');\n\
        const { desfeita } = { desfeita: __dirname }; path.join(desfeita, 'a.js');\n\
        // Uma função daqui ou de outro módulo não é a do `path`.\n\
        function join(a, b) {} join(raiz, 'a.js'); join(__dirname, 'a.js'); juntar(raiz, 'a.js');\n\
        const dirname = (p) => p; const q = dirname(fileURLToPath(import.meta.url)); path.join(q, 'a.js');\n\
        // Uma volta não acaba em lugar nenhum, e um nome que só começa igual é outro lugar.\n\
        const volta = path.join(gira, 'a.js'); const gira = path.join(volta, 'a.js');\n\
        const irmao = `${__dirname}-tmp`; path.join(irmao, 'a.js');\n\
        const antes = `tmp/${__dirname}`; path.join(antes, 'a.js');\n";
    let proprio = "const path = require('path');\n\
        function fileURLToPath(u) { return u; }\n\
        const r = fileURLToPath(new URL('./x', import.meta.url)); path.join(r, 'a.js');\n\
        path.join(fileURLToPath(new URL('./x', import.meta.url)), 'a.js');\n";
    let r = resolver(&[
        ("app/vite.config.js", config),
        ("app/proprio.js", proprio),
        ("app/meu.js", ""),
        ("app/a.js", ""),
        ("app/x/a.js", ""),
    ]);
    assert_eq!(r.alvos("app/vite.config.js"), ["app/meu.js", "app/x/"]);
    assert_eq!(r.alvos("app/proprio.js"), Vec::<&str>::new());
}

#[test]
fn as_constantes_que_se_multiplicam_nao_travam_a_leitura() {
    // Cada uma olha a anterior duas vezes: sem um limite para o total, seriam 2³⁹ voltas.
    let mut texto = "const path = require('path');\nconst a0 = __dirname;\n".to_string();
    for i in 1..40 {
        texto += &format!("const a{i} = path.resolve(__dirname, a{0}, a{0});\n", i - 1);
    }
    assert_eq!(Ts.extrair("a.js", &texto).imports.len(), 40);
}

#[test]
fn o_caminho_sabido_em_parte_cita_a_menor_pasta_com_quem_cita_e_o_comeco() {
    let fonte = "const path = require('path');\n\
        path.join(__dirname, nome);\n\
        path.join(__dirname, '..', 'dados', nome);\n\
        path.resolve(__dirname, '../../outra', `${nome}.js`);\n\
        path.join(__dirname, ...partes);\n\
        path.join(__dirname, `../${nome}`);\n\
        const d = `${__dirname}/../dados/${nome}`; path.join(d, 'f.js');\n\
        // Sem começo sabido, ou começando onde não há nada daqui, não se cita nada.\n\
        path.join(__dirname, 'dist', nome); path.join(__dirname, `dist/${nome}`); path.join(dir, nome);\n\
        path.join(__dirname, 'node_modules', nome); path.join(__dirname, '../../../fora', nome);\n\
        path.resolve(__dirname, nome, '/x');\n\
        // O texto que uma constante guarda se sabe; o de uma variável, não.\n\
        const feito = 'gerado'; path.join(__dirname, feito); path.join(__dirname, '..', feito, nome);\n\
        const fora = '/x'; path.resolve(__dirname, fora);\n\
        let trocavel = 'gerado'; path.join(__dirname, trocavel);\n";
    let r = resolver(&[
        ("app/sub/x.js", fonte),
        ("app/sub/node_modules/y/index.js", ""),
        ("app/dados/f.js", ""),
        ("outra/g.js", ""),
    ]);
    assert_eq!(r.de_dentro("app/sub/x.js"), ["app/sub", "app", "", "app/sub", "app", "app", "app/sub"]);
    assert_eq!((r.alvos("app/sub/x.js"), r.duvidas()), (vec![], vec![]));
}

#[test]
fn o_caminho_sabido_em_parte_so_deixa_a_menor_pasta_sem_coesao() {
    // `pacote` tem dois grupos, `{a, b, c}` e `{d, e, meio}`, e um arquivo de `meio/sub` monta um caminho em `dados`: algo de
    // lá é usado. `m`, acima, e `meio`, no caminho, também têm dois grupos e continuam avaliadas.
    let t = projeto(
        "em-parte",
        &[
            // O terceiro item de cada grupo.
            ("m/quatro-nota.js", "require('./um-nota');\n"),
            ("m/cinco-frete.js", "require('./tres-frete');\n"),
            ("m/pacote/c-nota.js", "require('./b-nota');\n"),
            ("m/pacote/e-frete.js", "require('./d-frete');\n"),
            ("m/pacote/meio/quatro-nota.js", "require('./um-nota');\n"),
            ("m/pacote/meio/cinco-frete.js", "require('./tres-frete');\n"),
            ("m/um-nota.js", "require('./pacote/a-nota');\n"),
            ("m/dois-frete.js", "require('./tres-frete');\n"),
            ("m/tres-frete.js", ""),
            ("m/pacote/a-nota.js", "require('./b-nota');\n"),
            ("m/pacote/b-nota.js", ""),
            ("m/pacote/d-frete.js", ""),
            ("m/pacote/meio/um-nota.js", "require('./sub/y');\n"),
            ("m/pacote/meio/dois-frete.js", "require('./tres-frete');\n"),
            ("m/pacote/meio/tres-frete.js", ""),
            (
                "m/pacote/meio/sub/x.js",
                "const path = require('path');\nrequire('./y');\nrequire('../../d-frete');\nconst aqui = __dirname;\npath.join(aqui, '../..', 'dados', nome);\n",
            ),
            ("m/pacote/meio/sub/y.js", ""),
            ("m/pacote/dados/f.js", ""),
        ],
    );
    let r = analisar(&t.0, &Config::default());
    assert_eq!(caminhos(&r), ["m", "m/pacote/meio"]);
    // Sem dependência, nome nem import não resolvido por causa do caminho: são os treze `require`.
    let d = &r.diagnostico;
    assert_eq!((d.dependencias_resolvidas, d.nao_resolvidos.len()), (13, 0));
    assert_eq!(d.coesao_nao_avaliada, ["m/pacote"]);
    assert_eq!(d.citadas_de_dentro["m/pacote"].linha, 5);
}

#[test]
fn o_caminho_literal_para_uma_pasta_em_volta_cita_de_dentro() {
    let fonte = "import path from 'node:path';\n\
        import { fileURLToPath } from 'node:url';\n\
        new URL('..', import.meta.url);\n\
        rodar({ cwd: fileURLToPath(new URL('../..', import.meta.url)) });\n\
        new URL('../', import.meta.url).pathname;\n\
        new URL('../sub', import.meta.url);\n\
        rodar({ cwd: `${__dirname}/..` });\n\
        // A própria pasta escrita assim é o `__dirname` de um módulo: a base, que não cita nada.\n\
        const __dirname = fileURLToPath(new URL('.', import.meta.url));\n\
        rodar({ root: fileURLToPath(new URL('./', import.meta.url)) }, `${__dirname}`, `${__dirname}/`);\n\
        // Como base de um caminho que se sabe, quem cita é o caminho.\n\
        path.join(fileURLToPath(new URL('..', import.meta.url)), 'a.js');\n";
    let r = resolver(&[("app/sub/x.mjs", fonte), ("app/a.js", "")]);
    assert_eq!(r.de_dentro("app/sub/x.mjs"), ["app", "", "app", "app/sub", "app"]);
    assert_eq!((r.alvos("app/sub/x.mjs"), r.duvidas()), (vec!["app/a.js"], vec![]));
    // `app` tem dois grupos, `{a, b, c}` e `{d, e, sub}`: a citação de dentro a deixa sem coesão avaliada.
    let t = projeto(
        "url-acima",
        &[
            ("app/a-nota.js", "require('./b-nota');\n"),
            ("app/b-nota.js", ""),
            ("app/d-frete.js", ""),
            ("app/sub/x.mjs", "import '../d-frete.js';\nnew URL('..', import.meta.url);\n"),
            ("app/c-nota.js", "require('./a-nota');\n"),
            ("app/e-frete.js", "require('./d-frete');\n"),
        ],
    );
    let r = analisar(&t.0, &Config::default());
    assert_eq!((r.violacoes, r.diagnostico.coesao_nao_avaliada), (Vec::new(), vec!["app".to_string()]));
}

#[test]
fn os_caminhos_por_constante_valem_como_do_zero_a_cada_mudanca() {
    let x = |corpo: &str| format!("const path = require('path');\n{corpo}\n");
    let t = projeto(
        "constantes-incremental",
        &[
            ("app/a-nota.js", "require('./b-nota');\n"),
            ("app/b-nota.js", ""),
            ("app/c-nota.js", "require('./a-nota');\n"),
            ("app/d-frete.js", ""),
            ("app/e-frete.js", "require('./d-frete');\n"),
            ("app/f-frete.js", "require('./d-frete');\n"),
            ("app/g-frete.js", "require('./d-frete');\n"),
            ("app/sub/x.js", &x("")),
        ],
    );
    let config = Config { limite: 0, ..Config::default() };
    let mut analisador = Analisador::novo(&t.0);
    // As dependências, as pastas sem coesão avaliada e se `app` se divide em dois grupos (o das notas, com `sub`, e o dos fretes), o que
    // um caminho de `sub/x.js` para o segundo desfaz sem ser dependência.
    let mut confere = || {
        let incremental = limpo(analisador.analisar(&config, |_, _| {}).unwrap());
        assert_eq!(incremental, limpo(analisar(&t.0, &config)));
        let dividida = incremental.violacoes.iter().any(|m| m.caminho == "app" && m.coesao.viola);
        (incremental.diagnostico.dependencias_resolvidas, incremental.diagnostico.coesao_nao_avaliada, dividida)
    };
    let x = |corpo: &str| x(&format!("require('../a-nota');\n{corpo}"));
    write(&t.0, "app/sub/x.js", x(""));
    assert_eq!(confere(), (6, vec![], true));
    let em_duvida = || vec!["app".to_string()];
    for (corpo, esperado) in [
        ("const raiz = __dirname;\npath.join(raiz, '../d-frete.js');", (6, vec![], false)),
        ("const raiz = __dirname;\npath.join(raiz, '..', nome);", (6, em_duvida(), false)),
        ("const raiz = __dirname;\npath.join(raiz, '../d-frete.js');", (6, vec![], false)),
        // A declaração que sobe cita a pasta de cima por si.
        ("const raiz = `${__dirname}/..`;\npath.join(raiz, 'd-frete.js');", (6, em_duvida(), false)),
        ("const raiz = __dirname;\npath.join(raiz, '../h-frete.js');", (6, vec![], true)),
    ] {
        write(&t.0, "app/sub/x.js", x(corpo));
        assert_eq!(confere(), esperado, "{corpo}");
    }
    // O alvo que aparece e some muda a resolução de quem o cita, sem que ele mude.
    write(&t.0, "app/h-frete.js", "require('./d-frete');\n");
    assert_eq!(confere(), (7, vec![], false));
    std::fs::remove_file(t.0.join("app/h-frete.js")).unwrap();
    assert_eq!(confere(), (6, vec![], true));
}

/// As miniaturas do outline (`server/routes` apontava o build de `app` por `path.join`) e do documenso (um `chdir` e
/// leituras de PDF em testes de `packages/lib/server-only`).
#[test]
fn o_caminho_escrito_em_texto_liga_mas_nao_e_dependencia() {
    let t = projeto(
        "so-liga",
        &[
            ("server/routes/app.ts", "import path from 'node:path';\nexport const dist = path.join(__dirname, '../../app/');\n"),
            ("app/index.ts", ""),
            (
                "lib/server-only/a.test.ts",
                "import fs from 'node:fs';\nimport path from 'node:path';\n\
                 process.chdir(path.join(__dirname, '../../apps/web'));\n\
                 fs.readFileSync(path.resolve(__dirname, '../../assets/gerador.ts'));\n\
                 fs.readFileSync(new URL('../../dados/modelo.ts', import.meta.url));\n\
                 fs.readFileSync(fileURLToPath(new URL('../../dados/outro.ts', import.meta.url)));\n\
                 fs.readFileSync(require.resolve('../../fontes/fonte.js'));\n\
                 new URL('../../assets/modelo.pdf', import.meta.url);\n\
                 require.resolve('../../assets/modelo.pdf');\n\
                 require.resolve('./nao-existe');\n",
            ),
            // O que se carrega como código conta: o worker, o `require.resolve` de um módulo e o `import` de um estilo.
            (
                "lib/server-only/b.ts",
                "new Worker(new URL('../../worker/w.ts', import.meta.url));\nrequire.resolve('../../config/y');\nimport '../../estilos/e.css';\n",
            ),
            ("apps/web/index.ts", ""),
            ("assets/gerador.ts", ""),
            ("assets/modelo.pdf", ""),
            ("dados/modelo.ts", ""),
            ("dados/outro.ts", ""),
            ("fontes/fonte.js", ""),
            ("worker/w.ts", ""),
            ("config/y.js", ""),
            ("estilos/e.css", ""),
            // Dois grupos que só um caminho montado une.
            ("z/a-nota.ts", "import './b-nota';\nimport './c-nota';\nimport path from 'node:path';\npath.join(__dirname, 'd-frete.ts');\n"),
            ("z/b-nota.ts", ""),
            ("z/c-nota.ts", ""),
            ("z/d-frete.ts", "import './e-frete';\nimport './f-frete';\n"),
            ("z/e-frete.ts", ""),
            ("z/f-frete.ts", ""),
        ],
    );
    let r = tudo(&t);
    assert!(r.diagnostico.nao_resolvidos.is_empty(), "{:?}", r.diagnostico.nao_resolvidos);
    assert!(externos(&r, "server").is_empty(), "{:?}", externos(&r, "server"));
    assert_eq!(externos(&r, "lib"), ["config", "estilos", "worker"]);
    assert!(r.violacoes.iter().all(|m| !m.coesao.viola), "{:?}", r.violacoes);
    // Sem o caminho montado, `z` são dois grupos.
    write(&t.0, "z/a-nota.ts", "import './b-nota';\nimport './c-nota';\n");
    assert!(modulo(&tudo(&t), "z").coesao.viola);
    write(&t.0, "z/a-nota.ts", "import './b-nota';\nimport './c-nota';\nimport path from 'node:path';\npath.join(__dirname, 'd-frete.ts');\n");
    // Os quatro imports de `z` e os três de `lib/server-only/b.ts`.
    assert_eq!(r.diagnostico.dependencias_resolvidas, 7);
}

#[test]
fn o_require_resolve_se_le_com_o_caminho_por_extenso() {
    let r = resolver(&[
        (
            "a.js",
            "require.resolve('./b');\nrequire.resolve(nome);\nrequire.resolve('./c', { paths: [x] });\nrequire.resolve('nao-ha');\n\
             function f(require) {\n  require.resolve('./d');\n}\n",
        ),
        ("b.js", ""),
        ("c.js", ""),
        ("d.js", ""),
    ]);
    assert_eq!(r.alvos("a.js"), ["b.js"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
}

/// Os pacotes do documenso (`hono`, `react-router`) e do outline (`history`, `jszip`) que nenhum `package.json` acima
/// declara, mas o lockfile diz instalados.
#[test]
fn o_pacote_instalado_segundo_o_lockfile_e_de_fora() {
    let yarn = "hono@^4:\n  version \"4\"\n\n\"@types/history@^5\":\n  version \"5\"\n\n\"@types/e__f@1\":\n  version \"1\"\n\n\
                \"mesmo@1\":\n  version \"1\"\n\n\"apelido@1\":\n  version \"1\"\n\n\"do-projeto@workspace:x\":\n  version \"0\"\n";
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"react":"19"}}"#),
        ("tsconfig.json", r#"{"compilerOptions":{"paths":{"apelido/*":["./nada/*"]}}}"#),
        ("yarn.lock", yarn),
        ("app/package.json", r#"{"devDependencies":{"@types/jszip":"1"}}"#),
        ("app/pnpm-lock.yaml", "packages:\n\n  react-router@7.0.0:\n    resolution: {}\n"),
        ("outro/package-lock.json", r#"{"packages":{"node_modules/sozinho":{"version":"1"}}}"#),
        // A coincidência e os `paths` seguem vindo antes.
        ("mesmo.ts", ""),
        (
            "app/a.ts",
            "import 'hono';\nimport 'hono/cors';\nimport 'history';\nimport '@e/f';\nimport 'jszip';\nimport 'react-router';\n\
             import 'sozinho';\nimport 'do-projeto';\nimport 'mesmo';\nimport 'apelido/x';\nimport 'nao-ha';\n",
        ),
    ]);
    assert_eq!(r.externos(), ["hono", "hono/cors", "history", "@e/f", "jszip", "react-router"]);
    let esperadas = [
        ("app/a.ts", "sozinho", NAO_DECLARADO),
        ("app/a.ts", "do-projeto", NAO_DECLARADO),
        ("app/a.ts", "mesmo", COINCIDE),
        ("app/a.ts", "apelido/x", "casa com paths de tsconfig.json"),
        ("app/a.ts", "nao-ha", NAO_DECLARADO),
    ];
    assert_eq!(r.duvidas(), esperadas);
}

#[test]
fn o_lockfile_maior_que_o_teto_dos_arquivos_se_le() {
    let entradas: Vec<String> = (0..30_000).map(|i| format!(r#""node_modules/p{i}":{{"version":"1.0.0"}}"#)).collect();
    let lock = format!(r#"{{"lockfileVersion":3,"packages":{{{}}}}}"#, entradas.join(","));
    assert!(lock.len() as u64 > crate::ide::files::MAX_FILE);
    let t = projeto("lockfile-grande", &[("package-lock.json", &lock), ("a.js", "require('p0');\nrequire('p29999');\n")]);
    let r = analisar(&t.0, &Config::default());
    assert!(r.diagnostico.nao_resolvidos.is_empty(), "{:?}", r.diagnostico.nao_resolvidos);
}

#[test]
fn o_lockfile_que_muda_vale_como_do_zero() {
    let t = projeto("lockfile-incremental", &[("package.json", "{}"), ("app/a.js", "require('hono');\n"), ("app/b.js", "require('./a');\n")]);
    let mut analisador = Analisador::novo(&t.0);
    let mut confere = || {
        let incremental = limpo(analisador.analisar(&Config::default(), |_, _| {}).unwrap());
        assert_eq!(incremental, limpo(analisar(&t.0, &Config::default())));
        incremental.diagnostico.coesao_nao_avaliada
    };
    let (sem, com) = (vec![String::new(), "app".to_string()], Vec::<String>::new());
    assert_eq!(confere(), sem);
    write(&t.0, "yarn.lock", "hono@1:\n  version \"1\"\n");
    assert_eq!(confere(), com);
    write(&t.0, "yarn.lock", "outro-pacote@1:\n  version \"1\"\n");
    assert_eq!(confere(), sem);
    write(&t.0, "app/pnpm-lock.yaml", "packages:\n\n  hono@1.0.0:\n    resolution: {}\n");
    assert_eq!(confere(), com);
    std::fs::remove_file(t.0.join("app/pnpm-lock.yaml")).unwrap();
    assert_eq!(confere(), sem);
}

/// O `vitest` do outline: `vitest.d.ts` e `vitest.config.mts` na raiz não são o `vitest`.
#[test]
fn so_coincide_com_um_modulo_que_o_import_acharia() {
    let base = [
        ("package.json", r#"{"devDependencies":{"vitest":"3"}}"#),
        ("vitest.d.ts", ""),
        ("vitest.config.mts", ""),
        (".oxlint/vitest.mjs", ""),
        ("vitest/outro.ts", ""),
        ("app/a.ts", "import 'vitest';\n"),
    ];
    assert_eq!(resolver(&base).externos(), ["vitest"]);
    for modulo in ["vitest.ts", "vitest/index.js", "src/vitest.mjs"] {
        let mut arquivos = base.to_vec();
        arquivos.push((modulo, ""));
        assert_eq!(resolver(&arquivos).duvidas(), [("app/a.ts", "vitest", COINCIDE)], "{modulo}");
    }
}

/// O `hono.ts` do documenso e o `i18n.ts` do social-app: um arquivo não importa a si mesmo, e o nome que só coincide com
/// o caminho de quem importa é o pacote.
#[test]
fn o_proprio_arquivo_nao_faz_o_nome_coincidir() {
    let r = resolver(&[
        ("packages/api/package.json", r#"{"dependencies":{"hono":"4"}}"#),
        ("packages/api/hono.ts", "import 'hono';\n"),
        ("bskylink/package.json", r#"{"dependencies":{"i18n":"0.15"}}"#),
        ("bskylink/src/i18n.ts", "import 'i18n';\n"),
    ]);
    assert_eq!((r.duvidas(), r.externos()), (Vec::new(), vec!["i18n", "hono"]));
    // Pela pasta do `index`, sem a extensão ou com a do JavaScript, continua sendo ele mesmo.
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"tema":"1","core":"1"}}"#),
        ("src/core/c.ts", "import 'core/c';\nimport 'core/c.js';\n"),
        ("src/tema/index.ts", "import 'tema';\n"),
    ]);
    assert_eq!((r.duvidas(), r.externos()), (Vec::new(), vec!["core/c", "core/c.js", "tema"]));
}

#[test]
fn com_outro_candidato_alem_de_quem_importa_a_duvida_continua() {
    let pacote = ("packages/api/package.json", r#"{"dependencies":{"hono":"4"}}"#);
    let proprio = ("packages/api/hono.ts", "import 'hono';\n");
    for outro in ["packages/api/hono.js", "packages/api/hono/index.ts", "packages/api/src/hono.ts", "hono.tsx"] {
        let r = resolver(&[pacote, proprio, (outro, "")]);
        assert_eq!(r.duvidas(), [("packages/api/hono.ts", "hono", COINCIDE)], "{outro}");
    }
    // Para os outros arquivos, `hono.ts` é um candidato como qualquer um.
    let r = resolver(&[pacote, proprio, ("packages/api/rota.ts", "import 'hono';\n")]);
    assert_eq!(r.duvidas(), [("packages/api/rota.ts", "hono", COINCIDE)]);
    assert_eq!(r.externos(), ["hono"]);
}

#[test]
fn o_outro_candidato_que_aparece_e_some_vale_como_do_zero() {
    let arquivos = [("package.json", r#"{"dependencies":{"hono":"4"}}"#), ("api/hono.ts", "import 'hono';\n"), ("api/b.ts", "import './hono';\n")];
    let t = projeto("coincide-consigo", &arquivos);
    let mut analisador = Analisador::novo(&t.0);
    let mut confere = || {
        let incremental = limpo(analisador.analisar(&Config::default(), |_, _| {}).unwrap());
        assert_eq!(incremental, limpo(analisar(&t.0, &Config::default())));
        incremental.diagnostico.coesao_nao_avaliada
    };
    assert_eq!(confere(), Vec::<String>::new());
    write(&t.0, "hono.ts", "");
    assert_eq!(confere(), [String::new(), "api".to_string()]);
    std::fs::remove_file(t.0.join("hono.ts")).unwrap();
    assert_eq!(confere(), Vec::<String>::new());
}

/// Os tipos de rota que o React Router gera no build.
#[test]
fn os_tipos_gerados_pelo_react_router_nao_deixam_duvida() {
    let r = resolver(&[
        ("app/routes/a.tsx", "import type { Route } from './+types/a';\nimport './nao-ha';\nimport '../+types/x';\n"),
        // O que existe em disco resolve como qualquer arquivo.
        ("app/routes/b.tsx", "import './+types/b';\n"),
        ("app/routes/+types/b.ts", ""),
    ]);
    assert_eq!(r.alvos("app/routes/b.tsx"), ["app/routes/+types/b.ts"]);
    assert_eq!(r.externos(), ["./+types/a"]);
    assert_eq!(r.duvidas().iter().map(|d| d.1).collect::<Vec<_>>(), ["./nao-ha", "../+types/x"]);
}

/// A miniatura do `playground/ssr-deps/require-absolute` do vite (`require(path.resolve(__dirname, './foo.js'))`), e as
/// outras formas: `import()`, `require.resolve`, por `const`, e o que continua sem carregar nada.
#[test]
fn o_require_de_um_caminho_montado_carrega_o_codigo_que_ele_diz() {
    let cita = "const path = require('node:path');\n\
        module.exports.hello = () => require(path.resolve(__dirname, './foo.js')).hello;\n";
    let r = resolver(&[("require-absolute/index.js", cita), ("require-absolute/foo.js", "module.exports.hello = 'oi';\n")]);
    assert_eq!(r.alvos("require-absolute/index.js"), ["require-absolute/foo.js"]);
    assert!(r.duvidas().is_empty(), "{:?}", r.duvidas());
    // O caminho montado é absoluto, também para o `require` criado para resolver de outro lugar.
    let de_outro = "const r = createRequire(outro);\nr(path.join(__dirname, './foo.js'));\n";
    let r = resolver(&[("a.js", &format!("const path = require('path');\n{de_outro}")), ("foo.js", "")]);
    assert_eq!(r.alvos("a.js"), ["foo.js"]);

    let t = projeto(
        "montado",
        &[
            (
                "app/a.js",
                "const path = require('node:path');\nconst { um } = require(path.resolve(__dirname, '../um/a.js'));\num();\n\
                 await import(path.join(__dirname, '..', 'dois', 'b'));\nrequire.resolve(path.join(__dirname, '../tres/c.js'));\n\
                 const d = path.join(__dirname, '../quatro/d.js');\nrequire(d);\n\
                 await import(fileURLToPath(new URL('../cinco/e.js', import.meta.url)));\n\
                 require(path.join(__dirname, '../dados/package.json'));\nawait import(path.join(__dirname, '../dados/x.css'));\n\
                 readFileSync(require.resolve(path.join(__dirname, '../lido/f.js')));\npath.join(__dirname, '../solto/g.js');\n\
                 function f(require) {\n  require(path.join(__dirname, '../local/h.js'));\n  require.resolve(path.join(__dirname, '../local/h.js'));\n}\n",
            ),
            ("um/a.js", "exports.um = () => 1;\n"),
            ("dois/b.js", ""),
            ("tres/c.js", ""),
            ("quatro/d.js", ""),
            ("cinco/e.js", ""),
            ("dados/package.json", "{}"),
            ("dados/x.css", ""),
            ("lido/f.js", ""),
            ("solto/g.js", ""),
            ("local/h.js", ""),
        ],
    );
    let r = tudo(&t);
    assert!(r.diagnostico.nao_resolvidos.is_empty(), "{:?}", r.diagnostico.nao_resolvidos);
    assert_eq!(externos(&r, "app"), ["cinco", "dois", "quatro", "tres", "um"]);
    assert_eq!(dependencia(&r, "app", "um").nomes[0].nome, "um");

    // O que não se sabe por inteiro, ou leva ao que não existe, continua não resolvido.
    let r = resolver(&[(
        "a.js",
        "const path = require('path');\nrequire(path.join(__dirname, './seed', nome));\nrequire(path.join(process.cwd(), nome));\n\
         require(path.join(__dirname, './dist/x.js'));\nrequire.resolve(path.join(__dirname, './nao-ha.js'));\n",
    )]);
    let escritos = ["path.join(__dirname, './seed', nome)", "path.join(process.cwd(), nome)", "./dist/x.js"];
    assert_eq!(r.duvidas().iter().map(|d| d.1).collect::<Vec<_>>(), escritos);
}

#[test]
fn o_new_url_numa_const_que_so_se_le_apenas_liga() {
    let t = projeto(
        "url-lida",
        &[
            (
                "app/a.mjs",
                "const u = new URL('../um/a.js', import.meta.url);\nreadFileSync(u);\nfs.createReadStream(u.pathname);\n\
                 function g(u) { new Worker(u); }\n\
                 const p = fileURLToPath(new URL('../dois/b.js', import.meta.url));\nawait fs.promises.readFile(p, 'utf8');\n\
                 const w = new URL('../tres/c.js', import.meta.url);\nreadFileSync(w);\nnew Worker(w);\n\
                 const i = new URL('../quatro/d.js', import.meta.url);\nreadFile(i);\nawait import(i.href);\n\
                 export const e = new URL('../cinco/e.js', import.meta.url);\nreadFile(e);\n\
                 const parada = new URL('../seis/f.js', import.meta.url);\n\
                 let solta = new URL('../sete/g.js', import.meta.url);\nreadFile(solta);\n",
            ),
            ("um/a.js", ""),
            ("dois/b.js", ""),
            ("tres/c.js", ""),
            ("quatro/d.js", ""),
            ("cinco/e.js", ""),
            ("seis/f.js", ""),
            ("sete/g.js", ""),
        ],
    );
    assert_eq!(externos(&tudo(&t), "app"), ["cinco", "quatro", "seis", "sete", "tres"]);
}
