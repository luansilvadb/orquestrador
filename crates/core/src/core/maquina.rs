//! Os recursos da máquina para a interface: memória e CPU em uso, o tom de cada percentual, quando o anel aparece e os
//! textos em GB. A leitura do sistema fica em `platform`; o resto é lógica pura.
use crate::platform;
use std::num::NonZeroUsize;

/// A partir de quantos por cento o uso pede atenção.
const AVISO: f32 = 75.0;
/// A partir de quantos por cento o uso é crítico.
const CRITICO: f32 = 90.0;

/// Percentual de CPU ocupada, de 0 a 100, entre duas amostras `(ocioso, kernel, usuário)` de `tempos_de_cpu`, em que o
/// kernel já inclui o ocioso. `None` se o total não andou ou se algum contador voltou.
pub fn cpu_entre(antes: (u64, u64, u64), depois: (u64, u64, u64)) -> Option<f32> {
    let ocioso = depois.0.checked_sub(antes.0)?;
    let total = depois.1.checked_sub(antes.1)?.checked_add(depois.2.checked_sub(antes.2)?)?;
    (total > 0).then(|| (total.saturating_sub(ocioso) as f64 / total as f64 * 100.0) as f32)
}

/// Guarda a amostra anterior: cada medida é a média desde a chamada anterior.
#[derive(Debug, Default)]
pub struct AmostradorCpu {
    anterior: Option<(u64, u64, u64)>,
}

impl AmostradorCpu {
    /// A CPU ocupada desde a chamada anterior. `None` na primeira e quando não dá para medir.
    pub fn amostrar(&mut self) -> Option<f32> {
        let agora = platform::tempos_de_cpu()?;
        self.anterior.replace(agora).and_then(|antes| cpu_entre(antes, agora))
    }
}

/// O retrato da máquina num instante. O que não pôde ser lido fica vazio: nome `""`, memória 0 e CPU `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct Recursos {
    pub nome: String,
    /// Processadores lógicos.
    pub nucleos: usize,
    /// Memória física, em bytes.
    pub memoria_total: u64,
    pub memoria_usada: u64,
    /// De 0 a 100.
    pub cpu: Option<f32>,
}

impl Recursos {
    /// Lê o sistema agora. A CPU vem de `amostrador`, por isso é `None` na primeira leitura dele.
    pub fn ler(amostrador: &mut AmostradorCpu) -> Recursos {
        let (memoria_total, memoria_usada) =
            platform::memoria().map_or((0, 0), |(total, disponivel, _)| (total, total.saturating_sub(disponivel)));
        Recursos {
            nome: platform::nome_do_computador().unwrap_or_default(),
            nucleos: std::thread::available_parallelism().map_or(1, NonZeroUsize::get),
            memoria_total,
            memoria_usada,
            cpu: amostrador.amostrar(),
        }
    }

    /// Memória em uso, de 0 a 100. `None` sem a leitura da memória.
    pub fn memoria_pct(&self) -> Option<f32> {
        (self.memoria_total > 0)
            .then(|| (self.memoria_usada.min(self.memoria_total) as f64 / self.memoria_total as f64 * 100.0) as f32)
    }
}

/// A gravidade de um percentual de uso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tom {
    Normal,
    Aviso,
    Critico,
}

/// Aviso a partir de 75%, crítico a partir de 90%.
pub fn tom_uso(pct: f32) -> Tom {
    if pct >= CRITICO {
        Tom::Critico
    } else if pct >= AVISO {
        Tom::Aviso
    } else {
        Tom::Normal
    }
}

/// Se o anel aparece: basta um dado, de memória ou de CPU.
pub fn mostrar_anel(memoria_pct: Option<f32>, cpu_pct: Option<f32>) -> bool {
    memoria_pct.is_some() || cpu_pct.is_some()
}

/// `bytes` em GB de 1024³, como no Gerenciador de Tarefas, com uma casa e vírgula: "15,9 GB".
pub fn formatar_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64).replace('.', ",")
}

/// A memória usada e a total: "8,9 GB de 15,9 GB".
pub fn formatar_memoria(usada: u64, total: u64) -> String {
    format!("{} de {}", formatar_gb(usada), formatar_gb(total))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANTES: (u64, u64, u64) = (1_000, 2_000, 500);

    /// A amostra que vem depois de `ANTES` com estes avanços; o do kernel já inclui o ocioso.
    fn depois(ocioso: u64, kernel: u64, usuario: u64) -> (u64, u64, u64) {
        (ANTES.0 + ocioso, ANTES.1 + kernel, ANTES.2 + usuario)
    }

    #[test]
    fn cpu_e_o_que_o_total_andou_menos_o_ocioso() {
        assert_eq!(cpu_entre(ANTES, depois(100, 100, 0)), Some(0.0));
        assert_eq!(cpu_entre(ANTES, depois(100, 150, 50)), Some(50.0));
        assert_eq!(cpu_entre(ANTES, depois(0, 60, 40)), Some(100.0));
        // O ocioso não é somado de novo ao total: somado, daria 14% em vez de 25%.
        assert_eq!(cpu_entre(ANTES, depois(75, 80, 20)), Some(25.0));
        assert_eq!(cpu_entre(ANTES, depois(101, 100, 0)), Some(0.0), "ocioso acima do total não fica negativo");
    }

    #[test]
    fn cpu_sem_total_ou_com_contador_que_volta_nao_tem_valor() {
        assert_eq!(cpu_entre(ANTES, ANTES), None);
        assert_eq!(cpu_entre(ANTES, depois(10, 0, 0)), None, "só o ocioso andou");
        for voltou in [(999, 2_100, 600), (1_010, 1_999, 600), (1_010, 2_100, 499), (0, 0, 0)] {
            assert_eq!(cpu_entre(ANTES, voltou), None, "{voltou:?}");
        }
        assert_eq!(cpu_entre((0, 0, 0), (0, u64::MAX, u64::MAX)), None, "soma que estoura");
    }

    #[test]
    fn tom_muda_em_75_e_em_90() {
        for (pct, tom) in [
            (0.0, Tom::Normal),
            (74.9, Tom::Normal),
            (75.0, Tom::Aviso),
            (89.9, Tom::Aviso),
            (90.0, Tom::Critico),
            (100.0, Tom::Critico),
        ] {
            assert_eq!(tom_uso(pct), tom, "{pct}%");
        }
    }

    #[test]
    fn anel_aparece_com_memoria_ou_cpu_conhecida() {
        let (baixo, critico) = (Some(10.0), Some(95.0));
        for (memoria, cpu, quer) in [
            (None, None, false),
            (baixo, None, true),
            (None, baixo, true),
            (baixo, baixo, true),
            (critico, critico, true),
        ] {
            assert_eq!(mostrar_anel(memoria, cpu), quer, "memória {memoria:?}, CPU {cpu:?}");
        }
    }

    #[test]
    fn memoria_em_percentual() {
        let com = |memoria_usada, memoria_total| {
            Recursos { nome: String::new(), nucleos: 1, memoria_total, memoria_usada, cpu: None }.memoria_pct()
        };
        assert_eq!(com(0, 0), None, "sem a leitura da memória");
        assert_eq!(com(0, 8), Some(0.0));
        assert_eq!(com(4, 8), Some(50.0));
        assert_eq!(com(9, 10), Some(90.0));
        assert_eq!(com(8, 8), Some(100.0));
        assert_eq!(com(9, 8), Some(100.0), "não passa de 100");
    }

    #[test]
    fn gigabytes_de_1024_com_virgula() {
        for (bytes, texto) in [
            (0, "0,0 GB"),
            (1, "0,0 GB"),
            (100 << 20, "0,1 GB"),
            (512 << 20, "0,5 GB"),
            (1 << 30, "1,0 GB"),
            (17_072_000_000, "15,9 GB"),
        ] {
            assert_eq!(formatar_gb(bytes), texto, "{bytes} bytes");
        }
        assert_eq!(formatar_memoria(9_556_000_000, 17_072_000_000), "8,9 GB de 15,9 GB");
        assert_eq!(formatar_memoria(0, 0), "0,0 GB de 0,0 GB");
    }

    /// Duas leituras da máquina de verdade. A saída (com `--nocapture`) não mostra o nome do computador.
    #[cfg(windows)]
    #[test]
    fn leitura_real_da_maquina() {
        let mut amostrador = AmostradorCpu::default();
        assert_eq!(Recursos::ler(&mut amostrador).cpu, None, "a primeira leitura não tem com o que comparar");
        std::thread::sleep(std::time::Duration::from_millis(200));
        let r = Recursos::ler(&mut amostrador);
        let cpu = r.cpu.expect("o Windows responde GetSystemTimes");
        println!(
            "nome preenchido: {}; núcleos: {}; memória: {} ({:?}%); CPU: {cpu:.1}%",
            !r.nome.is_empty(),
            r.nucleos,
            formatar_memoria(r.memoria_usada, r.memoria_total),
            r.memoria_pct(),
        );
        assert!((0.0..=100.0).contains(&cpu), "{cpu}");
        assert!(r.memoria_total > 0 && r.memoria_usada <= r.memoria_total, "{} de {}", r.memoria_usada, r.memoria_total);
        assert!(!r.nome.is_empty(), "nome do computador vazio");
        assert!(r.nucleos >= 1);
    }
}
