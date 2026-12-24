//! A tela desenhada, com projetos em disco. Nenhum teste roda uma ferramenta de verdade: os de Go não pedem nenhuma, e o de
//! Rust põe uma resposta pronta no lugar.
use super::*;
use gpui_kit::base::test_support::texts;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{ElementId, Entity, TestAppContext, VisualTestContext};
use orquestrador_core::ide::saude::Lugar;
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};

const DENSA: &str = "app/densa.go";
const SOMA: &str = "func Soma(a, b, c, d int) int {\n\treturn a + b + c + d + 1 + 2 + 3\n}\n";

/// Uma pasta de projeto que some quando o teste acaba.
struct Projeto(PathBuf);

impl Drop for Projeto {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Projeto {
    fn novo(tag: &str, arquivos: &[(&str, &str)]) -> Projeto {
        let raiz = std::env::temp_dir().join(format!("orq-saude-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(&raiz).expect("criar");
        let projeto = Projeto(raiz);
        for (arquivo, texto) in arquivos {
            projeto.escrever(arquivo, texto);
        }
        projeto
    }

    /// Um projeto de Go com uma função repetida e uma densa.
    fn sujo(tag: &str) -> Projeto {
        Projeto::novo(tag, &[(DENSA, &densa(20)), ("a/a.go", &format!("package a\n{SOMA}")), ("b/b.go", &format!("package b\n{SOMA}"))])
    }

    fn escrever(&self, caminho: &str, texto: &str) {
        let arquivo = self.0.join(caminho);
        std::fs::create_dir_all(arquivo.parent().expect("pasta")).expect("criar");
        std::fs::write(arquivo, texto).expect("gravar");
    }
}

/// Um arquivo com uma função de `n` decisões.
fn densa(n: usize) -> String {
    format!("package app\nfunc Densa(x int) int {{\n{}\treturn x\n}}\n", "\tif x > 1 {\n\t\tx--\n\t}\n".repeat(n))
}

type Eventos = Rc<RefCell<Vec<EventoSaude>>>;

/// A tela do projeto, ainda sem `definir_ativa`.
fn criar<'a>(projeto: &Projeto, cx: &'a mut TestAppContext) -> (Entity<TelaSaude>, Eventos, &'a mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tema::aplicar(cx);
    });
    let raiz = projeto.0.clone();
    let (tela, vcx) = cx.add_window_view(|_, cx| TelaSaude::new(raiz, cx));
    let eventos = Eventos::default();
    let e = eventos.clone();
    vcx.update(|_, cx| cx.subscribe(&tela, move |_, ev: &EventoSaude, _| e.borrow_mut().push(ev.clone())).detach());
    (tela, eventos, vcx)
}

/// A tela com a rota aberta e a primeira análise feita.
fn montar<'a>(projeto: &Projeto, cx: &'a mut TestAppContext) -> (Entity<TelaSaude>, Eventos, &'a mut VisualTestContext) {
    let (tela, eventos, vcx) = criar(projeto, cx);
    ativar(&tela, vcx, true, true);
    (tela, eventos, vcx)
}

fn ativar(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext, projeto_ativo: bool, rota_aberta: bool) {
    vcx.update(|w, cx| tela.update(cx, |t, cx| t.definir_ativa(projeto_ativo, rota_aberta, w, cx)));
    desenhar(vcx);
}

/// Deixa a rodada em curso acabar e redesenha.
fn desenhar(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|w, cx| w.draw(cx).clear(cx));
}

/// Uma rodada já, até o fim.
fn cutucar(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| tela.read(cx).cutucar());
    desenhar(vcx);
}

/// Deixa passar mais que o intervalo sem foco, cutuca e espera o que tiver começado.
fn passar_o_tempo(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(SEM_FOCO * 2);
    desenhar(vcx);
    cutucar(tela, vcx);
}

fn clicar(vcx: &mut VisualTestContext, id: impl Into<ElementId>) {
    let id = id.into();
    vcx.update(|w, cx| w.click(id, cx));
    desenhar(vcx);
}

/// Se todos estes textos foram desenhados. O coletor guarda também os dos quadros passados.
fn desenhou(vcx: &mut VisualTestContext, esperados: &[&str]) -> bool {
    let vistos: Vec<String> = vcx.update(|w, _| texts(w).into_iter().map(|t| t.text().to_string()).collect());
    esperados.iter().all(|e| vistos.iter().any(|v| v == e))
}

fn ha(vcx: &mut VisualTestContext, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    vcx.update(|w, _| w.try_find(id).is_some())
}

fn nomes(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|_, cx| tela.read(cx).itens.iter().map(|i| i.nome.clone()).collect())
}

const EM_GO: &str = "APAGAR em Go não verificado: falta o go.mod.";

#[gpui_kit::test]
fn a_lista_mostra_cada_etapa_com_uma_linha_por_tarefa(cx: &mut TestAppContext) {
    let projeto = Projeto::sujo("lista");
    let (_, eventos, vcx) = montar(&projeto, cx);
    let esperado = ["JUNTAR 1", "Soma ×2", "a.go:2, b.go:2", "SIMPLIFICAR 1", "Densa", "densa.go:2 · complexidade 21, meta abaixo de 15", EM_GO];
    assert!(desenhou(vcx, &esperado));

    clicar(vcx, ("saude-item", 1_usize));
    assert_eq!(*eventos.borrow(), [EventoSaude::AbrirArquivo { caminho: DENSA.into(), linha: 2, permanente: false }]);
}

/// O painel é estreito e o texto da linha, comprido: quem encolhe é o texto, e o botão fica à vista.
#[gpui_kit::test]
fn o_botao_de_copiar_cabe_no_painel_estreito(cx: &mut TestAppContext) {
    let projeto = Projeto::sujo("estreito");
    let (_, _, vcx) = montar(&projeto, cx);
    vcx.simulate_resize(gpui_kit::size(px(200.), px(400.)));
    desenhar(vcx);
    let direita = vcx.update(|w, _| w.find(("saude-copiar", 1_usize)).bounds().right());
    assert!(direita <= px(200.), "o botão acaba em {direita:?}");
}

#[gpui_kit::test]
fn copiar_leva_uma_tarefa_ou_todas_e_nao_abre_o_arquivo(cx: &mut TestAppContext) {
    let projeto = Projeto::sujo("copiar");
    let (_, eventos, vcx) = montar(&projeto, cx);
    clicar(vcx, ("saude-copiar", 1_usize));
    clicar(vcx, "saude-tudo");
    let eventos = eventos.borrow();
    let [EventoSaude::Copiar { texto: uma, partida }, EventoSaude::Copiar { texto: todas, .. }] = &eventos[..] else { panic!("{eventos:?}") };
    let densa = "SIMPLIFICAR  Densa · app/densa.go:2 · complexidade 21, meta abaixo de 15\n";
    assert!(uma.ends_with(&format!("\n\n{densa}")), "{uma}");
    assert!(todas.ends_with(&format!("\n\nJUNTAR       Soma ×2 · a/a.go:2, b/b.go:2\n{densa}")), "{todas}");
    assert_eq!((partida.copiados.len(), partida.todos.len(), partida.decisoes), (1, 2, 20));
}

#[gpui_kit::test]
fn a_tarefa_feita_sai_sozinha_ate_nao_sobrar_nada(cx: &mut TestAppContext) {
    let projeto = Projeto::sujo("sai");
    let (tela, _, vcx) = montar(&projeto, cx);
    assert_eq!(nomes(&tela, vcx), ["Soma", "Densa"]);
    projeto.escrever("b/b.go", "package b\n");
    cutucar(&tela, vcx);
    assert_eq!(nomes(&tela, vcx), ["Densa"]);
    projeto.escrever(DENSA, &densa(3));
    cutucar(&tela, vcx);
    assert!(nomes(&tela, vcx).is_empty() && desenhou(vcx, &[logica::LIMPO, EM_GO]));
    assert!(!ha(vcx, ("saude-item", 0_usize)) && !ha(vcx, "saude-tudo"), "sem nada a copiar, sem botão");
}

#[gpui_kit::test]
fn so_analisa_com_a_rota_aberta_e_descarta_ao_trocar_de_projeto(cx: &mut TestAppContext) {
    let projeto = Projeto::sujo("rota");
    let (tela, _, vcx) = criar(&projeto, cx);
    let nada = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            t.resultado.is_none() && t.analisador.is_none() && t.andamento.is_none() && t.itens.is_empty()
        })
    };
    ativar(&tela, vcx, true, false);
    passar_o_tempo(&tela, vcx);
    assert!(nada(vcx), "rota fechada");
    ativar(&tela, vcx, true, true);
    assert_eq!(nomes(&tela, vcx).len(), 2);

    // Fechada, o que mudou não é lido; aberta de novo, é na hora.
    ativar(&tela, vcx, true, false);
    projeto.escrever("b/b.go", "package b\n");
    passar_o_tempo(&tela, vcx);
    assert_eq!(nomes(&tela, vcx).len(), 2);
    ativar(&tela, vcx, true, true);
    assert_eq!(nomes(&tela, vcx), ["Densa"]);

    ativar(&tela, vcx, false, false);
    assert!(nada(vcx), "projeto trocado");
}

#[gpui_kit::test]
fn sem_codigo_conhecido_e_com_erro_a_tela_diz_por_que(cx: &mut TestAppContext) {
    let projeto = Projeto::novo("python", &[("a.py", "print(1)\n")]);
    let (tela, _, vcx) = montar(&projeto, cx);
    assert!(desenhou(vcx, &[logica::NAO_SUPORTADA]) && !desenhou(vcx, &[logica::LIMPO]));
    std::fs::remove_dir_all(&projeto.0).expect("apagar");
    cutucar(&tela, vcx);
    let erro = vcx.update(|_, cx| tela.read(cx).erro.clone()).expect("a pasta não existe mais");
    assert!(desenhou(vcx, &[&erro]));
}

/// A ferramenta roda à parte, na primeira vez e quando o código muda; o que ela acha entra na lista na ordem das etapas.
#[gpui_kit::test]
fn a_ferramenta_roda_sozinha_e_so_quando_o_codigo_muda(cx: &mut TestAppContext) {
    let projeto = Projeto::novo("ferramenta", &[("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/main.rs", "fn main() {}\nfn morta() {}\n")]);
    let (tela, eventos, vcx) = criar(&projeto, cx);
    let vezes = Arc::new(AtomicUsize::new(0));
    let conta = vezes.clone();
    let responder = move |ferramenta: Ferramenta, _: &Path, arquivos: &[String]| {
        assert_eq!(arquivos, ["Cargo.toml", "src/main.rs"]);
        let item = |etapa, nome: &str, linha| {
            let lugares = vec![Lugar { arquivo: "src/main.rs".into(), linha }];
            Item { etapa, nome: nome.into(), lugares, nota: String::new(), ferramenta: Some(ferramenta) }
        };
        if ferramenta == Ferramenta::Rustc {
            // A que o motor também acha é uma linha só.
            return Ok(vec![item(Etapa::Apagar, "morta", 2), item(Etapa::Apagar, "escondida", 9)]);
        }
        if conta.fetch_add(1, Ordering::Relaxed) == 1 {
            return Err("o projeto não compila".to_string());
        }
        Ok(vec![item(Etapa::Polir, "a → b", 1)])
    };
    vcx.update(|_, cx| tela.update(cx, |t, _| t.rodar = Arc::new(responder)));
    let rodadas = || vezes.load(Ordering::Relaxed);
    ativar(&tela, vcx, true, true);
    assert_eq!((nomes(&tela, vcx), rodadas()), (["morta", "escondida", "a → b"].map(String::from).to_vec(), 1));
    passar_o_tempo(&tela, vcx);
    assert_eq!(rodadas(), 1, "nada mudou");
    clicar(vcx, "saude-tudo");
    let copiado = eventos.borrow().last().cloned();
    assert!(matches!(&copiado, Some(EventoSaude::Copiar { partida, .. }) if partida.verificadas == [Ferramenta::Rustc, Ferramenta::Clippy]), "{copiado:?}");

    // Mudou: espera parar de mudar, e o motivo da falha vai para baixo da lista.
    projeto.escrever("src/main.rs", "fn main() { ;\n}\n");
    cutucar(&tela, vcx);
    cutucar(&tela, vcx);
    assert_eq!((nomes(&tela, vcx), rodadas()), (["morta", "escondida"].map(String::from).to_vec(), 2));
    assert!(desenhou(vcx, &["POLIR em Rust não verificado: o projeto não compila."]));

    // Reabrir a rota tenta de novo o que falhou.
    ativar(&tela, vcx, true, false);
    ativar(&tela, vcx, true, true);
    assert_eq!((nomes(&tela, vcx), rodadas()), (["morta", "escondida", "a → b"].map(String::from).to_vec(), 3));
}
