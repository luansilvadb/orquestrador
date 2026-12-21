//! A rota Saúde no projeto aberto. Ao "Adicionar ao Chat", o app chama `Core::registrar_saude`, que mede o projeto,
//! guarda a partida das pastas enviadas e devolve o texto do chat; daí em diante o resultado de cada lote traz a seção
//! SAÚDE, com o antes e o depois. O registro fica só em memória e some quando o projeto fecha ou muda; fechar o
//! orquestrador não o apaga.
use super::{Core, SEM_PROJETO};
use crate::ide::saude::{Acompanhamento, Config, Modulo};
use std::path::Path;
use std::sync::{Arc, Mutex};

impl Core {
    /// Registra as pastas enviadas ao chat e devolve o texto para o rascunho do Orquestrador. No app, vai no lugar de
    /// `texto_para_chat`, no `Core` do projeto (`Projects::core`): `violacoes` são as escolhidas, da análise que está na
    /// tela, e `config` é a dela.
    ///
    /// **Chame de uma thread de fundo**: analisa o projeto, o que na primeira vez pode levar segundos. Reenviar uma pasta
    /// atualiza a partida dela; a referência para "violações novas" passa a ser o projeto como está agora. No erro, nada
    /// é registrado e não há texto (`texto_para_chat` ainda serve).
    pub fn registrar_saude<'a>(&self, config: &Config, violacoes: impl IntoIterator<Item = &'a Modulo>) -> Result<String, String> {
        let registro = {
            let mut inner = self.lock()?;
            let projeto = inner.project.clone().ok_or(SEM_PROJETO)?;
            inner.saude.get_or_insert_with(|| Arc::new(Mutex::new(Acompanhamento::novo(Path::new(&projeto))))).clone()
        };
        let mut registro = registro.lock().unwrap_or_else(|e| e.into_inner());
        registro.registrar(config, violacoes)
    }

    /// A seção SAÚDE do resultado de um lote: vazia sem pasta registrada. Lê o disco, fora do lock do `Core`.
    pub(super) fn secao_saude(&self) -> String {
        let Some(registro) = self.lock().ok().and_then(|inner| inner.saude.clone()) else { return String::new() };
        let corpo = registro.lock().unwrap_or_else(|e| e.into_inner()).comparar();
        corpo.map_or_else(String::new, |corpo| format!("--- SAÚDE ---\n{corpo}"))
    }
}
