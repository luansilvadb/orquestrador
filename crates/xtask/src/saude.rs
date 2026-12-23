//! A rota Saúde sem interface: `cargo xtask saude` relata uma pasta, `cargo xtask medir saude` mede o motor.
//! A medição recompila o `xtask` em release e roda num processo à parte: o `cargo xtask` é de debug, o que falsearia o
//! tempo, e a memória tem de ser só a da análise.
use crate::medir::{git, mediana, win};
use orquestrador_core::ide::saude::{com_funcoes, diagnostico_das_funcoes, texto_para_chat, Analisador, Config, Historico, Referencia, Resultado};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const USO: &str = "uso: cargo xtask saude <pasta> [--limite N] [--corte N] [--excluir <pasta>]...";
const USO_MEDIR: &str = "uso: cargo xtask medir saude <pasta> [--limite N] [--corte N] [--excluir <pasta>]... [--repeticoes N] [--alterar <arquivo>]";
const MB: f64 = 1024. * 1024.;
/// Rodadas de cada tipo (sem mudança, com um arquivo alterado) para a mediana.
const RODADAS: usize = 5;
/// Metas em 10 mil arquivos, em ms.
const META_PRIMEIRA: f64 = 3000.;
const META_SEM_MUDANCA: f64 = 150.;
/// Extensões em que há um arquivo para alterar.
const CODIGO: [&str; 10] = ["rs", "go", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

#[derive(Debug, PartialEq)]
struct Opcoes {
    pasta: PathBuf,
    config: Config,
    /// Os limites pedidos; sem eles, `saude` usa os automáticos, como a tela.
    limite: Option<usize>,
    corte: Option<usize>,
    repeticoes: usize,
    /// Relativo à pasta; sem ele, o do meio da lista.
    alterar: Option<String>,
    /// Interno: já é o processo de release, que mede em vez de compilar.
    neste_processo: bool,
}

fn opcoes(args: &[String], medicao: bool) -> Result<Opcoes, String> {
    let uso = if medicao { USO_MEDIR } else { USO };
    let mut pasta = None;
    let mut o = Opcoes { pasta: PathBuf::new(), config: Config::default(), limite: None, corte: None, repeticoes: 3, alterar: None, neste_processo: false };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        // Um valor começado por "--" é a opção seguinte: o desta foi esquecido.
        let mut v = || it.next().filter(|v| !v.starts_with("--")).cloned().ok_or(format!("{a} sem valor\n{uso}"));
        let n = |s: String| s.parse::<usize>().map_err(|_| format!("{a}: número inválido\n{uso}"));
        match a.as_str() {
            "--limite" => {
                o.config.limite = n(v()?)?;
                o.limite = Some(o.config.limite);
            }
            "--corte" => {
                o.config.corte = n(v()?)?;
                o.corte = Some(o.config.corte);
            }
            "--excluir" => o.config.excluidas.push(v()?),
            "--repeticoes" if medicao => o.repeticoes = n(v()?)?.max(1),
            "--alterar" if medicao => o.alterar = Some(dentro(v()?)?),
            "--neste-processo" if medicao => o.neste_processo = true,
            _ if a.starts_with('-') => return Err(format!("opção desconhecida: {a}\n{uso}")),
            _ if pasta.is_some() => return Err(format!("só uma pasta: {a} sobrou\n{uso}")),
            _ => pasta = Some(PathBuf::from(a)),
        }
    }
    o.pasta = pasta.ok_or(format!("falta a pasta\n{uso}"))?;
    Ok(o)
}

/// Recusa caminho absoluto ou com "..": juntado à cópia, ele alteraria um arquivo fora dela.
fn dentro(rel: String) -> Result<String, String> {
    let ok = Path::new(&rel).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    ok.then_some(rel).ok_or("--alterar: o arquivo é relativo à pasta, sem \"..\"".into())
}

/// Caminho absoluto, para "." ter nome no relatório. Conferida aqui, porque o erro do motor para o que não é pasta é o
/// `fatal:` cru do Git.
fn absoluta(pasta: &Path) -> Result<PathBuf, String> {
    let pasta = std::path::absolute(pasta).map_err(|e| format!("{}: {e}", pasta.display()))?;
    if !pasta.is_dir() {
        return Err(format!("{} não é uma pasta", pasta.display()));
    }
    Ok(pasta)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let o = opcoes(args, false)?;
    let pasta = absoluta(&o.pasta)?;
    let (r, _) = Analisador::novo(&pasta).analisar_com_medida(o.limite, &o.config.excluidas, |_, _| {})?;
    if !r.linguagem_suportada {
        println!("Nenhum arquivo de linguagem suportada: não há o que medir.");
    }
    let mut historico = Historico::novo(&pasta);
    let mudancas = match o.corte {
        Some(corte) => historico.cruzar(&r.complexas, corte).map(|m| (corte, m)),
        None => historico.cruzar_calibrado(&r.complexas, r.violacoes.iter().map(|m| m.caminho.clone()).collect()),
    };
    let config = Config { limite: r.limite, corte: mudancas.as_ref().map_or(o.config.corte, |m| m.0), excluidas: o.config.excluidas };
    let mudancas = mudancas.map(|m| m.1);
    let funcoes = mudancas.as_ref().map_or(&[][..], |m| &m.funcoes);
    print!("{}", texto_para_chat(&pasta, &config, &com_funcoes(&r.violacoes, funcoes)));
    let de = |pedido: Option<usize>| if pedido.is_some() { "pedido" } else { "automático" };
    println!("\nLimites: {} áreas ({}); complexidade × mudança a partir de {} ({})", config.limite, de(o.limite), config.corte, de(o.corte));
    print!("\nDiagnóstico\n{}", r.diagnostico.texto());
    print!("{}", diagnostico_das_funcoes(r.complexas.len(), mudancas.as_ref()));
    Ok(())
}

pub fn medir(root: &Path, args: &[String]) -> Result<(), String> {
    let o = opcoes(args, true)?;
    if o.neste_processo {
        return medir_aqui(&o);
    }
    // Pasta errada se descobre antes de compilar.
    absoluta(&o.pasta)?;
    let exe = exe_release(root)?;
    let s = Command::new(&exe)
        .args(["medir", "saude"])
        .args(args)
        .arg("--neste-processo")
        .status()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    s.success().then_some(()).ok_or(format!("medição falhou ({s})"))
}

fn exe_release(root: &Path) -> Result<PathBuf, String> {
    let base = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or(root.join("target"));
    let dir = base.join("medir");
    println!("build: xtask em release em {}", dir.display());
    let s = Command::new(std::env::var("CARGO").unwrap_or("cargo".into()))
        .args(["build", "--release", "-p", "xtask"])
        .env("CARGO_TARGET_DIR", &dir)
        .current_dir(root)
        .status()
        .map_err(|e| e.to_string())?;
    if !s.success() {
        return Err(format!("build falhou ({s})"));
    }
    Ok(dir.join("release/xtask.exe"))
}

/// Uma análise como a da tela, com o que a referência compara, e o tempo dela em ms.
fn cronometrar(a: &mut Analisador, config: &Config) -> Result<(f64, Resultado), String> {
    let t = Instant::now();
    let (r, _) = a.analisar_com_medida(Some(config.limite), &config.excluidas, |_, _| {})?;
    Ok((t.elapsed().as_secs_f64() * 1000., r))
}

fn fases(r: &Resultado) -> String {
    let fases: Vec<String> = r.diagnostico.tempos.iter().map(|(fase, t)| format!("{fase} {:.0}", t.as_secs_f64() * 1000.)).collect();
    fases.join(", ")
}

/// Primeira análise de um analisador novo e as rodadas sem mudança depois dela.
struct Parada {
    analisador: Analisador,
    primeira: f64,
    sem_mudanca: Vec<f64>,
    /// O máximo de arquivos relidos numa rodada "sem mudança": acima de zero, alguém mexeu na pasta durante a medição.
    relidos: usize,
    resumo: String,
    fases_primeira: String,
    fases_sem_mudanca: String,
}

fn parada(pasta: &Path, config: &Config) -> Result<Parada, String> {
    let mut analisador = Analisador::novo(pasta);
    let (primeira, r) = cronometrar(&mut analisador, config)?;
    let d = &r.diagnostico;
    let resumo = format!(
        "{} arquivos de código, {} lidos, {} dependências, {} módulos na lista",
        d.arquivos_analisados, d.arquivos_lidos, d.dependencias_resolvidas, r.violacoes.len()
    );
    let fases_primeira = fases(&r);
    drop(r);
    let (mut sem_mudanca, mut relidos, mut fases_sem_mudanca) = (Vec::new(), 0, String::new());
    for _ in 0..RODADAS {
        let (ms, r) = cronometrar(&mut analisador, config)?;
        sem_mudanca.push(ms);
        relidos = relidos.max(r.diagnostico.arquivos_lidos);
        fases_sem_mudanca = fases(&r);
    }
    Ok(Parada { analisador, primeira, sem_mudanca, relidos, resumo, fases_primeira, fases_sem_mudanca })
}

/// O tempo em ms do que a tela faz depois da análise, cada um na primeira vez e na rodada seguinte, sem commit nem mudança.
struct Depois {
    comparar: [f64; 2],
    cruzar: [f64; 2],
}

/// A comparação com uma referência que só vive na memória e a complexidade × mudança num histórico novo.
fn depois(pasta: &Path, o: &Opcoes) -> Result<(Depois, Historico), String> {
    let (r, medida) = Analisador::novo(pasta).analisar_com_medida(Some(o.config.limite), &o.config.excluidas, |_, _| {})?;
    let mut historico = Historico::novo(pasta);
    let mut referencia = Referencia::nova(pasta, None);
    let mut comparar = || {
        let t = Instant::now();
        referencia.comparar(&medida, &historico);
        t.elapsed().as_secs_f64() * 1000.
    };
    let comparar = [comparar(), comparar()];
    let mut tempo = || {
        let t = Instant::now();
        historico.cruzar(&r.complexas, o.config.corte).map_err(|e| e.texto())?;
        Ok::<f64, String>(t.elapsed().as_secs_f64() * 1000.)
    };
    let cruzar = [tempo()?, tempo()?];
    Ok((Depois { comparar, cruzar }, historico))
}

fn medir_aqui(o: &Opcoes) -> Result<(), String> {
    let pasta = absoluta(&o.pasta)?;
    let pid = std::process::id();
    let memoria = || win::memoria(pid).ok_or("não foi possível ler a memória do processo");
    let picos = || win::picos(pid).ok_or("não foi possível ler a memória do processo");
    let privada_antes = memoria()?.0;

    // A memória é lida aqui, antes que a cópia e as repetições mexam no processo.
    let p = parada(&pasta, &o.config)?;
    let (privada, ws) = memoria()?;
    let (pico_ws, pico_privada) = picos()?;
    let Parada { analisador, primeira, mut sem_mudanca, mut relidos, resumo, fases_primeira, fases_sem_mudanca } = p;
    drop(analisador);
    println!("pasta: {}\n{resumo}", pasta.display());

    let (primeiro, historico) = depois(&pasta, o)?;
    let mut seguintes = vec![primeiro];
    let com_historico = memoria()?.0;
    drop(historico);
    let alterado = com_um_alterado(&pasta, o)?;
    let (pico_ws_fim, pico_privada_fim) = picos()?;

    let mut primeiras = vec![primeira];
    for _ in 1..o.repeticoes {
        let p = parada(&pasta, &o.config)?;
        primeiras.push(p.primeira);
        sem_mudanca.extend(p.sem_mudanca);
        relidos = relidos.max(p.relidos);
        seguintes.push(depois(&pasta, o)?.0);
    }

    let meta = |valor: f64, meta: f64| format!("meta em 10 mil arquivos: até {meta:.0} ms, {}", if valor <= meta { "ok" } else { "FALHOU" });
    let m = mediana(&mut primeiras.clone());
    println!("\nprimeira análise: {m:.0} ms (mediana de {primeiras:.0?}); {}", meta(m, META_PRIMEIRA));
    println!("  fases (ms): {fases_primeira}");
    let m = mediana(&mut sem_mudanca);
    println!("rodada sem mudança: {m:.0} ms (mediana de {}); {}", sem_mudanca.len(), meta(m, META_SEM_MUDANCA));
    println!("  fases (ms): {fases_sem_mudanca}");
    if relidos > 0 {
        println!("  ATENÇÃO: a pasta mudou durante a medição (até {relidos} arquivos relidos numa rodada \"sem mudança\")");
    }
    let Alterado { arquivo, mut tempos, mut sem_mudanca, analisados, fases } = alterado;
    println!("rodada com 1 arquivo alterado: {:.0} ms (mediana de {tempos:.0?})", mediana(&mut tempos));
    println!(
        "  sem mudança, na mesma cópia: {:.0} ms (a cópia fica em {}; a variável TMP muda o lugar)",
        mediana(&mut sem_mudanca),
        std::env::temp_dir().display()
    );
    println!("  fases (ms): {fases}");
    println!("  arquivo alterado, numa cópia com {analisados} arquivos de código: {arquivo}");
    let tempos = |qual: fn(&Depois) -> [f64; 2]| {
        let (primeiros, repetidos): (Vec<f64>, Vec<f64>) = seguintes.iter().map(|d| qual(d).into()).unzip();
        (mediana(&mut primeiros.clone()), primeiros, mediana(&mut repetidos.clone()))
    };
    let (m, todos, repetida) = tempos(|d| d.comparar);
    println!("comparação com a referência, à parte e depois da análise: {m:.0} ms (mediana de {todos:.0?})");
    println!("  sem commit nem mudança: {repetida:.0} ms");
    let (m, todos, repetida) = tempos(|d| d.cruzar);
    println!("complexidade × mudança, depois dela: {m:.0} ms (mediana de {todos:.0?})");
    println!("  sem commit nem mudança: {repetida:.0} ms");
    println!("  retida com o histórico vivo: {:.0} MB privados a mais que no começo", com_historico.saturating_sub(privada_antes) as f64 / MB);
    println!("pico de memória (working set / privada): {:.0} / {:.0} MB", pico_ws as f64 / MB, pico_privada as f64 / MB);
    println!("  com as rodadas de 1 arquivo alterado: {:.0} / {:.0} MB", pico_ws_fim as f64 / MB, pico_privada_fim as f64 / MB);
    println!(
        "retida com o analisador vivo: {:.0} MB privados a mais que no começo; working set de {:.0} MB",
        privada.saturating_sub(privada_antes) as f64 / MB,
        ws as f64 / MB
    );
    Ok(())
}

// ---------------------------------------------------------------- a cópia temporária

/// A pasta da cópia, apagada ao sair, com erro ou sem.
struct Temporaria(PathBuf);

impl Drop for Temporaria {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("não foi possível apagar {}: {e}", self.0.display());
        }
    }
}

struct Alterado {
    arquivo: String,
    tempos: Vec<f64>,
    /// A rodada sem mudança na própria cópia: é a referência, porque a pasta temporária pode listar mais devagar.
    sem_mudanca: Vec<f64>,
    analisados: usize,
    fases: String,
}

/// Copia a pasta, analisa a cópia e cronometra as rodadas sem mudança e depois de cada alteração de um arquivo dela.
fn com_um_alterado(pasta: &Path, o: &Opcoes) -> Result<Alterado, String> {
    let copia = std::env::temp_dir().join(format!("orq-medir-saude-{}", std::process::id()));
    std::fs::create_dir(&copia).map_err(|e| format!("{}: {e}", copia.display()))?;
    let copia = Temporaria(copia);
    let arquivos = copiar(pasta, &copia.0)?;
    let arquivo = match &o.alterar {
        Some(a) => a.clone(),
        None => do_meio(&arquivos, &o.config.excluidas).ok_or("nenhum arquivo de código para alterar")?,
    };
    let mut analisador = Analisador::novo(&copia.0);
    cronometrar(&mut analisador, &o.config)?;
    let mut sem_mudanca = Vec::new();
    for _ in 0..RODADAS {
        sem_mudanca.push(cronometrar(&mut analisador, &o.config)?.0);
    }
    let (mut tempos, mut analisados, mut ultimas) = (Vec::new(), 0, String::new());
    for k in 1..=RODADAS {
        acrescentar(&copia.0.join(&arquivo), k)?;
        let (ms, r) = cronometrar(&mut analisador, &o.config)?;
        if r.diagnostico.arquivos_lidos == 0 {
            return Err(format!("{arquivo} não é analisado: escolha outro com --alterar"));
        }
        tempos.push(ms);
        analisados = r.diagnostico.arquivos_analisados;
        ultimas = fases(&r);
    }
    Ok(Alterado { arquivo, tempos, sem_mudanca, analisados, fases: ultimas })
}

/// Copia o que a análise vê e devolve os caminhos, com "/". Num repositório, o que o Git lista (sem o `target`), e a
/// cópia vira um repositório para ser listada do mesmo jeito; fora dele, tudo menos `.git` e `node_modules`.
fn copiar(origem: &Path, destino: &Path) -> Result<Vec<String>, String> {
    let repositorio = origem.join(".git").exists();
    let mut arquivos = Vec::new();
    if repositorio {
        let s = Command::new("git")
            .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
            .current_dir(origem)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !s.status.success() {
            return Err(format!("git ls-files: {}", String::from_utf8_lossy(&s.stderr)));
        }
        arquivos.extend(String::from_utf8_lossy(&s.stdout).split('\0').filter(|p| !p.is_empty()).map(String::from));
    } else {
        percorrer(origem, "", &mut arquivos)?;
    }
    // Link e o que está no índice mas não no disco ficam de fora: alterar um link alteraria o original.
    arquivos.retain(|rel| std::fs::symlink_metadata(origem.join(rel)).is_ok_and(|m| m.is_file()));
    arquivos.sort();
    arquivos.dedup();
    for rel in &arquivos {
        let alvo = destino.join(rel);
        std::fs::create_dir_all(alvo.parent().unwrap_or(destino)).map_err(|e| format!("{rel}: {e}"))?;
        std::fs::copy(origem.join(rel), alvo).map_err(|e| format!("{rel}: {e}"))?;
    }
    if repositorio {
        git(destino, &["init", "-q"])?;
        git(destino, &["-c", "core.longpaths=true", "add", "-A", "-f"])?;
    }
    Ok(arquivos)
}

fn percorrer(raiz: &Path, pasta: &str, achados: &mut Vec<String>) -> Result<(), String> {
    for e in std::fs::read_dir(raiz.join(pasta)).map_err(|e| format!("{pasta}: {e}"))? {
        let e = e.map_err(|e| format!("{pasta}: {e}"))?;
        let nome = e.file_name().to_string_lossy().into_owned();
        let tipo = e.file_type().map_err(|e| format!("{pasta}/{nome}: {e}"))?;
        let rel = if pasta.is_empty() { nome.clone() } else { format!("{pasta}/{nome}") };
        if tipo.is_dir() && nome != ".git" && nome != "node_modules" {
            percorrer(raiz, &rel, achados)?;
        } else if tipo.is_file() {
            achados.push(rel);
        }
    }
    Ok(())
}

/// O arquivo de código do meio da lista (em ordem), fora das pastas excluídas.
fn do_meio(arquivos: &[String], excluidas: &[String]) -> Option<String> {
    let prefixos: Vec<String> = excluidas.iter().map(|p| format!("{}/", p.replace('\\', "/").trim_end_matches('/'))).collect();
    let codigo: Vec<&String> = arquivos
        .iter()
        .filter(|a| a.rsplit_once('.').is_some_and(|(_, e)| CODIGO.contains(&e)) && !prefixos.iter().any(|p| a.starts_with(p)))
        .collect();
    codigo.get(codigo.len() / 2).map(|a| a.to_string())
}

/// Uma função nova no fim do arquivo, na sintaxe dele.
fn acrescentar(arquivo: &Path, k: usize) -> Result<(), String> {
    use std::io::Write;
    let funcao = match arquivo.extension().and_then(|e| e.to_str()) {
        Some("rs") => format!("\nfn medicao_temporaria_{k}() {{}}\n"),
        Some("go") => format!("\nfunc medicaoTemporaria{k}() {{}}\n"),
        _ => format!("\nfunction medicaoTemporaria{k}() {{}}\n"),
    };
    let mut f = std::fs::File::options().append(true).open(arquivo).map_err(|e| format!("{}: {e}", arquivo.display()))?;
    f.write_all(funcao.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn args(linha: &str) -> Vec<String> {
        linha.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn pasta_limite_e_varias_exclusoes() {
        let o = opcoes(&args("proj --limite 3 --excluir vendor --excluir a/b/"), false).unwrap();
        assert_eq!(o.pasta, PathBuf::from("proj"));
        assert_eq!(o.config, Config { limite: 3, excluidas: vec!["vendor".into(), "a/b/".into()], ..Config::default() });
        assert_eq!((o.limite, o.corte), (Some(3), None));
        assert_eq!(opcoes(&args("proj"), false).unwrap().config, Config::default());
    }

    #[test]
    fn recusa_o_que_nao_entende() {
        for linha in ["", "--limite 3", "a b", "a --limite", "a --limite x", "a --excluir --limite 3", "a --nada"] {
            assert!(opcoes(&args(linha), false).is_err(), "{linha}");
        }
        // As opções da medição não valem no relatório.
        for linha in ["a --repeticoes 2", "a --alterar x.rs", "a --neste-processo"] {
            assert!(opcoes(&args(linha), false).is_err(), "{linha}");
        }
    }

    #[test]
    fn opcoes_da_medicao() {
        let o = opcoes(&args("p --repeticoes 0 --alterar src/lib.rs --neste-processo"), true).unwrap();
        assert_eq!((o.repeticoes, o.alterar.as_deref(), o.neste_processo), (1, Some("src/lib.rs"), true));
        let o = opcoes(&args("p"), true).unwrap();
        assert_eq!((o.repeticoes, o.alterar, o.neste_processo), (3, None, false));
    }

    #[test]
    fn alterar_nao_sai_da_copia() {
        for rel in ["../x.rs", "a/../../x.rs", "C:/x.rs", "/x.rs", r"\x.rs"] {
            assert!(opcoes(&["p".into(), "--alterar".into(), rel.into()], true).is_err(), "{rel}");
        }
    }

    #[test]
    fn altera_o_arquivo_de_codigo_do_meio_fora_das_excluidas() {
        let arquivos: Vec<String> = ["a.rs", "b.md", "c.go", "d.ts", "vendor/e.rs", "vendor/f.rs"].map(String::from).to_vec();
        assert_eq!(do_meio(&arquivos, &["vendor".into()]).as_deref(), Some("c.go"));
        assert_eq!(do_meio(&["b.md".to_string()], &[]), None);
    }
}
