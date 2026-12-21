//! Por onde o nome de uma chamada pode passar. Quando o destino não é certo, ou parece ser o do próprio módulo, é isto que
//! diz se a função pode vir de fora: os arquivos dos módulos que a declaram ou a repassam, por `use` e `use *`. A dúvida
//! aqui pesa ao contrário da das dependências: antes descartar uma chamada do que perdê-la.
use super::super::leitor::Ligacao;
use super::arvore::Indice;
use super::fonte::{Caminho, Chamada, Fim, Fonte, Uso};
use super::ligacoes::{usos_de, Arquivo, SALTOS};
use super::nomes::Alvo;
use std::collections::{BTreeSet, HashMap};

/// Repasses um atrás do outro além disto não se seguem: ninguém escreve, e a pilha da thread agradece.
const FUNDO: usize = 64;

/// O que se sabe de onde o nome pode vir.
#[derive(Default)]
struct Rastro {
    arquivos: BTreeSet<String>,
    /// Há um caminho que não se segue: pode vir de qualquer lugar.
    solto: bool,
}

/// A chamada de destino incerto, quando o nome dela vem de algum lugar do projeto ou não se sabe de onde; se esse lugar
/// cruza a fronteira do módulo, quem vê é o motor.
pub(super) fn incerta(arquivo: &Arquivo, chamada: &Chamada) -> Option<Ligacao> {
    let mut rastro = Rastro::default();
    let nos = arquivo.nos(chamada.escopo);
    if chamada.generico {
        // O `T::f` é de um trait: o que liga é a assinatura dele. Sem nenhum do projeto que declare `f`, não se sabe.
        let traits = chamada.caminho.segmentos.last().map_or(&[][..], |funcao| arquivo.indice.com_trait(funcao));
        rastro.arquivos.extend(traits.iter().map(|&no| arquivo.indice.nos[no].arquivo.clone()));
        rastro.solto = traits.is_empty();
    } else if nos.is_empty() {
        rastro.solto = fora_da_arvore(arquivo, chamada);
    }
    for &no in nos.iter().filter(|_| !chamada.generico) {
        Busca { indice: arquivo.indice, de: no, rastro: &mut rastro, vistos: HashMap::new(), fundo: 0 }.chamada(arquivo, no, chamada);
    }
    // Num molde, o nome solto de função que aqui não é nada pode ser o de quem usa a macro.
    let solto_no_molde = |nome: &str| chamada.molde && nome.starts_with(|c: char| c.is_lowercase() || c == '_');
    if let [nome] = chamada.caminho.segmentos.as_slice() {
        rastro.solto |= rastro.arquivos.is_empty() && solto_no_molde(nome);
    }
    if rastro.solto || chamada.desconhecida {
        return Some(Ligacao::ChamadaIncerta { alvos: None });
    }
    (!rastro.arquivos.is_empty()).then(|| Ligacao::ChamadaIncerta { alvos: Some(rastro.arquivos.into_iter().collect()) })
}

/// Fora de toda árvore de módulos não há onde conferir: o que começa na crate, numa do projeto ou em `super` pode vir de
/// fora, e um nome solto também, se um `use *` de um desses está à vista.
fn fora_da_arvore(arquivo: &Arquivo, chamada: &Chamada) -> bool {
    let de_fora = |primeiro: &str| matches!(primeiro, "crate" | "$crate" | "super") || arquivo.indice.nomes_de_crate.contains(primeiro);
    let (_, caminho) = arquivo.expandir(chamada.escopo, &chamada.caminho);
    let fonte = arquivo.fonte;
    match caminho.segmentos.as_slice() {
        [nome] => {
            !fonte.itens.iter().any(|i| i.nome == *nome) && fonte.usos.iter().any(|u| u.nome.is_none() && de_fora(&u.caminho.segmentos[0]))
        }
        segmentos => de_fora(&segmentos[0]),
    }
}

/// O que um `use *` diz de um nome.
enum Trouxe {
    Sim,
    Nao,
    /// Não se segue até o fim. Só pesa se nenhum outro o traz: dois não dão o mesmo nome no que compila.
    Talvez,
}

struct Busca<'a, 'r> {
    indice: &'a Indice,
    /// O módulo em que a chamada está: um `use` de outro só traz o que se vê daqui.
    de: usize,
    rastro: &'r mut Rastro,
    /// O que já se procurou, como (módulo, nome), e se se achou: contra ciclo de `use *`.
    vistos: HashMap<(usize, String), bool>,
    /// Quantos módulos já se atravessaram até aqui.
    fundo: usize,
}

impl<'a> Busca<'a, '_> {
    fn arquivo(&self, no: usize) -> Option<Arquivo<'a>> {
        let nome = &self.indice.nos[no].arquivo;
        Some(Arquivo { indice: self.indice, nome, fonte: self.indice.fontes.get(nome)? })
    }

    fn passa(&mut self, no: usize) {
        self.rastro.arquivos.insert(self.indice.nos[no].arquivo.clone());
    }

    /// Os módulos a que se chega de `modulo` descendo pelos nomes, um a um.
    fn submodulos(&self, modulo: usize, nomes: &[String]) -> Vec<usize> {
        let indice = self.indice;
        nomes.iter().fold(vec![modulo], |modulos, nome| {
            let filhos = modulos.iter().flat_map(|&m| indice.variantes(m)).filter_map(|v| indice.nos[v].filhos.get(nome));
            filhos.flatten().copied().collect()
        })
    }

    /// Se o módulo declara `mod nome;`.
    fn declara_mod(&self, modulo: usize, nome: &str) -> bool {
        let bloco = self.indice.nos[modulo].escopo;
        self.arquivo(modulo).is_some_and(|a| a.fonte.modulos.iter().any(|d| d.escopo == bloco && d.nome == nome && d.corpo.is_none()))
    }

    fn chamada(&mut self, arquivo: &Arquivo, no: usize, chamada: &Chamada) {
        let Caminho { global, segmentos } = &chamada.caminho;
        match segmentos.split_last() {
            // `::nome(…)` seria a raiz de uma crate, que não se chama.
            Some((nome, [])) if !global => self.solto_no_bloco(arquivo, no, chamada.escopo, nome),
            Some((nome, prefixo)) if !prefixo.is_empty() => {
                let prefixo = Caminho { global: *global, segmentos: prefixo.to_vec() };
                self.depois_de(arquivo, no, chamada.escopo, &prefixo, nome, false);
            }
            _ => {}
        }
    }

    /// Um nome escrito sozinho no bloco: um item dali, o que um `use` traz ou o que um `use *` pode trazer.
    fn solto_no_bloco(&mut self, arquivo: &Arquivo, no: usize, bloco: usize, nome: &str) {
        let fonte = arquivo.fonte;
        let modulo = fonte.escopos[bloco].modulo;
        let blocos = || std::iter::successors(Some(bloco), |&b| (b != modulo).then(|| fonte.escopos[b].pai));
        let declara = |b: usize| fonte.itens.iter().any(|i| Some(i.dono) == fonte.escopos[b].dono && i.nome == nome);
        if blocos().any(declara) {
            return self.passa(no);
        }
        let usos = usos_de(fonte, bloco, nome);
        if !usos.is_empty() {
            for i in usos {
                self.pelo_use(arquivo, no, &fonte.usos[i]);
            }
            return;
        }
        self.rastro.solto |= fonte.usos.iter().any(|u| u.de_macro && u.nome.as_deref() == Some(nome) && blocos().any(|b| b == u.escopo));
        let (mut sim, mut talvez) = (false, false);
        for uso in fonte.usos.iter().filter(|u| u.nome.is_none() && blocos().any(|b| b == u.escopo)) {
            match self.pelo_glob(arquivo, no, uso, nome) {
                Trouxe::Sim => sim = true,
                Trouxe::Talvez => talvez = true,
                Trouxe::Nao => {}
            }
        }
        self.rastro.solto |= talvez && !sim;
    }

    /// Segue um `use` escrito no módulo `no` até onde está o que ele traz.
    fn pelo_use(&mut self, arquivo: &Arquivo, no: usize, uso: &Uso) {
        // Um `use nome;` traz uma crate, que não se chama.
        let Some((nome, prefixo)) = uso.caminho.segmentos.split_last().filter(|(_, prefixo)| !prefixo.is_empty()) else { return };
        let prefixo = Caminho { global: uso.caminho.global, segmentos: prefixo.to_vec() };
        self.depois_de(arquivo, no, uso.escopo, &prefixo, nome, true);
    }

    /// `prefixo::nome`, escrito no bloco `bloco`.
    fn depois_de(&mut self, arquivo: &Arquivo, no: usize, bloco: usize, prefixo: &Caminho, nome: &str, de_use: bool) {
        let (onde, expandido) = arquivo.expandir(bloco, prefixo);
        let de_use = de_use || onde != bloco || expandido != *prefixo;
        match self.indice.seguir(no, onde, &expandido, Fim::Prefixo, de_use) {
            Alvo::Modulo(modulo) => {
                self.passa(modulo);
                self.membro(modulo, nome);
            }
            Alvo::Item(modulo) => match arquivo.item(no, onde, &expandido, de_use) {
                Some((caminho, i)) => {
                    // `mod a;` ao lado de um `use a::a;`: o segmento também é um módulo, e é nele que o caminho segue.
                    let filhos = self.submodulos(modulo, &caminho.segmentos[i..]);
                    for &filho in &filhos {
                        self.passa(filho);
                        self.membro(filho, nome);
                    }
                    // Um `mod` sem arquivo na análise (de pasta excluída): o que há nele não conta.
                    if filhos.is_empty() && !self.declara_mod(modulo, &caminho.segmentos[i]) {
                        self.associada(modulo, &caminho.segmentos[i], nome);
                    }
                }
                None => {
                    self.passa(modulo);
                    self.rastro.solto = true;
                }
            },
            Alvo::Incerto(modulo) | Alvo::Oculto(modulo) => {
                self.passa(modulo);
                self.rastro.solto = true;
            }
            Alvo::Duvida(_) => self.rastro.solto = true,
            Alvo::Externo => {}
        }
    }

    /// O `nome` que o módulo oferece: o que ele declara, o que um `use` dele repassa e, sem nenhum dos dois, o que os
    /// `use *` dele dão. Cada módulo por onde o nome passa entra no rastro.
    fn membro(&mut self, modulo: usize, nome: &str) -> bool {
        let chave = (modulo, nome.to_string());
        if let Some(&achado) = self.vistos.get(&chave) {
            return achado;
        }
        if self.fundo == FUNDO {
            self.rastro.solto = true;
            return true;
        }
        self.vistos.insert(chave.clone(), false);
        self.fundo += 1;
        let indice = self.indice;
        let variantes: Vec<usize> = indice.variantes(modulo).collect();
        let mut achado = false;
        for &no in &variantes {
            let Some(arquivo) = self.arquivo(no) else { continue };
            let (fonte, bloco, de) = (arquivo.fonte, indice.nos[no].escopo, self.de);
            if fonte.itens.iter().any(|i| i.dono == bloco && i.nome == nome && indice.alcanca(&i.vis, no, de)) {
                self.passa(no);
                achado = true;
            }
            let repassa = |u: &&Uso| u.nome.as_deref() == Some(nome) && fonte.escopos[u.escopo].dono == Some(bloco) && indice.alcanca(&u.vis, no, de);
            for uso in fonte.usos.iter().filter(repassa) {
                self.passa(no);
                achado = true;
                match uso.de_macro {
                    true => self.rastro.solto = true,
                    false => self.pelo_use(&arquivo, no, uso),
                }
            }
        }
        if !achado {
            let mut talvez = None;
            for &no in &variantes {
                let Some(arquivo) = self.arquivo(no) else { continue };
                let (fonte, bloco, de) = (arquivo.fonte, indice.nos[no].escopo, self.de);
                let curinga = |u: &&Uso| u.nome.is_none() && fonte.escopos[u.escopo].dono == Some(bloco) && indice.alcanca(&u.vis, no, de);
                for uso in fonte.usos.iter().filter(curinga) {
                    match self.pelo_glob(&arquivo, no, uso, nome) {
                        Trouxe::Sim => {
                            self.passa(no);
                            achado = true;
                        }
                        Trouxe::Talvez => talvez = Some(no),
                        Trouxe::Nao => {}
                    }
                }
                // Um `include!` ou uma macro que deixa um `use` pode declarar o nome aqui.
                if !achado && indice.origem_oculta(fonte, bloco).is_some() {
                    self.passa(no);
                    achado = true;
                }
            }
            if let Some(no) = talvez.filter(|_| !achado) {
                self.passa(no);
                self.rastro.solto = true;
                achado = true;
            }
        }
        self.vistos.insert(chave, achado);
        self.fundo -= 1;
        achado
    }

    /// O `nome` que o `use *` escrito no módulo `no` pode trazer.
    fn pelo_glob(&mut self, arquivo: &Arquivo, no: usize, uso: &Uso, nome: &str) -> Trouxe {
        let trouxe = |sim: bool| if sim { Trouxe::Sim } else { Trouxe::Nao };
        match self.indice.seguir(no, uso.escopo, &uso.caminho, Fim::Prefixo, true) {
            Alvo::Modulo(modulo) => trouxe(self.membro(modulo, nome)),
            // O `use Enum::*` traz as variantes.
            Alvo::Item(modulo) => {
                let Some((caminho, i)) = arquivo.item(no, uso.escopo, &uso.caminho, true) else { return Trouxe::Talvez };
                let onde = self.associadas(modulo, &caminho.segmentos[i], nome);
                if !onde.is_empty() {
                    self.passa(modulo);
                }
                for &no in &onde {
                    self.passa(no);
                }
                trouxe(!onde.is_empty())
            }
            Alvo::Incerto(_) | Alvo::Oculto(_) | Alvo::Duvida(_) => Trouxe::Talvez,
            Alvo::Externo => Trouxe::Nao,
        }
    }

    /// `Tipo::nome`, com o tipo como o módulo o oferece: por onde o tipo vem e onde está a função.
    fn associada(&mut self, modulo: usize, tipo: &str, nome: &str) {
        self.passa(modulo);
        self.membro(modulo, tipo);
        let onde = self.associadas(modulo, tipo, nome);
        // Um tipo do projeto sem `impl` à vista: a função é de um trait, de um `derive` ou de uma macro que o leitor não
        // segue. Sem tipo nenhum (um apelido de crate de fora, um módulo gerado), basta por onde o nome veio.
        self.rastro.solto |= onde.is_empty() && self.arquivo(modulo).is_some_and(|a| a.definicao(modulo, tipo, SALTOS).is_some());
        for no in onde {
            self.passa(no);
        }
    }

    /// Os módulos que dão `funcao` ao tipo: o que o define, se a tem (ou se é um trait que a declara), senão os de todo
    /// `impl` dela na mesma crate que possa ser do mesmo tipo.
    fn associadas(&self, modulo: usize, tipo: &str, funcao: &str) -> Vec<usize> {
        self.associadas_ate(modulo, tipo, funcao, SALTOS)
    }

    fn associadas_ate(&self, modulo: usize, tipo: &str, funcao: &str, saltos: usize) -> Vec<usize> {
        let definicao = self.arquivo(modulo).and_then(|a| a.definicao(modulo, tipo, SALTOS));
        let tipo = definicao.as_ref().map_or(tipo, |(_, nome)| nome.as_str());
        if let Some((onde, _)) = definicao {
            let tem = (self.indice.nos[onde].escopo, tipo.to_string(), funcao.to_string());
            let la = |f: &Fonte| f.associadas.contains(&tem) || f.associadas_incertas.contains(&tem) || f.de_trait.contains(&tem);
            if self.arquivo(onde).is_some_and(|a| la(a.fonte)) {
                return vec![onde];
            }
            // Num `type A = B<…>;` as funções são as de `B`.
            let apelidado = self.arquivo(onde).and_then(|a| {
                let meu = a.fonte.tipos_apelidados.iter().find(|t| t.0 == tem.0 && t.1 == tipo);
                meu.map(|t| t.2.clone())
            });
            if let (Some(alvo), true) = (apelidado, saltos > 0) {
                let ultimo = alvo.segmentos.last().map_or("", String::as_str);
                return match self.indice.seguir(onde, tem.0, &alvo, Fim::Use, false) {
                    Alvo::Item(destino) => self.associadas_ate(destino, ultimo, funcao, saltos - 1),
                    _ => Vec::new(),
                };
            }
        }
        let krate = self.indice.nos[modulo].krate;
        let mesmo = |no: usize| match (&definicao, self.arquivo(no).and_then(|a| a.definicao(no, tipo, SALTOS))) {
            (Some(um), Some(outro)) => *um == outro,
            _ => true,
        };
        self.indice.com_impl(tipo, funcao).iter().copied().filter(|&no| self.indice.nos[no].krate == krate && mesmo(no)).collect()
    }
}
