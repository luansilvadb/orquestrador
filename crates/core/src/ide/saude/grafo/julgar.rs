//! O grafo de quem usa quem, e o que nele nenhum caminho liga ao programa.
use super::pontos::{Fonte, Ponto, Tipo};
use crate::ide::saude::apagar::NINGUEM_USA;
use crate::ide::saude::{Etapa, Ferramenta, Item, Lugar};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const SO_OS_TESTES: &str = "só os testes dela usam, apague junto";
const SO_O_QUE_SAI: &str = "só o que também é para apagar usa";
const NUNCA_LIDO: &str = "preenchido e nunca lido";

/// Onde o compilador viu algo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Visto {
    /// Dentro do ponto de número tal.
    Ponto(usize),
    /// Num `use`.
    Importacao(usize),
    /// No arquivo de número tal, fora de tudo isso.
    Solto(usize),
}

/// Como se usa: dar valor a um campo não é precisar dele.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Uso {
    Le,
    Preenche,
}

pub(super) struct Grafo<'a> {
    fontes: &'a [Fonte],
    /// Todos os pontos, na ordem dos arquivos, com o número do arquivo.
    pontos: Vec<(usize, &'a Ponto)>,
    /// O número do primeiro ponto de cada arquivo.
    primeiro: Vec<usize>,
    por_caminho: HashMap<&'a str, usize>,
    /// O que cada ponto usa.
    usa: Vec<HashSet<usize>>,
    /// Os que algo fora de qualquer ponto usa.
    soltos: HashSet<usize>,
    /// Os campos a que cada ponto dá valor.
    preenche: Vec<HashSet<usize>>,
    compilados: HashSet<usize>,
    arquivos_compilados: HashSet<usize>,
}

impl<'a> Grafo<'a> {
    pub(super) fn novo(fontes: &'a [Fonte]) -> Grafo<'a> {
        let mut pontos = Vec::new();
        let mut primeiro = Vec::with_capacity(fontes.len());
        for (i, fonte) in fontes.iter().enumerate() {
            primeiro.push(pontos.len());
            pontos.extend(fonte.pontos.iter().map(|p| (i, p)));
        }
        Grafo {
            por_caminho: fontes.iter().enumerate().map(|(i, f)| (f.caminho.as_str(), i)).collect(),
            usa: vec![HashSet::new(); pontos.len()],
            soltos: HashSet::new(),
            preenche: vec![HashSet::new(); pontos.len()],
            compilados: HashSet::new(),
            arquivos_compilados: HashSet::new(),
            fontes,
            pontos,
            primeiro,
        }
    }

    /// O que há em `trecho` do arquivo com as marcas, e o que ali se faz; `None` se ele não é um dos que se leram.
    pub(super) fn lugar(&self, caminho: &str, trecho: Range<usize>) -> Option<(Visto, Uso)> {
        let arquivo = *self.por_caminho.get(caminho)?;
        let fonte = &self.fontes[arquivo];
        let trecho = fonte.original(trecho.start)..fonte.original(trecho.end);
        // O de dentro começa depois do que está em volta.
        let dentro = fonte.pontos.iter().rposition(|p| p.trecho.contains(&trecho.start));
        let onde = match dentro {
            Some(i) => Visto::Ponto(self.primeiro[arquivo] + i),
            None if fonte.importacoes.iter().any(|t| t.contains(&trecho.start)) => Visto::Importacao(arquivo),
            None => Visto::Solto(arquivo),
        };
        Some((onde, if fonte.escritas.contains(&trecho) { Uso::Preenche } else { Uso::Le }))
    }

    /// O ponto que a marca no `texto` do aviso nomeia.
    pub(super) fn marcado(&self, texto: &str) -> Option<usize> {
        let (caminho, i) = texto.rsplit_once(": saude:")?.1.rsplit_once('|')?;
        let numero = self.primeiro[*self.por_caminho.get(caminho)?] + i.parse::<usize>().ok()?;
        (numero < self.pontos.len()).then_some(numero)
    }

    pub(super) fn compilou(&mut self, onde: Visto) {
        let arquivo = match onde {
            Visto::Ponto(i) => {
                self.compilados.insert(i);
                self.pontos[i].0
            }
            Visto::Importacao(arquivo) | Visto::Solto(arquivo) => arquivo,
        };
        self.arquivos_compilados.insert(arquivo);
    }

    /// Alguém usa `usado` em `onde`; sem saber onde, conta como o programa.
    pub(super) fn usou(&mut self, usado: usize, onde: Option<(Visto, Uso)>) {
        match onde {
            Some((Visto::Importacao(_), _)) => {}
            // O tipo de um campo faz parte do tipo em volta, que não se julga.
            Some((Visto::Ponto(de), uso)) if self.pontos[de].1.tipo != Tipo::Campo => {
                let usos = if uso == Uso::Preenche && self.pontos[usado].1.tipo == Tipo::Campo { &mut self.preenche } else { &mut self.usa };
                usos[de].insert(usado);
            }
            _ => drop(self.soltos.insert(usado)),
        }
    }

    /// As tarefas, na ordem dos arquivos. `so_o_projeto` diz se o que é `pub` num arquivo só pode ser usado daqui.
    pub(super) fn julgar(&self, mut so_o_projeto: impl FnMut(&str) -> bool) -> Vec<Item> {
        let nao_vistos = self.nomes_nao_vistos();
        let e_do_programa = |(i, (arquivo, p)): &(usize, &(usize, &Ponto))| {
            let de_fora = p.publico && !so_o_projeto(&self.fontes[*arquivo].caminho);
            !p.de_teste && (!p.marcado || de_fora || self.soltos.contains(i) || nao_vistos.contains(&p.marca))
        };
        let comecos: Vec<usize> = self.pontos.iter().enumerate().filter(e_do_programa).map(|(i, _)| i).collect();
        let vivos = self.alcancados(comecos);
        let sem_caminho = |i: &usize| !vivos.contains(i) && self.compilados.contains(i) && !self.pontos[*i].1.de_teste;
        let mortos: HashSet<usize> = (0..self.pontos.len()).filter(sem_caminho).collect();

        let usados_por = |i: usize| self.usa[i].iter().copied().filter(move |&usado| usado != i);
        let pelos_testes: HashSet<usize> = (0..self.pontos.len()).filter(|&i| self.pontos[i].1.de_teste).flat_map(usados_por).collect();
        // O campo de um tipo que ninguém cria não é a tarefa: o tipo é que sobra.
        let preenchidos: HashSet<usize> = vivos.iter().flat_map(|&i| &self.preenche[i]).copied().collect();
        let e_tarefa = |i: &usize| self.pontos[*i].1.tipo != Tipo::Campo || (preenchidos.contains(i) && !pelos_testes.contains(i));
        let candidatos = mortos.iter().copied().filter(e_tarefa).collect();
        let testes = self.o_que_os_testes_alcancam(&mortos);
        let mut saem: Vec<usize> = self.so_os_que_podem_sair(&mortos, candidatos, &testes).into_iter().collect();
        saem.sort_unstable();
        let por_eles: HashSet<usize> = saem.iter().copied().flat_map(usados_por).collect();
        let nota = |i: usize| match (pelos_testes.contains(&i), por_eles.contains(&i)) {
            _ if self.pontos[i].1.tipo == Tipo::Campo => NUNCA_LIDO,
            (true, _) => SO_OS_TESTES,
            (_, true) => SO_O_QUE_SAI,
            _ => NINGUEM_USA,
        };
        saem.into_iter().map(|i| self.item(i, nota(i))).collect()
    }

    fn item(&self, i: usize, nota: &str) -> Item {
        let (arquivo, ponto) = self.pontos[i];
        Item {
            etapa: Etapa::Apagar,
            nome: ponto.nome.clone(),
            lugares: vec![Lugar { arquivo: self.fontes[arquivo].caminho.clone(), linha: ponto.linha }],
            nota: nota.into(),
            ferramenta: Some(Ferramenta::Compilador),
        }
    }

    /// As palavras do que o compilador pode não ter visto. O trecho condicional ou compila inteiro ou não compila: com um ponto
    /// dele compilado, ele foi visto.
    fn nomes_nao_vistos(&self) -> HashSet<u32> {
        let mut nomes = HashSet::new();
        for (arquivo, fonte) in self.fontes.iter().enumerate() {
            if !self.arquivos_compilados.contains(&arquivo) {
                nomes.extend(fonte.palavras(0..fonte.texto.len()));
                continue;
            }
            let visto = |i: usize| self.compilados.contains(&(self.primeiro[arquivo] + i));
            for trecho in &fonte.condicionais {
                let compilou = fonte.pontos.iter().enumerate().any(|(i, p)| visto(i) && trecho.start <= p.trecho.start && p.trecho.end <= trecho.end);
                if !compilou {
                    nomes.extend(fonte.palavras(trecho.clone()));
                }
            }
        }
        nomes
    }

    /// Tudo a que se chega a partir de `comecos`, com eles.
    fn alcancados(&self, comecos: impl IntoIterator<Item = usize>) -> HashSet<usize> {
        let mut falta: Vec<usize> = comecos.into_iter().collect();
        let mut vistos: HashSet<usize> = falta.iter().copied().collect();
        while let Some(i) = falta.pop() {
            falta.extend(self.usa[i].iter().filter(|usado| vistos.insert(**usado)));
        }
        vistos
    }

    /// O que cada função de teste alcança do programa. Só as que alcançam algo de `mortos`.
    fn o_que_os_testes_alcancam(&self, mortos: &HashSet<usize>) -> Vec<HashSet<usize>> {
        let do_programa = |i: &usize| !self.pontos[*i].1.de_teste;
        let sem_marca: HashMap<u32, usize> =
            self.pontos.iter().enumerate().filter(|(i, (_, p))| do_programa(i) && !p.marcado).map(|(i, (_, p))| (p.marca, i)).collect();
        // Destes o compilador não diz quem os usa: basta que o nome apareça.
        let pelo_nome = |i: &usize| {
            let (arquivo, ponto) = self.pontos[*i];
            self.fontes[arquivo].palavras(ponto.trecho.clone()).filter_map(|nome| sem_marca.get(&nome).copied()).collect::<Vec<_>>()
        };
        let testes = (0..self.pontos.len()).filter(|i| !do_programa(i)).map(|i| self.alcancados([i])).filter(|a| !a.is_disjoint(mortos));
        testes.map(|alcancados| alcancados.iter().copied().filter(do_programa).chain(alcancados.iter().flat_map(pelo_nome)).collect()).collect()
    }

    /// De `saem`, parte de `mortos`, os que saem sem levar junto a prova de algo que fica: o teste que alcança um deles não
    /// alcança nada que fique, nem por meio dele, e nenhum dos que ficam o usa.
    fn so_os_que_podem_sair(&self, mortos: &HashSet<usize>, mut saem: HashSet<usize>, testes: &[HashSet<usize>]) -> HashSet<usize> {
        loop {
            let dos_testes = testes.iter().filter(|alcancados| !alcancados.is_subset(&saem)).flatten();
            let dos_que_ficam = mortos.difference(&saem).flat_map(|&i| &self.usa[i]);
            let presos: HashSet<usize> = dos_testes.chain(dos_que_ficam).copied().collect();
            let antes = saem.len();
            saem.retain(|i| !presos.contains(i));
            if saem.len() == antes {
                return saem;
            }
        }
    }
}
