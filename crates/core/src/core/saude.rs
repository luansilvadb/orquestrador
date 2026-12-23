//! A rota Saúde no projeto aberto. Ao "Copiar", o app chama `Core::preparar_saude`, que mede o projeto e devolve o texto
//! com a partida pendente, e a registra ao pôr o texto na área de transferência; daí em diante o resultado de cada lote
//! traz a seção SAÚDE, com o antes e o depois, tenha o texto sido colado no Orquestrador ou não. O registro fica só em memória e some quando o projeto fecha
//! ou muda; fechar o orquestrador não o apaga.
use super::{Core, SEM_PROJETO};
use crate::ide::saude::{Acompanhamento, Config, Modulo};
use std::path::Path;
use std::sync::Arc;

/// O que uma cópia calculada ainda vai registrar. Quem copiou o texto chama [`registrar`](Self::registrar); largada sem
/// isso (o projeto fechou), nada muda.
#[must_use]
pub struct PartidaPendente(Box<dyn FnOnce() + Send>);

impl PartidaPendente {
    /// Guarda a partida das pastas copiadas; copiada de novo, a pasta fica com a nova, e a referência para as "pastas que
    /// passaram a aparecer" passa a ser o projeto como estava no cálculo. Só mexe na memória, sem esperar medida: chame da thread da
    /// interface, logo após copiar, que elas ficam na ordem em que foram copiadas. Com o projeto já fechado, não tem
    /// efeito.
    pub fn registrar(self) {
        (self.0)()
    }
}

impl Core {
    /// O texto das pastas a copiar e o registro delas, pendente. No app, vai no lugar de
    /// `texto_para_chat`, no `Core` do projeto (`Projects::core`): `violacoes` são as escolhidas, da análise que está na
    /// tela, e `config` é a dela.
    ///
    /// **Chame de uma thread de fundo**: analisa o projeto, o que na primeira vez pode levar segundos. No erro, não há
    /// texto (`texto_para_chat` ainda serve).
    pub fn preparar_saude<'a>(
        &self, config: &Config, violacoes: impl IntoIterator<Item = &'a Modulo>,
    ) -> Result<(String, PartidaPendente), String> {
        let registro = {
            let mut inner = self.lock()?;
            let projeto = inner.project.clone().ok_or(SEM_PROJETO)?;
            inner.saude.get_or_insert_with(|| Arc::new(Acompanhamento::novo(Path::new(&projeto)))).clone()
        };
        let (texto, registrar) = registro.preparar(config, violacoes)?;
        Ok((texto, PartidaPendente(Box::new(move || registrar(&registro)))))
    }

    /// A seção SAÚDE que o resultado de um lote traria agora: vazia sem pasta registrada. Lê o disco, fora do lock do
    /// `Core`.
    pub fn secao_saude(&self) -> String {
        let Some(registro) = self.lock().ok().and_then(|inner| inner.saude.clone()) else { return String::new() };
        registro.comparar().map_or_else(String::new, |corpo| format!("--- SAÚDE ---\n{corpo}"))
    }
}
