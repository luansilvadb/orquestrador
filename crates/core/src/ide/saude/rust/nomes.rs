//! O que um caminho quer dizer num módulo, na ordem do Rust: o que o bloco declara (submódulo, item e `use`), `use *` e,
//! por último, nome de crate. O que não se acha em nada disso (`std`, um tipo, um enum) é de fora: não vira dependência
//! por parecer com o nome de um arquivo.
//!
//! # Fronteira da garantia
//!
//! Sem o compilador não há certeza total sobre o que um nome quer dizer em Rust, e perseguir cada caso artificial não
//! termina. O crivo vale para Rust escrito de forma convencional, e o critério é não haver dependência falsa em código
//! real.
//!
//! ## O que o leitor garante
//!
//! **Falhar fechado**: perder uma dependência é aceitável, inventar não é. Quando as origens que ele vê não dizem com
//! certeza o que um nome é no escopo em que é usado, ele não escolhe um alvo. Se o arquivo do módulo pai do ponto ambíguo
//! for um alvo certo, aponta para ele (`Item`, `Incerto`); se não, a resolução é `NaoResolvida` com o motivo (`Duvida`), e
//! o motor deixa de avaliar a coesão das pastas acima.
//!
//! Não se enumera, e é dúvida:
//! - um `use *` do pacote (ou de uma crate que o alcance, ver abaixo) cujo caminho não chega com certeza a um módulo (por reexportação, em cadeia) ou que chega a um
//!   que varia com o `cfg`: repetido ou com `cfg_attr(path)`;
//! - o que um `use` escrito numa macro traria (na invocação ou num `macro_rules!` do projeto) e o que um `include!`
//!   declararia;
//! - o que só se declara sob `cfg`, quando o nome também pode ser outra coisa.
//!
//! O que não vira dúvida:
//! - um `use nome::…` em que `nome` é uma crate é a crate, no bloco dele e nos de fora: um `use *` que trouxesse o mesmo
//!   nome daria erro de ambiguidade no compilador (E0659), e pelo mesmo erro o que um `use *` seguido traz vale;
//! - um `use *` de biblioteca de fora (`std`, `core`, `alloc` e as dependências sem `path`) não põe em dúvida o que é
//!   crate ou módulo do projeto;
//! - um nome que no projeto não é de módulo, de crate nem de apelido não leva a arquivo nenhum, venha de onde vier;
//! - um submódulo escrito sob `cfg` ao lado de um `use *` de fora: `modulo::…` é ele, que passa na frente do `use *`;
//! - um módulo com um arquivo por sistema, todos na mesma pasta: não se sabe o arquivo, e a dependência é da pasta;
//! - um `use *` de enum só traz variantes, que não são caminho para nada;
//! - o nome de um atributo (`#[case::nome]`, do `rstest`) sem o primeiro pedaço à vista como módulo ou crate do projeto:
//!   um `use *` que não se segue não o põe à vista, e o nome é de fora;
//! - o que não se segue num `use *` de outra crate do projeto que não alcança o pacote de quem escreve o nome (pelas
//!   dependências que não são de dev): como crates não formam ciclo, de lá não sai arquivo do pacote, e a dependência para
//!   a crate o próprio `use` já prova. A que alcança o pacote (uma `dev-dependency` que depende dele, a lib vista pelos
//!   testes) continua em dúvida. Se o que ela alcança tem um módulo ou apelido com o nome, ele também não cai na crate de
//!   mesmo nome;
//! - `std`, `core`, `alloc`, `proc_macro` e `test` por causa de um `use *`, sem módulo ou crate do projeto com o nome que
//!   se veja dali;
//! - `use pai::nome;` seguido de `nome::…` no código usa o submódulo, traga o que trouxer junto um `use *` de fora.
//!
//! ## Limites conhecidos
//!
//! Casos em que o leitor pode errar por não ver o que o compilador vê. Todos passam no `cargo check`, e nenhum é o modo
//! comum de escrever. Quando ele detecta a ambiguidade, falha fechado; quando não detecta, erra:
//! - `mod` e `use` gerados por um `macro_rules!` definido em outro arquivo, ou invocado por apelido ou por outra macro;
//! - um item sob um `#[cfg]` desligado junto de um `use *` que traria o mesmo nome;
//! - o mesmo nome trazido por `use *` num escopo e por `use … as nome` em outro;
//! - um tipo declarado dentro de uma função com o nome do que um `use *` traria, e o `use *` é descartado;
//! - um `use` sob `cfg` dentro de uma função com o nome de um módulo local, que ele sombreia;
//! - um parâmetro genérico com o nome de uma crate do projeto: `fn f<util: T>() { util::g() }`;
//! - o que uma macro de fora do projeto, um atributo ou um `derive` geram sem estar escrito;
//! - um `#![cfg(…)]` no topo do arquivo, que não é avaliado nem contado;
//! - um `use *` de biblioteca de fora, ou de outra crate que não alcança o pacote, que traz um nome igual ao de uma crate
//!   ou módulo do projeto: com `use std::*;` e uma crate `fmt`, o `fmt::format` é o do `std`, e o leitor aponta a crate;
//! - o que um `[patch]` ou um `#[path]` para dentro de outro pacote levam de um lado a outro;
//! - um apelido (`use x as core;`) com o nome de uma das bibliotecas da linguagem, trazido por um `use *` que não se segue.
//!
//! Na contagem das chamadas com muitos argumentos (Posição e descartadas), em casos raros:
//! - num arquivo que a gramática não reconhece por inteiro, podem não ser contadas as de guarda de `match`
//!   (`_ if f(1, 2, 3, 4) =>`), em `f(…) | x` e em bloco `const` dentro de `impl`;
//! - podem não ser contadas as que têm metavariável ou repetição de `macro_rules!` nos argumentos:
//!   `f($t { x: 1 }, 2, 3, 4)`, `f({ $($c)* }, 2, 3, 4)`, `f(1, 2, 3, 4, $($a),*)`;
//! - podem contar a mais nas descartadas o `Tipo::f` sem `impl` à vista (gerado por macro ou `derive`) e o `$f(…)` de um
//!   `macro_rules!`.
use super::super::caminho::pasta_de;
use super::arvore::{Indice, No};
use super::fonte::{Caminho, Fim, Fonte, Uso, Vis};
use std::collections::HashSet;

/// `use` que leva a `use` além disto é ciclo ou coisa que ninguém escreve.
const SALTOS: usize = 32;
/// As bibliotecas que vêm com a linguagem.
const DA_LINGUAGEM: [&str; 5] = ["std", "core", "alloc", "proc_macro", "test"];
const ACIMA_DA_RAIZ: &str = "`super` acima da raiz da crate";
const MAIS_DE_UM_USE: &str = "mais de um `use` com este nome";
const FUNDO_DEMAIS: &str = "`use` em cadeia longa demais";
const GLOB_OPACO: &str = "um `use *` que não se segue por inteiro pode trazer este nome";
const USE_DE_MACRO: &str = "um `use` dentro de macro pode trazer este nome";
const INCLUSAO: &str = "um `include!` pode declarar este nome";
const DISPUTA: &str = "o nome é um submódulo e também um item ou `use`";
const SOB_CFG: &str = "o nome só é declarado sob `cfg` e pode ser outra coisa";

#[derive(Clone, Copy, Debug)]
pub(super) enum Alvo {
    /// O caminho inteiro são módulos.
    Modulo(usize),
    /// Um item (tipo, função, macro) do módulo, ou algo dentro dele.
    Item(usize),
    /// O caminho segue por um nome do módulo que não serve daqui (não se vê, ou é uma função onde se pede um módulo ou um
    /// tipo): certo é só o módulo, e um `use` assim não traz o nome.
    Oculto(usize),
    /// O nome existe, mas as declarações de um `cfg` discordam sobre o que ele é: certo é só o módulo, e um `use` assim
    /// traz o nome.
    Incerto(usize),
    Externo,
    Duvida(&'static str),
}

/// Os `use` já em seguimento, como (nó, índice): um `use` não serve para resolver a si mesmo.
type Vistos = Vec<(usize, usize)>;

/// Uma busca de um nome pelos `use *`.
struct Busca<'a> {
    nome: &'a str,
    fim: Fim,
    /// Os módulos já olhados, cada um com o ancestral comum de quem olhava, que é o que decide o que se vê: só com o
    /// módulo, o resultado dependeria da ordem dos `use`.
    passados: HashSet<(usize, Option<usize>)>,
    /// Já se está dentro de um `use *` de uma crate que não alcança o pacote de quem escreve o nome: os de dentro dele
    /// também não alcançam.
    alheia: bool,
}

impl<'a> Busca<'a> {
    fn de(nome: &'a str, fim: Fim) -> Busca<'a> {
        Busca { nome, fim, passados: HashSet::new(), alheia: false }
    }

    /// Outra, do mesmo nome, sem o que esta já olhou.
    fn de_novo(&self, alheia: bool) -> Busca<'a> {
        Busca { alheia, ..Busca::de(self.nome, self.fim) }
    }
}

/// O que os `use *` e os `include!` podem fazer um nome ser.
#[derive(Default)]
struct Trazido {
    /// O que os `use *` seguidos por inteiro trazem.
    alvo: Option<Alvo>,
    /// Há um `use *` de biblioteca de fora, que só traz coisas de fora: não põe o nome em dúvida, mas um `use` do
    /// submódulo ainda pode trazer junto o que vier dele (`glob_pode_trazer`).
    de_fora: bool,
    /// Há uma origem que não se enumera e que pode trazer algo do projeto: o motivo.
    opaco: Option<&'static str>,
    /// Um `use *` de outra crate que não se segue pode ser quem dá o nome: sem outra origem, ele é de fora, e não cai na
    /// crate de mesmo nome.
    encoberto: bool,
}

impl Trazido {
    /// Se há algo que não se conferiu: um glob que não se segue ou uma dúvida achada no caminho.
    fn nao_se_sabe(&self) -> bool {
        self.opaco.is_some() || matches!(self.alvo, Some(Alvo::Duvida(_)))
    }

    /// Fica o menor dos motivos, para a resposta não depender da ordem dos `use`.
    fn duvidar(&mut self, motivo: &'static str) {
        self.opaco = Some(self.opaco.map_or(motivo, |outro| outro.min(motivo)));
    }

    /// O que vale do que veio de uma crate que não alcança o pacote de quem escreve o nome: o que se achou, e nenhuma
    /// dúvida, porque nada de lá é arquivo do pacote. O que não se sabe fica como coisa de fora.
    fn de_outra_crate(self) -> Trazido {
        let de_fora = self.de_fora || self.nao_se_sabe();
        Trazido { alvo: self.alvo.filter(|alvo| !matches!(alvo, Alvo::Duvida(_))), de_fora, opaco: None, encoberto: self.encoberto }
    }
}

/// Aonde leva o caminho de um `use *`.
enum Destino {
    /// Um módulo, que se enumera.
    Modulo(usize),
    /// Um enum, de que só saem variantes.
    Variantes,
    DeFora,
    Opaco,
}

/// Quem vê o submódulo, entre as declarações dele.
enum Visao {
    Toda,
    /// Só em algumas variantes de `cfg`.
    Parte,
    Nenhuma,
}

impl Indice {
    /// Para onde leva o caminho escrito no bloco `bloco` do módulo `no`; `fim` diz o que o último segmento pode ser, e
    /// `de_use`, que está escrito num `use`.
    pub(super) fn seguir(&self, no: usize, bloco: usize, caminho: &Caminho, fim: Fim, de_use: bool) -> Alvo {
        self.seguir_com(no, bloco, caminho, fim, de_use, &mut Vec::new(), true)
    }

    /// Se o primeiro nome do caminho é, à vista do bloco, um módulo ou crate do projeto. O que só um `use *` que não se
    /// segue, uma macro ou um `include!` poderiam trazer não está à vista.
    pub(super) fn a_vista(&self, no: usize, bloco: usize, caminho: &Caminho) -> bool {
        let primeiro = Caminho { global: caminho.global, segmentos: caminho.segmentos.iter().take(1).cloned().collect() };
        match self.seguir(no, bloco, &primeiro, Fim::Prefixo, false) {
            Alvo::Externo => false,
            Alvo::Duvida(motivo) => !matches!(motivo, GLOB_OPACO | USE_DE_MACRO | INCLUSAO),
            _ => true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn seguir_com(&self, no: usize, bloco: usize, caminho: &Caminho, fim: Fim, de_use: bool, vistos: &mut Vistos, com_globs: bool) -> Alvo {
        let Some((primeiro, resto)) = caminho.segmentos.split_first() else { return Alvo::Externo };
        let krate = self.nos[no].krate;
        let fim_do_primeiro = if resto.is_empty() { fim } else { Fim::Prefixo };
        let inicio = match primeiro.as_str() {
            nome if caminho.global => self.crate_de_nome(krate, nome, vistos),
            "crate" | "$crate" => Some(Alvo::Modulo(self.crates[krate].raiz)),
            "self" => Some(Alvo::Modulo(no)),
            "super" => Some(self.nos[no].pai.map_or(Alvo::Duvida(ACIMA_DA_RAIZ), Alvo::Modulo)),
            "Self" => None,
            nome => self.procurar(no, bloco, nome, fim_do_primeiro, de_use, vistos, com_globs).or_else(|| self.crate_de_nome(krate, nome, vistos)),
        };
        let mut atual = match inicio {
            None => return Alvo::Externo,
            Some(Alvo::Modulo(modulo)) => modulo,
            // O que vem depois de um item (`Tipo::funcao`, `Enum::Variante`) é dele.
            Some(Alvo::Item(_)) if !resto.is_empty() => return Alvo::Externo,
            Some(outro) => return outro,
        };
        for (i, segmento) in resto.iter().enumerate() {
            if segmento == "super" {
                let Some(pai) = self.nos[atual].pai else { return Alvo::Duvida(ACIMA_DA_RAIZ) };
                atual = pai;
                continue;
            }
            let fim = if i + 1 == resto.len() { fim } else { Fim::Prefixo };
            atual = match self.submodulo(atual, segmento, fim, &[no], vistos) {
                None if fim == Fim::Prefixo && self.so_valor(atual, segmento) => return Alvo::Oculto(atual),
                None => return Alvo::Item(atual),
                Some(filho) => match (self.visao(atual, segmento, &[no]), filho) {
                    (Visao::Nenhuma, _) => return Alvo::Oculto(atual),
                    (Visao::Parte, _) => return Alvo::Incerto(atual),
                    (Visao::Toda, Ok(filho)) => filho,
                    (Visao::Toda, Err(motivo)) => return Alvo::Duvida(motivo),
                },
            };
        }
        Alvo::Modulo(atual)
    }

    /// O módulo e as variantes de `cfg` dele, que repartem o que declaram.
    pub(super) fn variantes(&self, no: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(no).chain(self.nos[no].variantes.iter().copied())
    }

    /// O submódulo `nome`; `Err` quando as variantes dele (as de um `cfg`) estão em pastas diferentes. Com um arquivo por
    /// sistema na mesma pasta, vale por todas a primeira (`Indice::alvo_de`), se o `mod` é do mesmo módulo.
    pub(super) fn filho(&self, no: usize, nome: &str) -> Option<Result<usize, &'static str>> {
        let mut filhos = self.variantes(no).filter_map(|v| self.nos[v].filhos.get(nome)).flatten();
        let primeiro = *filhos.next()?;
        let No { arquivo, variantes, .. } = &self.nos[primeiro];
        let equivale = |f: &usize| {
            let outro = &self.nos[*f].arquivo;
            outro == arquivo || variantes.contains(f) && pasta_de(outro) == pasta_de(arquivo)
        };
        Some(if filhos.all(equivale) { Ok(primeiro) } else { Err("mais de um módulo com este nome") })
    }

    /// O submódulo `nome`, quando o segmento só pode ser ele; `None` quando pode ser um item do módulo.
    fn submodulo(&self, no: usize, nome: &str, fim: Fim, de: &[usize], vistos: &mut Vistos) -> Option<Result<usize, &'static str>> {
        if fim == Fim::Item {
            return None;
        }
        let filho = self.filho(no, nome)?;
        (!self.declara(no, nome, fim == Fim::Use, de, vistos)).then_some(filho)
    }

    /// Se o módulo tem `nome`, ou pode ter, também fora dos submódulos: um tipo ou um `use` e, com `tudo`, qualquer item,
    /// o que um `include!` declare e o que um `use *` dele possa trazer a `de`.
    fn declara(&self, no: usize, nome: &str, tudo: bool, de: &[usize], vistos: &mut Vistos) -> bool {
        let krate = &self.crates[self.nos[no].krate];
        if tudo && no == krate.raiz && krate.exportadas.contains(nome) {
            return true;
        }
        // Sob `cfg` o submódulo pode não estar lá, e aí o que um `use *` traz não é escondido.
        let sob_cfg = self.so_sob_cfg(no, self.nos[no].escopo, nome);
        self.variantes(no).any(|no| {
            let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return false };
            let bloco = self.nos[no].escopo;
            fonte.itens.iter().any(|i| i.dono == bloco && i.nome == nome && (tudo || i.tipo))
                || fonte.usos.iter().any(|u| {
                    // O `use` de dentro só não disputa onde a disputa seria de tipos.
                    fonte.vale_em(u, bloco) && u.nome.as_deref() == Some(nome) && (tudo || !de_dentro(&u.caminho, nome))
                })
                || (tudo || sob_cfg) && (self.origem_oculta(fonte, bloco).is_some() || self.glob_pode_trazer(no, nome, tudo, sob_cfg, de, vistos))
        })
    }

    /// Se um `use *` do módulo pode levar a `de` algo que se chama `nome` e disputa com o submódulo: o que não é só módulo
    /// ou, com `ate_modulo`, qualquer coisa. Num `nome::…` (sem `tudo`), o que vem de fora não disputa, que o `mod` escrito
    /// passa na frente dele: só um `use` do submódulo traz junto a função que venha de lá.
    fn glob_pode_trazer(&self, no: usize, nome: &str, tudo: bool, ate_modulo: bool, de: &[usize], vistos: &mut Vistos) -> bool {
        let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return false };
        let bloco = self.nos[no].escopo;
        let quem = [de, &[no]].concat();
        let de_fora_disputa = tudo && !de.first().is_some_and(|&de| self.usa_como_caminho(de, nome));
        let globs = fonte.usos.iter().enumerate().filter(|(_, uso)| uso.nome.is_none() && fonte.vale_em(uso, bloco));
        globs.filter(|(_, uso)| self.todos_alcancam(&uso.vis, no, de)).any(|(i, uso)| {
            // Já em seguimento, ou fundo demais: não se confere, então pode.
            if vistos.len() >= SALTOS || vistos.contains(&(no, i)) {
                return true;
            }
            vistos.push((no, i));
            let trazido = self.dado_pelo_glob(no, uso, nome, &quem, vistos);
            vistos.pop();
            let disputa = trazido.alvo.is_some_and(|alvo| ate_modulo || !matches!(alvo, Alvo::Modulo(_)));
            disputa || trazido.opaco.is_some() || trazido.de_fora && de_fora_disputa
        })
    }

    /// O que um `use *` de `no` pode dar a `quem` pelo nome, seja módulo, item ou variante de enum.
    fn dado_pelo_glob(&self, no: usize, uso: &Uso, nome: &str, quem: &[usize], vistos: &mut Vistos) -> Trazido {
        let alheio = !self.alcanca_o_pacote(self.de_onde(no, uso, vistos), quem[0]);
        let mut trazido = Trazido::default();
        match self.destino(no, uso, vistos) {
            Destino::Modulo(modulo) => self.membro(modulo, &mut Busca::de(nome, Fim::Use).de_novo(alheio), quem, vistos, &mut trazido),
            Destino::Variantes => trazido.alvo = Some(Alvo::Item(no)),
            Destino::DeFora => trazido.de_fora = true,
            Destino::Opaco => trazido.duvidar(GLOB_OPACO),
        }
        if alheio { trazido.de_outra_crate() } else { trazido }
    }

    /// Se o módulo `no` escreve `nome::…` no código.
    fn usa_como_caminho(&self, no: usize, nome: &str) -> bool {
        self.fonte(&self.nos[no].arquivo).is_some_and(|fonte| fonte.caminhos.contains(&(self.nos[no].escopo, nome.to_string())))
    }

    /// Se o bloco `dono` tem uma origem de nomes que não se enumera: um `include!` ou a invocação de uma macro do projeto
    /// que deixa um `use`.
    pub(super) fn origem_oculta(&self, fonte: &Fonte, dono: usize) -> Option<&'static str> {
        if fonte.inclusoes.contains(&dono) {
            return Some(INCLUSAO);
        }
        self.macros_com_use.iter().any(|nome| fonte.invocacoes.contains(&(dono, nome.clone()))).then_some(USE_DE_MACRO)
    }

    /// Se `nome` é no módulo com certeza só função, constante, `static` ou macro, que não são caminho para nada. Com um
    /// `use *`, uma origem oculta ou variantes de `cfg` no módulo não há essa certeza.
    fn so_valor(&self, no: usize, nome: &str) -> bool {
        let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return false };
        let bloco = self.nos[no].escopo;
        let itens = || fonte.itens.iter().filter(|i| i.dono == bloco && i.nome == nome);
        self.nos[no].variantes.is_empty()
            && self.filho(no, nome).is_none()
            && self.origem_oculta(fonte, bloco).is_none()
            && itens().next().is_some()
            && itens().all(|i| !i.tipo)
            && !fonte.usos.iter().any(|u| fonte.vale_em(u, bloco) && u.nome.as_deref().is_none_or(|n| n == nome))
    }

    /// Se o que `dono` declara com `vis` se vê de `de`, com certeza.
    pub(super) fn alcanca(&self, vis: &Vis, dono: usize, de: usize) -> bool {
        let ate = match vis {
            Vis::Publica => return true,
            Vis::Crate => return self.nos[de].krate == self.nos[dono].krate,
            Vis::Privada => Some(dono),
            Vis::Em(caminho) => self.limite(dono, caminho),
        };
        ate.is_some_and(|ate| self.dentro(de, ate))
    }

    /// Se todos os de `quem` veem, com certeza, o que `dono` declara com `vis`.
    fn todos_alcancam(&self, vis: &Vis, dono: usize, quem: &[usize]) -> bool {
        quem.iter().all(|&de| self.alcanca(vis, dono, de))
    }

    /// Se `no` é `ate` ou está dentro dele.
    fn dentro(&self, no: usize, ate: usize) -> bool {
        std::iter::successors(Some(no), |&no| self.nos[no].pai).any(|no| no == ate)
    }

    /// O módulo mais fundo que contém todos de `quem`; `None` quando são de crates diferentes.
    fn comum(&self, quem: &[usize]) -> Option<usize> {
        std::iter::successors(quem.first().copied(), |&no| self.nos[no].pai).find(|&acima| quem.iter().all(|&de| self.dentro(de, acima)))
    }

    /// O módulo de um `pub(super)` ou `pub(in …)` escrito em `dono`.
    fn limite(&self, dono: usize, caminho: &[String]) -> Option<usize> {
        let (primeiro, resto) = caminho.split_first()?;
        let mut atual = match primeiro.as_str() {
            "crate" => self.crates[self.nos[dono].krate].raiz,
            "self" => dono,
            "super" => self.nos[dono].pai?,
            _ => return None,
        };
        for nome in resto {
            atual = match nome.as_str() {
                "super" => self.nos[atual].pai?,
                nome => self.filho(atual, nome)?.ok()?,
            };
        }
        Some(atual)
    }

    /// Quem, entre os `mod nome` de `no` e das variantes dele, se vê de todos em `de`.
    fn visao(&self, no: usize, nome: &str, de: &[usize]) -> Visao {
        let (mut vistas, mut escondidas) = (false, false);
        for variante in self.variantes(no) {
            for &filho in self.nos[variante].filhos.get(nome).into_iter().flatten() {
                if self.todos_alcancam(&self.nos[filho].vis, variante, de) {
                    vistas = true;
                } else {
                    escondidas = true;
                }
            }
        }
        match (vistas, escondidas) {
            (_, false) => Visao::Toda,
            (true, true) => Visao::Parte,
            (false, true) => Visao::Nenhuma,
        }
    }

    /// O nome em escopo no bloco: sobe os blocos até o do módulo, e não passa dele.
    #[allow(clippy::too_many_arguments)]
    fn procurar(&self, no: usize, mut bloco: usize, nome: &str, fim: Fim, de_use: bool, vistos: &mut Vistos, com_globs: bool) -> Option<Alvo> {
        let fonte = self.fonte(&self.nos[no].arquivo)?;
        loop {
            if let Some(alvo) = self.declarado(no, bloco, nome, fim, vistos) {
                // Com o `cfg` falso a declaração some, e o nome passa a ser a outra coisa que puder ser.
                let outra = self.so_sob_cfg(no, bloco, nome)
                    && (self.crate_do_projeto(self.nos[no].krate, nome, vistos) || com_globs && self.pelos_globs(no, bloco, nome, fim, vistos).is_some());
                return Some(if outra { Alvo::Duvida(SOB_CFG) } else { alvo });
            }
            if com_globs && !self.crate_provada(no, bloco, nome, de_use, vistos) {
                if let Some(alvo) = self.pelos_globs(no, bloco, nome, fim, vistos) {
                    return Some(alvo);
                }
            }
            if bloco == self.nos[no].escopo || fonte.escopos[bloco].pai == bloco {
                return None;
            }
            bloco = fonte.escopos[bloco].pai;
        }
    }

    /// O que o próprio bloco diz de `nome`: submódulo, tipo e `use`, que ganham de um `use *` e de uma crate.
    fn declarado(&self, no: usize, bloco: usize, nome: &str, fim: Fim, vistos: &mut Vistos) -> Option<Alvo> {
        if bloco == self.nos[no].escopo && self.filho(no, nome).is_some() {
            return Some(self.pelo_submodulo(no, nome, fim, &[no], vistos));
        }
        let fonte = self.fonte(&self.nos[no].arquivo)?;
        let dono = fonte.escopos[bloco].dono;
        let tipo = fonte.itens.iter().any(|i| Some(i.dono) == dono && i.tipo && i.nome == nome).then_some(Alvo::Item(no));
        match self.explicito(no, bloco, nome, fim, vistos, |_| true) {
            Some(uso) => Some(self.um_so(tipo, uso, fim)),
            None => tipo.or_else(|| talvez_de_macro(fonte, bloco, nome).then_some(Alvo::Duvida(USE_DE_MACRO))),
        }
    }

    /// O que o nome de um submódulo de `no` quer dizer a quem o vê.
    fn pelo_submodulo(&self, no: usize, nome: &str, fim: Fim, de: &[usize], vistos: &mut Vistos) -> Alvo {
        let filho = match fim {
            Fim::Prefixo if self.disputado(no, nome, de, vistos) => return Alvo::Duvida(DISPUTA),
            Fim::Prefixo => self.filho(no, nome),
            _ => self.submodulo(no, nome, fim, de, vistos),
        };
        filho.map_or(Alvo::Item(no), |filho| filho.map_or_else(Alvo::Duvida, Alvo::Modulo))
    }

    /// Se um tipo ou um `use` (sob `cfg`, também um `use *`) disputa com o submódulo o que `nome::…` quer dizer. Um `use`
    /// de função não disputa.
    fn disputado(&self, no: usize, nome: &str, de: &[usize], vistos: &mut Vistos) -> bool {
        if self.so_sob_cfg(no, self.nos[no].escopo, nome) && self.glob_pode_trazer(no, nome, false, true, de, vistos) {
            return true;
        }
        self.variantes(no).any(|no| {
            let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return false };
            let bloco = self.nos[no].escopo;
            fonte.itens.iter().any(|i| i.dono == bloco && i.tipo && i.nome == nome)
                || talvez_de_macro(fonte, bloco, nome)
                || self.explicito(no, bloco, nome, Fim::Prefixo, vistos, |uso| !de_dentro(&uso.caminho, nome)).is_some()
        })
    }

    /// Se o bloco declara `nome` só sob `cfg`. De dentro de uma variante, o submódulo que é só de outra também.
    fn so_sob_cfg(&self, no: usize, bloco: usize, nome: &str) -> bool {
        if bloco == self.nos[no].escopo && self.filho(no, nome).is_some() {
            return self.nos[no].filhos.get(nome).is_none_or(|filhos| filhos.iter().all(|&f| self.nos[f].cfg));
        }
        let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return false };
        let dono = fonte.escopos[bloco].dono;
        let itens = fonte.itens.iter().filter(|i| Some(i.dono) == dono && i.tipo && i.nome == nome).map(|i| i.cfg);
        let usos = fonte.usos.iter().filter(|u| !u.de_macro && u.escopo == bloco && u.nome.as_deref() == Some(nome)).map(|u| u.cfg);
        let mut declaracoes = itens.chain(usos).peekable();
        declaracoes.peek().is_some() && declaracoes.all(|cfg| cfg)
    }

    /// Se o compilador prova que `nome` é a crate apesar dos `use *` do bloco: um `use nome::…` escrito nele ou mais para
    /// dentro daria erro de ambiguidade se algum o trouxesse.
    fn crate_provada(&self, no: usize, bloco: usize, nome: &str, de_use: bool, vistos: &mut Vistos) -> bool {
        let krate = self.nos[no].krate;
        // `std` e `core` estão sempre à mão, como uma dependência.
        if !matches!(nome, "std" | "core") && !self.crates[krate].de_fora.contains(nome) && self.crate_de_nome(krate, nome, vistos).is_none() {
            return false;
        }
        let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return false };
        de_use
            || fonte.usos.iter().any(|u| {
                // Sob `cfg` ou numa macro o `use` pode não existir, e `use ::nome` não disputa com o que está em escopo.
                let vale = !u.de_macro && !u.cfg && !u.de_crate && !u.caminho.global;
                vale && u.caminho.segmentos.first().is_some_and(|primeiro| primeiro == nome) && contem(fonte, bloco, u.escopo)
            })
    }

    /// O que os `use *` e `include!` do bloco fazem de `nome`; `None` quando não mudam o que ele é.
    fn pelos_globs(&self, no: usize, bloco: usize, nome: &str, fim: Fim, vistos: &mut Vistos) -> Option<Alvo> {
        let mut trazido = Trazido::default();
        self.por_glob(no, bloco, &mut Busca::de(nome, fim), &[no], vistos, &mut trazido);
        // Sem módulo, crate ou apelido com o nome, nada do projeto pode ser ele. O de uma biblioteca da linguagem só com um
        // módulo ou crate que se veja daqui.
        let nomeavel = trazido.opaco.filter(|_| self.nomeaveis.contains(nome));
        match nomeavel.filter(|_| !DA_LINGUAGEM.contains(&nome) || self.tem_do_projeto(no, nome, vistos)) {
            Some(motivo) => Some(Alvo::Duvida(motivo)),
            None => trazido.alvo.or(trazido.encoberto.then_some(Alvo::Externo)),
        }
    }

    /// Se o módulo `no` pode ver um módulo ou crate do projeto chamado `nome`: uma dependência da crate dele, ou um `mod`
    /// do pacote que se alcance dali (na mesma crate) ou que seja `pub` (noutra).
    fn tem_do_projeto(&self, no: usize, nome: &str, vistos: &mut Vistos) -> bool {
        let krate = self.nos[no].krate;
        let pacote = self.crates[krate].pacote;
        let se_ve = |pai: usize, filho: usize| match self.nos[pai].krate == krate {
            true => self.alcanca(&self.nos[filho].vis, pai, no),
            false => self.nos[filho].vis == Vis::Publica,
        };
        self.crate_do_projeto(krate, nome, vistos)
            || (self.nos.iter().enumerate()).any(|(pai, acima)| {
                self.crates[acima.krate].pacote == pacote && acima.filhos.get(nome).is_some_and(|filhos| filhos.iter().any(|&f| se_ve(pai, f)))
            })
    }

    /// O que os `use` do bloco que trazem `nome` querem dizer. O que não se vê de onde o `use` está ele não traz.
    fn explicito(&self, no: usize, bloco: usize, nome: &str, fim: Fim, vistos: &mut Vistos, aceita: impl Fn(&Uso) -> bool) -> Option<Alvo> {
        let usos = &self.fonte(&self.nos[no].arquivo)?.usos;
        let mut achado = None;
        for (i, uso) in usos.iter().enumerate() {
            if uso.de_macro || uso.escopo != bloco || uso.nome.as_deref() != Some(nome) || !aceita(uso) || vistos.contains(&(no, i)) {
                continue;
            }
            if vistos.len() >= SALTOS {
                achado = Some(self.um_so(achado, Alvo::Duvida(FUNDO_DEMAIS), fim));
                continue;
            }
            vistos.push((no, i));
            let alvo = self.seguir_com(no, bloco, &uso.caminho, fim, true, vistos, true);
            vistos.pop();
            if !matches!(alvo, Alvo::Oculto(_)) {
                achado = Some(self.um_so(achado, alvo, fim));
            }
        }
        achado
    }

    /// Junta em `trazido` o que os `use *` e `include!` do bloco podem dar pelo nome. `quem` são os módulos por onde o nome
    /// passa até onde foi escrito, e todos precisam vê-lo.
    fn por_glob(&self, no: usize, bloco: usize, busca: &mut Busca, quem: &[usize], vistos: &mut Vistos, trazido: &mut Trazido) {
        let Some(fonte) = self.fonte(&self.nos[no].arquivo) else { return };
        let dono = fonte.escopos[bloco].dono;
        if let Some(motivo) = dono.and_then(|dono| self.origem_oculta(fonte, dono)) {
            trazido.duvidar(motivo);
        }
        let mut adiante = quem.to_vec();
        adiante.push(no);
        for (i, uso) in fonte.usos.iter().enumerate() {
            // O `use` de uma macro vale no bloco em volta dela.
            let aqui = uso.escopo == bloco || uso.de_macro && dono.is_some() && fonte.escopos[uso.escopo].dono == dono;
            if uso.nome.is_some() || !aqui || !self.todos_alcancam(&uso.vis, no, quem) || vistos.contains(&(no, i)) {
                continue;
            }
            // Um `use nome::*` não dá outro `nome` a um caminho: o do próprio `use` ficaria ambíguo (E0659).
            if busca.fim == Fim::Prefixo && !uso.caminho.global && uso.caminho.segmentos.first().is_some_and(|primeiro| primeiro == busca.nome) {
                continue;
            }
            if vistos.len() >= SALTOS {
                trazido.duvidar(FUNDO_DEMAIS);
                continue;
            }
            vistos.push((no, i));
            let origem = self.de_onde(no, uso, vistos);
            if !busca.alheia && !self.alcanca_o_pacote(origem, quem[0]) {
                let mut veio = Trazido::default();
                self.um_glob(no, uso, &mut busca.de_novo(true), &adiante, vistos, &mut veio);
                trazido.encoberto |= veio.nao_se_sabe() && self.pode_dar(origem, busca.nome);
                let veio = veio.de_outra_crate();
                trazido.de_fora |= veio.de_fora;
                trazido.encoberto |= veio.encoberto;
                if let Some(alvo) = veio.alvo {
                    trazido.alvo = Some(self.um_so(trazido.alvo, alvo, busca.fim));
                }
            } else {
                self.um_glob(no, uso, busca, &adiante, vistos, trazido);
            }
            vistos.pop();
        }
    }

    /// Junta em `trazido` o que um `use *` de `no` pode dar pelo nome.
    fn um_glob(&self, no: usize, uso: &Uso, busca: &mut Busca, quem: &[usize], vistos: &mut Vistos, trazido: &mut Trazido) {
        match self.destino(no, uso, vistos) {
            Destino::Variantes => {}
            Destino::DeFora => trazido.de_fora = true,
            Destino::Opaco => trazido.duvidar(if uso.de_macro { USE_DE_MACRO } else { GLOB_OPACO }),
            Destino::Modulo(modulo) if !uso.de_macro && !uso.cfg => self.membro(modulo, busca, quem, vistos, trazido),
            // O de macro ou sob `cfg` pode não valer.
            Destino::Modulo(modulo) => {
                let mut talvez = Trazido::default();
                self.membro(modulo, &mut busca.de_novo(busca.alheia), quem, vistos, &mut talvez);
                trazido.de_fora |= talvez.de_fora;
                trazido.encoberto |= talvez.encoberto;
                if let Some(motivo) = talvez.opaco {
                    trazido.duvidar(motivo);
                }
                if let Some(alvo) = talvez.alvo {
                    // Sem ele o nome ainda seria a crate; o de macro nem escrito assim precisa estar.
                    if uso.de_macro {
                        trazido.duvidar(USE_DE_MACRO);
                    } else if self.crate_do_projeto(self.nos[no].krate, busca.nome, vistos) {
                        trazido.duvidar(SOB_CFG);
                    }
                    trazido.alvo = Some(self.um_so(trazido.alvo, alvo, busca.fim));
                }
            }
        }
    }

    /// A crate de que o `use *` de `no` parte: a que o primeiro nome do caminho alcança e, sem saber, a do próprio módulo.
    fn de_onde(&self, no: usize, uso: &Uso, vistos: &mut Vistos) -> usize {
        let propria = self.nos[no].krate;
        let Some(primeiro) = uso.caminho.segmentos.first() else { return propria };
        let primeiro = Caminho { global: uso.caminho.global, segmentos: vec![primeiro.clone()] };
        match self.seguir_com(no, uso.escopo, &primeiro, Fim::Prefixo, true, vistos, false) {
            Alvo::Modulo(alvo) | Alvo::Item(alvo) | Alvo::Oculto(alvo) | Alvo::Incerto(alvo) => self.nos[alvo].krate,
            Alvo::Externo | Alvo::Duvida(_) => propria,
        }
    }

    /// Se o que não se segue da crate `krate` pode ter `nome`: um pacote que ela alcança tem um módulo ou apelido assim.
    fn pode_dar(&self, krate: usize, nome: &str) -> bool {
        self.declarado_em.get(nome).is_some_and(|pacotes| !pacotes.is_disjoint(&self.crates[krate].alcance))
    }

    /// Se um nome saído da crate `krate` pode ser de um arquivo do pacote do módulo `no`.
    fn alcanca_o_pacote(&self, krate: usize, no: usize) -> bool {
        self.crates[krate].alcance.contains(&self.crates[self.nos[no].krate].pacote)
    }

    /// Aonde leva o caminho do `use *` de `no`. Ele não se procura em outros globs: em cadeia, a busca explodiria, e o que
    /// não se acha sem eles fica sem certeza.
    fn destino(&self, no: usize, uso: &Uso, vistos: &mut Vistos) -> Destino {
        match self.seguir_com(no, uso.escopo, &uso.caminho, Fim::Prefixo, true, vistos, false) {
            Alvo::Modulo(modulo) if self.nos[modulo].variantes.is_empty() && !self.nos[modulo].opaco => Destino::Modulo(modulo),
            Alvo::Item(modulo) if uso.caminho.segmentos.last().is_some_and(|nome| self.e_enum(modulo, nome)) => Destino::Variantes,
            Alvo::Externo if self.de_fora(self.nos[no].krate, &uso.caminho) => Destino::DeFora,
            _ => Destino::Opaco,
        }
    }

    /// Se `nome` é no arquivo de `no` um tipo e nenhum `use`: um `use *` de um tipo só compila se ele for um enum.
    pub(super) fn e_enum(&self, no: usize, nome: &str) -> bool {
        self.fonte(&self.nos[no].arquivo).is_some_and(|fonte| {
            fonte.itens.iter().any(|i| i.tipo && i.nome == nome) && !fonte.usos.iter().any(|u| u.nome.as_deref() == Some(nome))
        })
    }

    /// Se o caminho, que não se achou sem os `use *`, só pode dar em coisa de fora: começa numa biblioteca de fora, ou num
    /// nome que não leva a módulo nenhum do projeto (o `Kind` de um `use Kind::*`, venha de onde vier).
    fn de_fora(&self, krate: usize, caminho: &Caminho) -> bool {
        let biblioteca = |nome: &str| DA_LINGUAGEM.contains(&nome) || self.crates[krate].de_fora.contains(nome);
        caminho.global || caminho.segmentos.first().is_some_and(|nome| !self.nomeaveis.contains(nome) || biblioteca(nome))
    }

    /// Junta em `trazido` o que o módulo oferece a `quem`: o que ele declara e, se não declara, o que os `use *` dele dão.
    fn membro(&self, modulo: usize, busca: &mut Busca, quem: &[usize], vistos: &mut Vistos, trazido: &mut Trazido) {
        if !busca.passados.insert((modulo, self.comum(quem))) {
            return;
        }
        let Some(fonte) = self.fonte(&self.nos[modulo].arquivo) else { return };
        let (bloco, nome, fim) = (self.nos[modulo].escopo, busca.nome, busca.fim);
        let visivel = |vis: &Vis| self.todos_alcancam(vis, modulo, quem);
        let submodulo = self.filho(modulo, nome).is_some();
        let visto = match submodulo.then(|| self.visao(modulo, nome, quem)) {
            Some(Visao::Toda) => Some(self.pelo_submodulo(modulo, nome, fim, quem, vistos)),
            Some(Visao::Parte) => Some(Alvo::Incerto(modulo)),
            Some(Visao::Nenhuma) | None => {
                let mut itens = fonte.itens.iter().filter(|i| i.dono == bloco && i.nome == nome && (i.tipo || fim == Fim::Use));
                let item = itens.any(|i| visivel(&i.vis)).then_some(Alvo::Item(modulo));
                match self.explicito(modulo, bloco, nome, fim, vistos, |uso| visivel(&uso.vis)) {
                    Some(uso) => Some(self.um_so(item, uso, fim)),
                    None => item,
                }
            }
        };
        if let Some(alvo) = visto {
            let de = quem.first().copied().unwrap_or(modulo);
            if self.so_sob_cfg(modulo, bloco, nome) && self.crate_do_projeto(self.nos[de].krate, nome, vistos) {
                trazido.duvidar(SOB_CFG);
            }
            trazido.alvo = Some(self.um_so(trazido.alvo, alvo, fim));
        }
        // O que o módulo declara, mesmo escondido de quem olha, esconde o que um `use *` dele daria.
        let ocupado = submodulo
            || fonte.itens.iter().any(|i| i.dono == bloco && i.tipo && i.nome == nome)
            || self.explicito(modulo, bloco, nome, Fim::Prefixo, vistos, |_| true).is_some();
        if ocupado {
            return;
        }
        if fonte.usos.iter().any(|u| u.de_macro && fonte.vale_em(u, bloco) && u.nome.as_deref() == Some(nome) && visivel(&u.vis)) {
            trazido.duvidar(USE_DE_MACRO);
        }
        self.por_glob(modulo, bloco, busca, quem, vistos, trazido);
    }

    /// Dois jeitos de ler o mesmo nome (as variantes de um `cfg`, ou namespaces diferentes) só valem quando fazem contar
    /// o mesmo arquivo; senão não se sabe qual é o usado. A ordem em que chegam não muda a resposta.
    fn um_so(&self, antes: Option<Alvo>, novo: Alvo, fim: Fim) -> Alvo {
        let Some(antes) = antes else { return novo };
        // Um item por onde o caminho só passa (`Tipo::funcao`) não faz contar nada.
        let conta = |alvo: Alvo| match alvo {
            Alvo::Modulo(no) | Alvo::Incerto(no) => Some(&self.nos[no].arquivo),
            Alvo::Item(no) if fim != Fim::Prefixo => Some(&self.nos[no].arquivo),
            _ => None,
        };
        // Contando o mesmo, fica o que menos afirma.
        let peso = |alvo: Alvo| match alvo {
            Alvo::Modulo(no) => (0, usize::MAX - no),
            Alvo::Item(no) => (1, usize::MAX - no),
            Alvo::Oculto(no) => (2, usize::MAX - no),
            Alvo::Externo => (3, 0),
            Alvo::Incerto(no) => (4, usize::MAX - no),
            Alvo::Duvida(_) => (5, 0),
        };
        match (antes, novo) {
            (Alvo::Duvida(um), Alvo::Duvida(outro)) => Alvo::Duvida(um.min(outro)),
            (duvida @ Alvo::Duvida(_), _) | (_, duvida @ Alvo::Duvida(_)) => duvida,
            _ if conta(antes) != conta(novo) => Alvo::Duvida(MAIS_DE_UM_USE),
            _ if peso(antes) >= peso(novo) => antes,
            _ => novo,
        }
    }

    /// Se `nome` é crate de um jeito que pode levar a um arquivo: não um `extern crate` de biblioteca de fora.
    fn crate_do_projeto(&self, krate: usize, nome: &str, vistos: &mut Vistos) -> bool {
        self.crate_de_nome(krate, nome, vistos).is_some_and(|alvo| !matches!(alvo, Alvo::Externo))
    }

    /// O que o nome quer dizer como crate: um `extern crate` da raiz, que passa na frente, uma dependência do projeto ou a
    /// própria lib.
    fn crate_de_nome(&self, krate: usize, nome: &str, vistos: &mut Vistos) -> Option<Alvo> {
        let raiz = self.crates[krate].raiz;
        if let Some(alvo) = self.explicito(raiz, self.nos[raiz].escopo, nome, Fim::Prefixo, vistos, |uso| uso.de_crate) {
            return Some(alvo);
        }
        self.crates[krate].externas.get(nome).map(|externa| match *externa {
            Ok(lib) => Alvo::Modulo(self.crates[lib].raiz),
            Err(motivo) => Alvo::Duvida(motivo),
        })
    }
}

/// Se o bloco `dentro` é `bloco` ou está nele, sem sair do módulo.
fn contem(fonte: &Fonte, bloco: usize, mut dentro: usize) -> bool {
    while dentro != bloco {
        let escopo = &fonte.escopos[dentro];
        if escopo.modulo == dentro || escopo.pai == dentro {
            return false;
        }
        dentro = escopo.pai;
    }
    true
}

/// Se um `use` escrito numa macro do bloco, que o leitor não expande, traz `nome`.
fn talvez_de_macro(fonte: &Fonte, bloco: usize, nome: &str) -> bool {
    let dono = fonte.escopos[bloco].dono;
    dono.is_some() && fonte.usos.iter().any(|u| u.de_macro && fonte.escopos[u.escopo].dono == dono && u.nome.as_deref() == Some(nome))
}

/// Um `use` de dentro do próprio submódulo (`pub use ler::ler;`) não disputa o tipo com ele: se trouxesse um, não
/// compilaria.
fn de_dentro(caminho: &Caminho, nome: &str) -> bool {
    let segmentos = match caminho.segmentos.split_first() {
        Some((primeiro, resto)) if primeiro == "self" => resto,
        _ => &caminho.segmentos[..],
    };
    !caminho.global && segmentos.len() > 1 && segmentos[0] == nome
}
