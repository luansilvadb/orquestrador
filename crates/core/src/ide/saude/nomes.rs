//! Se duas funções de texto igual querem dizer o mesmo. O que elas usam pode ser outra coisa em cada arquivo: uma constante com
//! outro valor, um tipo com o mesmo nome. Na dúvida, não são a mesma.
use super::funcoes::{marca, ultimo_nome, Funcao, TUDO};
use super::lingua::Lingua;
use super::{pasta_de, Lido};
use std::collections::{HashMap, HashSet};

/// Os nomes que o projeto define fora de qualquer coisa.
pub(super) struct Nomes<'a> {
    /// Por lugar em que o nome vale (`escopo`), a impressão da definição.
    definidos: HashMap<(&'a str, u32), u64>,
    /// Os que têm uma definição só, ainda que repetida.
    unicos: HashSet<u32>,
    /// Os que têm mais de uma.
    ambiguos: HashSet<u32>,
}

/// Onde vale o que o arquivo define: em Go, na pasta inteira.
fn escopo<'a>(lido: &Lido<'a>) -> &'a str {
    if lido.lingua == Lingua::Go { pasta_de(lido.caminho) } else { lido.caminho }
}

/// O que um nome é num arquivo.
#[derive(Clone, Copy, PartialEq)]
enum Origem {
    Definido(u64),
    Importado(u64),
    /// Dele, da linguagem, ou de um `*`.
    Local,
}

impl<'a> Nomes<'a> {
    pub(super) fn de(lidos: &[Lido<'a>]) -> Nomes<'a> {
        let mut nomes = Nomes { definidos: HashMap::new(), unicos: HashSet::new(), ambiguos: HashSet::new() };
        let mut primeira: HashMap<u32, u64> = HashMap::new();
        for lido in lidos {
            for &(nome, impressao) in &lido.funcoes.origens.definidos {
                nomes.definidos.insert((escopo(lido), nome), impressao);
                if *primeira.entry(nome).or_insert(impressao) != impressao {
                    nomes.ambiguos.insert(nome);
                }
            }
        }
        nomes.unicos = primeira.into_keys().filter(|nome| !nomes.ambiguos.contains(nome)).collect();
        nomes
    }

    fn origem(&self, lido: &Lido, nome: u32) -> Origem {
        let importado = || lido.funcoes.origens.importados.iter().find(|i| i.0 == nome).map(|i| Origem::Importado(i.1));
        self.definidos.get(&(escopo(lido), nome)).map(|&d| Origem::Definido(d)).or_else(importado).unwrap_or(Origem::Local)
    }

    /// Se tudo o que as `copias` usam é a mesma coisa em todas. Vindo de lugares diferentes, um nome só não deixa dúvida
    /// quando o projeto o define uma vez: uma cópia está onde ele é definido, e as outras o importam de algum jeito.
    pub(super) fn os_mesmos(&self, copias: &[(&Lido, &Funcao)]) -> bool {
        let proprios: Vec<u32> = copias.iter().map(|(_, f)| marca(ultimo_nome(&f.chave))).collect();
        let (primeira, outras) = (copias[0].0, &copias[1..]);
        let tudo = |lido: &Lido| {
            let mut tudo: Vec<u64> = lido.funcoes.origens.importados.iter().filter(|i| i.0 == marca(TUDO)).map(|i| i.1).collect();
            tudo.sort_unstable();
            tudo
        };
        let mesmos_curingas = outras.iter().all(|(lido, _)| tudo(lido) == tudo(primeira));
        copias[0].1.usa.iter().filter(|nome| !proprios.contains(nome)).all(|&nome| {
            let origem = self.origem(primeira, nome);
            let igual = outras.iter().all(|(lido, _)| self.origem(lido, nome) == origem);
            // O que ninguém define nem importa pode ter vindo de um `*`, e o de cada arquivo ser outro.
            let sem_duvida = origem != Origem::Local || mesmos_curingas || !self.ambiguos.contains(&nome);
            (igual && sem_duvida) || self.unicos.contains(&nome)
        })
    }
}

#[cfg(test)]
mod testes {
    use crate::ide::saude::{Analisador, Etapa};
    use crate::testutil::{write, Tmp};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Quantos grupos de funções repetidas há no projeto destes arquivos.
    fn grupos(arquivos: &[(&str, &str)]) -> usize {
        static N: AtomicUsize = AtomicUsize::new(0);
        let t = Tmp::new("orq-saude", &format!("nomes-{}", N.fetch_add(1, Ordering::Relaxed)));
        for (arquivo, texto) in arquivos {
            write(&t.0, arquivo, texto);
        }
        Analisador::novo(&t.0).analisar(|_, _| {}).unwrap().itens.iter().filter(|i| i.etapa == Etapa::Juntar).count()
    }

    const TS: &str = "export function chave(item) { const total = item.a + item.b; return [RAIZ, total, item.c]; }\n";
    const RUST: &str = "fn ler(a: &str, b: &str) -> Result<Tipo> { let x = abrir(a)?; let y = abrir(b)?; Ok(x + y) }\n";
    const GO: &str = "func Ler(a, b string) (Tipo, error) { x := abrir(a) + abrir(b) + 1; return Tipo(x), nil }\n";

    #[test]
    fn a_constante_de_cada_arquivo_e_outra_coisa() {
        let com = |raiz: &str| format!("const RAIZ = {raiz};\n{TS}");
        assert_eq!(grupos(&[("a.ts", &com("'a'")), ("b.ts", &com("'b'"))]), 0);
        assert_eq!(grupos(&[("a.ts", &com("'a'")), ("b.ts", &com("'a'"))]), 1);
        // O `item` é o parâmetro, ainda que outros arquivos definam um cada um.
        assert_eq!(grupos(&[("a.ts", &com("1")), ("b.ts", &com("1")), ("c.ts", "const item = 1;\n"), ("d.ts", "const item = 2;\n")]), 1);
    }

    #[test]
    fn o_import_conta_pelo_lugar_de_onde_vem() {
        let de = |import: &str| format!("{import}\n{TS}");
        let ts = |a: &str, b: &str| grupos(&[("x/a.ts", &de(a)), ("y/b.ts", &de(b)), ("x/r.ts", "export const RAIZ = 1;\n"), ("y/r.ts", "export const RAIZ = 2;\n")]);
        assert_eq!(ts("import { RAIZ } from './r';", "import { RAIZ } from './r';"), 0);
        assert_eq!(ts("import { RAIZ } from './r';", "import { RAIZ, outro } from '../x/r';"), 1);
        assert_eq!(ts("import { RAIZ } from 'um';", "import { RAIZ } from 'dois';"), 0);
        assert_eq!(ts("const { RAIZ } = require('./r');", "import { outro as RAIZ } from '../x/r';"), 0);

        let rs = |a: &str, b: &str| grupos(&[("src/a.rs", &format!("{a}\n{RUST}")), ("src/b/c.rs", &format!("{b}\n{RUST}"))]);
        assert_eq!(rs("use std::io::Result; use crate::t::{Tipo, abrir};", "use std::io::{self, Result};\nuse super::super::t::{abrir, Tipo};"), 1);
        assert_eq!(rs("use std::io::Result;", "use anyhow::Result;"), 0);
    }

    /// Uma cópia está no arquivo que define o que ela usa, e a outra o importa.
    #[test]
    fn o_que_o_projeto_define_uma_vez_e_o_mesmo_em_todo_lugar() {
        let tipo = "pub struct Tipo;\npub fn abrir() {}\n";
        assert_eq!(grupos(&[("src/a.rs", &format!("{tipo}{RUST}")), ("src/b.rs", &format!("use crate::a::*;\n{RUST}"))]), 1);
        assert_eq!(grupos(&[("src/a.rs", &format!("{tipo}{RUST}")), ("src/b.rs", &format!("pub struct Tipo(u8);\nuse crate::a::abrir;\n{RUST}"))]), 0);
    }

    #[test]
    fn em_go_o_nome_vale_na_pasta_inteira() {
        let go = |a: &str, b: &str| {
            grupos(&[
                ("a/a.go", &format!("package a\n{GO}")), ("b/b.go", &format!("package b\n{GO}")),
                ("a/t.go", &format!("package a\n{a}")), ("b/t.go", &format!("package b\n{b}")),
            ])
        };
        let igual = "type Tipo int\nfunc abrir(s string) int { return 1 }\n";
        assert_eq!(go(igual, igual), 1);
        assert_eq!(go(igual, "type Tipo int\nfunc abrir(s string) int { return 2 }\n"), 0);
    }
}
