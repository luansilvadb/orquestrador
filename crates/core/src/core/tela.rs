//! O texto que a tela de um terminal mostra agora, montado da saída guardada dele: é o que o orquestrador vê de um executor.
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;

struct Tamanho {
    colunas: usize,
    linhas: usize,
}

impl Dimensions for Tamanho {
    fn total_lines(&self) -> usize {
        self.linhas
    }
    fn screen_lines(&self) -> usize {
        self.linhas
    }
    fn columns(&self) -> usize {
        self.colunas
    }
}

/// As linhas da tela de `colunas` por `linhas` depois de toda a `saida`, sem cor e sem as vazias do fim.
pub fn texto(saida: &[u8], (colunas, linhas): (u16, u16)) -> String {
    let tamanho = Tamanho { colunas: colunas.max(2).into(), linhas: linhas.max(1).into() };
    let mut term = Term::new(Config { scrolling_history: 0, ..Config::default() }, &tamanho, VoidListener);
    Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut term, saida);
    let grade = term.grid();
    let linhas: Vec<String> = (0..tamanho.linhas as i32)
        .map(|l| {
            let linha = &grade[Line(l)];
            let celulas = (0..tamanho.colunas).map(|c| &linha[Column(c)]);
            // A segunda célula de um caractere largo não tem texto.
            let texto: String = celulas.filter(|c| !c.flags.contains(Flags::WIDE_CHAR_SPACER)).map(|c| c.c).collect();
            texto.trim_end().to_string()
        })
        .collect();
    linhas.join("\n").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tela_mostra_o_que_ficou_depois_dos_movimentos_do_cursor() {
        let saida = "linha velha\r\nPergunta?\r\n\x1b[1;32m❯ 1. Sim\x1b[0m\r\n  2. Não\x1b[1;1H\x1b[2Klinha nova 日本";
        assert_eq!(texto(saida.as_bytes(), (40, 6)), "linha nova 日本\nPergunta?\n❯ 1. Sim\n  2. Não");
        assert_eq!(texto(b"1\r\n2\r\n3\r\n4", (10, 2)), "3\n4", "o que rolou para fora não aparece");
        assert_eq!(texto(b"", (10, 2)), "");
    }
}
