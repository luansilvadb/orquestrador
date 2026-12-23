//! Atualização pelo Velopack, na abertura: o portão (`terminal/portao.rs`) roda a [`rodada`], que consulta a última
//! release, baixa a versão nova e a instala, e o Velopack reabre o app. Os ganchos dele gravam e removem os menus do
//! Explorer.
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use velopack::locator::VelopackLocatorConfig;
use velopack::{sources::HttpSource, Error, HttpOptions, NetworkError, UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};
use windows_registry::CURRENT_USER;

/// Os arquivos da última release, pelo link direto: a API do GitHub, que o `GithubSource` usa, aceita só 60 consultas por
/// hora por IP, e passar do limite bloquearia a abertura.
const RELEASE: &str = "https://github.com/luansilvadb/orquestrador/releases/latest/download";
/// O instalador da última release, para quando a instalação da atualização falha.
pub const INSTALADOR: &str = "https://github.com/luansilvadb/orquestrador/releases/latest/download/OrquestradorApp-win-Setup.exe";

/// Prazos da consulta e do download inteiro. Sem eles, o Velopack espera para sempre.
const PRAZO_CONSULTA: Duration = Duration::from_secs(30);
const PRAZO_DOWNLOAD: Duration = Duration::from_secs(15 * 60);
/// Quanto o "Instalando…" fica à vista antes de a janela fechar.
const PAUSA_INSTALANDO: Duration = Duration::from_secs(1);

/// Só a instância única se atualiza: instalar encerra tudo o que roda na pasta do app, e derrubaria a outra.
static UNICA: AtomicBool = AtomicBool::new(false);
/// O Velopack acabou de reabrir o app, tenha a instalação dado certo ou não. Lido uma vez, na primeira rodada.
static REABERTO: AtomicBool = AtomicBool::new(false);

/// O andamento que a tela mostra antes da etapa dos CLIs.
#[derive(Clone, Debug, PartialEq)]
pub enum Fase {
    Verificando,
    Baixando { versao: String, porcento: i16 },
    Instalando { versao: String },
}

/// Por que a rodada parou, com o motivo para a tela.
#[derive(Clone, Debug, PartialEq)]
pub enum Falha {
    /// Na consulta ou no download.
    Busca(String),
    /// Na instalação, que pode falhar sempre: a tela oferece também o instalador.
    Instalacao(String),
}

/// A partida do Velopack no app com janela; `unica` diz se esta é a única instância.
pub fn iniciar(unica: bool) {
    UNICA.store(unica, Ordering::Relaxed);
    // Quem aplica é a rodada, com a tela aberta.
    VelopackApp::build().set_auto_apply_on_startup(false).on_restarted(|_| REABERTO.store(true, Ordering::Relaxed)).run();
}

/// `Ok(())` em dia; com versão nova, instala e encerra o processo (o Velopack reabre o app).
pub fn rodada(avisar: impl Fn(Fase)) -> Result<(), Falha> {
    if !UNICA.load(Ordering::Relaxed) {
        return Ok(());
    }
    let consulta = match gerente(RELEASE, PRAZO_CONSULTA, None) {
        // Fora de uma instalação (`cargo run --release`) não há o que atualizar.
        Err(Error::NotInstalled(_)) => return Ok(()),
        g => g.map_err(|e| Falha::Busca(format!("Não foi possível verificar atualizações: {}.", explicar(&e))))?,
    };
    // Reaberto com o pacote ainda por aplicar: a instalação falhou. Tentar de novo sozinho reabriria o app sem parar.
    if REABERTO.swap(false, Ordering::Relaxed) {
        if let Some(pendente) = consulta.get_update_pending_restart() {
            return Err(Falha::Instalacao(nao_instalou(&pendente.Version, &consulta.get_app_id())));
        }
    }
    avisar(Fase::Verificando);
    let Some(nova) = procurar(&consulta)? else { return Ok(()) };
    let versao = nova.TargetFullRelease.Version.clone();
    gerente(RELEASE, PRAZO_DOWNLOAD, None)
        .and_then(|g| baixar(&g, &nova, |porcento| avisar(Fase::Baixando { versao: versao.clone(), porcento })))
        .map_err(|e| Falha::Busca(format!("Não foi possível baixar a atualização {versao}: {}.", explicar(&e))))?;
    avisar(Fase::Instalando { versao: versao.clone() });
    // O `Update.exe` espera este processo sair, instala e reabre o app com os mesmos caminhos.
    consulta
        .wait_exit_then_apply_updates(&*nova, false, true, caminhos())
        .map_err(|e| Falha::Instalacao(format!("Não foi possível instalar a atualização {versao}: {}.", explicar(&e))))?;
    std::thread::sleep(PAUSA_INSTALANDO);
    std::process::exit(0);
}

/// Os caminhos da linha de comando, já absolutos: o app reaberto parte de outra pasta.
fn caminhos() -> Vec<std::path::PathBuf> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    orquestrador_core::open_paths::extract_paths(&args, &std::env::current_dir().unwrap_or_default())
}

/// `local` só nos testes; no app, o Velopack acha a instalação pelo exe.
fn gerente(endereco: &str, prazo: Duration, local: Option<VelopackLocatorConfig>) -> Result<UpdateManager, Error> {
    let opcoes = HttpOptions { TimeoutMilliseconds: prazo.as_millis() as u64, ..Default::default() };
    UpdateManager::new(HttpSource::new_with_options(endereco, opcoes), None, local)
}

fn procurar(g: &UpdateManager) -> Result<Option<Box<UpdateInfo>>, Falha> {
    match g.check_for_updates() {
        Ok(UpdateCheck::UpdateAvailable(nova)) => Ok(Some(nova)),
        Ok(_) => Ok(None),
        Err(e) => Err(Falha::Busca(format!("Não foi possível verificar atualizações: {}.", explicar(&e)))),
    }
}

/// Baixa o pacote, conferido pelo Velopack; o que já está no disco não é baixado de novo.
fn baixar(g: &UpdateManager, nova: &UpdateInfo, progresso: impl Fn(i16)) -> Result<(), Error> {
    progresso(0);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
        let baixando = s.spawn(move || g.download_updates(nova, Some(tx)));
        rx.iter().for_each(progresso);
        baixando.join().unwrap_or_else(|_| Err(Error::Other("o download parou inesperadamente".into())))
    })
}

fn nao_instalou(versao: &str, app: &str) -> String {
    format!(
        "A versão {versao} foi baixada, mas não pôde ser instalada. Outro programa, como o antivírus, pode estar usando a \
         pasta do app. Os detalhes estão em %LOCALAPPDATA%\\velopack\\velopack_{app}.log."
    )
}

/// O motivo em português.
fn explicar(e: &Error) -> String {
    match e {
        Error::Network(rede) => match &**rede {
            NetworkError::Http(e) => explicar_rede(e),
            outro => format!("falha de rede ({outro})"),
        },
        // A leitura do corpo embrulha o erro da rede num de E/S.
        Error::Io(io) => match io.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()) {
            Some(e) => explicar_rede(e),
            None if io.kind() == std::io::ErrorKind::UnexpectedEof => "a conexão caiu no meio".into(),
            None => format!("falha de leitura ou gravação ({io})"),
        },
        Error::ChecksumInvalid(..) | Error::SizeInvalid(..) => "o arquivo chegou incompleto ou alterado".into(),
        outro => outro.to_string(),
    }
}

fn explicar_rede(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "o GitHub não respondeu a tempo".into(),
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => "sem conexão com o GitHub".into(),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => "sem conexão com o GitHub".into(),
        ureq::Error::StatusCode(c) => format!("o GitHub recusou o pedido (HTTP {c})"),
        outro => format!("falha de rede ({outro})"),
    }
}

/// Onde os menus ficam, em HKCU.
const CLASSES: &str = r"Software\Classes";
/// Os menus do clique direito (arquivo, pasta e fundo da pasta): chave, texto e o argumento que o Explorer preenche.
/// Nunca registrar por extensão: o Windows 11 trocaria o duplo clique pelo seletor de aplicativo.
const MENUS: [(&str, &str, &str); 3] = [
    (r"*\shell\Orquestrador", "Abrir com Orquestrador", "%1"),
    (r"Directory\shell\Orquestrador", "Abrir pasta no Orquestrador", "%1"),
    (r"Directory\Background\shell\Orquestrador", "Abrir pasta no Orquestrador", "%V"),
];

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
    use crate::apoio_testes::Tmp;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Uma instalação falsa da 1.0.0: só o que o Velopack lê para consultar e baixar.
    fn instalacao(raiz: &Path) -> VelopackLocatorConfig {
        let atual = raiz.join("current");
        std::fs::create_dir_all(&atual).unwrap();
        std::fs::create_dir_all(raiz.join("packages")).unwrap();
        std::fs::write(raiz.join("Update.exe"), "").unwrap();
        let manifesto = atual.join("sq.version");
        std::fs::write(
            &manifesto,
            r#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://schemas.microsoft.com/packaging/2010/07/nuspec.xsd">
            <metadata><id>Teste</id><version>1.0.0</version><channel>win</channel><mainExe>orquestrador.exe</mainExe></metadata></package>"#,
        )
        .unwrap();
        VelopackLocatorConfig {
            RootAppDir: raiz.into(),
            UpdateExePath: raiz.join("Update.exe"),
            PackagesDir: raiz.join("packages"),
            ManifestPath: manifesto,
            CurrentBinaryDir: atual,
            IsPortable: false,
        }
    }

    /// Servidor local que responde, em ordem, a cada conexão: o código, o tamanho anunciado e o corpo.
    fn servir(respostas: Vec<(u16, usize, Vec<u8>)>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let endereco = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for (codigo, tamanho, corpo) in respostas {
                let (mut s, _) = l.accept().unwrap();
                let _ = s.read(&mut [0u8; 4096]);
                let _ = write!(s, "HTTP/1.1 {codigo} X\r\nContent-Length: {tamanho}\r\nConnection: close\r\n\r\n");
                let _ = s.write_all(&corpo);
            }
        });
        endereco
    }

    fn inteira(codigo: u16, corpo: impl Into<Vec<u8>>) -> (u16, usize, Vec<u8>) {
        let corpo = corpo.into();
        (codigo, corpo.len(), corpo)
    }

    /// O `releases.win.json` com um pacote só, de conteúdo `abc` (o SHA1 é o dele).
    fn lista(versao: &str) -> Vec<u8> {
        format!(
            r#"{{"Assets":[{{"PackageId":"Teste","Version":"{versao}","Type":"Full","FileName":"Teste-{versao}-full.nupkg",
            "SHA1":"A9993E364706816ABA3E25717850C26C9CD0D89D","Size":3}}]}}"#
        )
        .into_bytes()
    }

    fn montar(tmp: &Tmp, respostas: Vec<(u16, usize, Vec<u8>)>) -> UpdateManager {
        gerente(&servir(respostas), Duration::from_secs(10), Some(instalacao(&tmp.0))).unwrap()
    }

    #[test]
    fn versao_nova_e_baixada_com_o_progresso_e_a_mesma_versao_nao() {
        let tmp = Tmp::new("atualizacao", "nova");
        let g = montar(&tmp, vec![inteira(200, lista("1.0.0")), inteira(200, lista("1.1.0")), inteira(200, "abc")]);
        assert!(procurar(&g).unwrap().is_none(), "em dia");
        let nova = procurar(&g).unwrap().expect("a 1.1.0 é nova");
        let vistos = std::cell::RefCell::new(vec![]);
        baixar(&g, &nova, |p| vistos.borrow_mut().push(p)).unwrap();
        assert_eq!(vistos.into_inner(), [0, 100]);
        assert_eq!(std::fs::read(tmp.0.join("packages/Teste-1.1.0-full.nupkg")).unwrap(), b"abc");
        // O servidor já acabou: baixar de novo só funciona porque o pacote está no disco.
        baixar(&g, &nova, |_| {}).unwrap();
    }

    /// Nada pela metade pode ficar no lugar do pacote, senão seria instalado.
    #[test]
    fn download_cortado_ou_alterado_e_recusado() {
        let tmp = Tmp::new("atualizacao", "cortado");
        let g = montar(&tmp, vec![inteira(200, lista("1.1.0")), (200, 3, b"a".to_vec()), inteira(200, "abd")]);
        let nova = procurar(&g).unwrap().unwrap();
        assert_eq!(explicar(&baixar(&g, &nova, |_| {}).unwrap_err()), "a conexão caiu no meio");
        assert_eq!(explicar(&baixar(&g, &nova, |_| {}).unwrap_err()), "o arquivo chegou incompleto ou alterado");
        assert!(!tmp.0.join("packages/Teste-1.1.0-full.nupkg").exists());
    }

    #[test]
    fn falha_da_consulta_traz_o_motivo() {
        let tmp = Tmp::new("atualizacao", "consulta");
        let g = montar(&tmp, vec![inteira(404, "")]);
        let esperado = "Não foi possível verificar atualizações: o GitHub recusou o pedido (HTTP 404).";
        assert_eq!(procurar(&g).unwrap_err(), Falha::Busca(esperado.into()));
        let motivo = |e| explicar(&Error::Network(Box::new(NetworkError::Http(e))));
        assert_eq!(motivo(ureq::Error::HostNotFound), "sem conexão com o GitHub");
        let recusada = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        assert_eq!(motivo(ureq::Error::Io(recusada)), "sem conexão com o GitHub");
    }

    /// Uma rede que aceita e não responde não pode prender a abertura.
    #[test]
    fn consulta_sem_resposta_para_no_prazo() {
        let tmp = Tmp::new("atualizacao", "prazo");
        let mudo = TcpListener::bind("127.0.0.1:0").unwrap();
        let endereco = format!("http://{}", mudo.local_addr().unwrap());
        let g = gerente(&endereco, Duration::from_millis(300), Some(instalacao(&tmp.0))).unwrap();
        let esperado = "Não foi possível verificar atualizações: o GitHub não respondeu a tempo.";
        assert_eq!(procurar(&g).unwrap_err(), Falha::Busca(esperado.into()));
    }

    #[test]
    fn sem_instancia_unica_a_rodada_nao_faz_nada() {
        assert_eq!(rodada(|f| panic!("{f:?}")), Ok(()));
    }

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
