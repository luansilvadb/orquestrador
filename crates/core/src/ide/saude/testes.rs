//! Testes do motor com um leitor falso, sem depender de linguagem nenhuma, e do incremental. Os do leitor de Go ficam
//! com ele.
use super::leitor::{ImportBruto, Linhas, Resolucao, TETO_DO_CODIGO};
use super::*;
use crate::ide::files;
use crate::testutil::{commit_all, git, identity, write, Tmp};
use std::path::Path;

/// Leitor só de teste: arquivos `.f`, um import por linha `usa <alvo>`. `?x` não se resolve, `ext:x` é biblioteca; o
/// resto é o alvo interno como está escrito.
struct Falso;

impl Leitor for Falso {
    fn extensoes(&self) -> &'static [&'static str] {
        &["f"]
    }

    fn extrair(&self, _caminho: &str, texto: &str) -> Extraido {
        let mut inicio = 0;
        texto
            .split_inclusive('\n')
            .filter_map(|linha| {
                let em = inicio + "usa ".len();
                inicio += linha.len();
                linha.trim_end().strip_prefix("usa ").map(|alvo| Linhas::de(texto).import(em, alvo))
            })
            .collect::<Vec<_>>()
            .into()
    }

    fn resolver(&self, _arquivo: &str, import: &ImportBruto, _projeto: &Projeto) -> Resolucao {
        match import.especificador.as_str() {
            e if e.starts_with('?') => Resolucao::NaoResolvida("alvo desconhecido".into()),
            e if e.starts_with("ext:") => Resolucao::Externa,
            e => Resolucao::Interna(e.to_string()),
        }
    }
}

/// Um projeto de arquivos `.f`, cada um com os alvos que usa.
fn projeto(tag: &str, arquivos: &[(&str, &[&str])]) -> Tmp {
    let tmp = Tmp::new("orq-saude", tag);
    for (caminho, alvos) in arquivos {
        write(&tmp.0, caminho, alvos.iter().map(|a| format!("usa {a}\n")).collect::<String>());
    }
    tmp
}

fn falso(dir: &Path) -> Analisador {
    Analisador::com_leitores(dir, vec![Box::new(Falso)])
}

fn medir(dir: &Path, limite: usize) -> Resultado {
    falso(dir).analisar(&Config { limite, ..Config::default() }, |_, _| {}).unwrap()
}

/// A análise de um projeto com os leitores de verdade.
pub(super) fn analisar(dir: &Path, config: &Config) -> Resultado {
    Analisador::novo(dir).analisar(config, |_, _| {}).unwrap()
}

pub(super) fn caminhos(r: &Resultado) -> Vec<&str> {
    r.violacoes.iter().map(|m| m.caminho.as_str()).collect()
}

pub(super) fn modulo<'a>(r: &'a Resultado, caminho: &str) -> &'a Modulo {
    r.violacoes.iter().find(|m| m.caminho == caminho).unwrap_or_else(|| panic!("{caminho} não está nas violações: {:?}", caminhos(r)))
}

/// Os itens como texto, pasta com "/" no fim.
pub(super) fn nomes(itens: &[Item]) -> Vec<String> {
    itens.iter().map(|i| if i.pasta { format!("{}/", i.caminho) } else { i.caminho.clone() }).collect()
}

fn dependencias(m: &Modulo) -> Vec<(&str, usize)> {
    m.acoplamento.dependencias().map(|d| (d.modulo.as_str(), d.citacoes.len())).collect()
}

#[test]
fn acoplamento_conta_os_modulos_de_fora_e_viola_acima_do_limite() {
    let t = projeto(
        "acoplamento",
        &[
            ("app/a.f", &["lib2/", "lib1/x.f", "app/sub/z.f", "ext:libc"]),
            ("app/b.f", &["lib1/y.f"]),
            ("app/sub/z.f", &["lib3/x.f"]),
            ("lib1/x.f", &[]),
            ("lib1/y.f", &[]),
            ("lib2/x.f", &[]),
            ("lib3/x.f", &[]),
        ],
    );
    let r = medir(&t.0, 2);
    assert_eq!(caminhos(&r), ["app"]);
    let app = modulo(&r, "app");
    assert_eq!((app.acoplamento.valor, app.acoplamento.limite, app.acoplamento.viola), (3, 2, true));
    // O mais citado primeiro, empate pelo caminho.
    assert_eq!(dependencias(app), [("lib1", 2), ("lib2", 1), ("lib3", 1)]);
    assert_eq!(app.acoplamento.areas[0].dependencias[0].citacoes[0], Citacao { arquivo: "app/a.f".into(), linha: 2, coluna: 5, trecho: "usa lib1/x.f".into() });
    assert!(medir(&t.0, 3).violacoes.is_empty(), "no limite não viola");
}

#[test]
fn o_proprio_arquivo_e_a_repeticao_nao_contam() {
    // `m/n/` só tem o próprio `a.f`: não sobra de quem depender.
    let t = projeto("propria", &[("m/n/a.f", &["m/n/a.f", "m/n/", "lib/x.f", "lib/x.f"]), ("lib/x.f", &[])]);
    let r = medir(&t.0, 0);
    assert_eq!(r.diagnostico.dependencias_resolvidas, 1);
    let m = modulo(&r, "m");
    assert_eq!(dependencias(m), [("lib", 1)]);
    assert_eq!(m.acoplamento.areas[0].dependencias[0].citacoes[0].linha, 3, "vale a primeira citação do par");
}

#[test]
fn importar_a_pasta_acima_conta_uma_vez_so() {
    let t = projeto("acima", &[("m/n/a.f", &["m/"]), ("m/b.f", &[]), ("m/c.f", &[])]);
    let r = medir(&t.0, 0);
    assert_eq!(caminhos(&r), ["m/n"]);
    assert_eq!(dependencias(modulo(&r, "m/n")), [("m", 1)], "uma citação, não uma por arquivo do pacote");
    assert_eq!(r.diagnostico.dependencias_resolvidas, 1);
}

#[test]
fn alvo_pasta_sao_os_arquivos_diretos_dela() {
    let t = projeto(
        "diretos",
        &[
            ("main.f", &["/"]), ("x-caixa.f", &[]), ("y-caixa.f", &[]), ("sub/z.f", &[]), ("p-frete/q.f", &["r-frete/s.f"]),
            ("r-frete/s.f", &[]), ("t-frete/u.f", &["r-frete/s.f"]),
        ],
    );
    let r = medir(&t.0, 10);
    let c = &modulo(&r, "").coesao;
    // `sub` não é do pacote da raiz: não entra no grupo de quem a importa.
    assert_eq!(
        c.componentes.iter().map(|c| nomes(c)).collect::<Vec<_>>(),
        [vec!["r-frete/", "p-frete/", "t-frete/"], vec!["x-caixa.f", "main.f", "y-caixa.f"]]
    );
    assert!(c.isolados.is_empty());
}

#[test]
fn pasta_sem_codigo_fica_como_nao_resolvida() {
    let t = projeto("sem-codigo", &[("m/a.f", &["so/"]), ("so/sub/x.f", &[])]);
    write(&t.0, "so/leia.txt", "x");
    let r = medir(&t.0, 0);
    assert!(r.violacoes.is_empty());
    assert_eq!(r.diagnostico.nao_resolvidos[0].motivo, "a pasta importada não tem código");
    assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "m"]);
}

/// Um projeto Go: o `go.mod` de `ex.com/app` na raiz e os arquivos dados.
fn projeto_go(tag: &str, arquivos: &[(&str, &str)]) -> Tmp {
    let tmp = Tmp::new("orq-saude", tag);
    write(&tmp.0, "go.mod", "module ex.com/app\n");
    for (caminho, texto) in arquivos {
        write(&tmp.0, caminho, texto);
    }
    tmp
}

#[test]
fn importar_o_pacote_da_raiz_conta_e_une() {
    let t = projeto_go(
        "raiz",
        &[
            // Três itens de cada lado: sem o import do pacote da raiz, ela teria dois grupos.
            ("app.go", "package app\nimport \"ex.com/app/internal/a\"\n"),
            ("x.go", "package app\n"),
            ("internal/a/a.go", "package a\n"),
            ("cmd/tool/main.go", "package main\nimport (\n\t\"ex.com/app\"\n\t\"ex.com/app/ferramentas\"\n\t\"ex.com/app/pkg/b\"\n)\n"),
            ("ferramentas/f.go", "package ferramentas\n"),
            ("pkg/b/b.go", "package b\n"),
        ],
    );
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    // A raiz não tem módulo de fora, então só apareceria por coesão: está tudo ligado.
    assert_eq!(caminhos(&r), ["cmd", "cmd/tool"]);
    for caminho in ["cmd", "cmd/tool"] {
        assert_eq!(dependencias(modulo(&r, caminho)), [("", 1), ("ferramentas", 1), ("pkg/b", 1)]);
    }
    assert_eq!(r.diagnostico.dependencias_resolvidas, 4);
}

#[test]
fn subpacote_que_importa_o_pai_conta_e_une() {
    // Sem a aresta de `y` para o pai, `m` teria dois grupos: o dos seus arquivos com `x`, e `y` com `w` e `z`.
    let t = projeto_go(
        "pai",
        &[
            ("m/a.go", "package m\nimport \"ex.com/app/m/x\"\n"),
            ("m/b.go", "package m\n"),
            ("m/c.go", "package m\n"),
            ("m/x/x.go", "package x\n"),
            ("m/y/y.go", "package y\nimport (\n\t\"ex.com/app/m\"\n\t\"ex.com/app/m/w\"\n\t\"ex.com/app/m/z\"\n)\n"),
            ("m/w/w.go", "package w\n"),
            ("m/z/z.go", "package z\n"),
        ],
    );
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert_eq!(caminhos(&r), ["m/y"], "`m` está ligada por inteiro");
    // O pacote `m` tem três arquivos, e a dependência tem uma citação só.
    assert_eq!(dependencias(modulo(&r, "m/y")), [("m", 1), ("m/w", 1), ("m/z", 1)]);
}

#[test]
fn arquivos_do_mesmo_pacote_ficam_juntos_sem_import() {
    let t = projeto_go(
        "pacote",
        &[
            ("m/a_nota.go", "package m\nimport (\n\t\"ex.com/app/m/x_nota\"\n\t\"ex.com/app/m/w_nota\"\n)\n"),
            ("m/b_frete.go", "package m\nimport (\n\t\"ex.com/app/m/y_frete\"\n\t\"ex.com/app/m/v_frete\"\n)\n"),
            ("m/c_cupom.go", "package m\nimport \"ex.com/app/m/z_cupom\"\n"),
            ("m/w_nota/w.go", "package w\n"),
            ("m/v_frete/v.go", "package v\n"),
            ("m/x_nota/x.go", "package x\n"),
            ("m/y_frete/y.go", "package y\n"),
            ("m/z_cupom/z.go", "package z\n"),
        ],
    );
    assert!(analisar(&t.0, &Config::default()).violacoes.is_empty());
}

#[test]
fn grupos_de_subpacotes_sem_ligacao_continuam_violando() {
    let t = projeto_go(
        "soltos",
        &[
            ("m/a_nota/a.go", "package a\nimport \"ex.com/app/m/b_nota\"\n"),
            ("m/b_nota/b.go", "package b\n"),
            ("m/c_frete/c.go", "package c\nimport \"ex.com/app/m/d_frete\"\n"),
            ("m/d_frete/d.go", "package d\n"),
            ("m/e_nota/e.go", "package e\nimport \"ex.com/app/m/b_nota\"\n"),
            ("m/f_frete/f.go", "package f\nimport \"ex.com/app/m/d_frete\"\n"),
        ],
    );
    let grupos = |r: &Resultado| modulo(r, "m").coesao.componentes.iter().map(|c| nomes(c)).collect::<Vec<_>>();
    let r = analisar(&t.0, &Config::default());
    assert_eq!(caminhos(&r), ["m"]);
    assert_eq!(grupos(&r), [["m/b_nota/", "m/a_nota/", "m/e_nota/"], ["m/d_frete/", "m/c_frete/", "m/f_frete/"]]);

    // Os arquivos do próprio pacote participam mesmo sem import nenhum: juntos, são mais um grupo.
    write(&t.0, "m/p_cupom.go", "package m\n");
    write(&t.0, "m/q_cupom.go", "package m\n");
    write(&t.0, "m/r_cupom.go", "package m\n");
    let r = analisar(&t.0, &Config::default());
    assert_eq!(grupos(&r), [["m/b_nota/", "m/a_nota/", "m/e_nota/"], ["m/d_frete/", "m/c_frete/", "m/f_frete/"], ["m/p_cupom.go", "m/q_cupom.go", "m/r_cupom.go"]]);
}

#[test]
fn teste_externo_do_pacote_nao_acusa_nada() {
    let t = projeto_go("externo", &[("m/x.go", "package x\n"), ("m/x_test.go", "package x_test\nimport \"ex.com/app/m\"\n")]);
    let r = analisar(&t.0, &Config { limite: 0, ..Config::default() });
    assert!(r.violacoes.is_empty());
    // A dependência do teste para o pacote em que ele está conta; só a dele para ele mesmo é que não.
    assert_eq!(r.diagnostico.dependencias_resolvidas, 1);
    assert!(r.diagnostico.nao_resolvidos.is_empty() && r.diagnostico.coesao_nao_avaliada.is_empty());
}

#[test]
fn go_mod_de_pasta_excluida_nao_e_lido() {
    let t = projeto_go(
        "gomod",
        &[
            // O caminho de módulo do exemplo toma o lugar do pacote `lib` deste projeto.
            ("exemplos/go.mod", "module ex.com/app/lib\n"),
            ("lib/lib.go", "package lib\n"),
            ("cmd/c.go", "package main\nimport \"ex.com/app/lib\"\n"),
        ],
    );
    let mut analisador = Analisador::novo(&t.0);
    let r = analisador.analisar(&Config { limite: 0, ..Config::default() }, |_, _| {}).unwrap();
    assert_eq!(r.diagnostico.arquivos_lidos, 4);
    assert_eq!(r.diagnostico.nao_resolvidos[0].motivo, "pacote não encontrado");

    // Excluída a pasta, o que já estava guardado do manifesto dela também deixa de valer.
    let config = Config { limite: 0, excluidas: vec!["exemplos/".into()], ..Config::default() };
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert!(r.diagnostico.nao_resolvidos.is_empty());
    assert_eq!(dependencias(modulo(&r, "cmd")), [("lib", 1)]);
    // E uma análise do zero nem o lê.
    assert_eq!(Analisador::novo(&t.0).analisar(&config, |_, _| {}).unwrap().diagnostico.arquivos_lidos, 3);
}

#[test]
fn coesao_conta_grupos_de_tres_ou_mais_com_o_mais_citado_primeiro() {
    let t = projeto(
        "coesao",
        &[
            ("m/a-nota.f", &["m/z-nota.f"]),
            ("m/b-nota.f", &["m/z-nota.f"]),
            ("m/z-nota.f", &[]),
            ("m/c-frete.f", &["m/d-frete/y.f"]),
            ("m/d-frete/y.f", &[]),
            ("m/e-frete.f", &["m/d-frete/y.f"]),
            ("m/i.f", &["fora/x.f"]),
            ("m/h/w.f", &["fora/x.f"]),
            ("m/solto.f", &["ext:libc"]),
            ("fora/x.f", &[]),
        ],
    );
    let r = medir(&t.0, 10);
    assert_eq!(caminhos(&r), ["m"]);
    let c = &modulo(&r, "m").coesao;
    assert_eq!((c.avaliada, c.valor, c.viola), (true, 2, true));
    let componentes: Vec<Vec<String>> = c.componentes.iter().map(|c| nomes(c)).collect();
    assert_eq!(componentes, [vec!["m/d-frete/", "m/c-frete.f", "m/e-frete.f"], vec!["m/z-nota.f", "m/a-nota.f", "m/b-nota.f"]]);
    // `solto.f` não participa de dependência interna nenhuma: nem isolado é.
    assert_eq!(nomes(&c.isolados), ["m/h/", "m/i.f"]);
}

#[test]
fn um_grupo_so_nao_viola_mesmo_com_isolados() {
    let arquivos: [(&str, &[&str]); 5] =
        [("m/a.f", &["m/b.f"]), ("m/b.f", &[]), ("m/c.f", &["m/b.f"]), ("m/i.f", &["fora/x.f"]), ("fora/x.f", &[])];
    let t = projeto("um-grupo", &arquivos);
    assert!(medir(&t.0, 10).violacoes.is_empty());
}

#[test]
fn na_duvida_nao_acusa_coesao_mas_o_acoplamento_segue() {
    let t = projeto(
        "duvida",
        &[
            ("m/a-nota.f", &["m/b-nota.f", "fora/x.f"]),
            ("m/b-nota.f", &[]),
            ("m/c-frete.f", &["m/d-frete.f"]),
            ("m/d-frete.f", &[]),
            ("m/e-nota.f", &["m/b-nota.f"]),
            ("m/f-frete.f", &["m/d-frete.f"]),
            ("m/sub/q.f", &["?sumido"]),
            ("fora/x.f", &[]),
            ("ok/a-nota.f", &["ok/b-nota.f"]),
            ("ok/b-nota.f", &[]),
            ("ok/c-frete.f", &["ok/d-frete.f"]),
            ("ok/d-frete.f", &[]),
            ("ok/e-nota.f", &["ok/b-nota.f"]),
            ("ok/f-frete.f", &["ok/d-frete.f"]),
        ],
    );
    let r = medir(&t.0, 0);
    assert_eq!(caminhos(&r), ["m", "ok"]);
    let m = modulo(&r, "m");
    assert_eq!((m.coesao.avaliada, m.coesao.viola, m.coesao.valor), (false, false, 0));
    assert!(m.coesao.componentes.is_empty() && m.coesao.isolados.is_empty());
    assert!(m.acoplamento.viola);
    assert!(modulo(&r, "ok").coesao.viola, "a dúvida não passa para a pasta ao lado");
    assert_eq!(r.diagnostico.coesao_nao_avaliada, ["", "m", "m/sub"]);
}

#[test]
fn alvo_que_o_leitor_inventa_fica_como_nao_resolvido() {
    let t = projeto("inventado", &[("m/a.f", &["nada/x.f", "nada/"])]);
    let r = medir(&t.0, 0);
    assert!(r.violacoes.is_empty());
    assert_eq!(r.diagnostico.nao_resolvidos.len(), 2);
}

#[test]
fn pasta_excluida_sai_da_analise_sem_virar_duvida() {
    let t = projeto(
        "excluida",
        &[
            ("m/a.f", &["gen/g.f", "gen/", "gerado/x.f"]),
            ("gen/g.f", &["m/a.f", "lib/x.f", "?sumido"]),
            ("gerado/x.f", &[]),
            ("lib/x.f", &[]),
        ],
    );
    // Sem a barra no fim, `gen` continua sem levar `gerado`.
    for excluida in ["gen/", "gen"] {
        let config = Config { limite: 0, excluidas: vec![excluida.into()], ..Config::default() };
        let r = falso(&t.0).analisar(&config, |_, _| {}).unwrap();
        assert_eq!(caminhos(&r), ["m"]);
        assert_eq!(dependencias(modulo(&r, "m")), [("gerado", 1)]);
        assert_eq!(r.diagnostico.arquivos_analisados, 3);
        assert!(r.diagnostico.nao_resolvidos.is_empty() && r.diagnostico.coesao_nao_avaliada.is_empty());
    }
}

#[test]
fn violacoes_ordenadas_por_areas_e_depois_caminho() {
    let grupos: &[(&str, &[&str])] = &[
        // `b` depende de duas áreas; as outras, de uma, e os dois grupos de `z/dois` não a adiantam.
        ("z/dois/a-nota.f", &["z/dois/b-nota.f", "lib/x.f"]),
        ("z/dois/b-nota.f", &[]),
        ("z/dois/c-frete.f", &["z/dois/d-frete.f"]),
        ("z/dois/d-frete.f", &[]),
        ("z/dois/e-nota.f", &["z/dois/b-nota.f"]),
        ("z/dois/f-frete.f", &["z/dois/d-frete.f"]),
        ("b/a.f", &["lib/x.f", "outra/y.f"]),
        ("a/a.f", &["lib/x.f"]),
        ("lib/x.f", &[]),
        ("outra/y.f", &[]),
    ];
    let t = projeto("ordem", grupos);
    // `z` herda o acoplamento de `z/dois`.
    assert_eq!(caminhos(&medir(&t.0, 0)), ["b", "a", "z", "z/dois"]);
}

#[test]
fn arquivo_pulado_deixa_a_coesao_em_duvida_e_binario_nao() {
    let grupos: [(&str, &[&str]); 6] =
        [("m/a-nota.f", &["m/b-nota.f"]), ("m/b-nota.f", &[]), ("m/e-nota.f", &["m/b-nota.f"]), ("m/c-frete.f", &["m/d-frete.f"]), ("m/d-frete.f", &[]), ("m/f-frete.f", &["m/d-frete.f"])];
    let t = projeto("pulados", &grupos);
    write(&t.0, "m/bin.f", b"usa x\0\0");
    let r = medir(&t.0, 10);
    assert!(modulo(&r, "m").coesao.viola);
    assert_eq!(r.diagnostico.pulados, [Pulado { arquivo: "m/bin.f".into(), motivo: "É um arquivo binário.".into() }]);

    write(&t.0, "m/grande.f", vec![b'a'; (TETO_DO_CODIGO + 1) as usize]);
    write(&t.0, "m/latin.f", b"usa \xFF\n");
    let r = medir(&t.0, 10);
    assert!(r.violacoes.is_empty(), "o arquivo que não se leu pode ligar os dois grupos");
    let pulados = "\nArquivos pulados: 3\n  m/bin.f  (É um arquivo binário.)\n  m/grande.f  (O arquivo passa de 4 MiB.)\n  \
                   m/latin.f  (Não é um arquivo UTF-8.)\n";
    let texto = r.diagnostico.texto();
    assert!(texto.contains(pulados), "{texto}");
}

/// Os dois `kubernetes_test.go` do `traefik`, de 1,1 e 2,1 MB: o editor não os abre, e a dependência que só eles têm conta.
#[test]
fn arquivo_de_codigo_maior_que_o_teto_do_editor_e_lido() {
    let t = projeto("grande", &[("lib/x.f", &[])]);
    for (caminho, tamanho) in [("m/teste.f", files::MAX_FILE + 1), ("n/no_teto.f", TETO_DO_CODIGO)] {
        let mut texto = "usa lib/x.f\n".to_string();
        texto.extend(std::iter::repeat_n('a', tamanho as usize - texto.len()));
        write(&t.0, caminho, texto);
    }
    let r = medir(&t.0, 0);
    assert!(r.diagnostico.pulados.is_empty(), "{:?}", r.diagnostico.pulados);
    assert_eq!(caminhos(&r), ["m", "n"]);
}

/// O `yarn-4.19.0.cjs` do `actual`, de 3,5 MiB: em JavaScript, o que passa de 1 MiB é um pacote montado, caro de ler e sem
/// nada do projeto. Nas outras linguagens, o arquivo do mesmo tamanho é lido, e a dependência dele conta.
#[test]
fn o_teto_do_javascript_e_menor_que_o_das_outras_linguagens() {
    let t = projeto("teto-por-linguagem", &[]);
    let grande = |inicio: &str, tamanho: usize| format!("{inicio}//{}\n", "a".repeat(tamanho - inicio.len() - 3));
    write(&t.0, "go.mod", "module m\n");
    write(&t.0, "Cargo.toml", "[package]\nname = \"m\"\n");
    write(&t.0, "lib/x.go", "package lib\n");
    write(&t.0, "lib/x.ts", "export const x = 1;\n");
    write(&t.0, "src/x.rs", "pub struct X;\n");
    write(&t.0, "go/a.go", grande("package a\n\nimport _ \"m/lib\"\n", 1_100_000));
    write(&t.0, "src/lib.rs", grande("mod x;\nuse x::X;\n", 1_100_000));
    for (pasta, extensao) in ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "CJS"].iter().enumerate() {
        write(&t.0, &format!("p{pasta}/a.{extensao}"), grande("import '../lib/x';\n", 1_100_000));
    }
    write(&t.0, "no-teto/a.cjs", grande("import '../lib/x';\n", 1_048_576));

    let d = analisar(&t.0, &Config::default()).diagnostico;
    let pulados: Vec<(&str, &str)> = d.pulados.iter().map(|p| (p.arquivo.as_str(), p.motivo.as_ref())).collect();
    let passa = "O arquivo passa de 1 MiB.";
    let esperados = [("p4/a.js", passa), ("p5/a.jsx", passa), ("p6/a.mjs", passa), ("p7/a.cjs", passa), ("p8/a.CJS", passa)];
    assert_eq!(pulados, esperados);
    assert!(d.nao_resolvidos.is_empty(), "{:?}", d.nao_resolvidos);
    // O `.go`, o `.rs`, os quatro de TypeScript e o `.cjs` que não passa do teto.
    assert_eq!(d.dependencias_resolvidas, 7);
}

/// O teto maior é só do código: o do manifesto e o da página seguem o do editor, e o diagnóstico diz o de cada um.
#[test]
fn o_manifesto_e_o_html_seguem_com_o_teto_do_editor() {
    let t = projeto("teto-dos-outros", &[]);
    write(&t.0, "a.ts", "export const a = 1;\n");
    write(&t.0, "go.mod", vec![b'a'; (files::MAX_FILE + 1) as usize]);
    write(&t.0, "grande.html", vec![b'a'; (files::MAX_FILE + 1) as usize]);
    let texto = analisar(&t.0, &Config::default()).diagnostico.texto();
    assert!(texto.contains("\n  go.mod  (O arquivo passa de 1 MiB.)\n"), "{texto}");
    assert!(texto.contains("\n  grande.html  (o HTML não se leu: O arquivo passa de 1 MiB.)\n"), "{texto}");
}

#[test]
fn diagnostico_em_texto_tem_uma_informacao_por_linha() {
    let t = projeto("texto", &[("src/x.f", &["?um", "?dois", "lib/y.f"]), ("lib/y.f", &[])]);
    write(&t.0, "leia.md", "x");
    write(&t.0, "outro.md", "x");
    write(&t.0, "LICENSE", "x");
    let r = medir(&t.0, 10);
    let texto = r.diagnostico.texto();
    let esperado = "Arquivos analisados: 2\n\
                    Arquivos lidos nesta rodada: 2\n\
                    Dependências resolvidas: 1\n\
                    Dependências só dos testes, fora da conta do acoplamento: 0\n\
                    Imports resolvidos só até o pacote (sem build): 0\n\
                    Imports internos não resolvidos: 2\n\
                    \x20 src/x.f:1  usa ?um  (alvo desconhecido)\n\
                    \x20 src/x.f:2  usa ?dois  (alvo desconhecido)\n\
                    Pastas com coesão não avaliada: 2\n\
                    \x20 (raiz)\n\
                    \x20 src\n\
                    Pastas com grupos não mostrados, por nome em comum: 0\n\
                    Pastas com grupos não mostrados, por grupo sem marca: 0\n\
                    Pastas que montam o projeto, não mostradas pelas áreas: 0\n\
                    HTML lidos: 0\n\
                    HTML em dúvida (a pasta de cada um e as de cima ficam sem coesão): 0\n\
                    Arquivos que deixam pastas sem coesão: 0\n\
                    Arquivos sem leitor: 3\n\
                    \x20 .md: 2\n\
                    \x20 (sem extensão): 1\n\
                    Arquivos pulados: 0\n\
                    Arquivos que a gramática não reconheceu por inteiro: 0\n\
                    Áreas comuns ao projeto, fora da conta do acoplamento: 0\n\
                    Conascência de nome: 0 (0 fora das pastas mostradas)\n\
                    Conascência de posição: 0 chamadas (0 fora das pastas mostradas)\n\
                    Chamadas descartadas por destino incerto: 0\n\
                    Imports curinga com nomes não resolvidos: 0\n\
                    Tempo de listagem: ";
    assert!(texto.starts_with(esperado), "{texto}");
    for fase in ["leitura de disco", "parsing", "resolução", "conascência", "medidas"] {
        assert!(texto.contains(&format!("\nTempo de {fase}: ")), "{texto}");
    }
}

#[test]
fn a_raiz_sai_com_nome_nas_areas_comuns() {
    let texto = Diagnostico { areas_comuns: vec![(String::new(), 80)], ..Diagnostico::default() }.texto();
    assert!(texto.contains("\n  (raiz)  (usada por 80% das pastas)\n"), "{texto}");
}

#[test]
fn projeto_sem_linguagem_suportada() {
    let t = Tmp::new("orq-saude", "sem-linguagem");
    write(&t.0, "src/a.txt", "x");
    write(&t.0, "leia.md", "x");
    let r = analisar(&t.0, &Config::default());
    assert!(!r.linguagem_suportada);
    assert!(r.violacoes.is_empty());
    assert_eq!(r.diagnostico.arquivos_lidos, 0);
}

#[test]
fn pasta_que_nao_existe_e_erro() {
    let t = Tmp::new("orq-saude", "sem-pasta");
    assert!(Analisador::novo(t.0.join("nada")).analisar(&Config::default(), |_, _| {}).is_err());
}

/// O projeto Go do incremental, num repositório: o `ls-files` continua listando o rastreado que foi apagado da pasta.
fn repositorio(tag: &str) -> Tmp {
    let t = Tmp::new("orq-saude", tag);
    git(&t.0, &["init", "-q"]);
    identity(&t.0);
    write(&t.0, "go.mod", "module ex.com/app\n");
    write(&t.0, "a/a.go", "package a\nimport \"ex.com/app/b\"\n");
    write(&t.0, "b/b.go", "package b\n");
    write(&t.0, "c/c.go", "package c\n");
    commit_all(&t.0, "base");
    t
}

#[test]
fn segunda_analise_so_rele_o_que_mudou() {
    let t = repositorio("incremental");
    let mut analisador = Analisador::novo(&t.0);
    let config = Config { limite: 0, ..Config::default() };
    let mut avisos = Vec::new();
    let r = analisador.analisar(&config, |lidos, total| avisos.push((lidos, total))).unwrap();
    assert_eq!(r.diagnostico.arquivos_lidos, 4, "três .go e o go.mod");
    assert_eq!(avisos, [(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]);
    assert_eq!(caminhos(&r), ["a"]);

    let igual = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(igual.diagnostico.arquivos_lidos, 0);
    assert_eq!(igual.violacoes, r.violacoes);

    write(&t.0, "c/c.go", "package c\nimport \"ex.com/app/a\"\n");
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(r.diagnostico.arquivos_lidos, 1);
    assert_eq!(caminhos(&r), ["a", "c"]);

    // O go.mod mudou: só ele é relido, e a resolução de todos muda com ele.
    write(&t.0, "go.mod", "module ex.com/outro-nome\n");
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!(r.diagnostico.arquivos_lidos, 1);
    assert!(r.violacoes.is_empty());
}

#[test]
fn arquivo_apagado_leva_as_suas_dependencias() {
    let t = repositorio("apagado");
    let mut analisador = Analisador::novo(&t.0);
    let config = Config { limite: 0, ..Config::default() };
    assert_eq!(analisador.analisar(&config, |_, _| {}).unwrap().diagnostico.dependencias_resolvidas, 1);
    std::fs::remove_file(t.0.join("a/a.go")).unwrap();
    let r = analisador.analisar(&config, |_, _| {}).unwrap();
    assert_eq!((r.diagnostico.arquivos_lidos, r.diagnostico.dependencias_resolvidas, r.diagnostico.arquivos_analisados), (0, 0, 2));
    assert!(r.violacoes.is_empty());
    assert!(r.diagnostico.pulados.is_empty(), "apagado não é pulado");
}
