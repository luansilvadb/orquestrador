//! A chave que assina as atualizações e a senha dela: onde a chave está, a senha que se pede antes de publicar e
//! `cargo xtask release senha-da-chave`, que põe ou troca a senha.
//!
//! O conteúdo da chave e a senha só chegam aos outros processos por variável de ambiente, e só aos que as usam: nunca vão
//! para linha de comando, mensagem ou arquivo.
use crate::publicar::{compilar, falha, ferramenta, texto, Comando, Mundo, Pc};
use crate::release::R;
use base64::{engine::general_purpose::STANDARD, Engine};

pub const CHAVE: &str = "ORQ_CHAVE_ASSINATURA";
pub const SENHA: &str = "ORQ_CHAVE_SENHA";
pub const SENHA_NOVA: &str = "ORQ_CHAVE_SENHA_NOVA";
/// Com que o assinador sai quando a senha não abre a chave.
const SENHA_ERRADA: i32 = 3;
const TENTATIVAS: usize = 3;

/// Sem `Debug`, para não ir parar numa mensagem.
pub struct Chave {
    /// O caminho ou, se a variável já a traz, o conteúdo.
    chave: String,
    /// Vazia na chave sem senha.
    senha: String,
}

impl Chave {
    /// As variáveis que a entregam a um processo.
    pub fn ambiente(&self) -> [(&'static str, String); 2] {
        [(CHAVE, self.chave.clone()), (SENHA, self.senha.clone())]
    }
}

/// O caminho da chave ou, se a variável já a traz, o conteúdo. O conteúdo não entra em mensagem nenhuma.
pub fn achar(pc: &Pc) -> R<String> {
    if let Some(v) = pc.chave.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let e_conteudo = || STANDARD.decode(v).is_ok_and(|b| b.starts_with(b"untrusted comment:"));
        if pc.raiz.join(v).is_file() || e_conteudo() {
            return Ok(v.to_string());
        }
        return Err(format!(
            "{CHAVE} não é um arquivo nem o conteúdo de uma chave privada. Corrija ou apague a variável (releases/README.md, \"Chave de assinatura\")."
        ));
    }
    let padrao = pc.perfil.as_ref().map(|p| p.join(".tauri").join("orquestrador-updater.key"));
    padrao.filter(|c| c.is_file()).map(|c| texto(&c)).ok_or_else(|| {
        format!("Sem a chave de assinatura: defina {CHAVE} ou restaure %USERPROFILE%\\.tauri\\orquestrador-updater.key do backup (releases/README.md, \"Chave de assinatura\").")
    })
}

/// Se a senha abre a chave. É erro o que não depende da senha, como um arquivo estragado.
fn abre(m: &mut dyn Mundo, pc: &Pc, chave: &Chave) -> R<bool> {
    let mut c = Comando::novo(ferramenta(pc, "assinador"), &["abre"]);
    c.env.extend(chave.ambiente());
    let s = m.executar(&c)?;
    match s.codigo {
        Some(0) => Ok(true),
        Some(SENHA_ERRADA) => Ok(false),
        _ => Err(format!("{}\nA chave não se lê: restaure-a do backup (releases/README.md, \"Chave de assinatura\").", falha(&c, &s))),
    }
}

/// A chave aberta, já conferida: a senha vem da variável ou, sem ela, do teclado. A chave sem senha não pergunta nada.
fn abrir(m: &mut dyn Mundo, pc: &Pc, chave: String) -> R<Chave> {
    compilar(m, "assinador")?;
    let mut chave = Chave { chave, senha: String::new() };
    if abre(m, pc, &chave)? {
        return Ok(chave);
    }
    if let Some(senha) = pc.senha.clone().filter(|s| !s.is_empty()) {
        chave.senha = senha;
        return if abre(m, pc, &chave)? {
            Ok(chave)
        } else {
            Err(format!("A senha de {SENHA} não abre a chave de assinatura. Corrija ou apague a variável: sem ela, o comando pergunta."))
        };
    }
    for _ in 0..TENTATIVAS {
        chave.senha = m.perguntar("Senha da chave de assinatura: ").map_err(|e| format!("{e} Ou defina {SENHA}."))?;
        if abre(m, pc, &chave)? {
            return Ok(chave);
        }
        m.dizer("Essa senha não abre a chave.");
    }
    Err(format!("A chave de assinatura não abriu em {TENTATIVAS} tentativas."))
}

/// Para publicar: a chave sem senha serve, mas o aviso diz como protegê-la.
pub fn abrir_para_publicar(m: &mut dyn Mundo, pc: &Pc, chave: String) -> R<Chave> {
    let chave = abrir(m, pc, chave)?;
    if chave.senha.is_empty() {
        m.dizer("AVISO: a chave de assinatura está sem senha. Ponha uma com `cargo xtask release senha-da-chave`.");
    }
    Ok(chave)
}

/// `cargo xtask release senha-da-chave`: põe ou troca a senha da chave guardada em arquivo. As senhas novas só vêm do
/// teclado.
pub fn trocar_senha(m: &mut dyn Mundo, pc: &Pc) -> R<String> {
    let caminho = achar(pc)?;
    if !pc.raiz.join(&caminho).is_file() {
        return Err(format!("{CHAVE} traz o conteúdo da chave, e não um arquivo: não há onde guardá-la com a senha nova."));
    }
    let chave = abrir(m, pc, caminho.clone())?;
    let nova = m.perguntar("Senha nova: ")?;
    if nova.is_empty() {
        return Err("A senha nova está vazia. A chave ficou como estava.".into());
    }
    if m.perguntar("Senha nova, de novo: ")? != nova {
        return Err("As duas não são iguais. A chave ficou como estava.".into());
    }
    let mut c = Comando::novo(ferramenta(pc, "assinador"), &["senha", &caminho]);
    c.env = vec![(SENHA, chave.senha), (SENHA_NOVA, nova)];
    let s = m.executar(&c)?;
    if s.codigo != Some(0) {
        return Err(falha(&c, &s));
    }
    Ok(format!(
        "A chave de {caminho} agora só abre com a senha nova. A chave pública é a mesma: os apps instalados continuam a aceitar o que ela assina.\n\
         Refaça o backup: as cópias antigas continuam a abrir como antes. E guarde a senha: sem ela, a chave não assina mais nada."
    ))
}

#[cfg(test)]
#[path = "chave_testes.rs"]
mod testes;
