//! O que o "Copiar" registrou de um projeto, para dizer no fim de cada lote o que saiu da lista, o que ficou e o que apareceu.
//! O registro vive na memória: some quando o projeto fecha.
use super::ferramenta::Ferramenta;
use super::{em_ordem, Analisador, Item};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A lista quando se copiou.
#[derive(Clone, Debug, PartialEq)]
pub struct Partida {
    pub copiados: Vec<Item>,
    /// Tudo o que estava na lista: o que não está aqui é novo.
    pub todos: Vec<Item>,
    /// As ferramentas que já tinham respondido. Das outras não se sabe o que é novo.
    pub verificadas: Vec<Ferramenta>,
    pub decisoes: u32,
}

/// Quantos itens a seção mostra de cada parte.
const MOSTRADOS: usize = 10;

pub(crate) struct Acompanhamento {
    projeto: PathBuf,
    /// Guardado para as medidas seguintes só relerem o que mudou. Lock próprio: medir lê o disco.
    analisador: Mutex<Analisador>,
    /// Lock à parte e curto: registrar uma cópia, na thread da janela, não espera uma medida.
    partida: Mutex<Option<Partida>>,
}

fn travar<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Acompanhamento {
    pub(crate) fn novo(projeto: &Path) -> Acompanhamento {
        Acompanhamento { projeto: projeto.to_path_buf(), analisador: Mutex::new(Analisador::novo(projeto)), partida: Mutex::new(None) }
    }

    /// Guarda a cópia. O que se copiou antes e ainda está na lista continua valendo.
    pub(crate) fn registrar(&self, mut nova: Partida) {
        let mut partida = travar(&self.partida);
        if let Some(antes) = partida.take() {
            let pendentes = comuns(&nova.todos, &antes.copiados);
            let faltam = fora(&pendentes, &nova.copiados);
            nova.copiados.extend(faltam);
        }
        *partida = Some(nova);
    }

    /// A lista de agora contra a da cópia; `None` sem cópia registrada. Analisa o projeto, e só roda as ferramentas de que veio
    /// algo copiado.
    pub(crate) fn comparar(&self) -> Option<String> {
        let partida = travar(&self.partida).clone()?;
        let agora = match travar(&self.analisador).analisar(|_, _| {}) {
            Ok(agora) => agora,
            Err(motivo) => return Some(format!("Não foi possível medir: {motivo}")),
        };
        let mut itens = agora.itens;
        let (mut falhas, mut rodadas) = (Vec::new(), Vec::new());
        for ferramenta in partida.verificadas.iter().copied().filter(|f| partida.copiados.iter().any(|i| i.ferramenta == Some(*f))) {
            // Sem a linguagem no projeto, não sobrou nada dela.
            let pedida = agora.ferramentas.iter().any(|(f, _)| *f == ferramenta);
            match if pedida { ferramenta.rodar(&self.projeto, &agora.arquivos) } else { Ok(Vec::new()) } {
                Ok(achados) => {
                    itens.extend(achados);
                    rodadas.push(ferramenta);
                }
                Err(motivo) => falhas.push(ferramenta.nao_verificada(&motivo)),
            }
        }
        falhas.dedup();
        Some(texto(&partida, &em_ordem(&itens), &rodadas, &falhas, agora.decisoes))
    }
}

/// Os de `itens` que também estão em `outros`; cada um de `outros` vale por um só.
fn comuns(itens: &[Item], outros: &[Item]) -> Vec<Item> {
    casar(itens, outros).0
}

/// Os de `itens` que não estão em `outros`.
fn fora(itens: &[Item], outros: &[Item]) -> Vec<Item> {
    casar(itens, outros).1
}

fn casar(itens: &[Item], outros: &[Item]) -> (Vec<Item>, Vec<Item>) {
    let mut livres: Vec<&Item> = outros.iter().collect();
    itens.iter().cloned().partition(|item| {
        let par = livres.iter().position(|outro| item.e_o_mesmo(outro));
        par.map(|i| livres.swap_remove(i)).is_some()
    })
}

fn texto(partida: &Partida, itens: &[Item], rodadas: &[Ferramenta], falhas: &[String], decisoes: u32) -> String {
    let respondido = |i: &&Item| i.ferramenta.is_none_or(|f| rodadas.contains(&f));
    let copiados: Vec<Item> = partida.copiados.iter().filter(respondido).cloned().collect();
    let restam = comuns(itens, &copiados);
    let novos = fora(itens, &partida.todos);
    let mut linhas = vec![format!("Resolvidos: {} de {}", copiados.len() - restam.len(), copiados.len())];
    for (titulo, itens) in [("Ainda na lista:", restam), ("Apareceram desde a cópia:", novos)] {
        if itens.is_empty() {
            continue;
        }
        linhas.push(titulo.to_string());
        linhas.extend(itens.iter().take(MOSTRADOS).map(|i| format!("  {}", i.linha())));
        if itens.len() > MOSTRADOS {
            linhas.push(format!("  … e mais {}", itens.len() - MOSTRADOS));
        }
    }
    linhas.extend(falhas.iter().cloned());
    linhas.push(format!("Decisões do projeto: {} → {decisoes}", partida.decisoes));
    linhas.join("\n") + "\n"
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::ide::saude::{Etapa, Lugar};

    fn item(etapa: Etapa, nome: &str, arquivo: &str, linha: u32) -> Item {
        let ferramenta = (etapa == Etapa::Polir).then_some(Ferramenta::Clippy);
        Item { etapa, nome: nome.into(), lugares: vec![Lugar { arquivo: arquivo.into(), linha }], nota: String::new(), ferramenta }
    }

    fn partida(copiados: &[Item], todos: &[Item]) -> Partida {
        Partida { copiados: copiados.to_vec(), todos: todos.to_vec(), verificadas: vec![Ferramenta::Clippy], decisoes: 40 }
    }

    #[test]
    fn diz_o_que_saiu_o_que_ficou_e_o_que_apareceu() {
        let [a, b, c] = ["a", "b", "c"].map(|nome| item(Etapa::Simplificar, nome, "x.go", 1));
        let p = partida(&[a.clone(), b.clone()], &[a, b, c.clone()]);
        let agora = [item(Etapa::Simplificar, "b", "x.go", 30), c, item(Etapa::Juntar, "d", "y.go", 2)];
        let esperado = "Resolvidos: 1 de 2\nAinda na lista:\n  SIMPLIFICAR  b · x.go:30\nApareceram desde a cópia:\n  JUNTAR       d · y.go:2\nDecisões do projeto: 40 → 38\n";
        assert_eq!(texto(&p, &agora, &[], &[], 38), esperado);
        assert_eq!(texto(&p, &agora[1..2], &[], &[], 40), "Resolvidos: 2 de 2\nDecisões do projeto: 40 → 40\n");
    }

    /// Duas trocas iguais no mesmo arquivo são duas tarefas.
    #[test]
    fn cada_item_igual_conta_uma_vez() {
        let duas = [item(Etapa::Polir, "t", "x.rs", 1), item(Etapa::Polir, "t", "x.rs", 9)];
        let p = partida(&duas, &duas);
        assert!(texto(&p, &duas[1..], &[Ferramenta::Clippy], &[], 40).starts_with("Resolvidos: 1 de 2\nAinda na lista:\n  POLIR"));
        // Sem o Clippy, não se sabe: nem resolvido, nem pendente.
        assert_eq!(texto(&p, &[], &[], &["POLIR não verificado: x.".into()], 40), "Resolvidos: 0 de 0\nPOLIR não verificado: x.\nDecisões do projeto: 40 → 40\n");
    }

    #[test]
    fn copiar_de_novo_guarda_o_que_ainda_esta_na_lista() {
        let [a, b, c] = ["a", "b", "c"].map(|nome| item(Etapa::Simplificar, nome, "x.go", 1));
        let registro = Acompanhamento::novo(Path::new("."));
        registro.registrar(partida(&[a.clone(), b.clone()], &[a, b.clone(), c.clone()]));
        registro.registrar(partida(std::slice::from_ref(&c), &[b.clone(), c.clone()]));
        assert_eq!(travar(&registro.partida).as_ref().unwrap().copiados, [c, b]);
    }
}
