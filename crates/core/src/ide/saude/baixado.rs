//! Os programas que a Saúde baixa na primeira vez que precisa deles, do npm ou de onde o projeto deles os publica: numa versão
//! fixa, conferida pelo SHA-512, para a pasta de dados do app.
use super::ferramenta::executar;
use crate::{platform, proc};
use sha2::{Digest, Sha512};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const PRAZO: Duration = Duration::from_secs(5 * 60);

pub(super) struct Pacote {
    pub nome: &'static str,
    pub versao: &'static str,
    pub endereco: &'static str,
    /// Outro conteúdo não é instalado.
    pub sha512: &'static str,
    /// O executável, dentro do pacote.
    pub programa: &'static str,
}

/// Onde a Saúde guarda os programas de que precisa.
fn pasta() -> Result<PathBuf, String> {
    Ok(platform::pasta_local_do_usuario().ok_or("a variável LOCALAPPDATA não está definida")?.join("orquestrador").join("ferramentas"))
}

impl Pacote {
    /// O programa. Na primeira vez, baixa-o.
    pub(super) fn programa(&self) -> Result<PathBuf, String> {
        // Um download por vez: dois projetos abertos pedem o mesmo programa.
        static BAIXANDO: Mutex<()> = Mutex::new(());
        let _baixando = BAIXANDO.lock().unwrap_or_else(PoisonError::into_inner);
        let ferramentas = pasta()?;
        let deste = format!("{}-", self.nome);
        let pasta = ferramentas.join(format!("{deste}{}", self.versao));
        let programa = pasta.join(self.programa);
        if programa.is_file() {
            return Ok(programa);
        }
        let espera = ferramentas.join(format!("{deste}{}.tmp", std::process::id()));
        let _ = std::fs::remove_dir_all(&espera);
        let instalado = self.baixar(&espera, &pasta);
        let _ = std::fs::remove_dir_all(&espera);
        // Outro processo do app pode ter chegado antes.
        if !programa.is_file() {
            instalado.map_err(|e| format!("não deu para baixar o {} ({e})", self.nome))?;
        }
        let versoes = std::fs::read_dir(&ferramentas).into_iter().flatten().flatten().map(|e| e.path());
        let velha = |p: &PathBuf| *p != pasta && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&deste) && !n.ends_with(".tmp"));
        for velha in versoes.filter(velha) {
            let _ = std::fs::remove_dir_all(velha);
        }
        Ok(programa)
    }

    /// Baixa o pacote em `espera`, confere-o e põe a pasta dele em `pasta`, com o `curl` e o `tar` do Windows.
    fn baixar(&self, espera: &Path, pasta: &Path) -> Result<(), String> {
        let do_windows = |nome: &str| proc::quiet(&format!(r"{}\System32\{nome}", std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())));
        std::fs::create_dir_all(espera).map_err(|e| e.to_string())?;
        let pacote = espera.join("pacote.tgz");
        let mut curl = do_windows("curl.exe");
        curl.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--output"]).arg(&pacote).arg(self.endereco);
        let concluir = |cmd, nome: &str| {
            let saida = executar(cmd, nome, PRAZO)?;
            if saida.status.success() { Ok(()) } else { Err(saida.texto().trim().to_string()) }
        };
        concluir(curl, "curl")?;
        let bytes = std::fs::read(&pacote).map_err(|e| e.to_string())?;
        let conta: String = Sha512::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if conta != self.sha512 {
            return Err("o arquivo que veio não é o esperado".into());
        }
        // O npm põe tudo numa pasta `package`; os outros, na raiz.
        let conteudo = espera.join("package");
        std::fs::create_dir_all(&conteudo).map_err(|e| e.to_string())?;
        let mut tar = do_windows("tar.exe");
        tar.arg("-xf").arg(&pacote).arg("-C").arg(&conteudo);
        if self.endereco.ends_with(".tgz") {
            tar.arg("--strip-components=1");
        }
        concluir(tar, "tar")?;
        std::fs::rename(conteudo, pasta).map_err(|e| e.to_string())
    }
}

/// Guarda `texto` em `nome`, na pasta dos programas, para um deles ler.
pub(super) fn gravar(nome: &str, texto: &str) -> Result<PathBuf, String> {
    let pasta = pasta()?;
    let arquivo = pasta.join(nome);
    if std::fs::read_to_string(&arquivo).is_ok_and(|gravado| gravado == texto) {
        return Ok(arquivo);
    }
    // Outro processo do app pode estar lendo: troca-se o arquivo inteiro de uma vez.
    let novo = pasta.join(format!("{}-{nome}.tmp", std::process::id()));
    let trocar = || {
        std::fs::create_dir_all(&pasta)?;
        std::fs::write(&novo, texto)?;
        std::fs::rename(&novo, &arquivo)
    };
    trocar().map_err(|e| format!("não deu para gravar {} ({e})", arquivo.display()))?;
    Ok(arquivo)
}
