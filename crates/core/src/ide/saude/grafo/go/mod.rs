//! Quem usa quem em Go. A biblioteca do compilador (`go/types`) vem com o Go e só se chama de um programa em Go: o `_grafo.go`,
//! que o `go run` compila e guarda, escreve de uma vez o que ela sabe. O que isso quer dizer se decide em `ligar`.
//!
//! O que ela pode não ter visto é o que só compila noutro sistema ou com outra marca, o que um texto cita, o método que uma
//! interface pede e o que alguém de fora traz de um pacote que se pode baixar.
mod ligar;

use super::julgar::{Grafo, No};
use super::{citados_em, metade_dos_nucleos};
use crate::ide::saude::baixado;
use crate::ide::saude::caminho::{nome_de, pasta_de};
use crate::ide::saude::ferramenta::executar;
use crate::ide::saude::{de_terceiros, e_de_teste, orfaos, Ferramenta, Item, Lugar};
use crate::proc;
use ligar::{Ligado, Pacote};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

const PROGRAMA: &str = include_str!("_grafo.go");

/// A primeira vez compila as dependências do projeto.
const PRAZO: Duration = Duration::from_secs(20 * 60);

/// O que o programa nunca alcança nos módulos do projeto em `dir`.
pub(in crate::ide::saude) fn rodar(dir: &Path, arquivos: &[String]) -> Result<Vec<Item>, String> {
    let pacotes = perguntar(dir, arquivos)?;
    let do_projeto = || pacotes.iter().filter(|p| p.do_projeto());
    let lidos: HashSet<&str> = do_projeto().flat_map(|p| &p.arquivos).map(|a| a.nome.as_str()).collect();
    let outros: Vec<&String> = arquivos.iter().filter(|a| !lidos.contains(a.as_str()) && !de_terceiros(a) && Ferramenta::Go.le(a)).collect();
    let nomes: Vec<&str> = do_projeto().flat_map(Pacote::nomes).collect();
    let por_nome: HashMap<&str, Vec<usize>> = nomes.iter().enumerate().map(|(i, nome)| (*nome, vec![i])).collect();
    let citados: HashSet<&str> = citados_em(dir, &outros, &por_nome)?.into_iter().map(|i| nomes[i]).collect();

    let ligados = ligar::ligar(&pacotes, &citados);
    let mut escritos: Vec<(&String, &Ligado)> = ligados.nos.iter().collect();
    escritos.sort_by_key(|(chave, no)| (no.arquivo, no.linha, *chave));
    let numeros: HashMap<&str, usize> = escritos.iter().enumerate().map(|(i, (chave, _))| (chave.as_str(), i)).collect();
    let numerar = |chaves: &HashSet<String>| chaves.iter().filter_map(|chave| numeros.get(chave.as_str()).copied()).collect();
    let nosso = |arquivo: &str| arquivos.binary_search_by(|a| a.as_str().cmp(arquivo)).is_ok() && !de_terceiros(arquivo);
    let no = |(_, e): &(&String, &Ligado)| No {
        nome: e.nome.clone(),
        lugar: Lugar { arquivo: e.arquivo.into(), linha: e.linha },
        campo_de: e.campo_de.as_ref().and_then(|tipo| numeros.get(tipo.as_str()).copied()),
        de_teste: e_de_teste(e.arquivo),
        comeco: e.comeco || !nosso(e.arquivo),
        // O que um pacote faz ao ser carregado não tem nome: não é uma tarefa.
        visto: !e.nome.is_empty(),
        usa: numerar(&e.usa),
        preenche: numerar(&e.preenche),
    };
    let nos: Vec<No> = escritos.iter().map(no).collect();
    let grafo = Grafo { nos, ferramenta: Ferramenta::Go };
    let mut itens = grafo.julgar(|_| Vec::new());
    let saem: HashSet<(&Lugar, &str)> = itens.iter().map(|i| (&i.lugares[0], i.nome.as_str())).collect();
    // O pacote que ninguém importa sai inteiro, se nada do que há nele fica.
    let sai_inteiro = |pacote: &&&Pacote| {
        let daqui: HashSet<&str> = pacote.do_programa().collect();
        let mut nele = grafo.nos.iter().filter(|no| daqui.contains(no.lugar.arquivo.as_str()) && no.visto && no.campo_de.is_none()).peekable();
        nele.peek().is_some() && nele.all(|no| saem.contains(&(&no.lugar, no.nome.as_str())))
    };
    let inteiros: Vec<Item> = ligados.sobram.iter().filter(sai_inteiro).flat_map(|p| p.do_programa()).map(|a| orfaos::item(a, Ferramenta::Go)).collect();
    itens.extend(inteiros);
    Ok(itens)
}

fn perguntar(dir: &Path, arquivos: &[String]) -> Result<Vec<Pacote>, String> {
    let modulos = arquivos.iter().filter(|a| nome_de(a) == "go.mod" && !de_terceiros(a) && !e_de_teste(a)).map(|a| pasta_de(a));
    let mut comando = proc::quiet("go");
    comando.arg("run").arg(baixado::gravar("grafo.go", PROGRAMA)?).args(modulos.map(|pasta| if pasta.is_empty() { "." } else { pasta }));
    comando.current_dir(dir).env("GOMAXPROCS", metade_dos_nucleos());
    let saida = executar(comando, "Go", PRAZO)?;
    serde_json::from_slice(&saida.out).map_err(|_| {
        let erro = String::from_utf8_lossy(&saida.err).lines().next().unwrap_or_default().trim().to_string();
        format!("o Go não compilou o projeto ({erro})")
    })
}
