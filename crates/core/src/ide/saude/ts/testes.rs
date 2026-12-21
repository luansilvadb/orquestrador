//! Testes do leitor de TypeScript e JavaScript: a extração, a resolução (sobre um projeto em memória) e a conascência
//! (pelo motor inteiro, no disco).
use super::*;
use crate::ide::saude::testes::{analisar, caminhos, modulo};
use crate::ide::saude::testes_conascencia::{dependencia, posicoes, tudo};
use crate::ide::saude::{Config, Contagem, Dependencia, Localidade, Resultado};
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
    assert_eq!(motivos[0], ("./nada", "o arquivo importado não existe"));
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
    // `./interno` não está no `exports` e `@m/saida` só aponta para o build. Sem `exports`, o caminho dentro do pacote vale.
    let pacote = "o pacote do projeto não leva a um arquivo (aponta para o build?)";
    assert_eq!(duvidas, [("@m/util/interno", pacote), ("@m/saida", pacote), ("@m/nao-existe", NAO_DECLARADO)]);
    assert_eq!(r.externos(), ["react"]);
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
    for sim in ["package.json", "a/tsconfig.json", "tsconfig.app.json", "x/base.tsconfig.json", "config/tsconfig/base.json", "packages/typescript-config/react.json", "jsconfig.build.json"] {
        assert!(Ts.e_manifesto(sim), "{sim}");
    }
    for nao in ["dados.json", "package-lock.json", "tsconfig.ts"] {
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
            ("packages/lib/package.json", r#"{"name":"lib","exports":"./index.ts"}"#),
            ("packages/lib/index.ts", "export const x = 1;\n"),
        ],
    );
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert_eq!(r.diagnostico.arquivos_analisados, 7);
    assert_eq!(r.diagnostico.dependencias_resolvidas, 4);
    assert_eq!(r.diagnostico.nao_resolvidos.len(), 1);
    assert_eq!(r.diagnostico.conascencia_de_nome, Contagem { total: 1, fora_das_violacoes: 0 });
    // O import não resolvido em `src/e` desliga a coesão de toda a cadeia acima, que sem isso violaria em `src`.
    let src = modulo(&r, "packages/app/src");
    assert!(!src.coesao.avaliada && !src.coesao.viola);
    assert_eq!(src.acoplamento.dependencias[0].modulo, "packages/lib");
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
    let mut arquivos = vec![("src/a.ts", "import './b';\n"), ("src/b.ts", b.as_str()), ("src/e.ts", "import './core/c';\n"), ("src/core/c.ts", "")];
    arquivos.extend_from_slice(extras);
    projeto(tag, &arquivos)
}

/// O import da ponte foi até o arquivo: nada em dúvida, nada acusado.
fn ligada(t: &Tmp, config: &Config) {
    let r = analisar(&t.0, config);
    assert_eq!(r.diagnostico.nao_resolvidos, Vec::new());
    assert_eq!((r.diagnostico.dependencias_resolvidas, r.violacoes), (3, Vec::new()));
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
        ("p/app/src/hooks/usar.ts", ""),
        ("p/app/config/a.ts", ""),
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
        ("hooks", COINCIDE),
        ("@hooks/usar", NAO_DECLARADO),
        ("config", COINCIDE),
    ];
    assert_eq!(duvidas, esperadas);
    // Módulo embutido ou declarado que nada no projeto explica: de fora.
    assert_eq!(r.externos(), ["fs", "node:path", "lodash", "@outro/x"]);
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
        &[("src/main.js", "require('./a');\nrequire('./b');\n"), ("src/a.js", "require('./x');\n"), ("src/a.d.ts", ""), ("src/x.js", ""), ("src/b.js", "")],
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
            &[("src/a.mjs", "import './b.mjs';\n"), ("src/b.mjs", b), ("src/e.mjs", "import './core/c.js';\n"), ("src/core/c.js", "")],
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
        // Uma pasta sem `index` não é módulo: o TypeScript segue para o `node_modules`, mas o empacotador pode não seguir.
        ("src/utils/x.ts", ""),
        ("src/a.ts", "import 'config';\nimport 'react';\nimport 'utils';\n"),
    ]);
    assert_eq!((r.alvos("src/a.ts"), r.externos()), (vec!["src/config/index.ts"], vec!["react"]));
    assert_eq!(r.duvidas(), [("src/a.ts", "utils", COINCIDE)]);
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
    assert_eq!(r.duvidas(), [("a.js", "raw-loader!./nada", "o arquivo importado não existe")]);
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
    let fora = app(r#""include":["src/a.ts","src/core"]"#);
    em_duvida(&ponte("ref-include", "@app/core/c", &[SOLUCAO, ("tsconfig.app.json", &fora)]), "casa com paths de tsconfig.app.json");
    // Coberto, o apelido resolve.
    let dentro = app(r#""include":["src"]"#);
    ligada(&ponte("ref-coberto", "@app/core/c", &[SOLUCAO, ("tsconfig.app.json", &dentro)]), &Config::default());
}

#[test]
fn apelido_de_um_tsconfig_so_tambem_pede_o_arquivo_coberto() {
    for (tag, filtro) in [("so-include", r#""include":["src/a.ts"]"#), ("so-exclude", r#""exclude":["src/b.ts"]"#)] {
        let tsconfig = format!(r#"{{"compilerOptions":{{"paths":{{"@app/*":["./src/*"]}}}},{filtro}}}"#);
        em_duvida(&ponte(tag, "@app/core/c", &[("tsconfig.json", &tsconfig)]), "casa com paths de tsconfig.json");
    }
}

#[test]
fn a_cobertura_vale_para_o_apelido_de_cerquilha_e_para_o_jsconfig() {
    // `#/x` é apelido comum de `paths`: a regra é a mesma dos outros.
    for (tag, filtro, cobre) in [("cerquilha-dentro", r#"["src"]"#, true), ("cerquilha-fora", r#"["src/a.ts"]"#, false)] {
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
        ("src/no-src/x.ts", ""),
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
            ("src/a.ts", "import './b';\n"),
            ("src/b.ts", "import 'core/c';\n"),
            ("src/e.ts", "import './app/core/c';\n"),
            ("src/app/core/c.ts", ""),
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
    for (tag, filtro) in [("base-include", r#""include":["src/a.ts","src/core"]"#), ("base-exclude", r#""exclude":["src/b.ts"]"#)] {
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
            ("src/a.ts", "import './b';\n"),
            ("src/b.ts", "import 'core/c';\n"),
            ("src/e.ts", "import './app/core/c';\n"),
            ("src/app/core/c.ts", ""),
        ],
    );
    em_duvida(&t, COINCIDE);
    let r = resolver(&[
        ("package.json", r#"{"dependencies":{"a":"1","b":"1","c":"1","d":"1","e":"1","parte":"1","livre":"1"}}"#),
        ("x/y/a/dentro.ts", ""),
        ("x/y/b/index.tsx", ""),
        ("x/y/c/estilo.css", ""),
        // Uma pasta no `src` de outro pacote conta, mesmo sem `index`.
        ("p/outro/package.json", "{}"),
        ("p/outro/src/d/x.ts", ""),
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
    let esperadas = ["a/dentro", "a/dentro.js", "c/estilo.css", "d", "e/f"].map(|e| ("app/a.ts", e, COINCIDE));
    assert_eq!(r.duvidas(), esperadas);
    assert_eq!(r.externos(), ["b", "parte/g", "livre"]);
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
