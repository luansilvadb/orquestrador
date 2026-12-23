//! Os limites que ninguém escolheu: saem do próprio projeto, para a lista do que já existe ter de `ITENS_MINIMOS` a
//! `ITENS_MAXIMOS` pastas. Eles só escolhem o que se mostra; a pasta com dois ou mais grupos aparece sempre, por mais que a
//! lista já tenha.
use super::{COMPLEXIDADE_MINIMA, MUDANCAS_MINIMAS};
use std::cmp::Reverse;
use std::collections::BTreeSet;

pub(super) const ITENS_MINIMOS: usize = 5;
pub(super) const ITENS_MAXIMOS: usize = 10;

/// O menor corte que diz algo: a conta de uma função com os dois mínimos.
pub(super) const CORTE_MINIMO: usize = COMPLEXIDADE_MINIMA as usize * MUDANCAS_MINIMAS;

/// O menor limite de áreas que não passa de `ITENS_MINIMOS` pastas; o resto do espaço é das funções. `areas` são as de cada
/// pasta. No empate a lista fica mais curta: mostrar só algumas das pastas iguais seria escolher por acaso.
pub(super) fn limite(mut areas: Vec<usize>) -> usize {
    areas.sort_unstable_by_key(|&n| Reverse(n));
    areas.get(ITENS_MINIMOS).copied().unwrap_or_default().max(1)
}

/// O menor corte com que a lista não passa de `ITENS_MAXIMOS` pastas. `contas` são as das funções, cada uma com a pasta, e
/// `mostradas`, as pastas que já estão na lista.
pub(super) fn corte(mut contas: Vec<(&str, usize)>, mostradas: &BTreeSet<String>) -> usize {
    contas.sort_unstable_by_key(|&(_, conta)| Reverse(conta));
    let mut pastas: BTreeSet<&str> = mostradas.iter().map(String::as_str).collect();
    for iguais in contas.chunk_by(|a, b| a.1 == b.1) {
        let antes = pastas.len();
        pastas.extend(iguais.iter().map(|&(pasta, _)| pasta));
        // A função numa pasta que já está na lista não ocupa lugar nenhum.
        if pastas.len() > ITENS_MAXIMOS && pastas.len() > antes {
            return (iguais[0].1 + 1).max(CORTE_MINIMO);
        }
    }
    CORTE_MINIMO
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_limite_deixa_cinco_pastas_acima() {
        assert_eq!(limite(vec![1, 9, 8, 7, 6, 5, 4, 3]), 4, "passam 9, 8, 7, 6 e 5");
        assert_eq!(limite(vec![9, 3, 3, 3, 3, 3, 3]), 3, "empatadas no corte, nenhuma delas entra");
        assert_eq!(limite(vec![4, 2]), 1, "com poucas pastas, todas as que dependem de mais de uma área");
        assert_eq!(limite(Vec::new()), 1);
    }

    #[test]
    fn o_corte_enche_a_lista_ate_dez_e_nao_desce_de_45() {
        let nomes: Vec<String> = (0..12).map(|i| format!("p{i:02}")).collect();
        let contas: Vec<(&str, usize)> = nomes.iter().enumerate().map(|(i, nome)| (nome.as_str(), 200 - 10 * i)).collect();
        // Dez entram, de 200 a 110; a décima primeira tem 100.
        assert_eq!(corte(contas.clone(), &BTreeSet::new()), 101);
        // Quatro já estavam na lista, duas delas com função: sobram seis lugares.
        let mostradas = ["p00", "p11", "x", "y"].map(String::from).into();
        assert_eq!(corte(contas.clone(), &mostradas), 131);
        assert_eq!(corte(contas[..3].to_vec(), &BTreeSet::new()), CORTE_MINIMO, "cabem todas");
        assert_eq!(CORTE_MINIMO, 45);
    }

    #[test]
    fn com_a_lista_cheia_a_funcao_de_uma_pasta_que_ja_esta_nela_ainda_aparece() {
        let mostradas: BTreeSet<String> = (0..11).map(|i| format!("p{i}")).collect();
        assert_eq!(corte(vec![("p1", 90), ("p2", 60)], &mostradas), CORTE_MINIMO);
        assert_eq!(corte(vec![("p1", 90), ("outra", 80), ("p2", 60)], &mostradas), 81);
    }
}
