//! POLIR: o que o Clippy sabe trocar por algo que faz o mesmo com menos trabalho para a máquina. Só as regras de desempenho em
//! que a troca é certa; as de estilo ficam de fora.
use super::cargo::{self, Projeto};
use super::ferramenta::Ferramenta;
use super::{de_terceiros, e_de_teste, Etapa, Item, Lugar};
use std::collections::HashSet;
use std::path::Path;

/// Cada regra e a troca que ela pede: as do grupo `perf` do Clippy 0.1.100. De fora dele não entra nenhuma: o que elas poupam
/// não se percebe, e a troca deixa o código pior de ler.
const REGRAS: [(&str, &str); 38] = [
    ("box_collection", "Box<Vec<…>> → Vec<…>"),
    ("boxed_local", "Box que não sai da função → o valor"),
    ("cloned_ref_to_slice_refs", "&[x.clone()] → slice::from_ref(&x)"),
    ("cmp_owned", "comparar com um valor criado → comparar com a referência"),
    ("collapsible_str_replace", "replace seguidos → um replace só"),
    ("double_ended_iterator_last", "last() → next_back()"),
    ("drain_collect", "drain(..).collect() → mem::take"),
    ("expect_fun_call", "expect(&format!(…)) → unwrap_or_else"),
    ("extend_with_drain", "extend(x.drain(..)) → append(&mut x)"),
    ("format_in_format_args", "format! dentro de format! → um só"),
    ("iter_overeager_cloned", "cloned() cedo demais → cloned() no fim"),
    ("large_const_arrays", "const grande → static"),
    ("large_enum_variant", "variante grande demais no enum → Box nela"),
    ("manual_clear", "truncate(0) → clear()"),
    ("manual_contains", "iter().any(…) → contains"),
    ("manual_ignore_case_cmp", "comparar em minúsculas → eq_ignore_ascii_case"),
    ("manual_memcpy", "laço que copia → copy_from_slice"),
    ("manual_retain", "filter e collect na mesma coleção → retain"),
    ("manual_str_repeat", "repeat_n(…).collect() → str::repeat"),
    ("manual_try_fold", "fold que carrega um Result → try_fold"),
    ("map_entry", "contains_key e insert → entry"),
    ("missing_const_for_thread_local", "thread_local! → com const { … }"),
    ("missing_spin_loop", "espera ocupada → spin_loop()"),
    ("readonly_write_lock", "write() que só lê → read()"),
    ("redundant_allocation", "ponteiro dentro de ponteiro → um só"),
    ("redundant_iter_cloned", "cloned() à toa → sem ele"),
    ("regex_creation_in_loops", "Regex criada no laço → criada fora dele"),
    ("replace_box", "Box novo no lugar do velho → gravar no que já existe"),
    ("result_large_err", "erro grande demais no Result → Box nele"),
    ("sliced_string_as_bytes", "s[a..b].as_bytes() → &s.as_bytes()[a..b]"),
    ("slow_vector_initialization", "Vec criado e preenchido depois → vec![0; n]"),
    ("to_string_in_format_args", "to_string() dentro de format! → sem ele"),
    ("unbuffered_bytes", "bytes() sem buffer → BufReader"),
    ("unnecessary_to_owned", "to_owned() à toa → a referência"),
    ("useless_borrows_in_formatting", "& à toa no format! → sem ele"),
    ("useless_vec", "vec![…] que não cresce → [ … ]"),
    ("vec_init_then_push", "Vec::new() e push seguidos → vec![…]"),
    ("waker_clone_wake", "waker.clone().wake() → wake_by_ref()"),
];

/// O que o Clippy acha no projeto do `Cargo.toml` de `raiz`.
pub(super) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let pasta = dir.join(raiz);
    let projeto = Projeto::de(&pasta)?;
    let saida = cargo::compilar(&pasta, &projeto.destino()?, "clippy", |cmd| {
        // Com o teto em aviso, o projeto que proíbe avisos não deixa de compilar por causa destes.
        cmd.args(["--no-deps", "--", "--cap-lints=warn", "-Aclippy::all"]).args(REGRAS.iter().map(|(regra, _)| format!("-Wclippy::{regra}")));
    })?;
    Ok(ler(&saida, |arquivo| {
        let arquivo = projeto.workspace_root.join(arquivo);
        let arquivo = arquivo.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/");
        arquivos.binary_search(&arquivo).is_ok().then_some(arquivo)
    }))
}

/// As tarefas da saída do Cargo, na ordem dos arquivos. `caminho` acerta o de cada uma, e `None` é o que não é do projeto.
fn ler(saida: &[u8], caminho: impl Fn(&str) -> Option<String>) -> Vec<Item> {
    // O mesmo arquivo compila na biblioteca e nos testes dela, e o aviso vem uma vez de cada.
    let mut vistos = HashSet::new();
    let mut itens: Vec<Item> = cargo::avisos(saida)
        .filter_map(|aviso| {
            let (_, troca) = REGRAS.iter().find(|(regra, _)| aviso.codigo().strip_prefix("clippy::") == Some(regra))?;
            let trecho = aviso.trecho()?;
            let arquivo = caminho(&trecho.file_name).filter(|a| !de_terceiros(a) && !e_de_teste(a))?;
            let lugares = vec![Lugar { arquivo, linha: trecho.line_start }];
            Some(Item { etapa: Etapa::Polir, nome: troca.to_string(), lugares, nota: String::new(), ferramenta: Some(Ferramenta::Clippy) })
        })
        .filter(|item| vistos.insert(item.clone()))
        .collect();
    itens.sort_by(|a, b| (&a.lugares[0].arquivo, a.lugares[0].linha).cmp(&(&b.lugares[0].arquivo, b.lugares[0].linha)));
    itens
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cada_aviso_vira_a_troca_a_fazer_uma_vez_so() {
        let aviso = |codigo: &str, arquivo: &str, linha: u32| {
            format!(r#"{{"reason":"compiler-message","message":{{"code":{{"code":"{codigo}"}},"level":"warning","spans":[{{"file_name":"{arquivo}","line_start":{linha},"is_primary":true}}]}}}}"#)
        };
        let saida = [
            r#"{"reason":"compiler-artifact","filenames":[]}"#.to_string(),
            aviso("clippy::cmp_owned", "src\\\\b.rs", 7),
            aviso("clippy::useless_vec", "src\\\\a.rs", 9),
            aviso("clippy::useless_vec", "src\\\\a.rs", 9),
            aviso("clippy::useless_vec", "tests\\\\t.rs", 1),
            aviso("clippy::format_push_string", "src\\\\a.rs", 2),
            aviso("dead_code", "src\\\\a.rs", 3),
            r#"{"message":{"code":null,"spans":[]}}"#.to_string(),
            r#"{"reason":"build-finished","success":true}"#.to_string(),
        ];
        let itens = ler(saida.join("\n").as_bytes(), |a| Some(a.replace('\\', "/")));
        let linhas: Vec<String> = itens.iter().map(Item::linha).collect();
        assert_eq!(linhas, ["POLIR        vec![…] que não cresce → [ … ] · src/a.rs:9", "POLIR        comparar com um valor criado → comparar com a referência · src/b.rs:7"]);
    }
}
