//! A partida de uma pasta violada: os números de antes do trabalho, que o Orquestrador compara com os de depois. O Ce
//! não distingue resolver de esconder (fachada, função que só repassa, arquivo absorvido na pasta): a rota não acusa
//! isso, ela dá os números e ele julga. O `Acompanhamento` guarda a partida do que foi ao chat e mede de novo quando
//! pedido, no fim de cada lote.
use super::caminho::sob;
use super::texto::{montar, nome_do_modulo};
use super::{prefixos, Analisador, Config, Modulo, Resultado};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

/// Os números de uma pasta num momento.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Partida {
    /// O Ce.
    pub modulos_externos: usize,
    /// Pares distintos (módulo externo, nome) da conascência de Nome.
    pub nomes_externos: usize,
    /// Os arquivos de código sob a pasta que entram na análise: o mesmo escopo do Ce.
    pub arquivos: usize,
    /// O LCOM4, só quando a pasta viola a coesão.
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
    /// Guardado para as medidas seguintes só relerem o que mudou.
    analisador: Analisador,
    config: Config,
    /// Por pasta enviada; reenviada, é atualizada.
    partidas: BTreeMap<String, Partida>,
    /// As violações do projeto inteiro no último envio, como (pasta, tipo).
    violacoes: BTreeSet<(String, &'static str)>,
}

impl Acompanhamento {
    pub(crate) fn novo(projeto: &Path) -> Acompanhamento {
        Acompanhamento {
            projeto: projeto.to_path_buf(),
            analisador: Analisador::novo(projeto),
            config: Config::default(),
            partidas: BTreeMap::new(),
            violacoes: BTreeSet::new(),
        }
    }

    /// Mede o projeto, guarda a partida das pastas de `violacoes` e as violações de agora, e devolve o texto para o
    /// chat. Numa falha da análise, nada muda.
    pub(crate) fn registrar<'a>(&mut self, config: &Config, violacoes: impl IntoIterator<Item = &'a Modulo>) -> Result<String, String> {
        let violacoes: Vec<&Modulo> = violacoes.into_iter().collect();
        let agora = self.medir(config)?;
        let partidas: Vec<Option<Partida>> = violacoes.iter().map(|m| Some(self.partida(&agora, &m.caminho))).collect();
        let texto = montar(&self.projeto, &violacoes, &partidas);
        // A pasta que passou a ser excluída sairia da comparação como se o trabalho a tivesse zerado.
        let excluidas = prefixos(&config.excluidas);
        self.partidas.retain(|pasta, _| !excluidas.iter().any(|e| format!("{pasta}/").starts_with(e.as_str())));
        // Contra o que se mediu com outra configuração, a comparação mostraria uma queda que ninguém fez: as que já
        // estavam são medidas de novo.
        if criterio(config) != criterio(&self.config) {
            self.partidas = self.partidas.keys().map(|pasta| (pasta.clone(), self.partida(&agora, pasta))).collect();
        }
        self.partidas.extend(violacoes.iter().map(|m| m.caminho.clone()).zip(partidas.into_iter().flatten()));
        self.violacoes = violacoes_de(&agora, config.limite);
        self.config = config.clone();
        Ok(texto)
    }

    /// Cada pasta registrada, antes e depois, e as violações que surgiram; ou por que não deu para medir. `None` sem
    /// pasta registrada.
    pub(crate) fn comparar(&mut self) -> Option<String> {
        if self.partidas.is_empty() {
            return None;
        }
        let config = self.config.clone();
        let agora = match self.medir(&config) {
            Ok(agora) => agora,
            Err(e) => return Some(format!("não foi possível medir: {e}\n")),
        };
        let mut t = String::new();
        // `writeln!` numa `String` não falha.
        for (pasta, antes) in &self.partidas {
            let nome = nome_do_modulo(&self.projeto, pasta);
            if !self.existe(pasta) {
                let _ = writeln!(t, "{nome}: não existe mais");
                continue;
            }
            let depois = self.partida(&agora, pasta);
            let _ = write!(t, "{nome}: módulos externos {} → {}", antes.modulos_externos, depois.modulos_externos);
            let _ = write!(t, "; nomes externos {} → {}", antes.nomes_externos, depois.nomes_externos);
            let _ = write!(t, "; arquivos {} → {}", antes.arquivos, depois.arquivos);
            if let Some(grupos) = antes.grupos {
                let _ = write!(t, "; grupos {grupos} → {}", grupos_agora(&agora, pasta));
            }
            t.push('\n');
        }
        let novas: Vec<String> = violacoes_de(&agora, config.limite)
            .difference(&self.violacoes)
            .map(|(pasta, tipo)| format!("{} ({tipo})", nome_do_modulo(&self.projeto, pasta)))
            .collect();
        let novas = if novas.is_empty() { "nenhuma".to_string() } else { novas.join(", ") };
        let _ = writeln!(t, "Violações novas: {novas}");
        Some(t)
    }

    /// A análise com limite 0: assim toda pasta que depende de outra vem medida, com os nomes, viole ou não. O pânico
    /// vira erro, para não derrubar o lote de quem pediu.
    fn medir(&mut self, config: &Config) -> Result<Resultado, String> {
        let tudo = Config { limite: 0, excluidas: config.excluidas.clone() };
        let analisador = &mut self.analisador;
        catch_unwind(AssertUnwindSafe(|| analisador.analisar(&tudo, |_, _| {}))).unwrap_or_else(|_| {
            // O estado dele pode ter ficado pela metade.
            self.analisador = Analisador::novo(&self.projeto);
            Err("falha interna na análise".into())
        })
    }

    /// Os números de `pasta` em `agora`, que veio de `medir`. A pasta que ele não traz não depende de nenhuma outra.
    fn partida(&self, agora: &Resultado, pasta: &str) -> Partida {
        let arquivos = self.analisador.codigo.keys().filter(|arquivo| sob(arquivo, pasta)).count();
        match agora.violacoes.iter().find(|m| m.caminho == pasta) {
            // Com limite 0, quem depende de outra pasta viola o acoplamento e vem com os nomes.
            Some(m) => Partida {
                modulos_externos: m.acoplamento.valor,
                nomes_externos: m.acoplamento.dependencias.iter().map(|d| d.nomes.len()).sum(),
                arquivos,
                grupos: m.coesao.viola.then_some(m.coesao.valor),
            },
            None => Partida { modulos_externos: 0, nomes_externos: 0, arquivos, grupos: None },
        }
    }

    /// Se ainda há algum arquivo sob a pasta: a que ficou vazia, para o Git, não existe.
    fn existe(&self, pasta: &str) -> bool {
        self.analisador.anterior.as_ref().is_some_and(|a| a.presentes.iter().any(|arquivo| sob(arquivo, pasta)))
    }
}

/// O LCOM4 de agora, para uma pasta que violava a coesão. Fora de `agora` ela não viola nem depende de ninguém, e só se
/// sabe que são no máximo 1.
fn grupos_agora(agora: &Resultado, pasta: &str) -> String {
    if agora.diagnostico.coesao_nao_avaliada.iter().any(|p| p == pasta) {
        return "não avaliados".into();
    }
    agora.violacoes.iter().find(|m| m.caminho == pasta).map_or("no máximo 1".into(), |m| m.coesao.valor.to_string())
}

/// As violações que uma análise com `limite` acusaria, tiradas de uma com limite 0.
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

    /// `app` depende de `x` (dois nomes) e de `y` (um), e viola o acoplamento com limite 1. `loja` depende só de `y` e tem
    /// dois grupos.
    fn pequeno(tag: &str) -> Tmp {
        projeto(
            tag,
            &[
                ("go.mod", GO_MOD),
                ("app/a.go", "package app\nimport (\n\t\"ex.com/app/x\"\n\t\"ex.com/app/y\"\n)\nfunc A() { x.F(); x.G(); y.H() }\n"),
                ("app/b.go", "package app\n"),
                ("loja/a/a.go", "package a\nimport \"ex.com/app/loja/b\"\nfunc A() { b.B() }\n"),
                ("loja/b/b.go", "package b\nimport \"ex.com/app/y\"\nfunc B() { y.H() }\n"),
                ("loja/c/c.go", "package c\nimport \"ex.com/app/loja/d\"\nfunc C() { d.D() }\n"),
                ("loja/d/d.go", "package d\nfunc D() {}\n"),
                ("x/x.go", "package x\nfunc F() {}\nfunc G() {}\n"),
                ("y/y.go", "package y\nfunc H() {}\n"),
            ],
        )
    }

    fn registrado(t: &Tmp, config: &Config) -> (Acompanhamento, String) {
        let r = Analisador::novo(&t.0).analisar(config, |_, _| {}).unwrap();
        let mut a = Acompanhamento::novo(&t.0);
        let texto = a.registrar(config, &r.violacoes).unwrap();
        (a, texto)
    }

    #[test]
    fn os_quatro_numeros_de_cada_pasta_enviada() {
        let t = pequeno("partida");
        let (a, texto) = registrado(&t, &LIMITE_1);
        let app = Partida { modulos_externos: 2, nomes_externos: 3, arquivos: 2, grupos: None };
        // Sem violar o acoplamento, os nomes também são medidos.
        let loja = Partida { modulos_externos: 1, nomes_externos: 1, arquivos: 4, grupos: Some(2) };
        assert_eq!(a.partidas, BTreeMap::from([("app".to_string(), app), ("loja".to_string(), loja)]));
        assert!(texto.contains("\napp\nPartida: módulos externos 2; nomes externos 3; arquivos 2\n"), "{texto}");
        assert!(texto.contains("\nloja\nPartida: módulos externos 1; nomes externos 1; arquivos 4; grupos 2\n"), "{texto}");
    }

    #[test]
    fn a_comparacao_diz_o_antes_e_o_depois_o_que_sumiu_e_o_que_surgiu() {
        let t = pequeno("partida-comparacao");
        let (mut a, _) = registrado(&t, &LIMITE_1);
        let igual = a.comparar().unwrap();
        assert!(igual.ends_with("Violações novas: nenhuma\n"), "{igual}");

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
             Violações novas: x (acoplamento)\n"
        );
    }

    #[test]
    fn os_grupos_de_depois_sao_exatos_ou_dizem_o_que_nao_se_sabe() {
        let t = pequeno("partida-grupos");
        let (mut a, _) = registrado(&t, &LIMITE_1);
        // Um import liga os dois grupos: resta um, e a pasta ainda depende de `y`, então vem medida.
        write(&t.0, "loja/b/b.go", "package b\nimport (\n\t\"ex.com/app/loja/c\"\n\t\"ex.com/app/y\"\n)\nfunc B() { y.H(); c.C() }\n");
        let ligada = a.comparar().unwrap();
        assert!(ligada.contains("loja: módulos externos 1 → 1; nomes externos 1 → 1; arquivos 4 → 4; grupos 2 → 1\n"), "{ligada}");
        // Sem depender de ninguém e sem violar, o motor não a traz.
        write(&t.0, "loja/b/b.go", "package b\nfunc B() {}\n");
        for pasta in ["c", "d"] {
            std::fs::remove_dir_all(t.0.join("loja").join(pasta)).unwrap();
        }
        let solta = a.comparar().unwrap();
        assert!(solta.contains("loja: módulos externos 1 → 0; nomes externos 1 → 0; arquivos 4 → 2; grupos 2 → no máximo 1\n"), "{solta}");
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
        assert!(texto.contains("\nloja\nPartida: módulos externos 1; nomes externos 1; arquivos 4; grupos 2\n"), "{texto}");
        assert_eq!(texto, registro);
        assert!(texto.ends_with("Quando o resultado de um lote trouxer a seção SAÚDE, compare com a partida.\n"), "{texto}");
    }

    #[test]
    fn mudar_a_configuracao_refaz_a_partida_das_pastas_ja_enviadas() {
        let t = pequeno("partida-config");
        let (mut a, _) = registrado(&t, &LIMITE_1);
        // Com `y` excluída, `app` depende de menos uma pasta sem que ninguém tenha mexido em nada.
        let config = Config { limite: 1, excluidas: vec!["y".into()] };
        let r = Analisador::novo(&t.0).analisar(&config, |_, _| {}).unwrap();
        a.registrar(&config, r.violacoes.iter().filter(|m| m.caminho == "loja")).unwrap();
        let texto = a.comparar().unwrap();
        assert!(texto.starts_with("app: módulos externos 1 → 1; nomes externos 2 → 2; arquivos 2 → 2\n"), "{texto}");
    }

    #[test]
    fn reenviar_atualiza_a_partida_e_falha_na_analise_vira_uma_linha() {
        let t = pequeno("partida-reenvio");
        let (mut a, _) = registrado(&t, &LIMITE_1);
        write(&t.0, "app/c.go", "package app\n");
        let r = Analisador::novo(&t.0).analisar(&LIMITE_1, |_, _| {}).unwrap();
        a.registrar(&LIMITE_1, r.violacoes.iter().filter(|m| m.caminho == "app")).unwrap();
        assert_eq!((a.partidas["app"].arquivos, a.partidas.len()), (3, 2), "a outra pasta continua registrada");

        std::fs::remove_dir_all(&t.0).unwrap();
        let texto = a.comparar().unwrap();
        assert!(texto.starts_with("não foi possível medir: ") && texto.ends_with('\n'), "{texto}");
    }
}
