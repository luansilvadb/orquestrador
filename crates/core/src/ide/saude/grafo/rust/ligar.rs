//! O que o compilador de Rust disse, ligado ao que há em cada arquivo: daqui sai o grafo.
use super::pontos::{Fonte, Ponto, Tipo};
use crate::ide::saude::grafo::julgar::{Grafo, No};
use crate::ide::saude::{Ferramenta, Item, Lugar};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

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

pub(super) struct Ligacoes<'a> {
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

impl<'a> Ligacoes<'a> {
    pub(super) fn novas(fontes: &'a [Fonte]) -> Ligacoes<'a> {
        let mut pontos = Vec::new();
        let mut primeiro = Vec::with_capacity(fontes.len());
        for (i, fonte) in fontes.iter().enumerate() {
            primeiro.push(pontos.len());
            pontos.extend(fonte.pontos.iter().map(|p| (i, p)));
        }
        Ligacoes {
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
    pub(super) fn julgar(mut self, mut so_o_projeto: impl FnMut(&str) -> bool) -> Vec<Item> {
        let nao_vistos = self.nomes_nao_vistos();
        let nos = (0..self.pontos.len()).map(|i| {
            let (arquivo, p) = self.pontos[i];
            let caminho = &self.fontes[arquivo].caminho;
            let de_fora = p.publico && !so_o_projeto(caminho);
            No {
                nome: p.nome.clone(),
                lugar: Lugar { arquivo: caminho.clone(), linha: p.linha },
                campo: p.tipo == Tipo::Campo,
                de_teste: p.de_teste,
                comeco: !p.marcado || de_fora || self.soltos.contains(&i) || nao_vistos.contains(&p.marca),
                visto: self.compilados.contains(&i),
                usa: std::mem::take(&mut self.usa[i]),
                preenche: std::mem::take(&mut self.preenche[i]),
            }
        });
        let grafo = Grafo { nos: nos.collect(), ferramenta: Ferramenta::Rustc };
        let sem_marca: HashMap<u32, usize> =
            self.pontos.iter().enumerate().filter(|(_, (_, p))| !p.de_teste && !p.marcado).map(|(i, (_, p))| (p.marca, i)).collect();
        // Destes o compilador não diz quem os usa: basta que o nome apareça.
        grafo.julgar(|i| {
            let (arquivo, ponto) = self.pontos[i];
            self.fontes[arquivo].palavras(ponto.trecho.clone()).filter_map(|nome| sem_marca.get(&nome).copied()).collect()
        })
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
}
