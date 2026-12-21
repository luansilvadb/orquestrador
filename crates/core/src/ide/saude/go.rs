//! O leitor de Go: as declarações `import`, resolvidas pelo caminho de módulo de cada `go.mod` do projeto. A unidade de
//! import do Go é o pacote, que é uma pasta, então todo alvo interno é uma pasta, e os arquivos de um pacote se usam sem
//! import.
use super::caminho::{pasta_de, sob};
use super::leitor::{Extraido, ImportBruto, Leitor, Linhas, Preparado, Projeto, Resolucao};
use std::sync::Arc;
use tree_sitter::{Node, Parser};

pub(super) struct Go;

/// O que um `go.mod` diz: o caminho de módulo da pasta dele.
struct GoMod {
    modulo: String,
}

impl Leitor for Go {
    fn extensoes(&self) -> &'static [&'static str] {
        &["go"]
    }

    fn manifestos(&self) -> &'static [&'static str] {
        &["go.mod"]
    }

    fn preparar(&self, _caminho: &str, texto: &str) -> Option<Preparado> {
        caminho_do_modulo(texto).map(|modulo| Arc::new(GoMod { modulo }) as Preparado)
    }

    fn extrair(&self, texto: &str) -> Extraido {
        imports(texto).into()
    }

    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao {
        // Os módulos de que o caminho importado faz parte: a pasta de cada um e o que sobra do caminho dentro dela.
        let mut candidatos: Vec<(usize, &str, &str)> = projeto
            .manifestos::<GoMod>()
            .filter_map(|(manifesto, go_mod)| {
                let resto = import.especificador.strip_prefix(&go_mod.modulo)?;
                let resto = if resto.is_empty() { resto } else { resto.strip_prefix('/')? };
                Some((go_mod.modulo.len(), pasta_de(manifesto), resto))
            })
            .collect();
        // Nenhum `go.mod` do projeto: stdlib ou módulo de terceiro.
        let Some(maior) = candidatos.iter().map(|c| c.0).max() else { return Resolucao::Externa };
        candidatos.retain(|c| c.0 == maior);
        // Mais de um `go.mod` com o mesmo caminho (exemplos, cópias): vale o do próprio arquivo.
        let escolhido = match candidatos.as_slice() {
            [unico] => Some(unico),
            varios => varios.iter().filter(|c| sob(arquivo, c.1)).max_by_key(|c| c.1.len()),
        };
        let Some(&(_, raiz, resto)) = escolhido else { return Resolucao::NaoResolvida("mais de um go.mod com este caminho de módulo") };
        let pasta = [raiz, resto].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        if projeto.arquivos_de(&pasta).iter().any(|nome| nome.ends_with(".go")) {
            Resolucao::Interna(format!("{pasta}/"))
        } else {
            Resolucao::NaoResolvida("pacote não encontrado")
        }
    }

    fn pacote_implicito(&self) -> bool {
        true
    }
}

/// O caminho de módulo de um `go.mod`: a diretiva `module`, com ou sem aspas ou parênteses.
fn caminho_do_modulo(texto: &str) -> Option<String> {
    let mut linhas = texto.lines().map(|l| l.split("//").next().unwrap_or("").trim());
    let mut valor = linhas.find_map(|l| l.strip_prefix("module").filter(|resto| resto.starts_with([' ', '\t', '('])))?.trim();
    if valor == "(" {
        valor = linhas.find(|l| !l.is_empty())?;
    }
    let valor = valor.trim_matches(['"', '`']);
    (!valor.is_empty() && valor != ")").then(|| valor.to_string())
}

/// Os caminhos importados. As declarações `import` vêm antes de todas as outras, então a leitura para na primeira delas.
fn imports(texto: &str) -> Vec<ImportBruto> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_go::LANGUAGE.into()).expect("a gramática de Go é da versão do tree-sitter");
    let Some(arvore) = parser.parse(texto, None) else { return Vec::new() };
    let linhas = Linhas::de(texto);
    let mut achados = Vec::new();
    // Em pré-ordem e sem recursão.
    let mut cursor = arvore.walk();
    // A linha em que sobrou uma aspa sem fechar: o resto dela é da string, não código.
    let mut aberta = None;
    loop {
        let no = cursor.node();
        match no.kind() {
            // A primeira das outras declarações, mesmo solta num trecho com erro.
            "func" | "type" | "var" | "const" => return achados,
            // Uma crase ou um `/*` sem fim: dali em diante não há código.
            "`" => return achados,
            "/" if texto[no.end_byte()..].starts_with('*') => return achados,
            "\"" => aberta = Some(no.start_position().row),
            "import_spec" if aberta != Some(no.start_position().row) => {
                achados.extend(caminho_importado(texto, no).map(|(em, caminho)| linhas.import(em, caminho)));
            }
            _ => {}
        }
        // Dentro de um literal inteiro, a aspa e a crase são dele.
        if !matches!(no.kind(), "interpreted_string_literal" | "raw_string_literal") && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return achados;
            }
        }
    }
}

/// O caminho de um `import_spec`, sem as aspas ou as crases, e o byte em que ele começa. Uma string entre aspas não passa
/// de uma linha: a que passa é uma sem fim.
fn caminho_importado<'a>(texto: &'a str, spec: Node) -> Option<(usize, &'a str)> {
    let caminho = spec.child_by_field_name("path")?;
    let literal = &texto[caminho.byte_range()];
    let sem_fim = caminho.kind() == "interpreted_string_literal" && literal.contains('\n');
    let valor = literal.get(1..literal.len().checked_sub(1)?)?;
    (!sem_fim).then_some((caminho.start_byte(), valor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ide::saude::testes::{analisar, caminhos, modulo, nomes};
    use crate::ide::saude::Config;
    use crate::testutil::{write, Tmp};

    /// Projeto com o módulo `ex.com/app` na raiz.
    fn projeto(tag: &str, arquivos: &[(&str, &str)]) -> Tmp {
        let tmp = Tmp::new("orq-saude-go", tag);
        write(&tmp.0, "go.mod", "module ex.com/app\n\ngo 1.22\n");
        for (caminho, texto) in arquivos {
            write(&tmp.0, caminho, texto);
        }
        tmp
    }

    fn especificadores(texto: &str) -> Vec<String> {
        imports(texto).into_iter().map(|i| i.especificador).collect()
    }

    #[test]
    fn pacote_com_onze_pacotes_internos_viola_o_acoplamento() {
        let linhas: String = (1..=11).map(|i| format!("\t\"ex.com/app/p{i:02}\"\n")).collect();
        let t = projeto("onze", &[("central/c.go", &format!("package central\n\nimport (\n{linhas})\n"))]);
        for i in 1..=11 {
            write(&t.0, &format!("p{i:02}/p.go"), "package p\n");
        }
        let r = analisar(&t.0, &Config::default());
        assert!(r.linguagem_suportada);
        assert_eq!(caminhos(&r), ["central"]);
        let a = &modulo(&r, "central").acoplamento;
        assert_eq!((a.valor, a.limite, a.viola), (11, 10, true));
        let primeira = &a.dependencias[0];
        assert_eq!(primeira.modulo, "p01");
        let c = &primeira.citacoes[0];
        assert_eq!((c.arquivo.as_str(), c.linha, c.coluna, c.trecho.as_str()), ("central/c.go", 4, 2, "\"ex.com/app/p01\""));
        assert!(analisar(&t.0, &Config { limite: 11, ..Config::default() }).violacoes.is_empty());
    }

    #[test]
    fn grupos_que_nao_se_importam_violam_a_coesao() {
        // Os dois lados são subpacotes: arquivos direto em `m` seriam do mesmo pacote e ligariam tudo.
        let t = projeto(
            "grupos",
            &[
                ("m/a/a.go", "package a\nimport \"ex.com/app/m/x\"\n"),
                ("m/b/b.go", "package b\nimport \"ex.com/app/m/y\"\n"),
                ("m/x/x.go", "package x\n"),
                ("m/y/y.go", "package y\n"),
            ],
        );
        let r = analisar(&t.0, &Config::default());
        assert_eq!(caminhos(&r), ["m"]);
        let c = &modulo(&r, "m").coesao;
        assert!(c.avaliada && c.viola);
        assert_eq!(c.valor, 2);
        assert_eq!(c.componentes.iter().map(|c| nomes(c)).collect::<Vec<_>>(), [["m/x/", "m/a/"], ["m/y/", "m/b/"]]);
    }

    #[test]
    fn stdlib_e_terceiro_nao_contam() {
        let t = projeto(
            "fora",
            &[("m/a.go", "package m\nimport (\n\t\"fmt\"\n\t\"net/http\"\n\t\"github.com/x/y\"\n\t\"ex.com/appendice/z\"\n\t\"C\"\n)\n")],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        assert!(r.violacoes.is_empty());
        assert_eq!(r.diagnostico.dependencias_resolvidas, 0);
        assert!(r.diagnostico.nao_resolvidos.is_empty());
    }

    #[test]
    fn pacote_inexistente_nao_conta_e_deixa_a_coesao_sem_avaliar() {
        let t = projeto(
            "inexistente",
            &[
                ("m/a.go", "package m\nimport \"ex.com/app/m/x\"\nimport \"ex.com/app/lib\"\n"),
                ("m/b.go", "package m\nimport (\n\t\"ex.com/app/m/y\"\n\t\"ex.com/app/nada\"\n)\n"),
                ("m/x/x.go", "package x\n"),
                ("m/y/y.go", "package y\n"),
                ("lib/lib.go", "package lib\n"),
                ("vazia/leia.txt", "sem .go\n"),
                ("z/z.go", "package z\nimport \"ex.com/app/vazia\"\n"),
            ],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        // O acoplamento segue com o que resolveu; a coesão de `m`, que teria dois grupos, não é acusada.
        let m = modulo(&r, "m");
        assert!(!m.coesao.avaliada && !m.coesao.viola && m.coesao.componentes.is_empty());
        assert_eq!(m.acoplamento.valor, 1);
        assert_eq!(r.diagnostico.dependencias_resolvidas, 3);
        let nao: Vec<(&str, u32, &str)> = r.diagnostico.nao_resolvidos.iter().map(|n| (n.citacao.arquivo.as_str(), n.citacao.linha, n.motivo)).collect();
        assert_eq!(nao, [("m/b.go", 4, "pacote não encontrado"), ("z/z.go", 2, "pacote não encontrado")]);
        assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "m", "z"]);
    }

    #[test]
    fn import_em_comentario_ou_string_nao_conta() {
        let texto = concat!(
            "// import \"a\"\n",
            "/* import \"b\"\n",
            "import \"c\" */\n",
            "package m // import \"d\"\n",
            "import \"e\" // \"f\"\n",
            "import ( /* \"g\" */\n",
            "\t// \"h\"\n",
            "\t\"i\"\n",
            ")\n",
            // Strings e rune soltas antes da primeira declaração, onde a leitura ainda não parou.
            "'\"' \"import \\\"m\\\"\" `\nimport \"n\"\n`\n",
            "var s = \"import \\\"j\\\"\"\n",
            "var t = `\nimport \"k\"\n`\n",
            "func f() { _ = '\"'; _ = \"l\" }\n",
        );
        assert_eq!(especificadores(texto), ["e", "i"]);
        assert_eq!(especificadores("package m\n/* import \"a\""), Vec::<String>::new());
        // Grupo por fechar: o que vem da declaração seguinte não é import.
        assert_eq!(especificadores("import (\n\t\"a\"\nfunc f() { g(\"b\") }\n"), ["a"]);
        // Aspas sem fechar não levam o resto do arquivo, nem o que há depois delas na linha vira import.
        assert_eq!(especificadores("package m\nimport \"a\"\nimport \"b\nfunc f() { g(\"c\") }\n"), ["a"]);
        assert_eq!(especificadores("package m\n/\" import \"a\"\nimport \"b\"\n"), ["b"]);
    }

    #[test]
    fn grupo_com_aliases_e_string_crua() {
        let texto = "package m\r\n\r\nimport (\r\n\tn \"a\"\r\n\t_ \"b\"\r\n\t. \"c\"\r\n\t`d`; \"e\"\r\n)\r\nimport apelido `f`\r\nimport . \"g\"\r\n";
        let achados = imports(texto);
        assert_eq!(achados.iter().map(|i| i.especificador.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d", "e", "f", "g"]);
        assert_eq!((achados[0].linha, achados[0].coluna, achados[0].trecho.as_str()), (4, 4, "n \"a\""));
        assert_eq!((achados[4].linha, achados[4].coluna, achados[4].trecho.as_str()), (7, 7, "`d`; \"e\""));
    }

    #[test]
    fn caminho_do_modulo_no_go_mod() {
        assert_eq!(caminho_do_modulo("// module falso\nmodule ex.com/a // nota\n"), Some("ex.com/a".into()));
        assert_eq!(caminho_do_modulo("module \"ex.com/b\"\r\n"), Some("ex.com/b".into()));
        assert_eq!(caminho_do_modulo("module (\n\n\tex.com/c\n)\n"), Some("ex.com/c".into()));
        assert_eq!(caminho_do_modulo("go 1.22\n"), None);
        assert_eq!(caminho_do_modulo("modulex ex.com/d\n"), None);
    }

    #[test]
    fn o_modulo_mais_longo_vence_e_o_do_arquivo_no_empate() {
        let t = projeto(
            "varios",
            &[
                ("sub/go.mod", "module ex.com/app/lib\n"),
                ("sub/p/p.go", "package p\n"),
                ("lib/p/outro.txt", "o módulo da raiz não serve para `ex.com/app/lib`\n"),
                ("cmd/c.go", "package main\nimport \"ex.com/app/lib/p\"\n"),
                // Uma cópia com o mesmo caminho de módulo da raiz: cada lado importa o seu.
                ("copia/go.mod", "module ex.com/app\n"),
                ("copia/util/u.go", "package util\n"),
                ("copia/cmd/c.go", "package main\nimport \"ex.com/app/util\"\n"),
                ("util/u.go", "package util\n"),
                ("raiz/r.go", "package raiz\nimport \"ex.com/app/util\"\n"),
            ],
        );
        let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
        let alvos = |caminho: &str| modulo(&r, caminho).acoplamento.dependencias.iter().map(|d| d.modulo.clone()).collect::<Vec<_>>();
        assert_eq!(alvos("cmd"), ["sub/p"]);
        assert_eq!(alvos("copia/cmd"), ["copia/util"]);
        assert_eq!(alvos("raiz"), ["util"]);
        assert!(r.diagnostico.nao_resolvidos.is_empty());
    }
}
