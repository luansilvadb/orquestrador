//! Regras da tela sem interface: os estados, as linhas da lista e as observações abaixo dela.
use orquestrador_core::ide::saude::{Achados, Etapa, Ferramenta, Item, Resultado};

pub const NAO_SUPORTADA: &str = "Linguagem ainda não suportada.";
pub const LIMPO: &str = "Nada a limpar.";

pub fn progresso(feitos: usize, total: usize) -> String {
    format!("Analisando {feitos} de {total} arquivos…")
}

/// O que a área abaixo do cabeçalho mostra.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Estado<'a> {
    /// Ainda sem resultado e sem contagem (o projeto está sendo listado).
    Aguardando,
    Analisando(usize, usize),
    Erro(&'a str),
    NaoSuportada,
    /// Nada na lista, e uma ferramenta ainda não respondeu: falta saber.
    Verificando,
    Limpo,
    Lista,
}

/// O erro vence o resultado antigo: uma lista velha diria o que pode não ser mais verdade. O progresso só aparece antes do
/// primeiro resultado, para as rodadas seguintes não piscarem a lista.
pub fn estado<'a>(resultado: Option<&Resultado>, itens: &[Item], rodando: bool, erro: Option<&'a str>, andamento: Option<(usize, usize)>) -> Estado<'a> {
    match (erro, resultado) {
        (Some(e), _) => Estado::Erro(e),
        (None, Some(r)) if !r.linguagem_suportada() => Estado::NaoSuportada,
        (None, Some(_)) if !itens.is_empty() => Estado::Lista,
        (None, Some(_)) => if rodando { Estado::Verificando } else { Estado::Limpo },
        (None, None) => match andamento {
            Some((feitos, total)) if total > 0 => Estado::Analisando(feitos, total),
            _ => Estado::Aguardando,
        },
    }
}

/// Uma linha da lista.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Linha {
    /// O nome da etapa e quantos itens ela tem.
    Etapa(Etapa, usize),
    /// A posição em `itens`.
    Item(usize),
}

/// As linhas de `itens`, que já vêm na ordem das etapas: cada etapa que tem algo e, abaixo dela, os itens.
pub fn linhas(itens: &[Item]) -> Vec<Linha> {
    let mut linhas = Vec::with_capacity(itens.len() + 4);
    for (i, item) in itens.iter().enumerate() {
        if i == 0 || itens[i - 1].etapa != item.etapa {
            linhas.push(Linha::Etapa(item.etapa, itens.iter().filter(|outro| outro.etapa == item.etapa).count()));
        }
        linhas.push(Linha::Item(i));
    }
    linhas
}

/// Uma ferramenta que o projeto pede: a última resposta dela, e a que está por vir.
pub struct Pedido {
    pub ferramenta: Ferramenta,
    /// A assinatura (`Resultado::ferramentas`) da rodada passada.
    pub vista: u64,
    /// A do que a resposta leu, e a resposta.
    pub feita: Option<(u64, Achados)>,
    pub rodando: bool,
}

impl Pedido {
    pub fn novo(ferramenta: Ferramenta) -> Pedido {
        Pedido { ferramenta, vista: 0, feita: None, rodando: false }
    }

    /// Se é hora de rodar, com `assinatura` a de agora. A primeira vez é já; depois, quando o código mudou e parou de mudar:
    /// no meio de um trabalho, a resposta sairia velha.
    pub fn deve_rodar(&mut self, assinatura: u64) -> bool {
        let parou = std::mem::replace(&mut self.vista, assinatura) == assinatura;
        !self.rodando && self.feita.as_ref().is_none_or(|(feita, _)| *feita != assinatura && parou)
    }

    pub fn itens(&self) -> &[Item] {
        self.feita.as_ref().and_then(|(_, achados)| achados.as_ref().ok()).map_or(&[], Vec::as_slice)
    }

    /// O que dizer dela abaixo da lista, quando ela não respondeu.
    pub fn observacao(&self) -> Option<String> {
        match &self.feita {
            _ if self.rodando => Some(self.ferramenta.verificando()),
            Some((_, Err(motivo))) => Some(self.ferramenta.nao_verificada(motivo)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use orquestrador_core::ide::saude::Lugar;

    fn item(etapa: Etapa) -> Item {
        Item { etapa, nome: "f".into(), lugares: vec![Lugar { arquivo: "a.rs".into(), linha: 1 }], nota: String::new(), ferramenta: None }
    }

    #[test]
    fn cada_etapa_com_algo_vem_antes_dos_itens_dela() {
        let itens = [item(Etapa::Apagar), item(Etapa::Simplificar), item(Etapa::Simplificar)];
        let esperado = [Linha::Etapa(Etapa::Apagar, 1), Linha::Item(0), Linha::Etapa(Etapa::Simplificar, 2), Linha::Item(1), Linha::Item(2)];
        assert_eq!(linhas(&itens), esperado);
        assert!(linhas(&[]).is_empty());
    }

    #[test]
    fn a_ferramenta_roda_na_primeira_vez_e_quando_o_codigo_para_de_mudar() {
        let mut p = Pedido::novo(Ferramenta::Clippy);
        assert!(p.deve_rodar(1), "a primeira vez é já");
        p.rodando = true;
        assert_eq!(p.observacao().as_deref(), Some("POLIR em Rust: verificando…"));
        assert!(!p.deve_rodar(2) && !p.deve_rodar(2), "uma por vez");
        (p.rodando, p.feita) = (false, Some((1, Ok(vec![item(Etapa::Polir)]))));
        assert_eq!((p.itens().len(), p.observacao()), (1, None));
        assert!(p.deve_rodar(2), "mudou enquanto ela rodava, e já parou");
        assert!(!p.deve_rodar(3), "ainda está mudando");
        assert!(p.deve_rodar(3));
        p.feita = Some((3, Err("o projeto não compila".into())));
        assert!(!p.deve_rodar(3), "sem mudança, a resposta seria a mesma");
        assert_eq!((p.itens().len(), p.observacao().as_deref()), (0, Some("POLIR em Rust não verificado: o projeto não compila.")));
    }
}
