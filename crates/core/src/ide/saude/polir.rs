//! POLIR: a troca por algo que faz o mesmo com menos trabalho para a máquina. Quem a acha é o programa que cada linguagem já
//! tem para isso, com só as regras em que a troca é certa e o que ela poupa cresce com os dados. As de estilo ficam de fora.
use super::ferramenta::Ferramenta;
use super::{de_terceiros, e_de_teste, Etapa, Item, Lugar};
use std::collections::HashSet;

/// Uma troca a fazer: o que trocar, o arquivo e a linha.
pub(super) type Troca = (&'static str, String, u32);

/// As tarefas das `trocas`, na ordem dos arquivos. O que é só dos testes ou de terceiros não é tarefa.
pub(super) fn itens(trocas: impl Iterator<Item = Troca>, ferramenta: Ferramenta) -> Vec<Item> {
    // O mesmo arquivo pode ser lido mais de uma vez: com os testes dele e sem eles.
    let mut vistos = HashSet::new();
    let mut itens: Vec<Item> = trocas
        .filter(|(_, arquivo, _)| !de_terceiros(arquivo) && !e_de_teste(arquivo))
        .map(|(troca, arquivo, linha)| Item {
            etapa: Etapa::Polir,
            nome: troca.to_string(),
            lugares: vec![Lugar { arquivo, linha }],
            nota: String::new(),
            ferramenta: Some(ferramenta),
        })
        .filter(|item| vistos.insert(item.clone()))
        .collect();
    itens.sort_by(|a, b| (&a.lugares[0].arquivo, a.lugares[0].linha).cmp(&(&b.lugares[0].arquivo, b.lugares[0].linha)));
    itens
}
