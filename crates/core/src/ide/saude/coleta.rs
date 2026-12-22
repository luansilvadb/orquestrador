//! O que os julgamentos, juntos, dizem do projeto: as dependências, as pastas em que algo não se sabe, a conascência e o que
//! o diagnóstico conta. Só soma o que já se julgou: não lê nada nem mede.
use super::caminho::{ate_a_raiz, pasta_de};
use super::conascencia::Registro;
use super::julgamento::Julgado;
use super::leitor::Leitor;
use super::medidas::{Aresta, Pagina};
use super::rodada::ComLeitor;
use super::{da_mais_numerosa, pacote_de, Citacao, Diagnostico, NaoResolvido, Pulado};
use crate::ide::search::{reason_text, SkipReason};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};

pub(super) struct Coleta<'a> {
    pub arestas: Vec<&'a Aresta>,
    /// As pastas com algo cujo alvo não se sabe: a coesão delas não se avalia.
    pub em_duvida: HashSet<&'a str>,
    pub registro: Registro,
    /// As páginas e o que cada uma cita.
    pub citados: Vec<Pagina<'a>>,
    pub diagnostico: Diagnostico,
    leitores: &'a [Box<dyn Leitor>],
    codigo: &'a [ComLeitor<'a>],
    /// Por leitor, as pastas que têm um manifesto dele que descreve um pacote.
    com_pacote: &'a [HashSet<&'a str>],
    /// Por leitor e pasta, os pacotes com código nela ou abaixo: só se monta se uma aresta perguntar.
    pacotes_com_codigo: OnceCell<HashSet<(usize, &'a str, &'a str)>>,
}

impl<'a> Coleta<'a> {
    pub(super) fn nova(
        leitores: &'a [Box<dyn Leitor>],
        codigo: &'a [ComLeitor<'a>],
        com_pacote: &'a [HashSet<&'a str>],
        diagnostico: Diagnostico,
    ) -> Coleta<'a> {
        Coleta {
            arestas: Vec::new(),
            em_duvida: HashSet::new(),
            registro: Registro::default(),
            citados: Vec::new(),
            diagnostico,
            leitores,
            codigo,
            com_pacote,
            pacotes_com_codigo: OnceCell::new(),
        }
    }

    /// Não se sabe tudo de que `rel` depende: a pasta dele e as de cima ficam em dúvida.
    fn duvidar(&mut self, rel: &'a str) {
        self.em_duvida.extend(ate_a_raiz(pasta_de(rel)));
    }

    /// Os arquivos de código, com o julgamento de cada um na mesma ordem.
    pub(super) fn arquivos(&mut self, julgados: &'a [Julgado]) {
        for (&(rel, _, leitor), julgado) in self.codigo.iter().zip(julgados) {
            match julgado.pulado {
                Some(motivo) => self.nao_lido(rel, leitor, motivo),
                None => self.arquivo(rel, leitor, julgado),
            }
        }
    }

    fn nao_lido(&mut self, rel: &'a str, leitor: usize, motivo: SkipReason) {
        let motivo_escrito = porque_nao_se_leu(motivo, self.leitores[leitor].teto_do_codigo(rel));
        self.diagnostico.pulados.push(Pulado { arquivo: rel.to_string(), motivo: motivo_escrito });
        // Os imports dele são desconhecidos (um binário não tem nenhum).
        if motivo != SkipReason::Binary {
            self.duvidar(rel);
        }
    }

    fn arquivo(&mut self, rel: &'a str, leitor: usize, julgado: &'a Julgado) {
        if julgado.com_erro {
            self.diagnostico.com_erro_de_sintaxe.push(rel.to_string());
        }
        if !julgado.nao_resolvidos.is_empty() {
            self.diagnostico.nao_resolvidos.extend_from_slice(&julgado.nao_resolvidos);
            self.duvidar(rel);
        }
        // Só a pasta citada: para as de cima e as do caminho até o arquivo, a ligação é interna a um filho delas.
        for (pasta, citacao) in &julgado.citadas_de_dentro {
            self.em_duvida.insert(pasta);
            self.diagnostico.citadas_de_dentro.entry(pasta.clone()).or_insert_with(|| citacao.clone());
        }
        self.arestas.extend(&julgado.arestas);
        let em_volta = julgado.arestas.iter().flat_map(Aresta::em_volta);
        let podem_ter: Vec<&str> = em_volta.filter(|&(pasta, raiz)| self.pode_ter_o_alvo(leitor, pasta, raiz)).map(|(pasta, _)| pasta).collect();
        self.em_duvida.extend(podem_ter);
        self.diagnostico.ate_o_pacote += julgado.ate_o_pacote;
        self.diagnostico.chamadas_incertas += julgado.chamadas_incertas;
        self.diagnostico.curingas_sem_nomes += julgado.curingas;
        for achado in &julgado.achados {
            self.registro.anotar(achado.clone());
        }
    }

    /// Se o alvo que só se sabe ser do pacote de `raiz` pode estar sob `pasta`: há código dele ali. Uma raiz que não é
    /// fronteira de pacote (a pasta sem `name` de um `link:`) não tem código "dela" por essa conta, e a dúvida vale em todas
    /// as pastas.
    fn pode_ter_o_alvo(&self, leitor: usize, pasta: &str, raiz: &str) -> bool {
        let com_codigo = || {
            let de_cada = self.codigo.iter().flat_map(|&(rel, _, leitor)| {
                let pacote = pacote_de(pasta_de(rel), &self.com_pacote[leitor]);
                ate_a_raiz(pasta_de(rel)).map(move |pasta| (leitor, pasta, pacote))
            });
            de_cada.collect()
        };
        !self.com_pacote[leitor].contains(raiz) || self.pacotes_com_codigo.get_or_init(com_codigo).contains(&(leitor, pasta, raiz))
    }

    /// Os arquivos que podem citar código e não são lidos, cada um com a extensão.
    pub(super) fn sem_ler(&mut self, citam: Vec<(&'a str, String)>) {
        let mut contagem = BTreeMap::new();
        for (rel, extensao) in citam {
            self.duvidar(rel);
            *contagem.entry(extensao).or_default() += 1;
        }
        self.diagnostico.citam_sem_ler = da_mais_numerosa(contagem);
    }

    /// As páginas, com o julgamento de cada uma na mesma ordem. Uma página só une o que cita (`medidas`); o que dela não se
    /// sabe deixa em dúvida a pasta dela e as de cima.
    pub(super) fn paginas(&mut self, paginas: &[ComLeitor<'a>], julgadas: &'a [Julgado]) {
        for (&(rel, _, _), julgada) in paginas.iter().zip(julgadas) {
            match julgada.pulado {
                Some(motivo) => self.diagnostico.paginas_em_duvida.push(pagina_nao_lida(rel, motivo)),
                None => self.diagnostico.paginas_lidas += 1,
            }
            if julgada.pulado.is_some() || !julgada.nao_resolvidos.is_empty() {
                self.duvidar(rel);
            }
            self.diagnostico.paginas_em_duvida.extend_from_slice(&julgada.nao_resolvidos);
            let achados = julgada.arestas.iter().flat_map(Aresta::caminhos).map(String::as_str).collect();
            self.citados.push(Pagina { caminho: rel, citados: achados, ausentes: &julgada.recursos_ausentes });
        }
    }
}

/// A página que não se leu: o motivo vai com a linha 0.
fn pagina_nao_lida(rel: &str, motivo: SkipReason) -> NaoResolvido {
    let citacao = Citacao { arquivo: rel.to_string(), linha: 0, coluna: 0, trecho: String::new() };
    NaoResolvido { citacao, motivo: format!("o HTML não se leu: {}", reason_text(motivo)).into() }
}

/// Por que um arquivo de código não se leu: o `teto` dele não é o da pesquisa, de quem é o texto dos outros motivos.
fn porque_nao_se_leu(motivo: SkipReason, teto: u64) -> Cow<'static, str> {
    match motivo {
        SkipReason::TooLarge => format!("O arquivo passa de {} MiB.", teto >> 20).into(),
        outro => reason_text(outro).into(),
    }
}

#[cfg(test)]
mod testes;
