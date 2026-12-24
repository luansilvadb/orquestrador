//! O que o compilador de Rust disse, ligado ao que há em cada arquivo: daqui sai o grafo.
use super::pontos::{Especie, Fonte, Ponto};
use crate::ide::saude::caminho::{nome_de, pasta_de};
use crate::ide::saude::grafo::julgar::{Grafo, No};
use crate::ide::saude::{orfaos, Ferramenta, Item, Lugar};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Onde o compilador viu algo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Visto {
    /// Dentro do ponto de número tal.
    Ponto(usize),
    /// Num `use`.
    Importacao(usize),
    /// No arquivo e no `impl` ou trait de números tais, fora de qualquer ponto.
    Bloco(usize, usize),
    /// No nome do tipo dele: não usa o tipo, diz de quem é o que está ali.
    Dono(usize, usize),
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
    /// O que cada `impl` e cada trait usa fora dos pontos dele, e o tipo de que ele é.
    dos_blocos: Vec<((usize, usize), usize)>,
    donos: HashMap<(usize, usize), usize>,
    /// Os que algo fora de qualquer ponto usa.
    soltos: HashSet<usize>,
    /// Os campos a que cada ponto dá valor.
    preenche: Vec<HashSet<usize>>,
    compilados: HashSet<usize>,
    arquivos_compilados: HashSet<usize>,
    /// Os arquivos que vão sair inteiros: o que eles citam não é uso.
    ignorados: HashSet<usize>,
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
            dos_blocos: Vec::new(),
            donos: HashMap::new(),
            soltos: HashSet::new(),
            preenche: vec![HashSet::new(); pontos.len()],
            compilados: HashSet::new(),
            arquivos_compilados: HashSet::new(),
            ignorados: HashSet::new(),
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
        let bloco = fonte.blocos.iter().rposition(|b| b.trecho.contains(&trecho.start));
        let onde = match (dentro, bloco) {
            (_, Some(b)) if fonte.blocos[b].nome == trecho => Visto::Dono(arquivo, b),
            // O `impl` pode estar dentro de uma função, e ela dentro de um `impl`: vale o de dentro.
            (Some(i), b) if b.is_none_or(|b| fonte.blocos[b].trecho.start <= fonte.pontos[i].trecho.start) => Visto::Ponto(self.primeiro[arquivo] + i),
            (_, Some(b)) => Visto::Bloco(arquivo, b),
            _ if fonte.importacoes.iter().any(|t| t.contains(&trecho.start)) => Visto::Importacao(arquivo),
            _ => Visto::Solto(arquivo),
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
            Visto::Importacao(arquivo) | Visto::Solto(arquivo) | Visto::Bloco(arquivo, _) | Visto::Dono(arquivo, _) => arquivo,
        };
        self.arquivos_compilados.insert(arquivo);
    }

    /// Alguém usa `usado` em `onde`; sem saber onde, conta como o programa.
    pub(super) fn usou(&mut self, usado: usize, onde: Option<(Visto, Uso)>) {
        match onde {
            Some((Visto::Importacao(_), _)) => {}
            Some((Visto::Dono(arquivo, bloco), _)) => drop(self.donos.insert((arquivo, bloco), usado)),
            Some((Visto::Bloco(arquivo, bloco), _)) => self.dos_blocos.push(((arquivo, bloco), usado)),
            Some((Visto::Ponto(de), uso)) => {
                let preenche = uso == Uso::Preenche && self.pontos[usado].1.especie == Especie::Campo;
                // O que o campo guarda faz parte do tipo em volta.
                let de = self.tipo_do_campo(de).unwrap_or(de);
                let usos = if preenche { &mut self.preenche } else { &mut self.usa };
                usos[de].insert(usado);
            }
            None | Some((Visto::Solto(_), _)) => drop(self.soltos.insert(usado)),
        }
    }

    fn tipo_do_campo(&self, i: usize) -> Option<usize> {
        let (arquivo, campo) = self.pontos[i];
        let em_volta = |tipo: &&Ponto| tipo.especie == Especie::Tipo && tipo.trecho.contains(&campo.trecho.start);
        let tipo = self.fontes[arquivo].pontos[..i - self.primeiro[arquivo]].iter().rposition(|p| em_volta(&p))?;
        (campo.especie == Especie::Campo).then_some(self.primeiro[arquivo] + tipo)
    }

    /// Liga o que está em cada `impl` e em cada trait ao tipo dele. Devolve os que cumprem um trait: sem que se veja, só se
    /// chamam por um valor do tipo.
    fn ligar_blocos(&mut self) -> HashSet<usize> {
        for (arquivo, fonte) in self.fontes.iter().enumerate() {
            for (b, bloco) in fonte.blocos.iter().enumerate() {
                let o_proprio = fonte.pontos.iter().position(|p| p.especie == Especie::Tipo && p.marcado && p.trecho == bloco.trecho);
                self.donos.extend(o_proprio.map(|i| ((arquivo, b), self.primeiro[arquivo] + i)));
            }
        }
        for (bloco, usado) in std::mem::take(&mut self.dos_blocos) {
            match self.donos.get(&bloco) {
                Some(&dono) => self.usa[dono].insert(usado),
                None => self.soltos.insert(usado),
            };
        }
        let mut cumprem = HashSet::new();
        for i in 0..self.pontos.len() {
            let (arquivo, ponto) = self.pontos[i];
            let blocos = &self.fontes[arquivo].blocos;
            let Some(b) = blocos.iter().rposition(|b| b.trecho.contains(&ponto.trecho.start) && b.trecho != ponto.trecho) else { continue };
            let Some(&dono) = self.donos.get(&(arquivo, b)).filter(|_| ponto.especie != Especie::Campo) else { continue };
            // Quem fica precisa do tipo em que está.
            self.usa[i].insert(dono);
            if blocos[b].de_trait && !ponto.marcado && ponto.so_cumpre {
                self.usa[dono].insert(i);
                cumprem.insert(i);
            }
        }
        cumprem
    }

    /// Os arquivos do programa que o compilador não leu e que nenhum outro declara: o que só outro sistema compila tem quem o
    /// declare.
    pub(super) fn sem_quem_declare(&self) -> Vec<String> {
        let comeca = |caminho: &str| matches!(nome_de(caminho), "main.rs" | "lib.rs") || format!("/{caminho}").contains("/src/bin/");
        // Uma macro pode declarar tudo o que há na pasta: `automod::dir!("src/casos")`.
        let da_pasta = |caminho: &str| {
            let pasta = pasta_de(caminho);
            let citada = format!("!(\"{}\"", pasta.rfind("src/").map_or("src", |i| &pasta[i..]));
            self.fontes.iter().any(|f| f.texto.contains(&citada))
        };
        let do_programa = |f: &Fonte| !f.de_teste && format!("/{}", f.caminho).contains("/src/") && !comeca(&f.caminho) && !da_pasta(&f.caminho);
        let nao_lido = |i: &usize| !self.arquivos_compilados.contains(i) && self.fontes[*i].no_fim;
        let mut achados: Vec<usize> = (0..self.fontes.len()).filter(nao_lido).filter(|&i| do_programa(&self.fontes[i])).collect();
        loop {
            let antes = achados.len();
            let ficam = (0..self.fontes.len()).filter(|i| !achados.contains(i));
            let declarados: HashSet<&str> = ficam.flat_map(|i| &self.fontes[i].modulos).map(String::as_str).collect();
            achados.retain(|&i| orfaos::alvo(&self.fontes[i].caminho).is_some_and(|modulo| !declarados.contains(modulo)));
            if achados.len() == antes {
                return achados.into_iter().map(|i| self.fontes[i].caminho.clone()).collect();
            }
        }
    }

    /// Deixa de lado o que estes arquivos citam: eles também vão sair.
    pub(super) fn ignorar(&mut self, itens: &[Item]) {
        let arquivos = itens.iter().flat_map(|i| &i.lugares).filter_map(|l| self.por_caminho.get(l.arquivo.as_str()));
        self.ignorados.extend(arquivos);
    }

    /// As tarefas, na ordem dos arquivos. `so_o_projeto` diz se o que é `pub` num arquivo só pode ser usado daqui.
    pub(super) fn julgar(mut self, mut so_o_projeto: impl FnMut(&str) -> bool) -> Vec<Item> {
        let nao_vistos = self.nomes_nao_vistos();
        let cumprem = self.ligar_blocos();
        let nos = (0..self.pontos.len()).map(|i| {
            let (arquivo, p) = self.pontos[i];
            let caminho = &self.fontes[arquivo].caminho;
            let de_fora = p.publico && !so_o_projeto(caminho);
            No {
                nome: p.nome.clone(),
                lugar: Lugar { arquivo: caminho.clone(), linha: p.linha },
                campo_de: self.tipo_do_campo(i),
                de_teste: p.de_teste,
                comeco: !(p.marcado || cumprem.contains(&i)) || de_fora || self.soltos.contains(&i) || nao_vistos.contains(&p.marca),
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
        for (arquivo, fonte) in self.fontes.iter().enumerate().filter(|(i, _)| !self.ignorados.contains(i)) {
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
