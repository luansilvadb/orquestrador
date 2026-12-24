//! O que nenhum caminho liga ao programa. Vale para qualquer linguagem: cada uma diz quem usa quem, e aqui se decide o que sai.
use crate::ide::saude::apagar::NINGUEM_USA;
use crate::ide::saude::{Etapa, Ferramenta, Item, Lugar};
use std::collections::HashSet;

const SO_OS_TESTES: &str = "só os testes dela usam, apague junto";
const SO_O_QUE_SAI: &str = "só o que também é para apagar usa";
const NUNCA_LIDO: &str = "preenchido e nunca lido";

/// O que se julga, ou o que só usa o resto. Os outros são citados pelo número, a posição na lista.
#[derive(Clone, Debug)]
pub(super) struct No {
    pub nome: String,
    pub lugar: Lugar,
    /// Se é um campo, o tipo em que está. Dar valor a ele não é precisar dele.
    pub campo_de: Option<usize>,
    pub de_teste: bool,
    /// O programa começa nele, ou alguém que não se vê pode usá-lo.
    pub comeco: bool,
    /// O compilador o leu. Do que não leu, não se sabe.
    pub visto: bool,
    pub usa: HashSet<usize>,
    /// Os campos a que dá valor.
    pub preenche: HashSet<usize>,
}

pub(super) struct Grafo {
    pub nos: Vec<No>,
    pub ferramenta: Ferramenta,
}

/// Tudo a que se chega a partir de `comecos`, com eles.
pub(super) fn alcancados(nos: &[No], comecos: impl IntoIterator<Item = usize>) -> HashSet<usize> {
    let mut falta: Vec<usize> = comecos.into_iter().collect();
    let mut vistos: HashSet<usize> = falta.iter().copied().collect();
    while let Some(i) = falta.pop() {
        falta.extend(nos[i].usa.iter().filter(|usado| vistos.insert(**usado)));
    }
    vistos
}

impl Grafo {
    /// As tarefas, na ordem dos nós. `cita` diz o que mais um nó pode usar, quando o compilador não diz: basta para um teste
    /// ser também a prova de outra coisa.
    pub(super) fn julgar(&self, cita: impl Fn(usize) -> Vec<usize>) -> Vec<Item> {
        let todos = || 0..self.nos.len();
        let vivos = alcancados(&self.nos, todos().filter(|&i| self.nos[i].comeco && !self.nos[i].de_teste));
        let mortos: HashSet<usize> = todos().filter(|i| !vivos.contains(i) && self.nos[*i].visto && !self.nos[*i].de_teste).collect();

        let usados_por = |i: usize| self.nos[i].usa.iter().copied().filter(move |&usado| usado != i);
        let pelos_testes: HashSet<usize> = todos().filter(|&i| self.nos[i].de_teste).flat_map(usados_por).collect();
        let preenchidos: HashSet<usize> = vivos.iter().flat_map(|&i| &self.nos[i].preenche).copied().collect();
        // O campo de um tipo que ninguém usa não é a tarefa: o tipo é que sobra.
        let e_tarefa = |i: &usize| self.nos[*i].campo_de.is_none_or(|tipo| vivos.contains(&tipo) && !pelos_testes.contains(i));
        let candidatos = mortos.iter().copied().filter(e_tarefa).collect();
        let testes = self.o_que_os_testes_alcancam(&mortos, cita);
        let mut saem: Vec<usize> = self.so_os_que_podem_sair(&mortos, candidatos, &testes).into_iter().collect();
        saem.sort_unstable();
        let por_eles: HashSet<usize> = saem.iter().copied().flat_map(usados_por).collect();
        let nota = |i: usize| match (pelos_testes.contains(&i), por_eles.contains(&i)) {
            _ if preenchidos.contains(&i) => NUNCA_LIDO,
            (true, _) => SO_OS_TESTES,
            (_, true) => SO_O_QUE_SAI,
            _ => NINGUEM_USA,
        };
        saem.into_iter().map(|i| self.item(i, nota(i))).collect()
    }

    fn item(&self, i: usize, nota: &str) -> Item {
        let no = &self.nos[i];
        Item { etapa: Etapa::Apagar, nome: no.nome.clone(), lugares: vec![no.lugar.clone()], nota: nota.into(), ferramenta: Some(self.ferramenta) }
    }

    /// O que cada teste alcança do programa. Só os que alcançam algo de `mortos`.
    fn o_que_os_testes_alcancam(&self, mortos: &HashSet<usize>, cita: impl Fn(usize) -> Vec<usize>) -> Vec<HashSet<usize>> {
        let do_programa = |i: &usize| !self.nos[*i].de_teste;
        let testes = (0..self.nos.len()).filter(|i| !do_programa(i)).map(|i| alcancados(&self.nos, [i])).filter(|a| !a.is_disjoint(mortos));
        testes.map(|alcancados| alcancados.iter().copied().filter(do_programa).chain(alcancados.iter().flat_map(|&i| cita(i))).collect()).collect()
    }

    /// De `saem`, parte de `mortos`, os que saem sem levar junto a prova de algo que fica: o teste que alcança um deles não
    /// alcança nada que fique, nem por meio dele, e nenhum dos que ficam o usa.
    fn so_os_que_podem_sair(&self, mortos: &HashSet<usize>, mut saem: HashSet<usize>, testes: &[HashSet<usize>]) -> HashSet<usize> {
        loop {
            let dos_testes = testes.iter().filter(|alcancados| !alcancados.is_subset(&saem)).flatten();
            let dos_que_ficam = mortos.difference(&saem).flat_map(|&i| &self.nos[i].usa);
            let presos: HashSet<usize> = dos_testes.chain(dos_que_ficam).copied().collect();
            let antes = saem.len();
            saem.retain(|i| !presos.contains(i));
            if saem.len() == antes {
                return saem;
            }
        }
    }
}
