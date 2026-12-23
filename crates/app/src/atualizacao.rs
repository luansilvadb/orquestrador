//! Atualização pelo Velopack: a versão nova da release do GitHub é baixada em segundo plano, sem tela, e o próprio
//! Velopack a aplica na abertura seguinte (`main.rs`). Os ganchos dele gravam e removem os menus do Explorer.
use std::path::Path;
use velopack::{sources::GithubSource, UpdateCheck, UpdateManager, VelopackApp};
use windows_registry::CURRENT_USER;

const REPOSITORIO: &str = "https://github.com/luansilvadb/orquestrador";

/// Onde os menus ficam, em HKCU.
const CLASSES: &str = r"Software\Classes";
/// Os menus do clique direito (arquivo, pasta e fundo da pasta): chave, texto e o argumento que o Explorer preenche.
/// Nunca registrar por extensão: o Windows 11 trocaria o duplo clique pelo seletor de aplicativo.
const MENUS: [(&str, &str, &str); 3] = [
    (r"*\shell\Orquestrador", "Abrir com Orquestrador", "%1"),
    (r"Directory\shell\Orquestrador", "Abrir pasta no Orquestrador", "%1"),
    (r"Directory\Background\shell\Orquestrador", "Abrir pasta no Orquestrador", "%V"),
];

pub fn buscar_em_segundo_plano() {
    std::thread::spawn(|| {
        if let Err(e) = buscar() {
            eprintln!("atualização: {e}");
        }
    });
}

/// Fora de uma instalação o `UpdateManager::new` já falha, então o `cargo run` não atualiza nada.
fn buscar() -> Result<(), velopack::Error> {
    let gerente = UpdateManager::new(GithubSource::new(REPOSITORIO, None, false), None, None)?;
    if let UpdateCheck::UpdateAvailable(nova) = gerente.check_for_updates()? {
        gerente.download_updates(&nova, None)?;
    }
    Ok(())
}

/// O `VelopackApp` dos processos de gancho (`--veloapp-*`).
pub fn ganchos() -> VelopackApp<'static> {
    VelopackApp::build()
        .on_after_install_fast_callback(|_| registrar())
        .on_after_update_fast_callback(|_| registrar())
        .on_before_uninstall_fast_callback(|_| remover_menus(CLASSES))
}

/// Os menus apontam para este exe, em `current\`, que não muda entre versões.
fn registrar() {
    let Ok(exe) = std::env::current_exe() else { return };
    if let Err(e) = gravar_menus(CLASSES, &exe) {
        eprintln!("menus do Explorer: {e}");
    }
}

fn gravar_menus(raiz: &str, exe: &Path) -> windows_registry::Result<()> {
    let exe = exe.display();
    for (chave, texto, argumento) in MENUS {
        let menu = CURRENT_USER.create(format!(r"{raiz}\{chave}"))?;
        menu.set_string("", texto)?;
        menu.set_string("Icon", format!("{exe},0"))?;
        menu.create("command")?.set_string("", format!("\"{exe}\" \"{argumento}\""))?;
    }
    Ok(())
}

fn remover_menus(raiz: &str) {
    for (chave, ..) in MENUS {
        let _ = CURRENT_USER.remove_tree(format!(r"{raiz}\{chave}"));
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Numa raiz própria, que o teste apaga: os menus reais do usuário não são tocados.
    #[test]
    fn grava_e_remove_os_menus() {
        let raiz = format!(r"Software\orquestrador-teste-{}", std::process::id());
        gravar_menus(&raiz, Path::new(r"C:\com espaço\orquestrador.exe")).unwrap();
        let ler = |chave: &str, nome: &str| CURRENT_USER.open(format!(r"{raiz}\{chave}")).unwrap().get_string(nome).unwrap();
        assert_eq!(ler(r"*\shell\Orquestrador", ""), "Abrir com Orquestrador");
        assert_eq!(ler(r"Directory\shell\Orquestrador", "Icon"), r"C:\com espaço\orquestrador.exe,0");
        assert_eq!(ler(r"Directory\Background\shell\Orquestrador\command", ""), r#""C:\com espaço\orquestrador.exe" "%V""#);
        remover_menus(&raiz);
        assert!(MENUS.iter().all(|(chave, ..)| CURRENT_USER.open(format!(r"{raiz}\{chave}")).is_err()));
        CURRENT_USER.remove_tree(&raiz).unwrap();
    }
}
