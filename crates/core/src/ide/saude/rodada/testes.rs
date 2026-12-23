//! O que cada rodada decide, sem projeto no disco.
use super::super::leitores;
use super::*;

/// Um carimbo qualquer: a escolha não olha para ele, só o leva junto.
fn carimbo() -> Carimbo {
    super::super::leitura::carimbo(std::path::Path::new(env!("CARGO_MANIFEST_DIR")), "Cargo.toml").unwrap()
}

/// De cada lista, os caminhos: ativos, código, páginas e manifestos.
fn escolhidos(presentes: &[&str], referidos: &[&str], excluidas: &[&str]) -> [Vec<String>; 4] {
    let presentes: Vec<(&str, Carimbo)> = presentes.iter().map(|&rel| (rel, carimbo())).collect();
    let referidos = referidos.iter().map(|rel| (rel.to_string(), 2)).collect();
    let excluidas: Vec<String> = excluidas.iter().map(|p| p.to_string()).collect();
    let e = escolher(&leitores(), &referidos, &presentes, &excluidas);
    let caminhos = |lista: Vec<&str>| lista.into_iter().map(String::from).collect();
    [
        caminhos(e.ativos.iter().map(|a| a.0).collect()),
        caminhos(e.codigo.iter().map(|a| a.0).collect()),
        caminhos(e.paginas.iter().map(|a| a.0).collect()),
        caminhos(e.manifestos.iter().map(|a| a.0).collect()),
    ]
}

#[test]
fn cada_arquivo_vai_para_a_lista_dele() {
    let presentes = ["README.md", "a/Cargo.toml", "a/x.rs", "b/package.json", "b/x.ts", "c/go.mod", "c/x.go", "index.html"];
    let [ativos, codigo, paginas, manifestos] = escolhidos(&presentes, &[], &[]);
    assert_eq!(ativos, presentes);
    assert_eq!(codigo, ["a/x.rs", "b/x.ts", "c/x.go"]);
    assert_eq!(paginas, ["index.html"]);
    assert_eq!(manifestos, ["a/Cargo.toml", "b/package.json", "c/go.mod"]);
}

#[test]
fn cada_codigo_leva_o_leitor_da_extensao_e_o_que_ele_ignora_fica_so_nos_ativos() {
    let presentes = [("a/_velho.go", carimbo()), ("a/testdata/y.go", carimbo()), ("a/x.go", carimbo()), ("a/x.rs", carimbo())];
    let leitores = leitores();
    let e = escolher(&leitores, &HashMap::new(), &presentes, &[]);
    let com_leitor: Vec<(&str, &str)> = e.codigo.iter().map(|&(rel, _, i)| (rel, leitores[i].extensoes()[0])).collect();
    assert_eq!(com_leitor, [("a/x.go", "go"), ("a/x.rs", "rs")]);
    assert_eq!(e.ativos.len(), 4);
}

/// A pasta excluída sai de tudo; `gen/` não leva `gerado/`. O manifesto dela só fica se outro manda lê-lo.
#[test]
fn a_pasta_excluida_sai_de_tudo_menos_o_manifesto_que_alguem_estende() {
    let presentes = ["gen/base.json", "gen/i.html", "gen/package.json", "gen/x.ts", "gerado/x.ts", "tsconfig.json"];
    let [ativos, codigo, paginas, manifestos] = escolhidos(&presentes, &[], &["gen/"]);
    assert_eq!(ativos, ["gerado/x.ts", "tsconfig.json"]);
    assert_eq!((codigo, paginas), (vec!["gerado/x.ts".to_string()], vec![]));
    assert_eq!(manifestos, ["tsconfig.json"]);
    let [ativos, _, _, manifestos] = escolhidos(&presentes, &["gen/base.json"], &["gen/"]);
    assert_eq!(manifestos, ["gen/base.json", "tsconfig.json"]);
    assert_eq!(ativos.len(), 2, "lido para resolver, mas não analisado");
}

/// A página é de quem tem código na análise: sem nenhum TypeScript, um HTML não é de ninguém.
#[test]
fn a_pagina_so_entra_com_codigo_do_leitor_dela() {
    assert_eq!(escolhidos(&["a.rs", "index.html"], &[], &[])[2], Vec::<String>::new());
    assert_eq!(escolhidos(&["gen/a.ts", "index.html"], &[], &["gen/"])[2], Vec::<String>::new(), "o código excluído não conta");
    let presentes = ["a.ts", "node_modules/x/i.html", "p/i.html", "p/testdata/i.html", "testdatas/i.html"];
    assert_eq!(escolhidos(&presentes, &[], &[])[2], ["p/i.html", "testdatas/i.html"]);
}

fn lido(codigo: bool, manifesto: bool) -> Atualizacao {
    let mudados = codigo.then(|| "a.rs".to_string()).into_iter().collect();
    Atualizacao { lidos: 0, parte_do_disco: 1., mudados, manifestos_mudados: manifesto.then_some(0).into_iter().collect() }
}

/// As 32 combinações do que há com o que se pede.
#[test]
fn a_analise_anterior_vale_ate_onde_o_que_mudou_deixa() {
    let opcoes = [(Some(10), false), (Some(10), true), (None, false), (None, true)].map(|(limite, com_cruas)| Pedida { limite, com_cruas });
    for tinha in opcoes {
        for agora in opcoes {
            let passo = |codigo, manifesto| decidir(Some(((), tinha)), agora, &lido(codigo, manifesto));
            // Manifesto mudado vence tudo, e código mudado vence o que se pede.
            assert_eq!([passo(false, true), passo(true, true)], [Passo::Completar(Some(())), Passo::Completar(Some(()))]);
            assert_eq!(passo(true, false), Passo::Julgar(()));
            let igual = matches!((tinha.limite == agora.limite, tinha.com_cruas, agora.com_cruas), (true, true, _) | (true, false, false));
            let esperado = if igual { Passo::Repetir(()) } else { Passo::Medir(()) };
            let caso = format!("{:?} {} → {:?} {}", tinha.limite, tinha.com_cruas, agora.limite, agora.com_cruas);
            assert_eq!(passo(false, false), esperado, "{caso}");
        }
    }
}

/// Uma lista de arquivos diferente pode não ter trazido nada para ler (um só foi apagado): mesmo assim se julga do zero.
#[test]
fn sem_analise_que_sirva_comeca_do_zero_mesmo_sem_nada_lido() {
    let agora = Pedida { limite: Some(10), com_cruas: false };
    for (codigo, manifesto) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(decidir::<()>(None, agora, &lido(codigo, manifesto)), Passo::Completar(None));
    }
}
