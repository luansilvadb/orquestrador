//! As fileiras que o comparador desenha, como o `@pierre/diffs` as monta para `diffStyle: 'split'` e `'unified'`: no
//! lado a lado, cada trecho de mudança pareia a k-ésima remoção com a k-ésima inclusão e o lado que sobra fica vazio
//! (hachurado); o aviso "No newline at end of file" vira uma fileira própria; as linhas inalteradas fora dos blocos do
//! patch ficam recolhidas, e o separador delas não aparece (o `unsafeCSS` do app esconde `[data-separator]`).
use super::palavras;
use crate::comparar::{Linha, Patch, Tipo, Unidade};
use std::ops::Range;

/// O conteúdo de uma célula de texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Celula {
    /// A linha `i` do patch; no contexto, `antiga` diz de que lado o texto é lido.
    Linha(usize),
    /// O aviso de fim sem quebra de linha, com o tipo da linha a que se refere.
    SemQuebra(Tipo),
    /// Espaço de alinhamento (hachurado no lado a lado).
    Vazia,
    /// Coluna que não existe (o lado novo de um arquivo removido).
    Nada,
}

/// Uma fileira: no unificado só `a` vale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fileira {
    pub a: Celula,
    pub b: Celula,
}

impl Fileira {
    /// A célula da coluna: a modificada em `b`, senão a `a`.
    pub fn celula(&self, b: bool) -> Celula {
        if b { self.b } else { self.a }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Modelo {
    pub linhas: Vec<Linha>,
    pub unidades: Vec<Unidade>,
    pub lado: Vec<Fileira>,
    pub unificado: Vec<Fileira>,
    /// Fileira de cada linha do patch em cada modo.
    pub fileira_lado: Vec<usize>,
    pub fileira_unificado: Vec<usize>,
    /// Realce por palavra de cada linha (faixas em bytes do texto).
    pub enfase: Vec<Vec<Range<usize>>>,
    pub arquivo_novo: bool,
    pub arquivo_removido: bool,
}

/// As fileiras dos dois modos sobre o patch lido (`comparar::ler`).
pub fn montar(patch: Patch) -> Modelo {
    let Patch { linhas, unidades, arquivo_novo, arquivo_removido } = patch;
    let n = linhas.len();
    let mut m = Modelo {
        linhas,
        fileira_lado: vec![0; n],
        fileira_unificado: vec![0; n],
        enfase: vec![Vec::new(); n],
        unidades,
        arquivo_novo,
        arquivo_removido,
        ..Default::default()
    };
    m.montar_unificado();
    let mut i = 0;
    while i < n {
        let bloco = m.linhas[i].bloco;
        let fim = (i..n).find(|&k| m.linhas[k].bloco != bloco).unwrap_or(n);
        m.montar_bloco(i..fim);
        i = fim;
    }
    m
}

/// A montagem das fileiras.
impl Modelo {
    /// Unificado: uma fileira por linha; o aviso de fim sem quebra vem logo depois (dois no contexto, um por lado).
    fn montar_unificado(&mut self) {
        for (i, l) in self.linhas.iter().enumerate() {
            self.fileira_unificado[i] = self.unificado.len();
            self.unificado.push(Fileira { a: Celula::Linha(i), b: Celula::Nada });
            if l.sem_quebra {
                let avisos = if l.tipo == Tipo::Contexto { 2 } else { 1 };
                self.unificado.extend(std::iter::repeat_n(Fileira { a: Celula::SemQuebra(l.tipo), b: Celula::Nada }, avisos));
            }
        }
    }

    /// Um bloco do lado a lado: o aviso de fim sem quebra entra depois da última fileira dele.
    fn montar_bloco(&mut self, bloco: Range<usize>) {
        let mut i = bloco.start;
        while i < bloco.end {
            if self.linhas[i].tipo == Tipo::Contexto {
                self.fileira_lado[i] = self.lado.len();
                self.por_no_lado(Celula::Linha(i), Celula::Linha(i));
                i += 1;
                continue;
            }
            let fim = (i..bloco.end).find(|&k| self.linhas[k].tipo == Tipo::Contexto).unwrap_or(bloco.end);
            self.parear(i..fim);
            i = fim;
        }
        // `fora` é o tipo de linha que o lado não tem.
        let aviso = |fora: Tipo| self.linhas[bloco.clone()].iter().rfind(|l| l.sem_quebra && l.tipo != fora).map(|l| l.tipo);
        let (antigo, novo) = (aviso(Tipo::Incluida), aviso(Tipo::Removida));
        if antigo.is_some() || novo.is_some() {
            self.por_no_lado(antigo.map_or(Celula::Vazia, Celula::SemQuebra), novo.map_or(Celula::Vazia, Celula::SemQuebra));
        }
    }

    /// Um trecho de mudança: a k-ésima remoção ao lado da k-ésima inclusão.
    fn parear(&mut self, trecho: Range<usize>) {
        let do_tipo = |t: Tipo| -> Vec<usize> { trecho.clone().filter(|&x| self.linhas[x].tipo == t).collect() };
        let (removidas, incluidas) = (do_tipo(Tipo::Removida), do_tipo(Tipo::Incluida));
        for p in 0..removidas.len().max(incluidas.len()) {
            let (d, a) = (removidas.get(p).copied(), incluidas.get(p).copied());
            for x in d.iter().chain(a.iter()) {
                self.fileira_lado[*x] = self.lado.len();
            }
            self.por_no_lado(d.map_or(Celula::Vazia, Celula::Linha), a.map_or(Celula::Vazia, Celula::Linha));
            // O par removida × incluída ganha o realce por palavra nos dois modos.
            if let (Some(d), Some(a)) = (d, a) {
                (self.enfase[d], self.enfase[a]) = palavras::realces(&self.linhas[d].texto, &self.linhas[a].texto);
            }
        }
    }

    fn por_no_lado(&mut self, a: Celula, b: Celula) {
        let b = if self.arquivo_removido { Celula::Nada } else { b };
        self.lado.push(Fileira { a, b });
    }
}

impl Modelo {
    pub fn fileiras(&self, lado: bool) -> &[Fileira] {
        if lado { &self.lado } else { &self.unificado }
    }

    /// Número mostrado na calha de uma célula: a linha antiga na coluna original, a nova na modificada; no unificado,
    /// a antiga só nas remoções.
    pub fn numero(&self, c: Celula, coluna_b: bool, lado: bool) -> Option<usize> {
        let Celula::Linha(i) = c else { return None };
        let l = &self.linhas[i];
        if self.lado_novo(i, coluna_b, lado) { l.nova } else { l.antiga }
    }

    /// Se a linha `i` é lida no arquivo novo: na coluna modificada do lado a lado; no unificado, fora das remoções.
    pub fn lado_novo(&self, i: usize, coluna_b: bool, lado: bool) -> bool {
        (lado && coluna_b) || (!lado && self.linhas[i].tipo != Tipo::Removida)
    }

    /// Tipo de uma célula (o `data-line-type`): `None` para vazio.
    pub fn tipo(&self, c: Celula) -> Option<Tipo> {
        match c {
            Celula::Linha(i) => Some(self.linhas[i].tipo),
            Celula::SemQuebra(t) => Some(t),
            _ => None,
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::comparar::ler;

    fn montar(patch: &str) -> Modelo {
        super::montar(ler(patch, None))
    }

    const PATCH: &str = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,6 +1,7 @@\n a\n-b\n+B\n+B2\n c\n d\n-e\n f\n";

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn pareia_remocoes_e_inclusoes() {
        let m = montar(PATCH);
        assert_eq!(m.linhas.len(), 8);
        assert_eq!(m.lado.len(), 7);
        assert_eq!(m.lado[1], Fileira { a: Celula::Linha(1), b: Celula::Linha(2) });
        assert_eq!(m.lado[2], Fileira { a: Celula::Vazia, b: Celula::Linha(3) });
        assert_eq!(m.lado[5], Fileira { a: Celula::Linha(6), b: Celula::Vazia });
        assert_eq!(m.unificado.len(), 8);
        assert_eq!(m.fileira_lado[3], 2);
        // b → B: o par ganha realce por palavra.
        assert_eq!(m.enfase[1], [0..1]);
        assert_eq!(m.enfase[2], [0..1]);
        assert_eq!(m.numero(m.unificado[1].a, false, false), Some(2));
        assert_eq!(m.numero(m.lado[1].b, true, true), Some(2));
    }

    #[test]
    fn fim_sem_quebra_vira_fileira() {
        let p = "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n";
        let m = montar(p);
        assert_eq!(m.unificado.len(), 5);
        assert_eq!(m.unificado[2].a, Celula::SemQuebra(Tipo::Removida));
        assert_eq!(m.unificado[4].a, Celula::SemQuebra(Tipo::Incluida));
        assert_eq!(m.lado.len(), 3);
        assert_eq!(m.lado[2], Fileira { a: Celula::SemQuebra(Tipo::Removida), b: Celula::SemQuebra(Tipo::Incluida) });
        // Só um lado sem quebra: o outro fica vazio.
        let m = montar("@@ -1 +1,2 @@\n a\n+b\n\\ No newline at end of file\n");
        assert_eq!(m.lado.last(), Some(&Fileira { a: Celula::Vazia, b: Celula::SemQuebra(Tipo::Incluida) }));
        // Contexto sem quebra: um aviso por lado no unificado.
        let m = montar("@@ -1,2 +1,2 @@\n-a\n+b\n c\n\\ No newline at end of file\n");
        assert_eq!(m.unificado.len(), 5);
    }

    #[test]
    fn blocos_recolhidos_sem_separador() {
        // Dois blocos com linhas inalteradas entre eles fora do patch: as fileiras ficam seguidas, sem separador.
        let p = "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n a\n-b\n+B\n@@ -40,2 +40,2 @@\n y\n-z\n+Z\n";
        let m = montar(p);
        assert_eq!(m.lado.len(), 4);
        assert_eq!(m.unificado.len(), 6);
        assert_eq!(m.linhas[3].antiga, Some(40));
        assert_eq!(m.linhas[3].bloco, 1);
        assert_eq!(m.numero(m.lado[2].a, false, true), Some(40));
    }

    #[test]
    fn arquivo_novo_e_removido() {
        let m = montar("diff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1,2 @@\n+x\n+y\n");
        assert!(m.arquivo_novo);
        assert_eq!(m.unificado.len(), 2);
        let m = montar("diff --git a/n b/n\ndeleted file mode 100644\n--- a/n\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n");
        assert!(m.arquivo_removido);
        assert_eq!(m.lado[0], Fileira { a: Celula::Linha(0), b: Celula::Nada });
    }
}
