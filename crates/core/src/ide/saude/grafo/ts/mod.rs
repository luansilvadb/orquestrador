//! Quem usa quem em TypeScript e JavaScript. O compilador é o TypeScript nativo, baixado numa versão fixa: ele lê o projeto como
//! ele está, com ou sem `tsconfig.json`, e diz de quem é cada nome.
//!
//! O que ele pode não ter visto é o nome de um valor sem tipo, o que está escrito dentro de um texto, os arquivos que ele não lê
//! (`.vue`, `.html`, `.json`) e o que alguém de fora traz pelo nome do arquivo. As classes se julgam inteiras: um objeto serve
//! para tudo o que pede a forma dele, e o compilador não diz quem chama cada método.
mod ligar;
mod pontos;

use super::lsp::{Aberto, Servidor};
use crate::ide::files;
use crate::ide::saude::baixado::Pacote;
use crate::ide::saude::{fallow, Item};
use crate::proc;
use ligar::Ligacoes;
use serde_json::json;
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

    let mut comando = proc::quiet(&TYPESCRIPT.programa()?.to_string_lossy());
    // Metade dos núcleos: o usuário segue trabalhando.
    let nucleos = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    comando.args(["--lsp", "--stdio"]).env("GOMAXPROCS", nucleos.to_string());
    // Sem isto, ele pede ao npm os tipos das bibliotecas que não os têm, e o projeto não é para sair daqui.
    let opcoes = json!({ "userPreferences": { "disableAutomaticTypeAcquisition": true, "automaticTypeAcquisitionEnabled": false } });
    let servidor = Servidor { comando, nome: "TypeScript", opcoes, prazo: PRAZO };
    let abertos: Vec<Aberto> = fontes.iter().map(|f| Aberto { caminho: &f.caminho, idioma: f.idioma(), texto: &f.texto }).collect();
    servidor.abrir(&files::base_projeto(dir)?, &abertos, |conversa| {
        ligacoes.modulos(conversa)?;
        ligacoes.comecar_por(&imports);
        ligacoes.programa(conversa)?;
        ligacoes.testes(conversa)
    })?;
    Ok(ligacoes.julgar())
}
