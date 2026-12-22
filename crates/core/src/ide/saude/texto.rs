//! O texto de "Adicionar ao Chat": as violações escolhidas, enxutas e com o lugar de cada coisa, para a tela e o `xtask`.
//! A rota não sugere o que fazer: dá a partida de cada pasta e o critério para julgar o depois (`partida.rs`).
use super::caminho::sob;
use super::partida::{Acompanhamento, Partida};
use super::{Config, Dependencia, Localidade, Modulo, Posicao};
use std::collections::HashSet;
use std::fmt::Write;
use std::path::Path;

/// Como julgar o trabalho, uma vez no fim do texto.
const CRITERIO: &str = "
Critério do acoplamento: resolvido quando caem os módulos externos e os nomes externos sem a pasta absorver os arquivos de que dependia. Se os números caíram e os arquivos aumentaram, confira se foi absorção.
Critério da coesão: resolvida quando os assuntos ficam em pastas próprias. Um arquivo que só liga os grupos não conta.
Quando o resultado de um lote trouxer a seção SAÚDE, compare com a partida.
";

/// O texto de `violacoes` (uma, várias ou todas), na ordem dada. `projeto` é a pasta dele, cujo nome é o da raiz, e
/// `config`, a da análise de onde elas vieram. As
/// citações `arquivo:linha` são relativas ao módulo violado. Uma pasta dentro de outra que está no texto não repete as
/// ligações que a de cima detalha: só diz quais são (`detalhadas_acima`).
///
/// A partida é a de `Core::preparar_saude`, sem registrar nada, e por isso analisa o projeto. Se a análise falhar, o
/// texto sai sem ela.
pub fn texto_para_chat<'a>(projeto: &Path, config: &Config, violacoes: impl IntoIterator<Item = &'a Modulo>) -> String {
    let violacoes: Vec<&Modulo> = violacoes.into_iter().collect();
    let medido = Acompanhamento::novo(projeto).preparar(config, violacoes.iter().copied());
    medido.map_or_else(|_| montar(projeto, &violacoes, &vec![None; violacoes.len()]), |(texto, _)| texto)
}

/// O nome de um módulo no texto: o caminho, ou o nome da pasta do projeto para a raiz.
pub(super) fn nome_do_modulo(projeto: &Path, caminho: &str) -> String {
    match caminho {
        "" => projeto.file_name().unwrap_or(projeto.as_os_str()).to_string_lossy().into_owned(),
        _ => caminho.to_string(),
    }
}

/// O texto com a partida já medida de cada violação (na mesma ordem delas; sem ela, a pasta fica sem a linha). Sem
/// violação, é só a primeira linha: não há o que julgar pelos critérios.
pub(super) fn montar(projeto: &Path, violacoes: &[&Modulo], partidas: &[Option<Partida>]) -> String {
    let nome = |caminho: &str| nome_do_modulo(projeto, caminho);
    let mut t = String::new();
    // `writeln!` numa `String` não falha.
    let _ = writeln!(t, "Saúde do código: {} com violação.", quantos(violacoes.len(), "módulo", "módulos"));
    if violacoes.is_empty() {
        return t;
    }
    for (&m, partida) in violacoes.iter().zip(partidas) {
        let relativo = |caminho: &str| {
            let resto = caminho.strip_prefix(m.caminho.as_str()).and_then(|r| r.strip_prefix('/'));
            resto.unwrap_or(caminho).to_string()
        };
        let _ = writeln!(t, "\n{}", nome(&m.caminho));
        if let Some(partida) = partida {
            let _ = writeln!(t, "Partida: {}", partida.linha());
        }
        let a = &m.acoplamento;
        if a.viola {
            let externos = quantos(a.valor, "módulo externo", "módulos externos");
            let _ = writeln!(t, "Acoplamento eferente (Ce): {externos}, limite {}.", a.limite);
            let acima = detalhadas_acima(violacoes, m);
            for (pasta, modulos) in &acima {
                let lista: Vec<String> = modulos.iter().map(|modulo| nome(modulo)).collect();
                let _ = writeln!(t, "Ligações detalhadas em {}: {} ({})", nome(pasta), lista.join(", "), lista.len());
            }
            let ja: HashSet<&str> = acima.iter().flat_map(|(_, modulos)| modulos.iter().copied()).collect();
            for area in &a.areas {
                let novas: Vec<&Dependencia> = area.dependencias.iter().filter(|d| !ja.contains(d.modulo.as_str())).collect();
                // A área que é a própria pasta citada vai numa linha só; as outras encabeçam as pastas de dentro.
                let recuo = match novas[..] {
                    [] => continue,
                    [so] if so.modulo == area.caminho => "",
                    _ => {
                        let _ = writeln!(t, "- {}:", nome(&area.caminho));
                        "  "
                    }
                };
                for d in novas {
                    let onde = match d.localidade {
                        Localidade::MesmoPacote => "mesmo pacote",
                        Localidade::OutroPacote => "outro pacote",
                    };
                    let mut citacoes: Vec<String> = d.citacoes.iter().map(|c| format!("{}:{}", relativo(&c.arquivo), c.linha)).collect();
                    citacoes.dedup();
                    let _ = writeln!(t, "{recuo}- {} ({onde}): {}", nome(&d.modulo), citacoes.join(", "));
                    // As chamadas à mesma função com a mesma contagem vão numa linha só.
                    for chamadas in d.posicoes.chunk_by(|a, b| (&a.funcao, a.argumentos) == (&b.funcao, b.argumentos)) {
                        let mut locais: Vec<String> = chamadas.iter().map(|p| format!("{}:{}", relativo(&p.arquivo), p.linha)).collect();
                        locais.dedup();
                        let Posicao { funcao, argumentos, .. } = &chamadas[0];
                        let _ = writeln!(t, "{recuo}  Posição: {funcao} com {argumentos} argumentos posicionais, em {}", locais.join(", "));
                    }
                    if !d.nomes.is_empty() {
                        let nomes: Vec<&str> = d.nomes.iter().map(|n| n.nome.as_str()).collect();
                        let _ = writeln!(t, "{recuo}  Nome, grau {}: {}", nomes.len(), nomes.join(", "));
                    }
                }
            }
        }
        if m.coesao.viola {
            let _ = writeln!(t, "Coesão (LCOM4): {}, limite 1.", quantos(m.coesao.valor, "componente", "componentes"));
            for (componente, marcas) in m.coesao.componentes.iter().zip(&m.coesao.marcas) {
                let itens: Vec<String> = componente.iter().map(|i| relativo(&i.caminho) + if i.pasta { "/" } else { "" }).collect();
                // O assunto na frente: até três das marcas, da mais frequente à menos.
                let _ = writeln!(t, "- {}: {}", marcas[..marcas.len().min(3)].join(", "), itens.join(", "));
            }
        }
        if a.viola && !a.comuns.is_empty() {
            let comuns: Vec<String> = a.comuns.iter().map(|area| nome(area)).collect();
            let _ = writeln!(t, "Comuns ao projeto, fora da conta: {}", comuns.join(", "));
        }
    }
    t.push_str(CRITERIO);
    t
}

/// Os módulos externos de `m` que o texto já detalha numa pasta acima dela, como (pasta, módulos na ordem em que ela os
/// mostra), da pasta mais próxima à mais distante. Quem detalha um módulo é a violação de acoplamento mais alta que o
/// tem: as do meio também só o citam, e por isso pode haver mais de uma pasta. A que só viola a coesão não detalha nada.
fn detalhadas_acima<'a>(violacoes: &[&'a Modulo], m: &'a Modulo) -> Vec<(&'a str, Vec<&'a str>)> {
    let e_de_cima = |x: &&Modulo| x.acoplamento.viola && x.caminho != m.caminho && sob(&m.caminho, &x.caminho);
    let mut de_cima: Vec<&Modulo> = violacoes.iter().copied().filter(e_de_cima).collect();
    // Todas são começo do caminho de `m`: a mais curta é a mais distante.
    de_cima.sort_by_key(|x| x.caminho.len());
    let mut resta: HashSet<&str> = m.acoplamento.dependencias().map(|d| d.modulo.as_str()).collect();
    let mut achadas: Vec<(&str, Vec<&str>)> = de_cima
        .into_iter()
        .map(|x| {
            let dela = x.acoplamento.dependencias().map(|d| d.modulo.as_str());
            (x.caminho.as_str(), dela.filter(|modulo| resta.remove(modulo)).collect::<Vec<_>>())
        })
        .filter(|(_, modulos)| !modulos.is_empty())
        .collect();
    achadas.reverse();
    achadas
}

fn quantos(n: usize, um: &str, varios: &str) -> String {
    format!("{n} {}", if n == 1 { um } else { varios })
}
