//! A partida de uma pasta enviada ao chat: os números de antes do trabalho, que o Orquestrador compara com os de depois.
//! O Ce não distingue desfazer uma dependência de escondê-la (fachada, função que só repassa, arquivo absorvido na
//! pasta): a rota não julga isso, ela dá os números e ele julga. O `Acompanhamento` guarda a partida do que foi ao chat e
//! mede de novo quando pedido, no fim de cada lote.
use super::caminho::sob;
use super::texto::{montar, nome_do_modulo};
use super::{prefixos, Analisador, Config, Modulo, Resultado};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Os números de uma pasta num momento.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Partida {
    /// O Ce: as áreas que contam (`acoplamento`).
    pub modulos_externos: usize,
    /// Pares distintos (módulo externo, nome) da conascência de Nome, nos módulos das áreas que contam.
    pub nomes_externos: usize,
    /// Os arquivos de código sob a pasta que entram na análise: o mesmo escopo do Ce.
    pub arquivos: usize,
    /// O LCOM4, só quando a pasta tem mais de um grupo.
    pub grupos: Option<usize>,
}

impl Partida {
    pub(super) fn linha(&self) -> String {
        let grupos = self.grupos.map_or(String::new(), |g| format!("; grupos {g}"));
        let (modulos, nomes, arquivos) = (self.modulos_externos, self.nomes_externos, self.arquivos);
        format!("módulos externos {modulos}; nomes externos {nomes}; arquivos {arquivos}{grupos}")
    }
}

/// O que numa configuração muda o que se mede, para saber se duas partidas se comparam.
fn criterio(config: &Config) -> (usize, BTreeSet<String>) {
    (config.limite, prefixos(&config.excluidas).into_iter().collect())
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

/// O que já chegou ao chat.
#[derive(Clone, Default)]
struct Enviado {
    config: Config,
    /// Por pasta enviada; reenviada, é atualizada.
    partidas: BTreeMap<String, Partida>,
    /// O que a rota mostrava no projeto inteiro no último envio, como (pasta, medida).
    violacoes: BTreeSet<(String, &'static str)>,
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
        let mut analisador = travar(&self.analisador);
        let agora = self.medir(&mut analisador, config)?;
        let arquivos: Vec<String> = analisador.codigo.keys().cloned().collect();
        drop(analisador);
        let partidas: Vec<Partida> = violacoes.iter().map(|m| partida(&agora, &arquivos, &m.caminho)).collect();
        let texto = montar(&self.projeto, &violacoes, &partidas.iter().copied().map(Some).collect::<Vec<_>>());
        let enviadas: Vec<(String, Partida)> = violacoes.iter().map(|m| m.caminho.clone()).zip(partidas).collect();
        let config = config.clone();
        Ok((texto, Box::new(move |registro: &Acompanhamento| registro.registrar(config, &agora, &arquivos, enviadas))))
    }

    /// Junta um envio que chegou ao chat ao que já havia. Só mexe na memória.
    fn registrar(&self, config: Config, agora: &Resultado, arquivos: &[String], enviadas: Vec<(String, Partida)>) {
        let mut enviado = travar(&self.enviado);
        // A pasta que passou a ser excluída sairia da comparação como se o trabalho a tivesse zerado.
        let excluidas = prefixos(&config.excluidas);
        enviado.partidas.retain(|pasta, _| !excluidas.iter().any(|e| format!("{pasta}/").starts_with(e.as_str())));
        // Contra o que se mediu com outra configuração, a comparação mostraria uma queda que ninguém fez: as que já
        // estavam são medidas de novo.
        if criterio(&config) != criterio(&enviado.config) {
            enviado.partidas = enviado.partidas.keys().map(|pasta| (pasta.clone(), partida(agora, arquivos, pasta))).collect();
        }
        enviado.partidas.extend(enviadas);
        enviado.violacoes = violacoes_de(agora, config.limite);
        enviado.config = config;
    }

    /// Cada pasta registrada, antes e depois, e as que passaram a aparecer; ou por que não deu para medir. `None` sem
    /// pasta registrada.
    pub(crate) fn comparar(&self) -> Option<String> {
        // Uma cópia: um envio que chegue durante a medida não espera por ela.
        let enviado = travar(&self.enviado).clone();
        if enviado.partidas.is_empty() {
            return None;
        }
        let mut analisador = travar(&self.analisador);
        let agora = match self.medir(&mut analisador, &enviado.config) {
            Ok(agora) => agora,
            Err(e) => return Some(format!("não foi possível medir: {e}\n")),
        };
        let arquivos: Vec<String> = analisador.codigo.keys().cloned().collect();
        let mut t = String::new();
        // `writeln!` numa `String` não falha.
        for (pasta, antes) in &enviado.partidas {
            let nome = nome_do_modulo(&self.projeto, pasta);
            if !existe(&analisador, pasta) {
                let _ = writeln!(t, "{nome}: não existe mais");
                continue;
            }
            let depois = partida(&agora, &arquivos, pasta);
            let _ = write!(t, "{nome}: módulos externos {} → {}", antes.modulos_externos, depois.modulos_externos);
            let _ = write!(t, "; nomes externos {} → {}", antes.nomes_externos, depois.nomes_externos);
            let _ = write!(t, "; arquivos {} → {}", antes.arquivos, depois.arquivos);
            if let Some(grupos) = antes.grupos {
                let _ = write!(t, "; grupos {grupos} → {}", grupos_agora(&agora, pasta));
            }
            t.push('\n');
        }
        let novas: Vec<String> = violacoes_de(&agora, enviado.config.limite)
            .difference(&enviado.violacoes)
            .map(|(pasta, tipo)| format!("{} ({tipo})", nome_do_modulo(&self.projeto, pasta)))
            .collect();
        let novas = if novas.is_empty() { "nenhuma".to_string() } else { novas.join(", ") };
        let _ = writeln!(t, "Pastas que passaram a aparecer: {novas}");
        Some(t)
    }

    /// A análise com limite 0: assim toda pasta que depende de outra vem medida, com os nomes, passe ou não do limite. O
    /// pânico vira erro, para não derrubar o lote de quem pediu.
    fn medir(&self, analisador: &mut Analisador, config: &Config) -> Result<Resultado, String> {
        let tudo = Config { limite: 0, excluidas: config.excluidas.clone() };
        catch_unwind(AssertUnwindSafe(|| analisador.analisar(&tudo, |_, _| {}))).unwrap_or_else(|_| {
            // O estado dele pode ter ficado pela metade.
            *analisador = Analisador::novo(&self.projeto);
            Err("falha interna na análise".into())
        })
    }
}

/// Trava mesmo envenenado: o pânico da análise não sai de `medir`, e o que se guarda nunca fica pela metade.
fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Os números de `pasta` em `agora`, que veio de `Acompanhamento::medir`, com os `arquivos` de código da mesma análise.
/// A pasta que `agora` não traz não depende de nenhuma área que conte.
fn partida(agora: &Resultado, arquivos: &[String], pasta: &str) -> Partida {
    let arquivos = arquivos.iter().filter(|arquivo| sob(arquivo, pasta)).count();
    match agora.violacoes.iter().find(|m| m.caminho == pasta) {
        // Com limite 0, quem depende de alguma área que conte viola o acoplamento e vem com os nomes.
        Some(m) => Partida {
            modulos_externos: m.acoplamento.valor,
            nomes_externos: m.acoplamento.dependencias().map(|d| d.nomes.len()).sum(),
            arquivos,
            grupos: m.coesao.viola.then_some(m.coesao.valor),
        },
        None => Partida { modulos_externos: 0, nomes_externos: 0, arquivos, grupos: None },
    }
}

/// Se ainda há algum arquivo sob a pasta: a que ficou vazia, para o Git, não existe.
fn existe(analisador: &Analisador, pasta: &str) -> bool {
    analisador.anterior.as_ref().is_some_and(|a| a.presentes.iter().any(|arquivo| sob(arquivo, pasta)))
}

/// O LCOM4 de agora, para uma pasta que tinha mais de um grupo. Fora de `agora` ela não os tem nem depende de ninguém, e
/// só se sabe que são no máximo 1.
fn grupos_agora(agora: &Resultado, pasta: &str) -> String {
    if agora.diagnostico.coesao_nao_avaliada.iter().any(|p| p == pasta) {
        return "não avaliados".into();
    }
    agora.violacoes.iter().find(|m| m.caminho == pasta).map_or("no máximo 1".into(), |m| m.coesao.valor.to_string())
}

/// O que uma análise com `limite` mostraria, como (pasta, medida), tirado de uma com limite 0.
fn violacoes_de(agora: &Resultado, limite: usize) -> BTreeSet<(String, &'static str)> {
    let de = |m: &Modulo| {
        let tipos = [(m.acoplamento.valor > limite).then_some("acoplamento"), m.coesao.viola.then_some("coesão")];
        let caminho = m.caminho.clone();
        tipos.into_iter().flatten().map(move |tipo| (caminho.clone(), tipo))
    };
    agora.violacoes.iter().flat_map(de).collect()
}

#[cfg(test)]
mod tests {
    use super::super::testes_conascencia::{projeto, GO_MOD};
    use super::*;
    use crate::testutil::{write, Tmp};

    const LIMITE_1: Config = Config { limite: 1, excluidas: Vec::new() };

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
        travar(&a.enviado).partidas.clone()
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
    fn os_quatro_numeros_de_cada_pasta_enviada() {
        let t = pequeno("partida");
        let (a, texto) = registrado(&t, &LIMITE_1);
        let app = Partida { modulos_externos: 2, nomes_externos: 3, arquivos: 2, grupos: None };
        // Sem violar o acoplamento, os nomes também são medidos.
        let loja = Partida { modulos_externos: 1, nomes_externos: 1, arquivos: 6, grupos: Some(2) };
        assert_eq!(partidas(&a), BTreeMap::from([("app".to_string(), app), ("loja".to_string(), loja)]));
        assert!(texto.contains("\napp\nPartida: módulos externos 2; nomes externos 3; arquivos 2\n"), "{texto}");
        assert!(texto.contains("\nloja\nPartida: módulos externos 1; nomes externos 1; arquivos 6; grupos 2\n"), "{texto}");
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
            "app: módulos externos 2 → 1; nomes externos 3 → 1; arquivos 2 → 3\n\
             loja: não existe mais\n\
             Pastas que passaram a aparecer: x (acoplamento)\n"
        );
    }

    #[test]
    fn os_grupos_de_depois_sao_exatos_ou_dizem_o_que_nao_se_sabe() {
        let t = pequeno("partida-grupos");
        let (a, _) = registrado(&t, &LIMITE_1);
        // Um import liga os dois grupos: resta um, e a pasta ainda depende de `y`, então vem medida.
        write(&t.0, "loja/b_nota/b.go", "package b\nimport (\n\t\"ex.com/app/loja/c_frete\"\n\t\"ex.com/app/y\"\n)\nfunc B() { y.H(); c.C() }\n");
        let ligada = a.comparar().unwrap();
        assert!(ligada.contains("loja: módulos externos 1 → 1; nomes externos 1 → 1; arquivos 6 → 6; grupos 2 → 1\n"), "{ligada}");
        // Sem depender de ninguém e sem violar, o motor não a traz.
        write(&t.0, "loja/b_nota/b.go", "package b\nfunc B() {}\n");
        for pasta in ["c_frete", "d_frete", "f_frete"] {
            std::fs::remove_dir_all(t.0.join("loja").join(pasta)).unwrap();
        }
        let solta = a.comparar().unwrap();
        assert!(solta.contains("loja: módulos externos 1 → 0; nomes externos 1 → 0; arquivos 6 → 3; grupos 2 → no máximo 1\n"), "{solta}");
    }

    #[test]
    fn o_texto_do_chat_mede_como_o_registro() {
        let t = pequeno("partida-texto");
        write(&t.0, "loja/gerado/g.go", "package gerado\n");
        let config = Config { limite: 1, excluidas: vec!["loja/gerado".into()] };
        let (_, registro) = registrado(&t, &config);
        let r = Analisador::novo(&t.0).analisar(&config, |_, _| {}).unwrap();
        let texto = super::super::texto_para_chat(&t.0, &config, &r.violacoes);
        // Sem a pasta excluída nos arquivos, e com os nomes da pasta que só viola a coesão.
        assert!(texto.contains("\nloja\nPartida: módulos externos 1; nomes externos 1; arquivos 6; grupos 2\n"), "{texto}");
        assert_eq!(texto, registro);
        assert!(texto.ends_with("- frete: d_frete/, c_frete/, f_frete/\n"), "o texto acaba nos números e nos lugares: {texto}");
    }

    #[test]
    fn mudar_a_configuracao_refaz_a_partida_das_pastas_ja_enviadas() {
        let t = pequeno("partida-config");
        let (a, _) = registrado(&t, &LIMITE_1);
        // Com `y` excluída, `app` depende de menos uma pasta sem que ninguém tenha mexido em nada.
        let config = Config { limite: 1, excluidas: vec!["y".into()] };
        enviar(&a, &t, &config, |pasta| pasta == "loja");
        let texto = a.comparar().unwrap();
        assert!(texto.starts_with("app: módulos externos 1 → 1; nomes externos 2 → 2; arquivos 2 → 2\n"), "{texto}");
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
        let config = Config { limite: 2, excluidas: vec!["loja".into()] };
        let r = Analisador::novo(&t.0).analisar(&config, |_, _| {}).unwrap();
        drop(a.preparar(&config, &r.violacoes).unwrap());
        assert_eq!(partidas(&a), antes.0);
        assert!(a.comparar().unwrap().contains("app: módulos externos 2 → 2; nomes externos 3 → 3; arquivos 2 → 3\n"));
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
