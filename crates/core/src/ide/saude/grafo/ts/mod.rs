//! Quem usa quem em TypeScript e JavaScript. O compilador é o TypeScript nativo, baixado numa versão fixa: ele lê o projeto como
//! ele está, com ou sem `tsconfig.json`, e diz de quem é cada nome.
//!
//! O que ele pode não ter visto é o nome de um valor sem tipo, o que está escrito dentro de um texto, os arquivos que ele não lê
//! (`.vue`, `.html`, `.json`) e o que alguém de fora traz pelo nome do arquivo. Um objeto serve para tudo o que pede a forma
//! dele: o método público fica se algum tipo, daqui ou de uma biblioteca, pede um com o mesmo nome, e se o objeto vai parar na
//! mão de quem está de fora. E o campo público que guarda um dado não se julga: `JSON.stringify` o lê sem dizer o nome.
mod ligar;
mod pontos;
mod tipos;

use super::lsp::{Aberto, Servidor};
use super::metade_dos_nucleos;
use crate::ide::files;
use crate::ide::saude::baixado::Pacote;
use crate::ide::saude::{fallow, Item};
use crate::proc;
use ligar::Ligacoes;
use serde_json::json;
use tipos::Bibliotecas;
use std::path::Path;
use std::time::Duration;

const TYPESCRIPT: Pacote = Pacote {
    nome: "typescript",
    versao: "7.1.2",
    endereco: "https://registry.npmjs.org/@typescript/typescript-win32-x64/-/typescript-win32-x64-7.1.2.tgz",
    sha512: "48d55d19a20eab526edc3c206c5a7a6603b798b8d1d8695abfc55991355c7e5df2ad55675395d72872c7cd236eb90ce1fde07bd80ffe7a4a9e277bebf287ef81",
    programa: "lib/tsc.exe",
};

const PRAZO: Duration = Duration::from_secs(5 * 60);

/// O que o programa nunca alcança no projeto em `dir`. `raizes` são as pastas com `package.json`.
pub(in crate::ide::saude) fn rodar(dir: &Path, raizes: &[&str], arquivos: &[String]) -> Result<Vec<Item>, String> {
    let imports = fallow::imports(dir, raizes)?;
    let fontes = pontos::ler(dir, arquivos)?;
    let mut ligacoes = Ligacoes::novas(dir, &fontes, arquivos)?;

    let programa = TYPESCRIPT.programa()?;
    let tsc = || {
        let mut comando = proc::quiet(&programa.to_string_lossy());
        comando.env("GOMAXPROCS", metade_dos_nucleos());
        comando
    };
    let mut comando = tsc();
    comando.args(["--lsp", "--stdio"]);
    // Sem isto, ele pede ao npm os tipos das bibliotecas que não os têm, e o projeto não é para sair daqui.
    let opcoes = json!({ "userPreferences": { "disableAutomaticTypeAcquisition": true, "automaticTypeAcquisitionEnabled": false } });
    let servidor = Servidor { comando, nome: "TypeScript", opcoes, prazo: PRAZO };
    let abertos: Vec<Aberto> = fontes.iter().map(|f| Aberto { caminho: &f.caminho, idioma: f.idioma(), texto: &f.texto }).collect();
    servidor.abrir(&files::base_projeto(dir)?, &abertos, |conversa| {
        ligacoes.modulos(conversa)?;
        ligacoes.comecar_por(&imports);
        ligacoes.programa(conversa)?;
        if fontes.iter().flat_map(|f| &f.pontos).any(|p| p.membro.is_some_and(|m| !m.privado)) {
            let nossos = fontes.iter().map(|f| f.caminho.as_str());
            match Bibliotecas::ler(tsc, dir, nossos, ligacoes.de_bibliotecas()) {
                Ok(bibliotecas) => ligacoes.ligar_membros(conversa, &bibliotecas)?,
                Err(motivo) => return Ok(Err(motivo)),
            }
        }
        ligacoes.testes(conversa).map(Ok)
    })??;
    Ok(ligacoes.julgar())
}
