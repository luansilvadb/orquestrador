//! A Saúde no projeto aberto. Quem copia tarefas da lista registra a cópia aqui; daí em diante o resultado de cada lote traz a
//! seção SAÚDE, com o que saiu da lista, o que ficou e o que apareceu, tenha o texto sido colado no Orquestrador ou não. O
//! registro fica só em memória e some quando o projeto fecha ou muda; fechar o orquestrador não o apaga.
use super::{Core, SEM_PROJETO};
use crate::ide::saude::{Acompanhamento, Partida};
use std::path::Path;
use std::sync::Arc;

impl Core {
    /// Guarda o que se copiou da lista. Só mexe na memória, sem esperar medida: chame logo após copiar, no `Core` do projeto.
    pub fn registrar_saude(&self, partida: Partida) -> Result<(), String> {
        let mut inner = self.lock()?;
        let projeto = inner.project.clone().ok_or(SEM_PROJETO)?;
        inner.saude.get_or_insert_with(|| Arc::new(Acompanhamento::novo(Path::new(&projeto)))).registrar(partida);
        Ok(())
    }

    /// A seção SAÚDE que o resultado de um lote traria agora: vazia sem cópia registrada. Lê o disco e, se algo copiado veio de
    /// uma ferramenta, a roda, fora do lock do `Core`.
    pub fn secao_saude(&self) -> String {
        let Some(registro) = self.lock().ok().and_then(|inner| inner.saude.clone()) else { return String::new() };
        registro.comparar().map_or_else(String::new, |corpo| format!("--- SAÚDE ---\n{corpo}"))
    }
}
