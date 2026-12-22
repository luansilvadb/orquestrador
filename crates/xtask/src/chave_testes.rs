//! A senha da chave, no mundo falso de `publicar`. O assinador falso só abre com `Falso::senha`.
use super::*;
use crate::publicar::testes::{com, falso, Falso, Mudanca};

const CERTA: &str = "senha CERTA 1";

fn com_senha(digitadas: &[&str]) -> Falso {
    let digitadas = digitadas.iter().map(|d| d.to_string()).collect();
    com(|f| (f.senha, f.digitadas) = (CERTA.into(), digitadas))
}

/// Os comandos que receberam a variável, sem repetir.
fn quem_recebeu(f: &Falso, nome: &str) -> Vec<String> {
    let mut quem: Vec<String> = f.envs.iter().filter(|e| e.1 == nome).map(|e| e.0.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect();
    quem.dedup();
    quem
}

/// Nada do que foi para a tela ou para uma linha de comando traz `segredo`.
fn nao_vaza(f: &Falso, fim: &R<String>, segredo: &str) {
    let fim = fim.as_ref().unwrap_or_else(|e| e);
    assert!(!f.linhas.iter().chain(&f.falas).chain(&f.perguntas).chain([fim]).any(|t| t.contains(segredo)));
}

#[test]
fn publicar_pede_a_senha_antes_dos_testes_e_so_a_entrega_a_quem_assina() {
    let mut f = com_senha(&[CERTA]);
    let fim = f.rodar(&[]);
    assert!(fim.is_ok(), "{fim:?}");
    assert_eq!(f.perguntas, ["Senha da chave de assinatura: "]);
    assert!(f.ultima_posicao("assinador.exe abre") < f.posicao("cargo test"), "errar a senha não pode custar os testes");
    assert_eq!(quem_recebeu(&f, SENHA), ["orquestrador-assinador.exe abre", "pwsh -NoProfile"]);
    assert_eq!(f.envs.iter().rfind(|e| e.1 == SENHA).unwrap().2, CERTA);
    assert!(!f.disse("sem senha"));
    nao_vaza(&f, &fim, CERTA);
}

#[test]
fn senha_errada_se_repete_ate_tres_vezes_e_nao_altera_nada() {
    let mut f = com_senha(&["errada-1", CERTA]);
    f.rodar(&["--ensaio"]).unwrap();
    assert_eq!(f.perguntas.len(), 2);

    let mut f = com_senha(&["errada-1", "errada-2", "errada-3", CERTA]);
    let fim = f.rodar(&[]);
    assert!(fim.as_ref().unwrap_err().contains("não abriu em 3 tentativas"), "{fim:?}");
    assert_eq!((f.perguntas.len(), f.contando("cargo test"), f.alteracoes().len()), (3, 0, 0));
    for digitada in ["errada-1", "errada-2", "errada-3"] {
        nao_vaza(&f, &fim, digitada);
    }
}

#[test]
fn a_variavel_vale_no_lugar_do_teclado() {
    let mut f = com_senha(&[]);
    f.senha_env = Some(CERTA.into());
    let fim = f.rodar(&[]);
    assert!(fim.is_ok(), "{fim:?}");
    assert_eq!(f.perguntas.len(), 0);
    nao_vaza(&f, &fim, CERTA);

    // Errada, não cai para o teclado: quem a definiu espera que ela valha.
    let mut f = com_senha(&[CERTA]);
    f.senha_env = Some("outra-senha".into());
    let fim = f.rodar(&[]);
    assert!(fim.as_ref().unwrap_err().contains("A senha de ORQ_CHAVE_SENHA não abre"), "{fim:?}");
    assert_eq!((f.perguntas.len(), f.contando("cargo test")), (0, 0));
    nao_vaza(&f, &fim, "outra-senha");
}

/// É o caso de hoje: publica sem perguntar nada, mas avisa.
#[test]
fn chave_sem_senha_publica_com_aviso() {
    let mut f = falso();
    f.senha_env = Some("sobra de outra chave".into());
    f.rodar(&[]).unwrap();
    assert!(f.perguntas.is_empty() && f.disse("AVISO: a chave de assinatura está sem senha") && f.disse("release senha-da-chave"));
    assert!(f.envs.iter().filter(|e| e.1 == SENHA).all(|e| e.2.is_empty()));
}

#[test]
fn sem_terminal_ou_com_a_chave_estragada_para_antes_dos_testes() {
    // O falso não tem mais o que digitar: é o erro de quem não tem terminal.
    let mut f = com_senha(&[]);
    assert!(f.rodar(&[]).unwrap_err().contains("sem terminal"));
    assert_eq!(f.contando("cargo test"), 0);
    let mut f = falso();
    f.falhar("assinador.exe abre", 1);
    let e = f.rodar(&[]).unwrap_err();
    assert!(e.contains("falha simulada") && e.contains("restaure-a do backup"), "{e}");
    assert_eq!(f.contando("cargo test"), 0);
}

fn trocar(f: &mut Falso) -> R<String> {
    let pc = f.pc();
    trocar_senha(f, &pc)
}

#[test]
fn senha_da_chave_poe_e_troca() {
    // Sem senha, não pergunta a atual.
    let mut f = com(|f| f.digitadas = vec!["nova-1".into(), "nova-1".into()]);
    let fim = trocar(&mut f);
    assert!(fim.as_ref().is_ok_and(|t| t.contains("Refaça o backup") && t.contains("orquestrador-updater.key")), "{fim:?}");
    assert_eq!((f.perguntas.join("|"), f.senha.as_str()), ("Senha nova: |Senha nova, de novo: ".into(), "nova-1"));
    nao_vaza(&f, &fim, "nova-1");

    f.perguntas.clear();
    f.digitadas = ["nova-1", "nova-2", "nova-2"].map(String::from).into();
    trocar(&mut f).unwrap();
    assert_eq!((f.perguntas.len(), f.senha.as_str()), (3, "nova-2"));
    assert_eq!(quem_recebeu(&f, SENHA_NOVA), ["orquestrador-assinador.exe senha"]);
}

#[test]
fn senha_da_chave_nao_troca_na_duvida() {
    let mudancas: [(Mudanca, &str); 4] = [
        (|f| f.digitadas = vec!["a1".into(), "a2".into()], "não são iguais"),
        (|f| f.digitadas = vec![String::new()], "está vazia"),
        (|f| f.chave_env = Some(STANDARD.encode("untrusted comment: x\ny\n")), "não há onde guardá-la"),
        (|f| f.falhar("assinador.exe senha", 1), "falha simulada"),
    ];
    for (mudar, motivo) in mudancas {
        let mut f = com(|f| f.digitadas = vec!["n".into(), "n".into()]);
        mudar(&mut f);
        let e = trocar(&mut f).unwrap_err();
        assert!(e.contains(motivo), "{motivo}: {e}");
        assert_eq!(f.senha, "", "{motivo}");
    }
}
