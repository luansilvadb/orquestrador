//! POLIR: o que o Clippy sabe trocar por algo que faz o mesmo com menos trabalho para a máquina. Só as regras de desempenho em
//! que a troca é certa; as de estilo ficam de fora.
use super::caminho::juntar;
use super::ferramenta::{executar, Ferramenta};
use super::{de_terceiros, e_de_teste, Etapa, Item, Lugar};
use crate::proc;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// A primeira vez compila as dependências do projeto.
const PRAZO: Duration = Duration::from_secs(10 * 60);

/// Cada regra e a troca que ela pede. As do grupo `perf` do Clippy 0.1.100 e três de fora dele, que também só tiram alocação.
const REGRAS: [(&str, &str); 41] = [
    ("format_push_string", "push_str(&format!(…)) → write!"),
    ("assigning_clones", "a = b.clone() → a.clone_from(&b)"),
    ("needless_collect", "collect() que só é percorrido → o próprio iterador"),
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

#[derive(Deserialize)]
struct Projeto {
    workspace_root: PathBuf,
    target_directory: PathBuf,
}

/// Uma linha da saída do Cargo; só as do compilador têm `message`.
#[derive(Deserialize)]
struct Linha {
    message: Option<Aviso>,
}

#[derive(Deserialize)]
struct Aviso {
    code: Option<Codigo>,
    spans: Vec<Trecho>,
}

#[derive(Deserialize)]
struct Codigo {
    code: String,
}

#[derive(Deserialize)]
struct Trecho {
    /// Relativo à raiz do workspace.
    file_name: String,
    line_start: u32,
    is_primary: bool,
}

/// O que o Clippy acha no projeto do `Cargo.toml` de `raiz`. Compila numa pasta própria dentro da `target` do projeto: na do
/// usuário, um esperaria o outro, e os dois recompilariam o que o outro fez.
pub(super) fn rodar(dir: &Path, raiz: &str, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let manifesto = dir.join(juntar(raiz, "Cargo.toml"));
    let cargo = |args: &[&str]| {
        let mut cmd = proc::quiet("cargo");
        // Sem isto, o rustup baixaria sozinho a versão de Rust que o projeto pede.
        cmd.env("RUSTUP_AUTO_INSTALL", "0").current_dir(dir.join(raiz)).args(args).arg("--manifest-path").arg(&manifesto);
        cmd
    };
    let saida = executar(cargo(&["metadata", "--no-deps", "--offline", "--format-version", "1"]), "Cargo", PRAZO)?;
    let projeto: Projeto = serde_json::from_slice(&saida.out).map_err(|_| motivo(&saida.err))?;

    let destino = projeto.target_directory.join("saude");
    // O projeto pode não ignorar a `target` dele: esta parte se ignora sozinha, e não aparece no Git.
    std::fs::create_dir_all(&destino).and_then(|()| std::fs::write(destino.join(".gitignore"), "*\n")).map_err(|e| format!("não deu para gravar em {} ({e})", destino.display()))?;
    let mut cmd = cargo(&["clippy", "--workspace", "--no-deps", "--locked", "--message-format=json"]);
    // Metade dos núcleos: o usuário segue trabalhando.
    let nucleos = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    cmd.arg("--target-dir").arg(destino).arg(format!("-j{nucleos}"));
    // Com o teto em aviso, o projeto que proíbe avisos não deixa de compilar por causa destes.
    cmd.args(["--", "--cap-lints=warn", "-Aclippy::all"]).args(REGRAS.iter().map(|(regra, _)| format!("-Wclippy::{regra}")));
    let saida = rodar_clippy(cmd)?;
    Ok(ler(&saida, |arquivo| {
        let arquivo = projeto.workspace_root.join(arquivo);
        let arquivo = arquivo.strip_prefix(dir).ok()?.to_str()?.replace('\\', "/");
        arquivos.binary_search(&arquivo).is_ok().then_some(arquivo)
    }))
}

fn rodar_clippy(cmd: Command) -> Result<Vec<u8>, String> {
    let saida = executar(cmd, "Clippy", PRAZO)?;
    if saida.status.success() { Ok(saida.out) } else { Err(motivo(&saida.err)) }
}

/// Por que o Cargo falhou, em poucas palavras.
fn motivo(erro: &[u8]) -> String {
    let erro = String::from_utf8_lossy(erro);
    let tem = |trecho: &str| erro.contains(trecho);
    if tem("no such command: `clippy`") || tem("cargo-clippy") {
        "o Clippy não está instalado".into()
    } else if tem("--locked") {
        "o Cargo.lock está desatualizado".into()
    } else if tem("could not compile") {
        "o projeto não compila".into()
    } else {
        let linha = erro.lines().find_map(|l| l.strip_prefix("error: ")).unwrap_or("sem explicação");
        format!("o Cargo falhou ({})", linha.trim_end_matches('.'))
    }
}

/// As tarefas da saída do Cargo, na ordem dos arquivos. `caminho` acerta o de cada uma, e `None` é o que não é do projeto.
fn ler(saida: &[u8], caminho: impl Fn(&str) -> Option<String>) -> Vec<Item> {
    // O mesmo arquivo compila na biblioteca e nos testes dela, e o aviso vem uma vez de cada.
    let mut vistos = HashSet::new();
    let mut itens: Vec<Item> = saida
        .split(|&b| b == b'\n')
        .filter_map(|linha| {
            let aviso = serde_json::from_slice::<Linha>(linha).ok()?.message?;
            let codigo = aviso.code?.code;
            let (_, troca) = REGRAS.iter().find(|(regra, _)| codigo.strip_prefix("clippy::") == Some(regra))?;
            let trecho = aviso.spans.into_iter().find(|t| t.is_primary)?;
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
            aviso("clippy::format_push_string", "src\\\\a.rs", 9),
            aviso("clippy::format_push_string", "src\\\\a.rs", 9),
            aviso("clippy::format_push_string", "tests\\\\t.rs", 1),
            aviso("clippy::too_many_lines", "src\\\\a.rs", 2),
            aviso("dead_code", "src\\\\a.rs", 3),
            r#"{"message":{"code":null,"spans":[]}}"#.to_string(),
            r#"{"reason":"build-finished","success":true}"#.to_string(),
        ];
        let itens = ler(saida.join("\n").as_bytes(), |a| Some(a.replace('\\', "/")));
        let linhas: Vec<String> = itens.iter().map(Item::linha).collect();
        assert_eq!(linhas, ["POLIR        push_str(&format!(…)) → write! · src/a.rs:9", "POLIR        comparar com um valor criado → comparar com a referência · src/b.rs:7"]);
    }

    #[test]
    fn o_motivo_da_falha_cabe_numa_linha() {
        assert_eq!(motivo(b"error: no such command: `clippy`\n"), "o Clippy n\u{e3}o est\u{e1} instalado");
        assert_eq!(motivo(b"error[E0425]: x\nerror: could not compile `a` (lib) due to 1 previous error\n"), "o projeto n\u{e3}o compila");
        let trava = b"error: cannot update the lock file D:\\a\\Cargo.lock because --locked was passed to prevent this\n";
        assert_eq!(motivo(trava), "o Cargo.lock est\u{e1} desatualizado");
        assert_eq!(motivo(b"error: failed to parse manifest.\n"), "o Cargo falhou (failed to parse manifest)");
    }
}
