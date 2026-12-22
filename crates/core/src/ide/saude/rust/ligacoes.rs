//! Do que um arquivo escreve ao que ele usa de cada alvo: os nomes e as chamadas com muitos argumentos, pela mesma árvore
//! de módulos das dependências. Na dúvida, o nome não sai e a chamada fica sem destino certo: dela só se diz por onde o
//! nome pode passar (`rastro`), para não sumir.
//!
//! O nome é o item onde o caminho termina; o módulo citado sem item é o próprio nome, e o de um `include!` é o do arquivo.
//! Um `use *` não dá nome nenhum: os nomes soltos que ele traz não se sabem, e ele é contado à parte. O de um enum só traz
//! variantes, e o nome é o enum.
use super::super::caminho::pasta_de;
use super::super::leitor::{ImportBruto, Ligacao, Resolucao};
use super::arvore::Indice;
use super::fonte::{Caminho, Chamada, Citado, Fim, Fonte, Uso, INCLUIDO};
use super::nomes::Alvo;
use super::rastro;
use std::collections::{BTreeMap, HashSet};

/// `use` que leva a `use` além disto não se segue: ciclo, ou coisa que ninguém escreve.
pub(super) const SALTOS: usize = 8;

/// Os nomes usados, como (arquivo alvo, módulo escrito nele, nome), e quantas vezes cada um.
type Nomes = BTreeMap<(String, String, String), usize>;

/// Onde um caminho termina.
#[derive(PartialEq)]
struct Destino {
    arquivo: String,
    /// O módulo escrito no arquivo em que o nome está (`Indice::escrito_em`).
    dentro: String,
    nome: String,
    /// O caminho inteiro são módulos.
    modulo: bool,
}

impl Destino {
    fn chave(&self) -> (String, String, String) {
        (self.arquivo.clone(), self.dentro.clone(), self.nome.clone())
    }
}

/// Um arquivo e a árvore em que se resolve o que ele escreve.
pub(super) struct Arquivo<'a> {
    pub indice: &'a Indice,
    pub nome: &'a str,
    pub fonte: &'a Fonte,
}

/// Os `use` que dão `nome` no bloco: os do primeiro bloco que o tem, subindo até o do módulo. Um item do próprio bloco com
/// o nome vem antes, e aí não há nenhum.
pub(super) fn usos_de(fonte: &Fonte, mut bloco: usize, nome: &str) -> Vec<usize> {
    loop {
        let escopo = &fonte.escopos[bloco];
        if escopo.dono.is_some() && fonte.itens.iter().any(|i| Some(i.dono) == escopo.dono && i.nome == nome) {
            return Vec::new();
        }
        let da = |u: &Uso| !u.de_macro && u.escopo == bloco && u.nome.as_deref() == Some(nome);
        let usos: Vec<usize> = fonte.usos.iter().enumerate().filter(|(_, u)| da(u)).map(|(i, _)| i).collect();
        if !usos.is_empty() || escopo.modulo == bloco || escopo.pai == bloco {
            return usos;
        }
        bloco = escopo.pai;
    }
}

/// Os nomes e as chamadas do arquivo `nome`. `resolvidos[i]` é para onde o motor levou `imports[i]`.
pub(super) fn de(indice: &Indice, nome: &str, fonte: &Fonte, imports: &[ImportBruto], resolvidos: &[Resolucao]) -> Vec<Ligacao> {
    let arquivo = Arquivo { indice, nome, fonte };
    let mut nomes = Nomes::new();
    let mut ligacoes = Vec::new();
    arquivo.caminhos(imports, resolvidos, &mut nomes);
    arquivo.usos(&mut nomes);
    for uso in fonte.usos.iter().filter(|u| u.nome.is_none() && !u.de_macro) {
        match arquivo.glob(uso) {
            Some(Ligacao::Nome { alvo, modulo, nome, .. }) => {
                nomes.entry((alvo, modulo, nome)).or_insert(1);
            }
            outro => ligacoes.extend(outro),
        }
    }
    ligacoes.extend(nomes.into_iter().map(|((alvo, modulo, nome), usos)| Ligacao::Nome { alvo, modulo, nome, usos }));
    for chamada in &fonte.chamadas {
        let Chamada { argumentos, linha, coluna, .. } = *chamada;
        match arquivo.certeza(chamada) {
            // O que parece ser do próprio módulo pode ser o repasse de outro: quem diz é o rastro.
            Some((alvo, funcao)) if pasta_de(&alvo) != pasta_de(nome) => ligacoes.push(Ligacao::Chamada { alvo, funcao, argumentos, linha, coluna }),
            _ => ligacoes.extend(rastro::incerta(&arquivo, chamada)),
        }
    }
    ligacoes
}

impl Arquivo<'_> {
    /// Os módulos da árvore em que o bloco está: nenhum quando o arquivo fica fora dela.
    pub(super) fn nos(&self, bloco: usize) -> &[usize] {
        self.indice.nos_de(self.nome, self.fonte.escopos[bloco].modulo)
    }

    /// Um uso por caminho escrito no código, do item em que ele termina; um `include!` usa o arquivo pelo nome.
    fn caminhos(&self, imports: &[ImportBruto], resolvidos: &[Resolucao], nomes: &mut Nomes) {
        for (import, resolucao) in imports.iter().zip(resolvidos) {
            let Resolucao::Interna(alvo) = resolucao else { continue };
            if import.especificador.starts_with(INCLUIDO) {
                let nome = alvo.rsplit('/').next().unwrap_or(alvo);
                *nomes.entry((alvo.clone(), String::new(), nome.to_string())).or_default() += 1;
                continue;
            }
            let Some((bloco, resto)) = import.especificador.split_once(' ') else { continue };
            let citado = Citado::de(resto);
            // Os `use` contam pelo que se faz com o que trazem, e `mod` não é dependência.
            let Ok(bloco) = bloco.parse() else { continue };
            if citado.de_use || resto.starts_with("mod ") {
                continue;
            }
            if let Some(destino) = self.destino(bloco, &citado.caminho, citado.fim, false).filter(|d| d.arquivo == *alvo) {
                *nomes.entry(destino.chave()).or_default() += 1;
            }
        }
    }

    /// O que os `use` trazem: cada nome solto escrito é um uso; o que ninguém escreve (um `pub use`, um trait dos métodos,
    /// um `as _`) é um uso só.
    fn usos(&self, nomes: &mut Nomes) {
        let fonte = self.fonte;
        let destinos: Vec<Option<Destino>> = (fonte.usos.iter())
            .map(|u| if u.nome.is_none() || u.de_macro { None } else { self.destino(u.escopo, &u.caminho, Fim::Use, true) })
            .collect();
        for ((bloco, nome), vezes) in &fonte.referencias {
            let mut achados = usos_de(fonte, *bloco, nome).into_iter().map(|i| destinos[i].as_ref());
            let Some(Some(destino)) = achados.next() else { continue };
            // Mais de um `use` com o nome, com destinos diferentes (variantes de `cfg`): não se sabe qual é.
            if !destino.modulo && achados.all(|d| d == Some(destino)) {
                *nomes.entry(destino.chave()).or_default() += vezes;
            }
        }
        for destino in destinos.iter().flatten().filter(|d| !d.modulo) {
            nomes.entry(destino.chave()).or_insert(1);
        }
        for (bloco, caminho) in &fonte.anonimos {
            if let Some(destino) = self.destino(*bloco, caminho, Fim::Use, true) {
                nomes.entry(destino.chave()).or_insert(1);
            }
        }
        // O módulo é o próprio nome só quando nada dele é citado: nem por `modulo::…` no código, nem aberto por um
        // `use modulo::*`, nem por outro nome no arquivo.
        let com_item: HashSet<String> = nomes.keys().map(|(alvo, _, _)| alvo.clone()).collect();
        for (uso, destino) in fonte.usos.iter().zip(destinos) {
            let Some(destino) = destino.filter(|d| d.modulo) else { continue };
            let Some(nome) = &uso.nome else { continue };
            let como_caminho = fonte.caminhos.iter().any(|(_, primeiro)| primeiro == nome);
            let aberto = fonte.usos.iter().any(|u| u.nome.is_none() && u.caminho.segmentos.first() == Some(nome));
            if !como_caminho && !aberto && !com_item.contains(&destino.arquivo) {
                nomes.entry(destino.chave()).or_insert(1);
            }
        }
    }

    /// Um `use *`: curinga quando é de um módulo, o nome do enum quando é de um. O mesmo em todas as árvores, ou nada.
    fn glob(&self, uso: &Uso) -> Option<Ligacao> {
        let mut ligacoes = self.nos(uso.escopo).iter().map(|&no| match self.indice.seguir(no, uso.escopo, &uso.caminho, Fim::Prefixo, true) {
            Alvo::Item(modulo) => match uso.caminho.segmentos.last().filter(|nome| self.indice.e_enum(modulo, nome)) {
                Some(nome) => Some(Ligacao::Nome { alvo: self.indice.alvo_de(modulo, no), modulo: self.indice.escrito_em(modulo), nome: nome.clone(), usos: 1 }),
                None => Some(Ligacao::Curinga { alvo: self.indice.alvo_de(modulo, no) }),
            },
            Alvo::Modulo(modulo) | Alvo::Oculto(modulo) | Alvo::Incerto(modulo) => Some(Ligacao::Curinga { alvo: self.indice.alvo_de(modulo, no) }),
            Alvo::Externo | Alvo::Duvida(_) => None,
        });
        let primeira = ligacoes.next()??;
        ligacoes.all(|l| l.as_ref() == Some(&primeira)).then_some(primeira)
    }

    /// O destino do caminho, se é o mesmo em todas as árvores em que o arquivo está.
    fn destino(&self, bloco: usize, caminho: &Caminho, fim: Fim, de_use: bool) -> Option<Destino> {
        let mut destinos = self.nos(bloco).iter().map(|&no| match self.indice.seguir(no, bloco, caminho, fim, de_use) {
            Alvo::Modulo(modulo) => {
                let nome = self.indice.nos[modulo].nome.clone();
                Some(Destino { arquivo: self.indice.alvo_de(modulo, no), dentro: self.indice.escrito_em(modulo), nome, modulo: true })
            }
            Alvo::Item(modulo) => {
                let (caminho, i) = self.item(no, bloco, caminho, de_use)?;
                let nome = caminho.segmentos[i].clone();
                Some(Destino { arquivo: self.indice.alvo_de(modulo, no), dentro: self.indice.escrito_em(modulo), nome, modulo: false })
            }
            _ => None,
        });
        let primeiro = destinos.next()??;
        destinos.all(|d| d.as_ref() == Some(&primeiro)).then_some(primeiro)
    }

    /// O caminho com o primeiro nome trocado pelo caminho do `use` que o traz, até onde houver um, e o bloco em que o
    /// resultado se lê.
    pub(super) fn expandir(&self, mut bloco: usize, caminho: &Caminho) -> (usize, Caminho) {
        let mut caminho = caminho.clone();
        for _ in 0..SALTOS {
            let primeiro = usos_de(self.fonte, bloco, &caminho.segmentos[0]).first().copied();
            let Some(i) = primeiro.filter(|_| !caminho.global) else { break };
            let uso = &self.fonte.usos[i];
            // `use nome;` e `use nome::…` de um `nome` igual: não há o que trocar.
            if uso.caminho.segmentos[0] == caminho.segmentos[0] {
                break;
            }
            let mut segmentos = uso.caminho.segmentos.clone();
            segmentos.extend_from_slice(&caminho.segmentos[1..]);
            caminho = Caminho { global: uso.caminho.global, segmentos };
            bloco = uso.escopo;
        }
        (bloco, caminho)
    }

    /// O caminho sem os apelidos e o segmento em que ele termina: o que vem depois do maior prefixo que é um módulo e, sem
    /// nenhum, o primeiro (o `Tipo` de um `Tipo::novo`, esteja em escopo por onde estiver). `None` quando um prefixo é
    /// incerto.
    pub(super) fn item(&self, no: usize, bloco: usize, caminho: &Caminho, de_use: bool) -> Option<(Caminho, usize)> {
        let (bloco, caminho) = self.expandir(bloco, caminho);
        for i in (1..caminho.segmentos.len()).rev() {
            let prefixo = Caminho { global: caminho.global, segmentos: caminho.segmentos[..i].to_vec() };
            match self.indice.seguir(no, bloco, &prefixo, Fim::Prefixo, de_use) {
                Alvo::Modulo(_) => return Some((caminho, i)),
                Alvo::Duvida(_) | Alvo::Incerto(_) => return None,
                _ => {}
            }
        }
        Some((caminho, 0))
    }

    /// O destino certo de uma chamada, como (arquivo, função exibida): o mesmo em todas as árvores em que o arquivo está.
    fn certeza(&self, chamada: &Chamada) -> Option<(String, String)> {
        if chamada.incerta {
            return None;
        }
        let mut certezas = self.nos(chamada.escopo).iter().map(|&no| self.certeza_em(no, chamada));
        let primeira = certezas.next()??;
        certezas.all(|c| c.as_ref() == Some(&primeira)).then_some(primeira)
    }

    fn certeza_em(&self, no: usize, chamada: &Chamada) -> Option<(String, String)> {
        let (mut bloco, mut caminho) = self.expandir(chamada.escopo, &chamada.caminho);
        // `use desenho::desenho;`: a função tem o nome do módulo. `expandir` não troca, que num `desenho::…` o primeiro
        // nome é o módulo; chamado sozinho, é a função do `use`.
        if let ([nome], false) = (caminho.segmentos.as_slice(), caminho.global) {
            let uso = usos_de(self.fonte, bloco, nome).first().map(|&i| &self.fonte.usos[i]);
            if let Some(uso) = uso.filter(|u| u.caminho.segmentos.len() > 1 && u.caminho.segmentos[0] == *nome) {
                (bloco, caminho) = (uso.escopo, uso.caminho.clone());
            }
        }
        let de_use = bloco != chamada.escopo || caminho != chamada.caminho;
        // Um nome solto que nenhum `use` escrito traz não tem destino certo.
        let (funcao, prefixo) = caminho.segmentos.split_last().filter(|(_, prefixo)| !prefixo.is_empty())?;
        let prefixo = Caminho { global: caminho.global, segmentos: prefixo.to_vec() };
        let nome_de = |modulo: usize| &self.indice.nos[modulo].nome;
        match self.indice.seguir(no, bloco, &prefixo, Fim::Prefixo, de_use) {
            // Função livre ou construtor de tupla: o módulo tem de declarar o nome ou reexportá-lo.
            Alvo::Modulo(modulo) if self.oferece(modulo, funcao) => Some((self.indice.alvo_de(modulo, no), format!("{}::{funcao}", nome_de(modulo)))),
            // `Tipo::funcao`: a função tem de estar num `impl` (ou ser a variante) no arquivo em que o tipo é definido.
            Alvo::Item(modulo) => {
                let (prefixo, i) = self.item(no, bloco, &prefixo, de_use)?;
                let tipo = prefixo.segmentos.get(i).filter(|tipo| i + 1 == prefixo.segmentos.len() && self.associa(modulo, tipo, funcao))?;
                Some((self.indice.alvo_de(modulo, no), format!("{}::{tipo}::{funcao}", nome_de(modulo))))
            }
            _ => None,
        }
    }

    /// Se o módulo declara `nome`, o reexporta por um `use` escrito, ou um `use *` dele o traz de um módulo que o declara.
    fn oferece(&self, modulo: usize, nome: &str) -> bool {
        let no = &self.indice.nos[modulo];
        let pelo_glob = |u: &Uso| {
            matches!(self.indice.seguir(modulo, u.escopo, &u.caminho, Fim::Prefixo, true), Alvo::Modulo(origem) if self.declara(origem, nome, false))
        };
        let globs = |fonte: &Fonte| fonte.usos.iter().any(|u| u.nome.is_none() && !u.de_macro && u.escopo == no.escopo && pelo_glob(u));
        self.declara(modulo, nome, false) || self.indice.fonte(&no.arquivo).is_some_and(|fonte| globs(fonte))
    }

    /// Se o módulo declara `nome` (com `tipo`, um tipo) ou o reexporta por um `use` escrito.
    fn declara(&self, modulo: usize, nome: &str, tipo: bool) -> bool {
        self.indice.variantes(modulo).any(|v| {
            let no = &self.indice.nos[v];
            let Some(fonte) = self.indice.fonte(&no.arquivo) else { return false };
            fonte.itens.iter().any(|i| i.dono == no.escopo && i.nome == nome && (i.tipo || !tipo))
                || !tipo && fonte.usos.iter().any(|u| !u.de_macro && u.escopo == no.escopo && u.nome.as_deref() == Some(nome))
        })
    }

    /// Se, no arquivo em que o tipo que o módulo oferece é definido, um `impl` dele tem a função (ou ele tem a variante de
    /// tupla).
    fn associa(&self, modulo: usize, tipo: &str, funcao: &str) -> bool {
        let Some((modulo, tipo)) = self.definicao(modulo, tipo, SALTOS) else { return false };
        let no = &self.indice.nos[modulo];
        let tem = (no.escopo, tipo, funcao.to_string());
        self.indice.fonte(&no.arquivo).is_some_and(|f| f.associadas.contains(&tem))
    }

    /// O módulo que define o tipo que `modulo` oferece como `tipo`, e o nome dele lá: o próprio, ou o de um `use` por
    /// extenso que o reexporta, em cadeia. Um `use *` não é seguido.
    pub(super) fn definicao(&self, modulo: usize, tipo: &str, saltos: usize) -> Option<(usize, String)> {
        if self.declara(modulo, tipo, true) {
            return Some((modulo, tipo.to_string()));
        }
        let no = &self.indice.nos[modulo];
        let fonte = self.indice.fonte(&no.arquivo)?;
        // O caminho do `use` se lê no arquivo em que está escrito.
        let la = Arquivo { indice: self.indice, nome: &no.arquivo, fonte };
        let usos = fonte.usos.iter().filter(|u| !u.de_macro && u.escopo == no.escopo && u.nome.as_deref() == Some(tipo));
        let mut origens = usos.map(|uso| {
            let Alvo::Item(origem) = self.indice.seguir(modulo, uso.escopo, &uso.caminho, Fim::Use, true) else { return None };
            let (caminho, i) = la.item(modulo, uso.escopo, &uso.caminho, true)?;
            (i + 1 == caminho.segmentos.len()).then(|| (origem, caminho.segmentos[i].clone()))
        });
        let (origem, nome) = origens.next()??;
        if saltos == 0 || !origens.all(|o| o.as_ref().is_some_and(|o| o.0 == origem && o.1 == nome)) {
            return None;
        }
        self.definicao(origem, &nome, saltos - 1)
    }
}
