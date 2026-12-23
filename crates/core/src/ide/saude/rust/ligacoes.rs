//! Do que um arquivo escreve ao que ele usa de cada alvo: os nomes e as chamadas com muitos argumentos, pela mesma árvore
//! de módulos das dependências. Na dúvida, o nome não sai e a chamada fica sem destino certo: dela só se diz por onde o
//! nome pode passar (`rastro`), para não sumir.
//!
//! O nome é o item onde o caminho termina; o módulo citado sem item é o próprio nome, e o de um `include!` é o do arquivo.
//! Um `use *` não dá nome nenhum: os nomes soltos que ele traz não se sabem, e ele é contado à parte. O de um enum só traz
//! variantes, e o nome é o enum.
//!
//! À parte vai o que a medida crua segue até a definição (`cru`): cada caminho a partir do módulo em que ele chega, com o
//! que vem depois, e o que cada módulo do arquivo oferece. O `pub use` aparece ali como repasse, e não se segue aqui.
use super::super::caminho::pasta_de;
use super::super::leitor::{ImportBruto, Ligacao, Oferta, Ponto, Resolucao, TUDO};
use super::arvore::Indice;
use super::fonte::{Caminho, Chamada, Citado, Fim, Fonte, Uso, Vis, INCLUIDO};
use super::nomes::Alvo;
use super::rastro;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// `use` que leva a `use` além disto não se segue: ciclo, ou coisa que ninguém escreve.
pub(super) const SALTOS: usize = 8;

/// O que o arquivo usa de outros.
#[derive(Default)]
struct Usados {
    /// Os nomes, como (arquivo alvo, nome), e quantas vezes cada um.
    nomes: BTreeMap<(String, String), usize>,
    /// Para a medida crua.
    pontos: BTreeSet<Ponto>,
}

impl Usados {
    /// Mais `vezes` usos do destino; com 0, só garante que ele esteja lá.
    fn usar(&mut self, destino: &Destino, vezes: usize) {
        let usos = self.nomes.entry((destino.arquivo.clone(), destino.nome.clone())).or_default();
        *usos = (*usos + vezes).max(1);
        self.pontos.insert(destino.ponto());
    }
}

/// Onde um caminho termina.
#[derive(Clone, PartialEq)]
struct Destino {
    arquivo: String,
    /// O arquivo e o módulo escrito nele em que o nome está (`Ponto`).
    lugar: String,
    nome: String,
    /// Do nome em diante, como está escrito: o `Tipo::novo` de um `modulo::Tipo::novo`. Vazio quando o caminho inteiro são
    /// módulos, e o nome é o do último.
    caminho: Vec<String>,
}

impl Destino {
    fn e_modulo(&self) -> bool {
        self.caminho.is_empty()
    }

    fn ponto(&self) -> Ponto {
        Ponto { lugar: self.lugar.clone(), caminho: self.caminho.clone() }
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
    let mut usados = Usados::default();
    // Aonde leva cada `use`, na ordem deles.
    let fim = |uso: &Uso| if uso.nome.is_none() { Fim::Prefixo } else { Fim::Use };
    let destinos: Vec<Option<Destino>> =
        fonte.usos.iter().map(|u| if u.de_macro { None } else { arquivo.destino(u.escopo, &u.caminho, fim(u), true) }).collect();
    let pontos: Vec<Option<Ponto>> = (0..destinos.len()).map(|i| arquivo.ponto(i, &destinos, SALTOS)).collect();
    arquivo.caminhos(imports, resolvidos, &pontos, &mut usados);
    arquivo.usos(&destinos, &mut usados);
    let mut ligacoes = arquivo.globs(&pontos, &mut usados);
    arquivo.repasses(&pontos, &mut usados);
    ligacoes.extend(usados.nomes.into_iter().map(|((alvo, nome), usos)| Ligacao::Nome { alvo, nome, usos }));
    ligacoes.extend(usados.pontos.into_iter().map(Ligacao::Usado));
    ligacoes.extend(arquivo.ofertas(pontos).into_iter().map(Ligacao::Oferta));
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

    /// Um uso por caminho escrito no código, do item em que ele termina; um `include!` usa o arquivo pelo nome. `pontos` são
    /// os dos `use`.
    fn caminhos(&self, imports: &[ImportBruto], resolvidos: &[Resolucao], pontos: &[Option<Ponto>], usados: &mut Usados) {
        for (import, resolucao) in imports.iter().zip(resolvidos) {
            let alvo = match resolucao {
                Resolucao::Interna(alvo) => Some(alvo),
                Resolucao::Externa => None,
                _ => continue,
            };
            if let (Some(alvo), true) = (alvo, import.especificador.starts_with(INCLUIDO)) {
                let nome = alvo.rsplit('/').next().unwrap_or(alvo);
                *usados.nomes.entry((alvo.clone(), nome.to_string())).or_default() += 1;
                usados.pontos.insert(Ponto { lugar: alvo.clone(), caminho: Vec::new() });
                continue;
            }
            let Some((bloco, resto)) = import.especificador.split_once(' ') else { continue };
            let citado = Citado::de(resto);
            // Os `use` contam pelo que se faz com o que trazem, e `mod` não é dependência.
            let Ok(bloco) = bloco.parse() else { continue };
            if citado.de_use || resto.starts_with("mod ") {
                continue;
            }
            let Some(alvo) = alvo else {
                // O de um `macro_rules!` parte de onde a macro for usada.
                if !citado.solto {
                    usados.pontos.extend(self.por_um_repasse(bloco, &citado.caminho, |i| pontos[i].clone()));
                }
                continue;
            };
            if let Some(destino) = self.destino(bloco, &citado.caminho, citado.fim, false).filter(|d| d.arquivo == *alvo) {
                usados.usar(&destino, 1);
            }
        }
    }

    /// O que o `use` da posição `i` traz: o destino dele ou, sem um, o que outro `use` do arquivo diz do começo do caminho.
    fn ponto(&self, i: usize, destinos: &[Option<Destino>], saltos: usize) -> Option<Ponto> {
        if let Some(destino) = &destinos[i] {
            return Some(destino.ponto());
        }
        let uso = &self.fonte.usos[i];
        let outro = |j: usize| if j == i || saltos == 0 { None } else { self.ponto(j, destinos, saltos - 1) };
        (!uso.de_macro).then(|| self.por_um_repasse(uso.escopo, &uso.caminho, outro)).flatten()
    }

    /// O `m1::carregar` de um `use fachada::m1;` em que a fachada só repassa o `m1`. Para a resolução, o que vem depois de um
    /// item é dele, e o caminho é de fora: aqui ele parte do `use`, e quem o segue diz se `m1` é um módulo ou um tipo.
    /// `ponto` diz o que o `use` de uma posição traz.
    fn por_um_repasse(&self, bloco: usize, caminho: &Caminho, ponto: impl Fn(usize) -> Option<Ponto>) -> Option<Ponto> {
        let (primeiro, dentro) = caminho.segmentos.split_first()?;
        if caminho.global || dentro.is_empty() {
            return None;
        }
        let mut achados = usos_de(self.fonte, bloco, primeiro).into_iter().map(ponto);
        let mut achado = achados.next()??;
        // De um módulo que se vê, a resolução já disse o que há.
        if achado.caminho.is_empty() || !achados.all(|outro| outro.as_ref() == Some(&achado)) {
            return None;
        }
        achado.caminho.extend_from_slice(dentro);
        Some(achado)
    }

    /// O que os `use` trazem: cada nome solto escrito é um uso; o que ninguém escreve (um `pub use`, um trait dos métodos,
    /// um `as _`) é um uso só. `destinos` são os deles.
    fn usos(&self, destinos: &[Option<Destino>], usados: &mut Usados) {
        let fonte = self.fonte;
        let com_nome = || fonte.usos.iter().zip(destinos).filter_map(|(uso, destino)| Some((uso.nome.as_ref()?, destino.as_ref()?)));
        for ((bloco, nome), vezes) in &fonte.referencias {
            let mut achados = usos_de(fonte, *bloco, nome).into_iter().map(|i| destinos[i].as_ref());
            let Some(Some(destino)) = achados.next() else { continue };
            // Mais de um `use` com o nome, com destinos diferentes (variantes de `cfg`): não se sabe qual é.
            if !destino.e_modulo() && achados.all(|d| d == Some(destino)) {
                usados.usar(destino, *vezes);
            }
        }
        for (_, destino) in com_nome().filter(|(_, d)| !d.e_modulo()) {
            usados.usar(destino, 0);
        }
        for (bloco, caminho) in &fonte.anonimos {
            if let Some(destino) = self.destino(*bloco, caminho, Fim::Use, true) {
                usados.usar(&destino, 0);
            }
        }
        // O módulo é o próprio nome só quando nada dele é citado: nem por `modulo::…` no código, nem aberto por um
        // `use modulo::*`, nem por outro nome no arquivo.
        let com_item: HashSet<String> = usados.nomes.keys().map(|(alvo, _)| alvo.clone()).collect();
        for (nome, destino) in com_nome().filter(|(_, d)| d.e_modulo()) {
            let como_caminho = fonte.caminhos.iter().any(|(_, primeiro)| primeiro == nome);
            let aberto = fonte.usos.iter().any(|u| u.nome.is_none() && u.caminho.segmentos.first() == Some(nome));
            if !como_caminho && !aberto && !com_item.contains(&destino.arquivo) {
                usados.usar(destino, 0);
            }
        }
    }

    /// O que os módulos do arquivo oferecem: os submódulos, os itens que se veem de fora e o que os `use` repassam. O `use` e o
    /// submódulo privados também contam, que os módulos de dentro os alcançam. `pontos` são os dos `use`.
    fn ofertas(&self, pontos: Vec<Option<Ponto>>) -> Vec<Oferta> {
        let fonte = self.fonte;
        let mut ofertas = Vec::new();
        for bloco in (0..fonte.escopos.len()).filter(|&bloco| fonte.escopos[bloco].modulo == bloco) {
            let Some(&no) = self.nos(bloco).first() else { continue };
            let lugar = self.lugar(self.nome, no);
            let mut oferecer = |nome: Option<&String>, de: Option<Ponto>, vis: &Vis| {
                ofertas.push(Oferta { lugar: lugar.clone(), nome: nome.cloned(), de, aberta: *vis != Vis::Privada });
            };
            for (uso, ponto) in fonte.usos.iter().zip(&pontos).filter(|(u, _)| !u.de_macro && u.escopo == bloco) {
                // Sem se saber aonde leva, o nome só serve para a busca não o procurar num `use *` ao lado.
                if ponto.is_some() || uso.nome.is_some() && uso.vis != Vis::Privada {
                    oferecer(uso.nome.as_ref(), ponto.clone(), &uso.vis);
                }
            }
            for item in fonte.itens.iter().filter(|i| i.dono == bloco && i.vis != Vis::Privada) {
                oferecer(Some(&item.nome), None, &item.vis);
            }
            for (nome, filhos) in &self.indice.nos[no].filhos {
                let vis = filhos.iter().map(|&f| &self.indice.nos[f].vis).find(|vis| **vis != Vis::Privada);
                // Direto da árvore: a resolução hesita entre um `mod` sob `cfg` e o que um `use *` ao lado poderia trazer.
                if let Some(Ok(filho)) = self.indice.filho(no, nome) {
                    let lugar = self.lugar(&self.indice.alvo_de(filho, no), filho);
                    oferecer(Some(nome), Some(Ponto { lugar, caminho: Vec::new() }), vis.unwrap_or(&Vis::Privada));
                }
            }
        }
        ofertas
    }

    /// O módulo `no`, que se chega a ele por `arquivo`, como lugar de um `Ponto`.
    fn lugar(&self, arquivo: &str, no: usize) -> String {
        match self.indice.escrito_em(no) {
            dentro if dentro.is_empty() => arquivo.to_string(),
            dentro => format!("{arquivo}::{dentro}"),
        }
    }

    /// O que os `use *` trazem. O de um enum é um nome a mais nos `usados`; os outros, que não dão nome, saem à parte.
    fn globs(&self, pontos: &[Option<Ponto>], usados: &mut Usados) -> Vec<Ligacao> {
        let mut ligacoes = Vec::new();
        for (uso, ponto) in self.fonte.usos.iter().zip(pontos).filter(|(u, _)| u.nome.is_none() && !u.de_macro) {
            let ligacao = self.glob(uso);
            if let Some(Ligacao::Nome { alvo, nome, .. }) = ligacao {
                usados.nomes.entry((alvo, nome)).or_insert(1);
                continue;
            }
            // Para a medida crua, o caminho escrito, que ela segue pelos repasses; sem ele, o arquivo do módulo.
            let do_modulo = match &ligacao {
                Some(Ligacao::Curinga { alvo }) => Some(Ponto { lugar: alvo.clone(), caminho: Vec::new() }),
                _ => None,
            };
            if let Some(mut ponto) = ponto.clone().or(do_modulo) {
                ponto.caminho.push(TUDO.to_string());
                ligacoes.push(Ligacao::Tudo(ponto));
            }
            ligacoes.extend(ligacao);
        }
        ligacoes
    }

    /// Para a medida crua, o que só um repasse liga ao módulo: `caminhos` e `usos` não chegam lá.
    fn repasses(&self, pontos: &[Option<Ponto>], usados: &mut Usados) {
        // Do módulo inteiro, `usos` já disse se conta.
        for (uso, ponto) in self.fonte.usos.iter().zip(pontos) {
            let Some(mut ponto) = ponto.clone().filter(|p| !p.caminho.is_empty()) else { continue };
            // Aberto por um `use *`, pode ser um enum, que é um nome, ou um módulo, que não dá nenhum: quem o segue diz.
            if uso.nome.is_none() {
                ponto.caminho.push(TUDO.to_string());
            }
            usados.pontos.insert(ponto);
        }
        for (bloco, caminho) in &self.fonte.anonimos {
            usados.pontos.extend(self.por_um_repasse(*bloco, caminho, |i| pontos[i].clone()));
        }
    }

    /// Um `use *`: curinga quando é de um módulo, o nome do enum quando é de um. O mesmo em todas as árvores, ou nada.
    fn glob(&self, uso: &Uso) -> Option<Ligacao> {
        let mut ligacoes = self.nos(uso.escopo).iter().map(|&no| match self.indice.seguir(no, uso.escopo, &uso.caminho, Fim::Prefixo, true) {
            Alvo::Item(modulo) => match uso.caminho.segmentos.last().filter(|nome| self.indice.e_enum(modulo, nome)) {
                Some(nome) => Some(Ligacao::Nome { alvo: self.indice.alvo_de(modulo, no), nome: nome.clone(), usos: 1 }),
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
        let mut destinos = self.nos(bloco).iter().map(|&no| {
            let (modulo, nome, caminho) = match self.indice.seguir(no, bloco, caminho, fim, de_use) {
                Alvo::Modulo(modulo) => (modulo, self.indice.nos[modulo].nome.clone(), Vec::new()),
                Alvo::Item(modulo) => {
                    let (caminho, i) = self.item(no, bloco, caminho, de_use)?;
                    (modulo, caminho.segmentos[i].clone(), caminho.segmentos[i..].to_vec())
                }
                _ => return None,
            };
            let arquivo = self.indice.alvo_de(modulo, no);
            Some(Destino { lugar: self.lugar(&arquivo, modulo), arquivo, nome, caminho })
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
