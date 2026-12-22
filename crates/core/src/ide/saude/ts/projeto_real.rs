//! O motor sobre um projeto real, para validar o leitor fora dos projetos de teste.
use super::fonte::Tipo;
use super::resolucao;
use super::Ts;
use crate::ide::saude::caminho::juntar;
use crate::ide::saude::leitor::{Leitor, Projeto, Resolucao};
use crate::ide::saude::medidas::Alvo;
use crate::ide::saude::testes::nomes;
use crate::ide::saude::{Analisador, Config};
use std::collections::BTreeMap;

/// Só leitura, sobre um projeto real:
/// `$env:ORQ_SAUDE_PROJETO='D:\...'; cargo test --release -p orquestrador-core --lib um_projeto_real -- --ignored --nocapture`.
///
/// Imprime o diagnóstico, as violações, os pares de dependência entre os pacotes do workspace contra o que os
/// `package.json` declaram, e amostras para conferir à mão. Para conferir por fora do motor, com `ORQ_SAUDE_RESOLUCOES`
/// grava num arquivo a resolução de cada import (arquivo, linha, tipo, especificador, resultado, alvo ou motivo) e, com
/// `ORQ_SAUDE_CONASCENCIA`, cada nome e cada chamada de Posição, separados por tabulação.
#[test]
#[ignore = "analisa o projeto de ORQ_SAUDE_PROJETO e imprime o relatório"]
fn um_projeto_real() {
    use std::collections::{BTreeSet, HashMap};
    use std::time::Instant;

    let raiz = std::env::var("ORQ_SAUDE_PROJETO").expect("diga a pasta do projeto em ORQ_SAUDE_PROJETO");
    let mut analisador = Analisador::novo(&raiz);
    let mut rodada = |limite| {
        let inicio = Instant::now();
        let r = analisador.analisar(&Config { limite, ..Config::default() }, |_, _| {}).unwrap();
        (r, inicio.elapsed())
    };
    let (r, primeira) = rodada(10);
    let (segunda, sem_mudanca) = rodada(10);
    // Com limite 0, todo módulo com dependência de fora aparece, e com ele os nomes e as chamadas.
    let (tudo, _) = rodada(0);
    assert_eq!((segunda.diagnostico.arquivos_lidos, &segunda.violacoes), (0, &r.violacoes));
    let d = &r.diagnostico;
    println!("Primeira análise: {} ms; rodada sem mudança: {} ms", primeira.as_millis(), sem_mudanca.as_millis());
    for (fase, tempo) in d.tempos.iter().chain(&segunda.diagnostico.tempos) {
        print!("{fase} {} ms; ", tempo.as_millis());
    }
    println!("\nArquivos analisados: {}; dependências resolvidas: {}", d.arquivos_analisados, d.dependencias_resolvidas);
    println!("Conascência de nome: {:?}; de posição: {:?}", d.conascencia_de_nome, d.conascencia_de_posicao);
    println!("Chamadas descartadas: {}; curingas: {}", d.chamadas_incertas, d.curingas_sem_nomes);
    println!("Pastas com coesão não avaliada: {}; arquivos pulados: {}", d.coesao_nao_avaliada.len(), d.pulados.len());
    println!("Com erro de sintaxe: {} {:?}", d.com_erro_de_sintaxe.len(), d.com_erro_de_sintaxe);

    let mut motivos: BTreeMap<&str, Vec<&crate::ide::saude::NaoResolvido>> = BTreeMap::new();
    for n in &d.nao_resolvidos {
        motivos.entry(&n.motivo).or_default().push(n);
    }
    println!("\nImports resolvidos só até o pacote: {}", d.ate_o_pacote);
    println!("Imports não resolvidos: {}", d.nao_resolvidos.len());
    for (motivo, casos) in &motivos {
        println!("  {} × {motivo}", casos.len());
        for n in casos.iter().step_by((casos.len() / 8).max(1)).take(8) {
            println!("      {}:{}  {}", n.citacao.arquivo, n.citacao.linha, n.citacao.trecho);
        }
    }

    println!("\nViolações (limite 10): {}", r.violacoes.len());
    for m in &r.violacoes {
        let (a, c) = (&m.acoplamento, &m.coesao);
        let marca = |viola| if viola { " VIOLA" } else { "" };
        println!("  {}  acoplamento {}{}  coesão {}{}", m.caminho, a.valor, marca(a.viola), c.valor, marca(c.viola));
        for grupo in c.componentes.iter().filter(|_| c.viola) {
            println!("      grupo: {}", nomes(grupo).join(", "));
        }
    }

    // O que o motor guardou: as arestas e o índice.
    let anterior = analisador.anterior.as_ref().unwrap();
    let presentes: Vec<&str> = anterior.presentes.iter().map(String::as_str).collect();
    let preparados = analisador.manifestos.iter().filter_map(|(rel, g)| Some((rel.clone(), g.leitura.as_ref().ok()?.clone()))).collect();
    let mut projeto = Projeto::novo(presentes.iter().copied(), preparados);
    projeto.guardar_indice(Ts.indexar(&[], &projeto).unwrap());
    let indice = projeto.indice::<resolucao::Indice>().unwrap();

    let membro = |arquivo: &str| indice.membro_de(arquivo);
    // Para cada par, um import que o mostra: um escrito pelo nome, se houver algum, que é o que o resolvedor decidiu.
    let mut achados: BTreeMap<(String, String), String> = BTreeMap::new();
    for julgado in &anterior.julgamentos.codigo {
        for aresta in &julgado.arestas {
            let alvo = match &aresta.alvo {
                Alvo::Arquivos(arquivos) => arquivos[0].clone(),
                Alvo::Pacote(raiz) => juntar(raiz, "package.json"),
                // O que só liga não é dependência entre os pacotes.
                Alvo::SoLiga(_) => continue,
            };
            let (de, para) = (membro(&aresta.citacao.arquivo), membro(&alvo));
            if let (Some(de), Some(para)) = (de, para) {
                if de != para {
                    let c = &aresta.citacao;
                    let relativo = c.trecho.contains("'.") || c.trecho.contains("\".");
                    let jeito = if relativo { "relativo" } else { "pelo nome" };
                    let exemplo = format!("{jeito}  {}:{}  {}", c.arquivo, c.linha, c.trecho);
                    let atual = achados.entry((de, para)).or_insert_with(|| exemplo.clone());
                    if atual.starts_with("relativo") && !relativo {
                        *atual = exemplo;
                    }
                }
            }
        }
    }
    let declarados = indice.declarados_entre_membros();
    let pares: BTreeSet<(String, String)> = achados.keys().cloned().collect();
    println!("\nPares entre pacotes do workspace: achados {}; declarados {}; batem {}", pares.len(), declarados.len(), pares.intersection(&declarados).count());
    println!("Sobram (achados sem declaração; `relativo` é um caminho que sai do pacote):");
    for par in pares.difference(&declarados) {
        println!("  {} -> {}  ({})", par.0, par.1, achados[par]);
    }
    println!("Faltam (declarados sem import achado):");
    let mut nomeados: HashMap<(String, String), Vec<String>> = HashMap::new();
    let mut fora: BTreeMap<String, usize> = BTreeMap::new();
    // Todas as resoluções, para conferir por fora do motor.
    let mut tudo_resolvido = String::new();
    for rel in &presentes {
        let Some(guardado) = analisador.codigo.get(*rel) else { continue };
        let Ok(extraido) = &guardado.leitura else { continue };
        for import in &extraido.imports {
            let (tipo, especificador) = Tipo::decodificar(&import.especificador);
            let resolucao = indice.resolver(rel, tipo, especificador);
            let (classe, detalhe) = match &resolucao {
                Resolucao::Interna(alvo) => ("interna", alvo.as_str()),
                Resolucao::Pacote(raiz) => ("pacote", raiz.as_str()),
                Resolucao::CitadaDeDentro(pasta) => ("de-dentro", pasta.as_str()),
                Resolucao::Externa => ("externa", ""),
                Resolucao::NaoResolvida(motivo) => ("nao", motivo.as_ref()),
                Resolucao::RecursoAusente(nome) => ("recurso", nome.as_str()),
            };
            tudo_resolvido.push_str(&format!("{rel}\t{}\t{tipo:?}\t{especificador}\t{classe}\t{detalhe}\n", import.linha));
            let Some(nome) = resolucao::nome_de_pacote(especificador).filter(|_| tipo != Tipo::NaoLiteral) else { continue };
            if let Some(de) = membro(rel) {
                let onde = nomeados.entry((de, nome.to_string())).or_default();
                onde.push(format!("{rel}:{}  {}  => {resolucao:?}", import.linha, import.trecho));
            }
            // De fora sem estar declarado em lugar nenhum: onde um apelido escondido apareceria.
            let builtin = especificador.starts_with("node:") || nodejs_builtin(nome);
            if resolucao == Resolucao::Externa && !builtin && !indice.declarado(rel, nome) {
                *fora.entry(nome.to_string()).or_default() += 1;
            }
        }
    }
    if let Ok(saida) = std::env::var("ORQ_SAUDE_RESOLUCOES") {
        std::fs::write(saida, &tudo_resolvido).unwrap();
    }
    for par in declarados.difference(&pares) {
        let usos = nomeados.get(par).map_or(&[][..], Vec::as_slice);
        println!("  {} -> {}  ({} imports pelo nome){}", par.0, par.1, usos.len(), usos.first().map_or(String::new(), |u| format!(" ex.: {u}")));
    }
    let mut fora: Vec<(String, usize)> = fora.into_iter().collect();
    fora.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    println!("\nExternos não declarados em package.json acima ({}): {:?}", fora.len(), &fora[..fora.len().min(40)]);

    let dependencias = tudo.violacoes.iter().flat_map(|m| m.acoplamento.dependencias().map(move |d| (m, d)));
    // Todos os nomes e todas as chamadas, para conferir por fora do motor.
    if let Ok(saida) = std::env::var("ORQ_SAUDE_CONASCENCIA") {
        let mut texto = String::new();
        for (m, d) in dependencias.clone() {
            d.nomes.iter().for_each(|n| texto.push_str(&format!("N\t{}\t{}\t{}\t{}\n", m.caminho, d.modulo, n.nome, n.usos)));
            d.posicoes.iter().for_each(|p| {
                texto.push_str(&format!("P\t{}\t{}\t{}\t{}\t{}\t{}\n", p.arquivo, p.linha, p.coluna, p.funcao, p.argumentos, d.modulo))
            });
        }
        std::fs::write(saida, texto).unwrap();
    }
    let nomes: BTreeSet<(String, String, String, String)> = dependencias
        .clone()
        .flat_map(|(m, d)| d.nomes.iter().map(move |n| (m.caminho.clone(), d.modulo.clone(), n.nome.clone(), d.citacoes[0].arquivo.clone())))
        .collect();
    println!("\nAmostra de nomes (módulo, de que módulo, nome, um arquivo):");
    for n in nomes.iter().step_by((nomes.len() / 20).max(1)).take(20) {
        println!("  {} <- {}  `{}`  {}", n.0, n.1, n.2, n.3);
    }
    let chamadas: BTreeSet<(String, u32, String, usize)> = dependencias
        .flat_map(|(_, d)| d.posicoes.iter().map(|p| (p.arquivo.clone(), p.linha, p.funcao.clone(), p.argumentos)))
        .collect();
    println!("\nAmostra de chamadas de Posição ({} no total):", chamadas.len());
    for c in chamadas.iter().step_by((chamadas.len() / 12).max(1)).take(12) {
        println!("  {}:{}  {} ({} argumentos)", c.0, c.1, c.2, c.3);
    }
}

fn nodejs_builtin(nome: &str) -> bool {
    const BASE: &[&str] = &[
        "assert", "async_hooks", "buffer", "child_process", "cluster", "console", "constants", "crypto", "dgram", "diagnostics_channel",
        "dns", "domain", "events", "fs", "http", "http2", "https", "inspector", "module", "net", "os", "path", "perf_hooks", "process",
        "punycode", "querystring", "readline", "repl", "stream", "string_decoder", "sys", "timers", "tls", "trace_events", "tty", "url",
        "util", "v8", "vm", "wasi", "worker_threads", "zlib",
    ];
    BASE.contains(&nome)
}
