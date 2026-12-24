//! O item da lista: uma tarefa, com o que arrumar e onde.
use super::caminho::nome_de;
use super::ferramenta::Ferramenta;
use std::collections::HashSet;

/// As etapas, na ordem em que se limpa: não se junta o que vai para o lixo, nem se simplifica o que vai virar um só.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Etapa {
    Apagar,
    Juntar,
    Simplificar,
    Polir,
}

impl Etapa {
    pub fn nome(self) -> &'static str {
        match self {
            Etapa::Apagar => "APAGAR",
            Etapa::Juntar => "JUNTAR",
            Etapa::Simplificar => "SIMPLIFICAR",
            Etapa::Polir => "POLIR",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Lugar {
    /// Relativo à raiz do projeto, com "/".
    pub arquivo: String,
    /// A partir de 1.
    pub linha: u32,
}

/// Uma tarefa. Ela sai da lista quando, relido o código, o que ela aponta não está mais lá.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Item {
    pub etapa: Etapa,
    /// O que se arruma: a função, o arquivo, a dependência ou a troca a fazer.
    pub nome: String,
    /// Onde: um, ou todas as cópias de `Etapa::Juntar`.
    pub lugares: Vec<Lugar>,
    /// Por quê, ou até onde; vazio quando a etapa já diz.
    pub nota: String,
    /// Quem achou; `None` é o próprio motor.
    pub ferramenta: Option<Ferramenta>,
}

impl Item {
    /// O nome, com quantas cópias há quando é mais de uma.
    pub fn titulo(&self) -> String {
        match self.lugares.len() {
            0 | 1 => self.nome.clone(),
            n => format!("{} ×{n}", self.nome),
        }
    }

    /// Os lugares e a nota, com só o nome de cada arquivo: a pasta fica para o clique e para a cópia.
    pub fn resumo(&self) -> String {
        self.detalhe(nome_de)
    }

    /// A linha do item no texto copiado, com os caminhos inteiros.
    pub fn linha(&self) -> String {
        format!("{:<12} {} · {}", self.etapa.nome(), self.titulo(), self.detalhe(|arquivo| arquivo))
    }

    fn detalhe(&self, como: impl Fn(&str) -> &str) -> String {
        let lugares: Vec<String> = self.lugares.iter().map(|l| format!("{}:{}", como(&l.arquivo), l.linha)).collect();
        let separador = if self.nota.is_empty() { "" } else { " · " };
        format!("{}{separador}{}", lugares.join(", "), self.nota)
    }

    /// Se é a mesma tarefa que `outro`, vista noutra hora: as linhas andam, e uma das cópias pode já ter saído.
    pub(super) fn e_o_mesmo(&self, outro: &Item) -> bool {
        let em_comum = || self.lugares.iter().any(|a| outro.lugares.iter().any(|b| a.arquivo == b.arquivo));
        // Quem achou não conta: o motor passa a ver sozinho o que só o compilador via, quando some o último que cita o nome.
        (self.etapa, &self.nome) == (outro.etapa, &outro.nome) && em_comum()
    }
}

/// O que o motor e as ferramentas acharam, na ordem das etapas; em cada uma, na ordem em que veio. O que é para apagar não
/// aparece nas outras, nem o que está num arquivo que sai inteiro aparece à parte: seria arrumar o que vai para o lixo. O que
/// dois acharam é um item só, o do primeiro.
pub fn em_ordem<'a>(itens: impl IntoIterator<Item = &'a Item>) -> Vec<Item> {
    let mut itens: Vec<Item> = itens.into_iter().cloned().collect();
    itens.sort_by_key(|item| item.etapa);
    let mut vistos = HashSet::new();
    itens.retain(|item| item.etapa != Etapa::Apagar || vistos.insert((item.nome.clone(), item.lugares.clone())));
    let (mut funcoes, mut arquivos) = (HashSet::new(), HashSet::new());
    for lugar in itens.iter().filter(|i| i.etapa == Etapa::Apagar).flat_map(|i| i.lugares.iter().map(move |l| (&i.nome, l))) {
        match lugar {
            (nome, lugar) if nome == nome_de(&lugar.arquivo) => drop(arquivos.insert(lugar.arquivo.clone())),
            (_, lugar) => drop(funcoes.insert(lugar.clone())),
        }
    }
    itens.retain_mut(|item| {
        if item.etapa == Etapa::Apagar {
            return item.lugares.iter().all(|l| item.nome == nome_de(&l.arquivo) || !arquivos.contains(&l.arquivo));
        }
        item.lugares.retain(|lugar| !funcoes.contains(lugar) && !arquivos.contains(&lugar.arquivo));
        item.lugares.len() >= if item.etapa == Etapa::Juntar { 2 } else { 1 }
    });
    itens
}

/// O texto do "Copiar": uma linha por tarefa. `tem_testes` é `Resultado::tem_testes`.
pub fn texto_para_chat(itens: &[Item], tem_testes: bool) -> String {
    let mut texto = String::from("Limpeza: resolva cada linha sem mudar o comportamento, e no fim rode o build e os testes.\n");
    if !tem_testes {
        texto.push_str("Este projeto não tem testes: confira à mão que nada mudou.\n");
    }
    texto.push('\n');
    for item in itens {
        texto.push_str(&item.linha());
        texto.push('\n');
    }
    texto
}

#[cfg(test)]
mod testes {
    use super::*;

    fn item(etapa: Etapa, nome: &str, lugares: &[(&str, u32)], nota: &str) -> Item {
        let lugares = lugares.iter().map(|&(arquivo, linha)| Lugar { arquivo: arquivo.into(), linha }).collect();
        Item { etapa, nome: nome.into(), lugares, nota: nota.into(), ferramenta: None }
    }

    #[test]
    fn uma_linha_por_tarefa_na_ordem_das_etapas() {
        let itens = [
            item(Etapa::Polir, "format! → write!", &[("a/commit.rs", 37)], ""),
            item(Etapa::Juntar, "juntar", &[("a/files.rs", 160), ("b/caminho.rs", 15)], ""),
            item(Etapa::Simplificar, "prepaint", &[("a/vista.rs", 1020)], "complexidade 62, meta abaixo de 15"),
            item(Etapa::Apagar, "definir_raiz", &[("a/tela.rs", 295)], "ninguém usa"),
        ];
        let itens = em_ordem(&itens);
        let esperado = "Limpeza: resolva cada linha sem mudar o comportamento, e no fim rode o build e os testes.\n\n\
            APAGAR       definir_raiz · a/tela.rs:295 · ninguém usa\n\
            JUNTAR       juntar ×2 · a/files.rs:160, b/caminho.rs:15\n\
            SIMPLIFICAR  prepaint · a/vista.rs:1020 · complexidade 62, meta abaixo de 15\n\
            POLIR        format! → write! · a/commit.rs:37\n";
        assert_eq!(texto_para_chat(&itens, true), esperado);
        assert_eq!(itens[1].resumo(), "files.rs:160, caminho.rs:15");
        let sem_testes = texto_para_chat(&itens[..1], false);
        assert_eq!(sem_testes.lines().nth(1), Some("Este projeto não tem testes: confira à mão que nada mudou."));
    }

    #[test]
    fn o_que_e_para_apagar_nao_aparece_nas_outras_etapas() {
        let itens = [
            item(Etapa::Apagar, "morta", &[("a.ts", 5)], "ninguém usa"),
            item(Etapa::Apagar, "velho.ts", &[("x/velho.ts", 1)], "ninguém importa"),
            item(Etapa::Apagar, "dentroDoVelho", &[("x/velho.ts", 4)], "ninguém usa"),
            item(Etapa::Juntar, "f", &[("a.ts", 9), ("b.ts", 1), ("x/velho.ts", 3)], ""),
            item(Etapa::Juntar, "g", &[("b.ts", 7), ("x/velho.ts", 8)], ""),
            item(Etapa::Simplificar, "morta", &[("a.ts", 5)], "complexidade 20"),
            item(Etapa::Simplificar, "viva", &[("a.ts", 9)], "complexidade 20"),
        ];
        let restam: Vec<String> = em_ordem(&itens).iter().map(|i| format!("{} {}", i.titulo(), i.resumo())).collect();
        let esperado = ["morta a.ts:5 · ninguém usa", "velho.ts velho.ts:1 · ninguém importa", "f ×2 a.ts:9, b.ts:1", "viva a.ts:9 · complexidade 20"];
        assert_eq!(restam, esperado);
    }

    #[test]
    fn o_que_dois_acharam_e_um_item_so() {
        let do_motor = item(Etapa::Apagar, "morta", &[("a.rs", 5)], "ninguém usa");
        let do_compilador = Item { ferramenta: Some(Ferramenta::Rustc), ..do_motor.clone() };
        let outra = item(Etapa::Apagar, "morta", &[("a.rs", 9)], "ninguém usa");
        assert_eq!(em_ordem(&[do_motor.clone(), do_compilador.clone(), outra.clone()]), [do_motor.clone(), outra]);
        assert!(do_motor.e_o_mesmo(&do_compilador));
    }

    #[test]
    fn a_tarefa_e_a_mesma_quando_a_linha_anda_ou_uma_copia_sai() {
        let tres = item(Etapa::Juntar, "f", &[("a.rs", 1), ("b.rs", 2), ("c.rs", 3)], "");
        assert!(tres.e_o_mesmo(&item(Etapa::Juntar, "f", &[("b.rs", 9), ("c.rs", 3)], "")));
        assert!(!tres.e_o_mesmo(&item(Etapa::Juntar, "f", &[("d.rs", 1)], "")));
        assert!(!tres.e_o_mesmo(&item(Etapa::Juntar, "g", &[("a.rs", 1)], "")));
        assert!(!tres.e_o_mesmo(&item(Etapa::Apagar, "f", &[("a.rs", 1)], "")));
    }
}
