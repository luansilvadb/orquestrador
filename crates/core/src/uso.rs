//! Uso do plano (cotas de 5 h e semanal) do Claude Code e do Codex: a leitura, feita perguntando ao próprio CLI, a
//! agenda de releitura e o texto que a tela mostra. Só a leitura abre processo; o resto é puro e recebe `agora`.
use crate::clis::Cli;
use crate::{platform, proc};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Prazo padrão de uma leitura.
pub const PRAZO: Duration = Duration::from_secs(20);
/// Com a resposta lida e a entrada fechada, quanto o CLI tem para sair sozinho antes de a árvore ser encerrada (medido:
/// 0,7 s no Claude Code 2.1.348).
const GRACA: Duration = Duration::from_secs(2);

/// Intervalo entre leituras que deram certo, em segundos; é também a primeira espera depois de uma falha.
const INTERVALO: i64 = 5 * 60;
/// A maior espera entre falhas seguidas.
const ESPERA_MAXIMA: i64 = 60 * 60;
/// Idade a partir da qual passar o mouse relê.
const IDADE_NO_HOVER: i64 = 60;
/// Quanto depois do reset de uma janela a leitura é refeita.
const FOLGA_DO_RESET: i64 = 5;

/// Duração da janela de sessão e da semanal do Claude, em minutos.
const SESSAO_MIN: u32 = 5 * 60;
const SEMANA_MIN: u32 = 7 * 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TipoJanela {
    Sessao,
    /// A cota longa de todos os modelos.
    Semana,
}

/// Uma cota do plano.
#[derive(Clone, Debug, PartialEq)]
pub struct Janela {
    pub rotulo: String,
    pub tipo: TipoJanela,
    /// Percentual usado, de 0 a 100.
    pub usado: f32,
    /// Quando a cota volta, em segundos Unix; `None` se o CLI não disse.
    pub reset: Option<i64>,
    pub duracao_min: Option<u32>,
}

impl Janela {
    pub fn restante(&self) -> f32 {
        100.0 - self.usado
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leitura {
    /// O e-mail da conta, quando o CLI o informa.
    pub conta: Option<String>,
    pub janelas: Vec<Janela>,
    /// Segundos Unix.
    pub lida_em: i64,
}

impl Leitura {
    /// A leitura sem as janelas cujo reset já passou (o número velho seria mentira); `None` se não sobrar nenhuma.
    pub fn vigente(&self, agora: i64) -> Option<Leitura> {
        let janelas: Vec<Janela> = self.janelas.iter().filter(|j| j.reset.is_none_or(|r| r > agora)).cloned().collect();
        (!janelas.is_empty()).then(|| Leitura { conta: self.conta.clone(), janelas, lida_em: self.lida_em })
    }

    /// A janela de sessão. Chame sobre a leitura `vigente`.
    pub fn sessao(&self) -> Option<&Janela> {
        self.janelas.iter().find(|j| j.tipo == TipoJanela::Sessao)
    }

    /// Das janelas longas (o Codex pode informar duas), a de maior uso, a mais perto de acabar; no empate, a primeira. Chame
    /// sobre a leitura `vigente`.
    pub fn semana_do_anel(&self) -> Option<&Janela> {
        self.janelas.iter().filter(|j| j.tipo != TipoJanela::Sessao).rev().max_by(|a, b| a.usado.total_cmp(&b.usado))
    }
}

/// Como terminou uma leitura.
#[derive(Clone, Debug, PartialEq)]
pub enum Resultado {
    Plano(Leitura),
    SemLogin,
    /// Logado sem cota de plano, como com chave de API.
    SemPlano,
    /// Não deu para ler; o texto diz por quê.
    Falha(String),
}

/// O tom do que resta de uma cota.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tom {
    Normal,
    Aviso,
    Critico,
}

/// Os limiares são os do medidor do próprio Claude: aviso com 75% usados, crítico com 90%.
pub fn tom_restante(restante: f32) -> Tom {
    if restante <= 10.0 {
        Tom::Critico
    } else if restante <= 25.0 {
        Tom::Aviso
    } else {
        Tom::Normal
    }
}

/// O tempo que falta para o reset: "2 d 4 h", "4 h 6 min", "6 min" ou "menos de 1 min".
pub fn formatar_reset(segundos_ate_o_reset: i64) -> String {
    let s = segundos_ate_o_reset;
    match s {
        86_400.. => format!("{} d {} h", s / 86_400, s % 86_400 / 3600),
        3600.. => format!("{} h {} min", s / 3600, s % 3600 / 60),
        60.. => format!("{} min", s / 60),
        _ => "menos de 1 min".into(),
    }
}

/// O relógio em segundos Unix, a medida de `lida_em`, de `reset` e da `Agenda`.
pub fn agora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Quando reler o uso de um CLI (cada um tem a sua). Sem relógio próprio: quem chama passa `agora`, em segundos Unix, e
/// não abre outra leitura com uma em curso.
#[derive(Clone, Debug, Default)]
pub struct Agenda {
    /// Quando a última leitura terminou.
    ultima: Option<i64>,
    /// `None` antes da primeira leitura e depois de `forcar`.
    proxima: Option<i64>,
    falhas: u32,
}

impl Agenda {
    pub fn deve_ler(&self, agora: i64) -> bool {
        self.proxima.is_none_or(|p| agora >= p)
    }

    /// Quando a próxima leitura vence; `None` quando não há espera (nunca leu, ou foi forçada).
    pub fn proxima(&self) -> Option<i64> {
        self.proxima
    }

    /// Anota como a leitura terminou. Depois de sucesso (também `SemLogin` e `SemPlano`), a próxima é em 5 min, ou antes,
    /// logo depois do reset mais próximo; depois de falhas seguidas, em 5, 10, 20, 40 e no máximo 60 min.
    pub fn registrar(&mut self, resultado: &Resultado, agora: i64) {
        self.ultima = Some(agora);
        let proxima = if let Resultado::Falha(_) = resultado {
            self.falhas = self.falhas.saturating_add(1);
            agora + (INTERVALO << (self.falhas - 1).min(4)).min(ESPERA_MAXIMA)
        } else {
            self.falhas = 0;
            // Só o reset posterior à leitura conta: um que já vinha vencido faria reler sem parar.
            let reset = match resultado {
                Resultado::Plano(l) => l.janelas.iter().filter_map(|j| j.reset).filter(|&r| r > l.lida_em).min(),
                _ => None,
            };
            reset.map_or(agora + INTERVALO, |r| r.saturating_add(FOLGA_DO_RESET).min(agora + INTERVALO))
        };
        self.proxima = Some(proxima);
    }

    /// Se passar o mouse deve reler: a última leitura tem mais de 1 min e não há espera de falha pendente.
    pub fn reler_no_hover(&self, agora: i64) -> bool {
        let esperando = self.falhas > 0 && !self.deve_ler(agora);
        !esperando && self.ultima.is_none_or(|u| agora - u > IDADE_NO_HOVER)
    }

    /// O botão atualizar: a leitura vence já, qualquer que seja a espera.
    pub fn forcar(&mut self) {
        self.proxima = None;
    }
}

/// Pergunta o uso ao CLI em `exe`. Bloqueia até a resposta ou o fim do `prazo` (o padrão é `PRAZO`): chame numa thread de
/// fundo. Não chama modelo, não grava sessão e, no Claude, não roda os hooks do usuário.
pub fn ler(cli: Cli, exe: &Path, prazo: Duration) -> Resultado {
    let mut cmd = Command::new(exe);
    let lida = match cli {
        Cli::Claude => {
            // Sem `--bare`: ele ignora o login OAuth.
            cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
                .args(["--no-session-persistence", "--strict-mcp-config", "--settings", r#"{"disableAllHooks":true}"#]);
            let entrada = linhas(&[
                json!({ "type": "control_request", "request_id": "i1", "request": { "subtype": "initialize" } }),
                json!({ "type": "control_request", "request_id": "u1", "request": { "subtype": "get_usage", "skip_behaviors": true } }),
            ]);
            let completa = |v: &Value| v["type"] == "control_response" && v["response"]["request_id"] == "u1";
            conversar(cmd, &entrada, prazo, completa).map(|s| interpretar_claude(&s, agora()))
        }
        Cli::Codex => {
            cmd.arg("app-server");
            let entrada = linhas(&[
                json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "orquestrador", "version": env!("CARGO_PKG_VERSION") } } }),
                json!({ "method": "initialized" }),
                json!({ "id": 2, "method": "account/rateLimits/read" }),
                json!({ "id": 3, "method": "account/read", "params": { "refreshToken": false } }),
            ]);
            let (mut uso, mut conta) = (false, false);
            let completa = move |v: &Value| {
                // Com `method` é notificação ou pedido do servidor, não a resposta.
                if v.get("method").is_none() {
                    uso |= v["id"] == 2;
                    conta |= v["id"] == 3;
                }
                uso && conta
            };
            conversar(cmd, &entrada, prazo, completa).map(|s| interpretar_codex(&s, agora()))
        }
    };
    lida.unwrap_or_else(|motivo| Resultado::Falha(format!("{}: {motivo}.", cli.nome())))
}

fn linhas(mensagens: &[Value]) -> String {
    mensagens.iter().map(|m| format!("{m}\n")).collect()
}

/// Roda o CLI sem janela, escreve `entrada` e lê a saída linha a linha até `completa` dizer que chegou tudo. Em qualquer
/// fim a árvore é encerrada antes de voltar, sem sobrar processo nem thread. Devolve o que saiu, ou o motivo da falha.
fn conversar(mut cmd: Command, entrada: &str, prazo: Duration, mut completa: impl FnMut(&Value) -> bool) -> Result<String, String> {
    // Fora de qualquer projeto: o CLI não carrega a configuração nem as instruções de uma pasta.
    cmd.current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let inicio = Instant::now();
    let (mut child, job) = platform::spawn_com_prazo(&mut cmd).map_err(|e| format!("não iniciou ({e})"))?;
    // Os dois pipes foram pedidos `piped`: as tomadas existem.
    let mut stdin = child.stdin.take().expect("stdin pedido com pipe");
    let stdout = child.stdout.take().expect("stdout pedido com pipe");
    let (tx, rx) = mpsc::channel();
    let leitor = thread::spawn(move || {
        for linha in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            if tx.send(String::from_utf8_lossy(&linha).into_owned()).is_err() {
                break;
            }
        }
    });
    // As mensagens cabem no buffer do pipe: a escrita não bloqueia mesmo que o CLI não leia. Se ele já saiu, o fim da
    // saída é que diz.
    let _ = stdin.write_all(entrada.as_bytes()).and_then(|()| stdin.flush());
    let mut saida = String::new();
    let fim = loop {
        let resta = prazo.saturating_sub(inicio.elapsed());
        if resta.is_zero() {
            break Err(RecvTimeoutError::Timeout);
        }
        match rx.recv_timeout(resta) {
            Ok(linha) => {
                saida.push_str(&linha);
                saida.push('\n');
                if serde_json::from_str(&linha).is_ok_and(|v| completa(&v)) {
                    break Ok(());
                }
            }
            Err(erro) => break Err(erro),
        }
    };
    drop(stdin);
    if fim != Err(RecvTimeoutError::Timeout) {
        let limite = Instant::now() + GRACA;
        while Instant::now() < limite && matches!(child.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(10));
        }
    }
    let status = proc::encerrar(&job, &mut child);
    // Com a árvore morta, o pipe fecha e a leitura acaba.
    let _ = leitor.join();
    match fim {
        Ok(()) => Ok(saida),
        Err(RecvTimeoutError::Timeout) => Err(format!("não respondeu em {} s", prazo.as_secs())),
        Err(RecvTimeoutError::Disconnected) => {
            let codigo = proc::codigo_ou_desconhecido(status.ok().and_then(|s| s.code()));
            Err(format!("saiu sem responder (código {codigo})"))
        }
    }
}

/// As linhas da saída que são JSON.
fn mensagens(saida: &str) -> impl Iterator<Item = Value> + '_ {
    saida.lines().filter_map(|linha| serde_json::from_str(linha).ok())
}

fn janela(rotulo: &str, tipo: TipoJanela, usado: f64, reset: Option<i64>, duracao_min: Option<u32>) -> Janela {
    Janela { rotulo: rotulo.into(), tipo, usado: (usado as f32).clamp(0.0, 100.0), reset, duracao_min }
}

/// Uma leitura com plano; sem nenhuma janela, o formato mudou e é falha.
fn plano(nome: &str, conta: Option<&str>, janelas: Vec<Janela>, agora: i64) -> Resultado {
    if janelas.is_empty() {
        return Resultado::Falha(format!("{nome}: a resposta não trouxe nenhuma janela de uso."));
    }
    Resultado::Plano(Leitura { conta: conta.map(String::from), janelas, lida_em: agora })
}

/// A saída do Claude Code em `stream-json`: as respostas `i1` (`initialize`) e `u1` (`get_usage`). `agora` vira `lida_em`.
pub fn interpretar_claude(saida: &str, agora: i64) -> Resultado {
    let respostas: Vec<Value> =
        mensagens(saida).filter(|v| v["type"] == "control_response").map(|mut v| v["response"].take()).collect();
    let resposta = |id: &str| respostas.iter().find(|r| r["request_id"] == id);
    let Some(uso) = resposta("u1") else {
        return Resultado::Falha(format!("{}: não respondeu ao pedido de uso.", Cli::Claude.nome()));
    };
    let conta = resposta("i1").map(|r| &r["response"]["account"]).filter(|c| c.is_object());
    // Com chave de API, o 2.1.348 também manda `tokenSource: "none"`, mas diz de onde veio a chave em `apiKeySource`.
    let sem_login = conta.is_some_and(|c| {
        c["tokenSource"] == "none"
            && c["apiKeySource"].as_str().is_none_or(|s| s == "none")
            && c["apiProvider"].as_str().is_none_or(|p| p == "firstParty")
    });
    if sem_login {
        return Resultado::SemLogin;
    }
    if uso["subtype"] != "success" {
        let motivo = uso["error"].as_str().unwrap_or("sem motivo");
        return Resultado::Falha(format!("{}: recusou o pedido de uso ({motivo}).", Cli::Claude.nome()));
    }
    let dados = &uso["response"];
    match dados["rate_limits_available"].as_bool() {
        Some(true) => {}
        Some(false) if conta.is_some() => return Resultado::SemPlano,
        _ => return Resultado::Falha(format!("{}: a resposta de uso veio em formato desconhecido.", Cli::Claude.nome())),
    }
    let limites = &dados["rate_limits"];
    let mut janelas: Vec<Janela> = limites["limits"].as_array().into_iter().flatten().filter_map(limite_claude).collect();
    if janelas.is_empty() {
        janelas = [("five_hour", "Sessão", TipoJanela::Sessao, SESSAO_MIN), ("seven_day", "Semana", TipoJanela::Semana, SEMANA_MIN)]
            .into_iter()
            .filter_map(|(chave, rotulo, tipo, duracao)| {
                let (usado, reset) = uso_e_reset(&limites[chave], "utilization")?;
                Some(janela(rotulo, tipo, usado, reset, Some(duracao)))
            })
            .collect();
    }
    plano(Cli::Claude.nome(), conta.and_then(|c| c["email"].as_str()), janelas, agora)
}

/// O percentual usado de um limite do Claude (`{chave}_precise`, senão `{chave}`) e o reset dele; `None` sem percentual.
fn uso_e_reset(limite: &Value, chave: &str) -> Option<(f64, Option<i64>)> {
    let usado = limite[format!("{chave}_precise")].as_f64().or_else(|| limite[chave].as_f64())?;
    Some((usado, limite["resets_at"].as_str().and_then(segundos_unix)))
}

/// Um item de `rate_limits.limits`; `None` para o `kind` que não é mostrado ou sem percentual.
fn limite_claude(limite: &Value) -> Option<Janela> {
    let (rotulo, tipo, duracao) = match limite["kind"].as_str()? {
        "session" => ("Sessão", TipoJanela::Sessao, SESSAO_MIN),
        "weekly_all" => ("Semana", TipoJanela::Semana, SEMANA_MIN),
        // Os desconhecidos e, de propósito, `weekly_scoped`: a cota de um modelo só não vai ao cartão nem ao anel.
        _ => return None,
    };
    let (usado, reset) = uso_e_reset(limite, "percent")?;
    Some(janela(rotulo, tipo, usado, reset, Some(duracao)))
}

/// A saída do `codex app-server`: as respostas de id 2 (`account/rateLimits/read`) e 3 (`account/read`). `agora` vira
/// `lida_em`.
pub fn interpretar_codex(saida: &str, agora: i64) -> Resultado {
    let respostas: Vec<Value> = mensagens(saida).filter(|v| v.get("method").is_none()).collect();
    let resposta = |id: i64| respostas.iter().find(|v| v["id"] == id);
    let recusou = |pedido: &str, v: &Value| {
        let motivo = v["error"]["message"].as_str().unwrap_or("formato desconhecido");
        Resultado::Falha(format!("{}: não informou {pedido} ({motivo}).", Cli::Codex.nome()))
    };
    let Some(resposta_conta) = resposta(3) else {
        return Resultado::Falha(format!("{}: não respondeu ao pedido da conta.", Cli::Codex.nome()));
    };
    let Some(conta) = resposta_conta["result"].get("account") else {
        return recusou("a conta", resposta_conta);
    };
    if conta.is_null() {
        return Resultado::SemLogin;
    }
    if conta["type"] != "chatgpt" {
        return Resultado::SemPlano;
    }
    let Some(uso) = resposta(2) else {
        return Resultado::Falha(format!("{}: não respondeu ao pedido de uso.", Cli::Codex.nome()));
    };
    let Some(resultado) = uso.get("result") else {
        return recusou("o uso", uso);
    };
    let limites = Some(&resultado["rateLimits"]).filter(|l| l.is_object()).unwrap_or(&resultado["rateLimitsByLimitId"]["codex"]);
    let janelas = [("primary", SESSAO_MIN), ("secondary", SEMANA_MIN)]
        .into_iter()
        .filter_map(|(chave, da_posicao)| limite_codex(&limites[chave], da_posicao))
        .collect();
    plano(Cli::Codex.nome(), conta["email"].as_str(), janelas, agora)
}

/// Uma janela do Codex, rotulada pela duração; sem ela, vale a da posição (`primary` curta, `secondary` semanal).
fn limite_codex(limite: &Value, da_posicao: u32) -> Option<Janela> {
    let usado = limite["usedPercent"].as_f64()?;
    let duracao = limite["windowDurationMins"].as_u64().and_then(|d| u32::try_from(d).ok());
    let (rotulo, tipo) = match duracao.unwrap_or(da_posicao) {
        0..=1440 => ("Sessão".to_string(), TipoJanela::Sessao),
        SEMANA_MIN => ("Semana".to_string(), TipoJanela::Semana),
        // Outra cota longa aparece com a duração dela, no lugar de se passar por semanal.
        minutos => (format!("{} dias", minutos.div_ceil(1440)), TipoJanela::Semana),
    };
    Some(janela(&rotulo, tipo, usado, limite["resetsAt"].as_i64(), duracao))
}

/// `2026-12-16T12:59:59.511736+00:00` em segundos Unix, sem a fração. `None` fora desse formato.
fn segundos_unix(iso: &str) -> Option<i64> {
    let numero = |de: usize, ate: usize| iso.get(de..ate)?.parse::<i64>().ok();
    let (ano, mes, dia) = (numero(0, 4)?, numero(5, 7)?, numero(8, 10)?);
    let (hora, minuto, segundo) = (numero(11, 13)?, numero(14, 16)?, numero(17, 19)?);
    let mut resto = iso.get(19..)?;
    if let Some(fracao) = resto.strip_prefix('.') {
        resto = fracao.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let fuso = if resto == "Z" {
        0
    } else {
        let sinal = match resto.get(..1)? {
            "+" => 1,
            "-" => -1,
            _ => return None,
        };
        sinal * (resto.get(1..3)?.parse::<i64>().ok()? * 3600 + resto.get(4..6)?.parse::<i64>().ok()? * 60)
    };
    // Dias desde 1970-01-01 no calendário gregoriano (`days_from_civil`, de Howard Hinnant): o ano começa em março.
    let ano = if mes <= 2 { ano - 1 } else { ano };
    let (era, ano_da_era) = (ano.div_euclid(400), ano.rem_euclid(400));
    let dia_do_ano = (153 * ((mes + 9) % 12) + 2) / 5 + dia - 1;
    let dia_da_era = ano_da_era * 365 + ano_da_era / 4 - ano_da_era / 100 + dia_do_ano;
    let dias = era * 146_097 + dia_da_era - 719_468;
    Some(dias * 86_400 + hora * 3600 + minuto * 60 + segundo - fuso)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_LOGADO: &str = include_str!("../tests/dados/uso/claude-logado.jsonl");
    const CLAUDE_SEM_LOGIN: &str = include_str!("../tests/dados/uso/claude-sem-login.jsonl");
    const CODEX_LOGADO: &str = include_str!("../tests/dados/uso/codex-logado.jsonl");
    const CODEX_SEM_LOGIN: &str = include_str!("../tests/dados/uso/codex-sem-login.jsonl");
    /// O instante das amostras: 2026-12-16, antes de todos os resets delas.
    const AGORA: i64 = 1_797_411_913;

    fn leitura(resultado: Resultado) -> Leitura {
        match resultado {
            Resultado::Plano(leitura) => leitura,
            outro => panic!("esperava uma leitura com plano: {outro:?}"),
        }
    }

    /// Rótulo, tipo, usado com uma casa (em décimos), reset e duração.
    type Resumo<'a> = (&'a str, TipoJanela, i32, Option<i64>, Option<u32>);

    fn resumo(leitura: &Leitura) -> Vec<Resumo<'_>> {
        let decimos = |usado: f32| (usado * 10.0).round() as i32;
        leitura.janelas.iter().map(|j| (j.rotulo.as_str(), j.tipo, decimos(j.usado), j.reset, j.duracao_min)).collect()
    }

    /// A saída do Claude Code com a `conta` e o `uso` dados.
    fn claude(conta: Value, uso: Value) -> String {
        let resposta = |id: &str, dados: Value| {
            json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": dados } })
        };
        linhas(&[resposta("i1", json!({ "account": conta })), resposta("u1", uso)])
    }

    #[test]
    fn claude_logado() {
        let l = leitura(interpretar_claude(CLAUDE_LOGADO, AGORA));
        assert_eq!(l.conta.as_deref(), Some("pessoa@exemplo.com"));
        assert_eq!(l.lida_em, AGORA);
        assert_eq!(
            resumo(&l),
            [
                ("Sessão", TipoJanela::Sessao, 145, Some(1_797_425_999), Some(300)),
                ("Semana", TipoJanela::Semana, 592, Some(1_797_598_799), Some(10_080)),
            ]
        );
        assert_eq!(l.sessao().unwrap().rotulo, "Sessão");
        assert_eq!(l.semana_do_anel().unwrap().rotulo, "Semana");
        assert!((l.sessao().unwrap().restante() - 85.5).abs() < 0.01);
    }

    #[test]
    fn codex_logado() {
        let l = leitura(interpretar_codex(CODEX_LOGADO, AGORA));
        assert_eq!(l.conta.as_deref(), Some("pessoa@exemplo.com"));
        assert_eq!(
            resumo(&l),
            [
                ("Sessão", TipoJanela::Sessao, 0, Some(1_797_429_914), Some(300)),
                ("Semana", TipoJanela::Semana, 250, Some(1_797_868_217), Some(10_080)),
            ]
        );
    }

    #[test]
    fn sem_login_nos_dois() {
        assert_eq!(interpretar_claude(CLAUDE_SEM_LOGIN, AGORA), Resultado::SemLogin);
        assert_eq!(interpretar_codex(CODEX_SEM_LOGIN, AGORA), Resultado::SemLogin);
    }

    #[test]
    fn chave_de_api_e_sem_plano_nos_dois() {
        let sem_cota = json!({ "rate_limits_available": false, "rate_limits": null });
        // A primeira é a medida no Claude Code 2.1.348 com `ANTHROPIC_API_KEY`.
        for conta in [
            json!({ "tokenSource": "none", "apiKeySource": "ANTHROPIC_API_KEY", "apiProvider": "firstParty" }),
            json!({ "apiKeySource": "/login managed key", "apiProvider": "firstParty" }),
            json!({ "tokenSource": "none", "apiProvider": "bedrock" }),
        ] {
            assert_eq!(interpretar_claude(&claude(conta.clone(), sem_cota.clone()), AGORA), Resultado::SemPlano, "{conta}");
        }
        let codex = linhas(&[
            json!({ "id": 2, "error": { "code": -32600, "message": "chatgpt authentication required" } }),
            json!({ "id": 3, "result": { "account": { "type": "apiKey" }, "requiresOpenaiAuth": true } }),
        ]);
        assert_eq!(interpretar_codex(&codex, AGORA), Resultado::SemPlano);
    }

    #[test]
    fn claude_sem_limits_cai_para_five_hour_e_seven_day() {
        let uso = json!({ "rate_limits_available": true, "rate_limits": {
            "five_hour": { "utilization": 15, "utilization_precise": 14.5, "resets_at": "2026-12-16T12:59:59.5+00:00" },
            "seven_day": { "utilization": 60, "resets_at": null },
        }});
        let l = leitura(interpretar_claude(&claude(json!({ "email": "pessoa@exemplo.com" }), uso), AGORA));
        assert_eq!(
            resumo(&l),
            [
                ("Sessão", TipoJanela::Sessao, 145, Some(1_797_425_999), Some(300)),
                ("Semana", TipoJanela::Semana, 600, None, Some(10_080)),
            ]
        );
    }

    #[test]
    fn claude_ignora_kind_desconhecido() {
        let uso = json!({ "rate_limits_available": true, "rate_limits": { "limits": [
            { "kind": "novidade", "percent": 99 },
            { "kind": "session", "percent": 7, "resets_at": null },
        ]}});
        let l = leitura(interpretar_claude(&claude(json!({}), uso), AGORA));
        assert_eq!(resumo(&l), [("Sessão", TipoJanela::Sessao, 70, None, Some(300))]);
    }

    /// A cota semanal de um modelo só, com a forma que o Claude Code manda.
    fn por_modelo(percent: u32) -> Value {
        json!({ "kind": "weekly_scoped", "percent": percent, "resets_at": null, "scope": { "model": { "display_name": "Modelo" } } })
    }

    #[test]
    fn claude_ignora_o_limite_por_modelo() {
        let uso = json!({ "rate_limits_available": true, "rate_limits": { "limits": [
            { "kind": "weekly_all", "percent": 40, "resets_at": null },
            por_modelo(95),
        ]}});
        let l = leitura(interpretar_claude(&claude(json!({}), uso), AGORA));
        assert_eq!(resumo(&l), [("Semana", TipoJanela::Semana, 400, None, Some(10_080))]);
        assert_eq!(l.semana_do_anel().unwrap().rotulo, "Semana");
    }

    #[test]
    fn claude_so_com_limite_por_modelo_cai_para_five_hour_e_seven_day() {
        let uso = json!({ "rate_limits_available": true, "rate_limits": {
            "limits": [por_modelo(95)],
            "five_hour": { "utilization": 15, "resets_at": null },
            "seven_day": { "utilization": 60, "resets_at": null },
        }});
        let l = leitura(interpretar_claude(&claude(json!({}), uso), AGORA));
        assert_eq!(
            resumo(&l),
            [("Sessão", TipoJanela::Sessao, 150, None, Some(300)), ("Semana", TipoJanela::Semana, 600, None, Some(10_080))]
        );
    }

    #[test]
    fn codex_por_id_do_limite_e_rotulo_pela_duracao() {
        let codex = linhas(&[
            json!({ "id": 2, "result": { "rateLimitsByLimitId": { "codex": {
                "primary": { "usedPercent": 5, "windowDurationMins": 60, "resetsAt": null },
                "secondary": { "usedPercent": 6, "windowDurationMins": 43_200, "resetsAt": null },
            }}}}),
            json!({ "id": 3, "result": { "account": { "type": "chatgpt", "email": "pessoa@exemplo.com" } } }),
        ]);
        let l = leitura(interpretar_codex(&codex, AGORA));
        assert_eq!(
            resumo(&l),
            [("Sessão", TipoJanela::Sessao, 50, None, Some(60)), ("30 dias", TipoJanela::Semana, 60, None, Some(43_200))]
        );
    }

    #[test]
    fn saida_quebrada_ou_sem_resposta_e_falha() {
        let so_i1 = CLAUDE_LOGADO.lines().next().unwrap();
        for saida in ["", "não é json\n{\"type\":", so_i1] {
            assert!(matches!(interpretar_claude(saida, AGORA), Resultado::Falha(_)), "claude: {saida}");
            assert!(matches!(interpretar_codex(saida, AGORA), Resultado::Falha(_)), "codex: {saida}");
        }
        // Com plano mas sem nenhuma janela, e logado no Codex com erro no pedido de uso.
        let vazio = claude(json!({}), json!({ "rate_limits_available": true, "rate_limits": null }));
        assert!(matches!(interpretar_claude(&vazio, AGORA), Resultado::Falha(_)));
        let erro = linhas(&[
            json!({ "id": 2, "error": { "code": -32603, "message": "sem rede" } }),
            json!({ "id": 3, "result": { "account": { "type": "chatgpt" } } }),
        ]);
        assert_eq!(interpretar_codex(&erro, AGORA), Resultado::Falha("Codex: não informou o uso (sem rede).".into()));
    }

    #[test]
    fn vigente_tira_a_janela_vencida() {
        let l = leitura(interpretar_claude(CLAUDE_LOGADO, AGORA));
        assert_eq!(l.vigente(AGORA), Some(l.clone()));
        // No segundo do reset da sessão ela já não vale.
        let depois = l.vigente(1_797_425_999).unwrap();
        assert_eq!(depois.janelas.len(), 1);
        assert!(depois.sessao().is_none());
        assert_eq!(l.vigente(1_797_598_799), None);
    }

    #[test]
    fn anel_usa_a_semana_de_maior_uso() {
        // Duas janelas longas, como o Codex pode informar.
        let codex = linhas(&[
            json!({ "id": 2, "result": { "rateLimits": {
                "primary": { "usedPercent": 20, "windowDurationMins": 10_080 },
                "secondary": { "usedPercent": 80, "windowDurationMins": 43_200 },
            }}}),
            json!({ "id": 3, "result": { "account": { "type": "chatgpt" } } }),
        ]);
        let mut l = leitura(interpretar_codex(&codex, AGORA));
        assert_eq!(l.semana_do_anel().unwrap().rotulo, "30 dias");
        l.janelas[1].usado = l.janelas[0].usado;
        assert_eq!(l.semana_do_anel().unwrap().rotulo, "Semana", "no empate, a primeira");
    }

    #[test]
    fn tons_nos_limites() {
        let casos = [(100.0, Tom::Normal), (25.1, Tom::Normal), (25.0, Tom::Aviso), (10.1, Tom::Aviso), (10.0, Tom::Critico), (0.0, Tom::Critico)];
        for (restante, tom) in casos {
            assert_eq!(tom_restante(restante), tom, "{restante}");
        }
    }

    #[test]
    fn reset_formatado() {
        let casos = [
            (2 * 86_400 + 4 * 3600 + 59, "2 d 4 h"),
            (86_400, "1 d 0 h"),
            (86_399, "23 h 59 min"),
            (4 * 3600 + 6 * 60, "4 h 6 min"),
            (3600, "1 h 0 min"),
            (3599, "59 min"),
            (6 * 60 + 30, "6 min"),
            (60, "1 min"),
            (59, "menos de 1 min"),
            (-5, "menos de 1 min"),
        ];
        for (segundos, texto) in casos {
            assert_eq!(formatar_reset(segundos), texto, "{segundos}");
        }
    }

    fn com_reset(lida_em: i64, reset: i64) -> Resultado {
        let janelas = vec![janela("Sessão", TipoJanela::Sessao, 1.0, Some(reset), None)];
        Resultado::Plano(Leitura { conta: None, janelas, lida_em })
    }

    #[test]
    fn agenda_le_de_5_em_5_min_e_recua_nas_falhas() {
        let mut agenda = Agenda::default();
        assert!(agenda.deve_ler(0) && agenda.reler_no_hover(0));
        for resultado in [Resultado::SemLogin, Resultado::SemPlano, com_reset(1000, 99_000)] {
            agenda.registrar(&resultado, 1000);
            assert_eq!(agenda.proxima(), Some(1300), "{resultado:?}");
        }
        assert!(!agenda.deve_ler(1299) && agenda.deve_ler(1300));
        let falha = Resultado::Falha("x".into());
        let mut agora = 2000;
        for minutos in [5, 10, 20, 40, 60, 60] {
            agenda.registrar(&falha, agora);
            assert_eq!(agenda.proxima(), Some(agora + minutos * 60), "{minutos} min");
            agora += minutos * 60;
        }
        // O sucesso zera as falhas.
        agenda.registrar(&Resultado::SemPlano, agora);
        agenda.registrar(&falha, agora);
        assert_eq!(agenda.proxima(), Some(agora + 300));
    }

    #[test]
    fn agenda_no_hover() {
        let mut agenda = Agenda::default();
        agenda.registrar(&Resultado::SemPlano, 1000);
        assert!(!agenda.reler_no_hover(1060), "até 1 min a leitura é nova");
        assert!(agenda.reler_no_hover(1061));
        agenda.registrar(&Resultado::Falha("x".into()), 2000);
        assert!(!agenda.reler_no_hover(2061), "a espera da falha vale também no hover");
        assert!(agenda.reler_no_hover(2300), "vencida a espera");
    }

    #[test]
    fn agenda_antecipa_para_logo_depois_do_reset() {
        let mut agenda = Agenda::default();
        agenda.registrar(&com_reset(1000, 1100), 1000);
        assert_eq!(agenda.proxima(), Some(1105));
        // Reset que já vinha vencido na leitura não faz reler sem parar.
        agenda.registrar(&com_reset(1105, 1100), 1105);
        assert_eq!(agenda.proxima(), Some(1405));
        // Vencido entre a leitura e o registro: relê já.
        agenda.registrar(&com_reset(1090, 1100), 1110);
        assert_eq!(agenda.proxima(), Some(1105));
        assert!(agenda.deve_ler(1110));
    }

    #[test]
    fn agenda_forcar_ignora_a_espera() {
        let mut agenda = Agenda::default();
        let falha = Resultado::Falha("x".into());
        agenda.registrar(&falha, 1000);
        assert!(!agenda.deve_ler(1001));
        agenda.forcar();
        assert!(agenda.deve_ler(1001));
        // Forçar não perdoa a falha: a seguinte continua o recuo.
        agenda.registrar(&falha, 1001);
        assert_eq!(agenda.proxima(), Some(1001 + 600));
    }

    #[test]
    fn instante_iso_em_segundos_unix() {
        assert_eq!(segundos_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(segundos_unix("2026-12-16T12:59:59.511736+00:00"), Some(1_797_425_999));
        assert_eq!(segundos_unix("2024-02-29T23:30:00-03:00"), Some(1_709_260_200));
        assert_eq!(segundos_unix("2026-12-16"), None);
        assert_eq!(segundos_unix("2026-12-16T12:59:59"), None, "sem fuso o instante é ambíguo");
    }
}
