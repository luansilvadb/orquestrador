//! A partida de uma pasta enviada ao chat: os números de antes do trabalho, que o Orquestrador compara com os de depois.
//! São os da medida crua (`cru`), para mover, renomear ou passar por uma fachada não parecer trabalho feito. Mesmo ela não
//! distingue desfazer uma dependência de escondê-la (função que só chama outra, objeto que junta os módulos, arquivo
//! absorvido na pasta): a rota não julga isso, ela dá os números e ele julga. O `Acompanhamento` guarda a partida do que foi
//! ao chat e mede de novo quando pedido, no fim de cada lote.
//!
//! Das funções vão a maior, as decisões da pasta, do projeto e das macros, e as novas com quantas são chamadas uma vez só: é
//! onde se vê a função picotada, a que só mudou de pasta e a que foi para dentro de uma macro. Quanto cada uma muda fica de
//! fora: o próprio trabalho é uma mudança, e o número subiria com ele.
use super::caminho::{ate_a_raiz, pasta_de, sob};
use super::cru::{Crua, Cruas};
use super::decisoes::{Decisoes, Inventario};
use super::texto::{montar, nome_do_modulo};
use super::{prefixos, Analisador, Config, Modulo, Resultado};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Os números de uma pasta quando foi ao chat.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Partida {
    pub pastas_externas: usize,
    pub nomes_externos: usize,
    /// Os imports curinga de fora: se sobem enquanto os nomes caem, pode ter sido só a troca de uns pelos outros.
    pub curingas: usize,
    /// Os arquivos de código sob a pasta que entram na análise.
    pub arquivos: usize,
    /// Os grupos só por import, quando a tela mostra a pasta pelos grupos dela: são outra conta, e o número pode diferir.
    pub grupos: Option<usize>,
    pub decisoes: Decisoes,
    /// A soma do projeto inteiro: se a da pasta cai e esta não, as decisões só foram para outra.
    pub decisoes_do_projeto: u32,
}

impl Partida {
    pub(super) fn linha(&self) -> String {
        let grupos = self.grupos.map_or(String::new(), |g| format!("; grupos por import {g}"));
        let (pastas, nomes, curingas, arquivos) = (self.pastas_externas, self.nomes_externos, self.curingas, self.arquivos);
        format!("pastas externas {pastas}; nomes externos {nomes}; imports curinga {curingas}; arquivos {arquivos}{grupos}")
    }

    /// `None` na pasta sem função nenhuma. A soma do projeto, que é a mesma para todas, o texto do chat diz no topo.
    pub(super) fn linha_das_funcoes(&self) -> Option<String> {
        self.decisoes.maior.as_ref()?;
        let Decisoes { soma, em_macros, .. } = self.decisoes;
        let maior = maior_funcao(&self.decisoes);
        Some(format!("maior função {maior}; decisões da pasta {soma}; decisões em macros {em_macros}"))
    }
}

/// A complexidade e o nome dela; 0 quando não há mais função na pasta, ou ainda não havia.
fn maior_funcao(decisoes: &Decisoes) -> String {
    decisoes.maior.as_ref().map_or("0".into(), |(complexidade, nome)| format!("{complexidade} ({nome})"))
}

/// Os arquivos de código da análise e o tamanho de cada um.
pub(super) type Arquivos = BTreeMap<String, u64>;

/// O projeto numa medida.
#[derive(Clone, Default)]
struct Foto {
    /// O que a tela mostra, como (pasta, medida).
    mostradas: BTreeSet<(String, &'static str)>,
    cruas: Arc<Cruas>,
    arquivos: Arc<Arquivos>,
    inventario: Inventario,
}

/// O que o "Adicionar ao Chat" registrou de um projeto, para comparar com o estado de depois.
pub(crate) struct Acompanhamento {
    projeto: PathBuf,
    /// Guardado para as medidas seguintes só relerem o que mudou. Lock próprio: medir lê o disco.
    analisador: Mutex<Analisador>,
    /// Lock à parte e curto: registrar um envio, na thread da janela, não espera uma medida.
    enviado: Mutex<Enviado>,
}

/// O registro de um envio que ainda não chegou ao chat. Largado, nada muda.
type Pendente = Box<dyn FnOnce(&Acompanhamento) + Send>;

/// Uma pasta que foi ao chat.
#[derive(Clone)]
struct Enviada {
    partida: Partida,
    /// Os do projeto naquela medida, para achar a pasta se ela mudar de lugar.
    arquivos: Arc<Arquivos>,
    /// As funções do projeto naquela medida, para saber quais são novas.
    inventario: Inventario,
}

/// O que já chegou ao chat.
#[derive(Clone, Default)]
struct Enviado {
    config: Config,
    /// Por pasta enviada; reenviada, é atualizada.
    pastas: BTreeMap<String, Enviada>,
    /// O projeto inteiro no último envio.
    foto: Foto,
}

impl Acompanhamento {
    pub(crate) fn novo(projeto: &Path) -> Acompanhamento {
        Acompanhamento {
            projeto: projeto.to_path_buf(),
            analisador: Mutex::new(Analisador::novo(projeto)),
            enviado: Mutex::default(),
        }
    }

    /// Mede o projeto e devolve o texto para o chat e o registro pendente: a partida das pastas de `violacoes` e o que
    /// esta medida mostraria, a aplicar só depois que o texto chegar ao chat. Até lá, e numa falha da análise, o que
    /// está registrado não muda.
    pub(crate) fn preparar<'a>(
        &self, config: &Config, violacoes: impl IntoIterator<Item = &'a Modulo>,
    ) -> Result<(String, Pendente), String> {
        let violacoes: Vec<&Modulo> = violacoes.into_iter().collect();
        let foto = self.medir(&mut travar(&self.analisador), config)?;
        let partidas: Vec<Partida> = violacoes.iter().map(|m| foto.partida(&m.caminho)).collect();
        let texto = montar(&self.projeto, &violacoes, &partidas.iter().cloned().map(Some).collect::<Vec<_>>());
        let enviadas: Vec<(String, Partida)> = violacoes.iter().map(|m| m.caminho.clone()).zip(partidas).collect();
        let config = config.clone();
        Ok((texto, Box::new(move |registro: &Acompanhamento| registro.registrar(config, foto, enviadas))))
    }

    /// Junta um envio que chegou ao chat ao que já havia. Só mexe na memória.
    fn registrar(&self, config: Config, foto: Foto, enviadas: Vec<(String, Partida)>) {
        let mut enviado = travar(&self.enviado);
        // A pasta que passou a ser excluída sairia da comparação como se o trabalho a tivesse zerado.
        let excluidas: BTreeSet<String> = prefixos(&config.excluidas).into_iter().collect();
        enviado.pastas.retain(|pasta, _| !excluidas.iter().any(|e| format!("{pasta}/").starts_with(e.as_str())));
        let com = |partida| Enviada { partida, arquivos: foto.arquivos.clone(), inventario: foto.inventario.clone() };
        // Contra o que se mediu com outras pastas excluídas, a comparação mostraria uma queda que ninguém fez: as que já
        // estavam são medidas de novo. O limite só escolhe o que a tela mostra, e a medida crua não olha para ele.
        if excluidas != prefixos(&enviado.config.excluidas).into_iter().collect() {
            enviado.pastas = enviado.pastas.keys().map(|pasta| (pasta.clone(), com(foto.partida(pasta)))).collect();
        }
        enviado.pastas.extend(enviadas.into_iter().map(|(pasta, partida)| (pasta, com(partida))));
        enviado.foto = foto;
        enviado.config = config;
    }

    /// Cada pasta registrada, antes e depois, e as que passaram a aparecer; ou por que não deu para medir. `None` sem
    /// pasta registrada.
    pub(crate) fn comparar(&self) -> Option<String> {
        // Uma cópia: um envio que chegue durante a medida não espera por ela.
        let enviado = travar(&self.enviado).clone();
        if enviado.pastas.is_empty() {
            return None;
        }
        let mut analisador = travar(&self.analisador);
        let agora = match self.medir(&mut analisador, &enviado.config) {
            Ok(agora) => agora,
            Err(e) => return Some(format!("não foi possível medir: {e}\n")),
        };
        let mut t = String::new();
        // As enviadas que mudaram de lugar, do novo para o antigo.
        let mut mudadas: HashMap<&str, &str> = HashMap::new();
        // `writeln!` numa `String` não falha.
        for (pasta, Enviada { partida: antes, arquivos, inventario }) in &enviado.pastas {
            let _ = write!(t, "{}: ", nome_do_modulo(&self.projeto, pasta));
            // Sem código nela, o que ela tinha pode só ter mudado de lugar.
            let mudou = if agora.crua(pasta).arquivos == 0 { para_onde(pasta, arquivos, &agora.arquivos) } else { None };
            if let Some(Mudou { para, achados, de }) = mudou {
                mudadas.insert(para, pasta);
                let para = nome_do_modulo(&self.projeto, para);
                let _ = write!(t, "agora em {para} ({achados} de {de} arquivos, pelo nome e pelo tamanho): ");
            } else if !existe(&analisador, pasta) {
                t.push_str("não existe mais\n");
                continue;
            }
            let onde = mudou.map_or(pasta.as_str(), |m| m.para);
            let depois = agora.crua(onde);
            let _ = write!(t, "pastas externas {} → {}", antes.pastas_externas, depois.pastas);
            let _ = write!(t, "; nomes externos {} → {}", antes.nomes_externos, depois.nomes);
            let _ = write!(t, "; imports curinga {} → {}", antes.curingas, depois.curingas);
            let _ = write!(t, "; arquivos {} → {}", antes.arquivos, depois.arquivos);
            if let Some(grupos) = antes.grupos {
                let _ = write!(t, "; grupos por import {grupos} → {}", quantos_grupos(&depois));
            }
            t.push('\n');
            if let Some(funcoes) = funcoes_antes_e_depois(antes, inventario, &agora.inventario, onde, &analisador) {
                let _ = writeln!(t, "  {funcoes}");
            }
        }
        let novas = self.passaram_a_aparecer(&enviado.foto, &agora, &mudadas);
        let novas = if novas.is_empty() { "nenhuma".to_string() } else { novas.join(", ") };
        let _ = writeln!(t, "Pastas que passaram a aparecer: {novas}");
        Some(t)
    }

    /// O que a tela mostra agora e não mostrava em `antes`, cada pasta com os números crus: ela também passa a aparecer por
    /// causa das outras (uma área que deixou de ser comum) ou de um nome de arquivo, e só eles dizem se algo nela mudou.
    /// `mudadas` são as pastas que já se sabe que só mudaram de lugar, da nova para a antiga.
    fn passaram_a_aparecer(&self, antes: &Foto, agora: &Foto, mudadas: &HashMap<&str, &str>) -> Vec<String> {
        let mut novas = Vec::new();
        for (pasta, tipo) in agora.mostradas.difference(&antes.mostradas) {
            // A que não havia pode ser uma que só mudou de lugar.
            let de_antes = match mudadas.get(pasta.as_str()) {
                Some(antiga) => antiga,
                None if antes.cruas.contains_key(pasta) => pasta.as_str(),
                None => para_onde(pasta, &agora.arquivos, &antes.arquivos).map_or(pasta.as_str(), |m| m.para),
            };
            if antes.mostradas.contains(&(de_antes.to_string(), *tipo)) {
                continue;
            }
            let (a, d) = (antes.crua(de_antes), agora.crua(pasta));
            let numeros = match *tipo {
                COESAO => format!("grupos por import {} → {}", quantos_grupos(&a), quantos_grupos(&d)),
                _ => format!(
                    "pastas externas {} → {}; nomes externos {} → {}; imports curinga {} → {}",
                    a.pastas, d.pastas, a.nomes, d.nomes, a.curingas, d.curingas
                ),
            };
            novas.push(format!("{} ({tipo}: {numeros})", nome_do_modulo(&self.projeto, pasta)));
        }
        novas
    }

    /// O pânico vira erro, para não derrubar o lote de quem pediu.
    fn medir(&self, analisador: &mut Analisador, config: &Config) -> Result<Foto, String> {
        let medido = catch_unwind(AssertUnwindSafe(|| analisador.analisar_com_cruas(config))).unwrap_or_else(|_| {
            // O estado dele pode ter ficado pela metade.
            *analisador = Analisador::novo(&self.projeto);
            Err("falha interna na análise".into())
        });
        let (resultado, cruas) = medido?;
        let tamanhos = analisador.codigo.iter().map(|(rel, g)| (rel.clone(), g.carimbo.map_or(0, |c| c.tamanho())));
        Ok(Foto { mostradas: mostradas(&resultado), cruas, arquivos: Arc::new(tamanhos.collect()), inventario: analisador.inventario() })
    }
}

/// Trava mesmo envenenado: o pânico da análise não sai de `medir`, e o que se guarda nunca fica pela metade.
fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Foto {
    /// Os números de `pasta`; zerados, e sem grupo, para a que não tem arquivo na análise.
    fn crua(&self, pasta: &str) -> Crua {
        self.cruas.get(pasta).copied().unwrap_or(Crua { grupos: Some(0), ..Crua::default() })
    }

    fn partida(&self, pasta: &str) -> Partida {
        let Crua { pastas, nomes, curingas, arquivos, grupos } = self.crua(pasta);
        let pelos_grupos = self.mostradas.contains(&(pasta.to_string(), COESAO));
        Partida {
            pastas_externas: pastas,
            nomes_externos: nomes,
            curingas,
            arquivos,
            grupos: grupos.filter(|_| pelos_grupos),
            decisoes: self.inventario.decisoes(pasta),
            decisoes_do_projeto: self.inventario.decisoes("").soma,
        }
    }
}

/// As funções da pasta que está em `onde`, contra a partida dela e o inventário daquele dia; `None` se ela não tem nenhuma nem
/// tinha.
fn funcoes_antes_e_depois(antes: &Partida, inventario: &Inventario, agora: &Inventario, onde: &str, analisador: &Analisador) -> Option<String> {
    let depois = agora.decisoes(onde);
    antes.decisoes.maior.as_ref().or(depois.maior.as_ref())?;
    let mut t = format!("maior função {} → {}", maior_funcao(&antes.decisoes), maior_funcao(&depois));
    // `write!` numa `String` não falha.
    let _ = write!(t, "; decisões da pasta {} → {}", antes.decisoes.soma, depois.soma);
    let _ = write!(t, "; decisões do projeto {} → {}", antes.decisoes_do_projeto, agora.decisoes("").soma);
    let _ = write!(t, "; decisões em macros {} → {}", antes.decisoes.em_macros, depois.em_macros);
    let novas = agora.novas(inventario, onde);
    let _ = write!(t, "; funções novas {}", novas.len());
    if !novas.is_empty() {
        let _ = match analisador.chamadas_uma_vez(agora, &novas) {
            Ok(uma_vez) => write!(t, ", chamadas uma vez só {uma_vez}"),
            Err(e) => write!(t, ", e não foi possível contar as chamadas: {e}"),
        };
    }
    Some(t)
}

const ACOPLAMENTO: &str = "acoplamento";
const COESAO: &str = "coesão";

/// O que a tela mostra, como (pasta, medida). As funções ficam de fora: os commits do próprio trabalho as fariam aparecer.
fn mostradas(r: &Resultado) -> BTreeSet<(String, &'static str)> {
    let de = |m: &Modulo| {
        let tipos = [m.acoplamento.viola.then_some(ACOPLAMENTO), m.coesao.viola.then_some(COESAO)];
        let caminho = m.caminho.clone();
        tipos.into_iter().flatten().map(move |tipo| (caminho.clone(), tipo))
    };
    r.violacoes.iter().flat_map(de).collect()
}

/// Se ainda há algum arquivo sob a pasta: a que ficou vazia, para o Git, não existe.
fn existe(analisador: &Analisador, pasta: &str) -> bool {
    analisador.anterior.as_ref().is_some_and(|a| a.presentes.iter().any(|arquivo| sob(arquivo, pasta)))
}

fn quantos_grupos(crua: &Crua) -> String {
    crua.grupos.map_or("não avaliados".into(), |g| g.to_string())
}

/// O novo lugar de uma pasta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Mudou<'a> {
    pub para: &'a str,
    /// Quantos dos arquivos dela estão lá, e quantos ela tinha.
    achados: usize,
    de: usize,
}

/// A pasta que em `agora` tem mais da metade dos arquivos que `pasta` tinha em `antes`: nos mesmos lugares dentro dela, com
/// tamanho parecido (mudar de lugar mexe nos imports) e que não estavam lá.
pub(super) fn para_onde<'a>(pasta: &str, antes: &Arquivos, agora: &'a Arquivos) -> Option<Mudou<'a>> {
    let dentro_de = |arquivo: &'_ str, acima: &str| if acima.is_empty() { 0 } else { acima.len() + 1 }.min(arquivo.len());
    let dela: HashMap<&str, u64> =
        antes.iter().filter(|(arquivo, _)| sob(arquivo, pasta)).map(|(arquivo, &n)| (&arquivo[dentro_de(arquivo, pasta)..], n)).collect();
    let parecido = |a: u64, b: u64| a.min(b) * 4 >= a.max(b) * 3;
    let mut achados: BTreeMap<&str, usize> = BTreeMap::new();
    for (arquivo, &tamanho) in agora.iter().filter(|(arquivo, _)| !antes.contains_key(*arquivo)) {
        for acima in ate_a_raiz(pasta_de(arquivo)) {
            if dela.get(&arquivo[dentro_de(arquivo, acima)..]).is_some_and(|&n| parecido(n, tamanho)) {
                *achados.entry(acima).or_default() += 1;
            }
        }
    }
    // No empate, a primeira em ordem de caminho.
    let (para, achados) = achados.into_iter().rev().max_by_key(|&(_, n)| n)?;
    (achados * 2 > dela.len()).then_some(Mudou { para, achados, de: dela.len() })
}

#[cfg(test)]
mod tests {
    use super::super::testes_conascencia::{projeto, GO_MOD};
    use super::*;
    use crate::testutil::{write, Tmp};

    const LIMITE_1: Config = Config { limite: 1, corte: 100, excluidas: Vec::new() };

    /// `app` depende de `x` (dois nomes) e de `y` (um), e passa do limite 1. `loja` depende só de `y` e tem dois grupos.
    fn pequeno(tag: &str) -> Tmp {
        projeto(
            tag,
            &[
                ("go.mod", GO_MOD),
                ("app/a.go", "package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc A() { x.F(); x.G(); y.H() }\n"),
                ("app/b.go", "package app\n"),
                ("loja/a_nota/a.go", "package a\nimport \"ex.com/app/loja/b_nota\"\nfunc A() { b.B() }\n"),
                ("loja/b_nota/b.go", "package b\nimport \"ex.com/app/y\"\nfunc B() { y.H() }\n"),
                ("loja/c_frete/c.go", "package c\nimport \"ex.com/app/loja/d_frete\"\nfunc C() { d.D() }\n"),
                ("loja/d_frete/d.go", "package d\nfunc D() {}\n"),
                ("loja/e_nota/e.go", "package e\nimport \"ex.com/app/loja/b_nota\"\nfunc E() { b.B() }\n"),
                ("loja/f_frete/f.go", "package f\nimport \"ex.com/app/loja/d_frete\"\nfunc F() { d.D() }\n"),
                ("x/x.go", "package x\nfunc F() {}\nfunc G() {}\n"),
                ("y/y.go", "package y\nfunc H() {}\n"),
            ],
        )
    }

    fn registrado(t: &Tmp, config: &Config) -> (Acompanhamento, String) {
        let a = Acompanhamento::novo(&t.0);
        let texto = enviar(&a, t, config, |_| true);
        (a, texto)
    }

    /// Um envio das pastas que `quais` aceitar, colado e registrado.
    fn enviar(a: &Acompanhamento, t: &Tmp, config: &Config, quais: impl Fn(&str) -> bool) -> String {
        let r = Analisador::novo(&t.0).analisar(config, |_, _| {}).unwrap();
        let (texto, pendente) = a.preparar(config, r.violacoes.iter().filter(|m| quais(&m.caminho))).unwrap();
        pendente(a);
        texto
    }

    fn partidas(a: &Acompanhamento) -> BTreeMap<String, Partida> {
        travar(&a.enviado).pastas.iter().map(|(pasta, e)| (pasta.clone(), e.partida.clone())).collect()
    }

    #[test]
    fn a_lista_vai_pelas_areas_e_depois_pelos_grupos() {
        let t = pequeno("partida-ordem");
        // `tres` depende de mais que `app`, e por isso vai à frente dela, mesmo depois no alfabeto. `loja` não passa do
        // limite: com três grupos ou com dois, vem depois de todas as que passam.
        write(
            &t.0,
            "tres/t.go",
            "package tres\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n\t\"ex.com/app/z\"\n)\nfunc T() { x.F(); y.H(); z.Z() }\n",
        );
        write(&t.0, "z/z.go", "package z\nfunc Z() {}\n");
        let r = Analisador::novo(&t.0).analisar(&LIMITE_1, |_, _| {}).unwrap();
        let ordem: Vec<(&str, usize, usize)> =
            r.violacoes.iter().map(|m| (m.caminho.as_str(), m.acoplamento.valor, m.coesao.valor)).collect();
        assert_eq!(ordem, [("tres", 3, 0), ("app", 2, 0), ("loja", 1, 2)]);
    }

    #[test]
    fn os_numeros_de_cada_pasta_enviada() {
        let t = pequeno("partida");
        let (a, texto) = registrado(&t, &LIMITE_1);
        let decisoes = |primeira: &str| Decisoes { maior: Some((1, primeira.to_string())), soma: 0, em_macros: 0 };
        let app = Partida {
            pastas_externas: 2, nomes_externos: 3, curingas: 0, arquivos: 2, grupos: None, decisoes: decisoes("A"), decisoes_do_projeto: 0,
        };
        // Sem passar do limite, as pastas e os nomes também são medidos.
        let loja = Partida { pastas_externas: 1, nomes_externos: 1, arquivos: 6, grupos: Some(2), ..app.clone() };
        assert_eq!(partidas(&a), BTreeMap::from([("app".to_string(), app), ("loja".to_string(), loja)]));
        assert!(texto.contains("\napp\nPartida: pastas externas 2; nomes externos 3; imports curinga 0; arquivos 2\n"), "{texto}");
        assert!(texto.contains("\nloja\nPartida: pastas externas 1; nomes externos 1; imports curinga 0; arquivos 6; grupos por import 2\n"), "{texto}");
    }

    #[test]
    fn a_comparacao_diz_o_antes_e_o_depois_o_que_sumiu_e_o_que_surgiu() {
        let t = pequeno("partida-comparacao");
        let (a, _) = registrado(&t, &LIMITE_1);
        let igual = a.comparar().unwrap();
        assert!(igual.ends_with("Pastas que passaram a aparecer: nenhuma\n"), "{igual}");

        // `app` absorve o `y`; `loja` é apagada; `x` passa a depender de dois módulos.
        write(&t.0, "app/a.go", "package app\nimport \"ex.com/app/x\"\nfunc A() { x.F() }\n");
        write(&t.0, "app/y.go", "package app\nfunc H() {}\n");
        std::fs::remove_dir_all(t.0.join("loja")).unwrap();
        write(&t.0, "x/x.go", "package x\nimport (\n\t\"ex.com/app/y\"\n\t\"ex.com/app/z\"\n)\nfunc F() { y.H(); z.Z() }\n");
        write(&t.0, "z/z.go", "package z\nfunc Z() {}\n");
        assert_eq!(
            a.comparar().unwrap(),
            "app: pastas externas 2 → 1; nomes externos 3 → 1; imports curinga 0 → 0; arquivos 2 → 3\n  \
             maior função 1 (A) → 1 (A); decisões da pasta 0 → 0; decisões do projeto 0 → 0; decisões em macros 0 → 0; \
             funções novas 1, chamadas uma vez só 0\n\
             loja: não existe mais\n\
             Pastas que passaram a aparecer: x (acoplamento: pastas externas 0 → 2; nomes externos 0 → 2; imports curinga 0 → 0)\n"
        );
    }

    /// Os jeitos de baixar o número sem simplificar, um depois do outro, e por fim o que simplifica.
    #[test]
    fn picotar_e_levar_para_fora_aparecem_no_antes_e_depois() {
        let t = pequeno("partida-funcoes");
        let ses = |n: usize| "\tif x.F() {\n\t}\n".repeat(n);
        let app = |resto: &str| format!("package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\n{resto}");
        write(&t.0, "app/a.go", app(&format!("func A() {{\n\ty.H()\n{}}}\n", ses(20))));
        let (a, texto) = registrado(&t, &LIMITE_1);
        assert!(texto.contains("\nPartida das funções: maior função 21 (A); decisões da pasta 20; decisões em macros 0\n"), "{texto}");
        assert!(texto.contains("\nDecisões do projeto: 20.\n"), "{texto}");
        let funcoes = |a: &Acompanhamento| {
            let texto = a.comparar().unwrap();
            texto.lines().find_map(|linha| linha.strip_prefix("  ")).unwrap_or_else(|| panic!("{texto}")).to_string()
        };
        // Em pedaços usados uma vez só: a maior cai, e a soma não.
        let partes = format!("func A() {{\n\ty.H()\n\tparteUm()\n\tparteDois()\n}}\nfunc parteUm() {{\n{}}}\nfunc parteDois() {{\n{}}}\n", ses(12), ses(8));
        write(&t.0, "app/a.go", app(&partes));
        assert_eq!(
            funcoes(&a),
            "maior função 21 (A) → 13 (parteUm); decisões da pasta 20 → 20; decisões do projeto 20 → 20; decisões em macros 0 → 0; \
             funções novas 2, chamadas uma vez só 2"
        );
        // Noutra pasta: a soma desta cai, e a do projeto não.
        write(&t.0, "app/a.go", app("func A() { y.H() }\n"));
        write(&t.0, "y/fuga.go", format!("package y\nfunc Fuga() {{\n{}}}\n", ses(20)));
        assert!(funcoes(&a).starts_with("maior função 21 (A) → 1 (A); decisões da pasta 20 → 0; decisões do projeto 20 → 20;"), "{}", funcoes(&a));
        // Simplificar baixa as duas.
        write(&t.0, "y/fuga.go", "package y\n");
        assert!(funcoes(&a).contains("decisões da pasta 20 → 0; decisões do projeto 20 → 0;"), "{}", funcoes(&a));
    }

    #[test]
    fn os_grupos_de_depois_sao_exatos_ou_dizem_o_que_nao_se_sabe() {
        let t = pequeno("partida-grupos");
        let (a, _) = registrado(&t, &LIMITE_1);
        // Um import liga os dois grupos: resta um, e a pasta ainda depende de `y`, então vem medida.
        write(&t.0, "loja/b_nota/b.go", "package b\nimport (\n\t\"ex.com/app/loja/c_frete\"\n\t\"ex.com/app/y\"\n)\nfunc B() { y.H(); c.C() }\n");
        let ligada = a.comparar().unwrap();
        assert!(ligada.contains("loja: pastas externas 1 → 1; nomes externos 1 → 1; imports curinga 0 → 0; arquivos 6 → 6; grupos por import 2 → 1\n"), "{ligada}");
        // Sem depender de ninguém e com um grupo só, a tela não a mostra, e o número continua exato.
        write(&t.0, "loja/b_nota/b.go", "package b\nfunc B() {}\n");
        for pasta in ["c_frete", "d_frete", "f_frete"] {
            std::fs::remove_dir_all(t.0.join("loja").join(pasta)).unwrap();
        }
        let solta = a.comparar().unwrap();
        assert!(solta.contains("loja: pastas externas 1 → 0; nomes externos 1 → 0; imports curinga 0 → 0; arquivos 6 → 3; grupos por import 2 → 1\n"), "{solta}");
    }

    #[test]
    fn o_texto_do_chat_mede_como_o_registro() {
        let t = pequeno("partida-texto");
        write(&t.0, "loja/gerado/g.go", "package gerado\n");
        let config = Config { excluidas: vec!["loja/gerado".into()], ..LIMITE_1 };
        let (_, registro) = registrado(&t, &config);
        let r = Analisador::novo(&t.0).analisar(&config, |_, _| {}).unwrap();
        let texto = super::super::texto_para_chat(&t.0, &config, &r.violacoes);
        // Sem a pasta excluída nos arquivos, e com os nomes da pasta que só viola a coesão.
        assert!(texto.contains("\nloja\nPartida: pastas externas 1; nomes externos 1; imports curinga 0; arquivos 6; grupos por import 2\n"), "{texto}");
        assert_eq!(texto, registro);
        assert!(texto.ends_with("- frete: d_frete/, c_frete/, f_frete/\n"), "o texto acaba nos números e nos lugares: {texto}");
    }

    #[test]
    fn mudar_a_configuracao_refaz_a_partida_das_pastas_ja_enviadas() {
        let t = pequeno("partida-config");
        let (a, _) = registrado(&t, &LIMITE_1);
        // Com `y` excluída, `app` depende de menos uma pasta sem que ninguém tenha mexido em nada.
        let config = Config { excluidas: vec!["y".into()], ..LIMITE_1 };
        enviar(&a, &t, &config, |pasta| pasta == "loja");
        let texto = a.comparar().unwrap();
        assert!(texto.starts_with("app: pastas externas 1 → 1; nomes externos 2 → 2; imports curinga 0 → 0; arquivos 2 → 2\n"), "{texto}");
    }

    /// O limite só escolhe o que a tela mostra: mudá-lo no meio do trabalho não pode apagar o antes.
    #[test]
    fn mudar_so_o_limite_guarda_a_partida_das_pastas_ja_enviadas() {
        let t = pequeno("partida-limite");
        let (a, _) = registrado(&t, &LIMITE_1);
        write(&t.0, "app/a.go", "package app\nimport \"ex.com/app/x\"\nfunc A() { x.F() }\n");
        enviar(&a, &t, &Config { limite: 0, ..LIMITE_1 }, |pasta| pasta == "loja");
        let texto = a.comparar().unwrap();
        assert!(texto.starts_with("app: pastas externas 2 → 1; nomes externos 3 → 1; imports curinga 0 → 0; arquivos 2 → 2\n"), "{texto}");
    }

    #[test]
    fn reenviar_atualiza_a_partida_e_falha_na_analise_vira_uma_linha() {
        let t = pequeno("partida-reenvio");
        let (a, _) = registrado(&t, &LIMITE_1);
        write(&t.0, "app/c.go", "package app\n");
        enviar(&a, &t, &LIMITE_1, |pasta| pasta == "app");
        let registradas = partidas(&a);
        assert_eq!((registradas["app"].arquivos, registradas.len()), (3, 2), "a outra pasta continua registrada");

        std::fs::remove_dir_all(&t.0).unwrap();
        let texto = a.comparar().unwrap();
        assert!(texto.starts_with("não foi possível medir: ") && texto.ends_with('\n'), "{texto}");
    }

    #[test]
    fn calcular_nao_registra_e_o_pendente_largado_deixa_a_partida_anterior() {
        let t = pequeno("partida-pendente");
        let a = Acompanhamento::novo(&t.0);
        let r = Analisador::novo(&t.0).analisar(&LIMITE_1, |_, _| {}).unwrap();
        let (texto, pendente) = a.preparar(&LIMITE_1, &r.violacoes).unwrap();
        assert!(texto.contains("\napp\nPartida: "), "{texto}");
        assert_eq!(a.comparar(), None, "sem colar, não há pasta a acompanhar");
        drop(pendente);

        enviar(&a, &t, &LIMITE_1, |_| true);
        let antes = (partidas(&a), a.comparar().unwrap());
        // Um segundo envio, com outra configuração e o projeto já mexido, que não chega ao chat.
        write(&t.0, "app/c.go", "package app\n");
        let config = Config { limite: 2, excluidas: vec!["loja".into()], ..LIMITE_1 };
        let r = Analisador::novo(&t.0).analisar(&config, |_, _| {}).unwrap();
        drop(a.preparar(&config, &r.violacoes).unwrap());
        assert_eq!(partidas(&a), antes.0);
        assert!(a.comparar().unwrap().contains("app: pastas externas 2 → 2; nomes externos 3 → 3; imports curinga 0 → 0; arquivos 2 → 3\n"));
    }

    #[test]
    fn dois_envios_calculados_antes_de_colar_se_somam_na_ordem_em_que_sao_colados() {
        let t = pequeno("partida-dois");
        let a = Acompanhamento::novo(&t.0);
        let r = Analisador::novo(&t.0).analisar(&LIMITE_1, |_, _| {}).unwrap();
        let (_, primeiro) = a.preparar(&LIMITE_1, &r.violacoes).unwrap();
        write(&t.0, "app/c.go", "package app\n");
        let (_, segundo) = a.preparar(&LIMITE_1, r.violacoes.iter().filter(|m| m.caminho == "app")).unwrap();
        primeiro(&a);
        segundo(&a);
        let registradas = partidas(&a);
        assert_eq!((registradas["app"].arquivos, registradas["loja"].arquivos), (3, 6), "vale o último colado, sem perder o outro");
    }
}
