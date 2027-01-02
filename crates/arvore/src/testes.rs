//! Testes da árvore numa janela de teste do Kit com o core numa pasta temporária de verdade. Excluir manda os arquivos temporários à Lixeira. Recortar,
//! copiar e colar usam o clipboard de arquivos do Windows de verdade: cada teste que o confere o usa sozinho (ver
//! [`clipboard::sozinho`]), guarda o conteúdo do usuário e devolve no fim.
use crate::{EventoArvore, Explorador};
use gpui_kit::base::Root;
use orquestrador_core::ide::files::{Exclusao, Falha};
use orquestrador_ui::tema::cor;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AppContext, Bounds, Entity, Point, SharedString, TestAppContext, VisualTestContext, WindowBounds,
    WindowHandle, WindowOptions,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("orq-arvore-teste-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Tenta de novo uma vez: com a máquina no limite, o Windows às vezes não abre por um instante uma pasta que existe, e o
/// `create_dir_all` falha por ela já existir.
fn arquivo(raiz: &Path, rel: &str, texto: &str) {
    let p = raiz.join(rel);
    let gravar = || std::fs::create_dir_all(p.parent().unwrap()).and_then(|()| std::fs::write(&p, texto));
    gravar()
        .or_else(|_| {
            std::thread::sleep(Duration::from_millis(100));
            gravar()
        })
        .unwrap();
}

/// A árvore de exemplo, sem Git.
fn exemplo(raiz: &Path) {
    for rel in [
        ".gitignore", "README.md", "debug.log", "package.json", "assets/logo.png", "dados/exportacao.json",
        "docs/design-system.md", "docs/rascunho-painel.md", "docs/apagado.md", "docs/visual-comparador.md",
        "src/App.tsx", "src/main.tsx", "src/lib/utils.ts", "dist/index.js",
    ] {
        arquivo(raiz, rel, rel);
    }
    std::fs::create_dir_all(raiz.join("tests")).unwrap();
}

struct Mesa {
    janela: WindowHandle<Root>,
    arvore: Entity<Explorador>,
    eventos: Rc<RefCell<Vec<EventoArvore>>>,
    cx: VisualTestContext,
    /// A vez no clipboard, junto com os outros testes. `None` em quem já o usa sozinho.
    _vez: Option<clipboard::Junto>,
}

fn montar(cx: &mut TestAppContext, raiz: &Path) -> Mesa {
    let vez = clipboard::junto();
    let mut m = montar_sem_pedir_a_vez(cx, raiz);
    m._vez = Some(vez);
    m
}

/// Para o teste que confere o clipboard e já o usa sozinho: pedir a vez de novo travaria o teste nele mesmo.
fn montar_sozinho(cx: &mut TestAppContext, raiz: &Path, _vez: &clipboard::Sozinho) -> Mesa {
    montar_sem_pedir_a_vez(cx, raiz)
}

fn montar_sem_pedir_a_vez(cx: &mut TestAppContext, raiz: &Path) -> Mesa {
    let raiz = raiz.to_path_buf();
    let (janela, arvore) = cx.update(|cx| {
        gpui_kit::init(cx);
        orquestrador_ui::tema::aplicar(cx);
        let opcoes = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(700.), px(600.)) })),
            ..Default::default()
        };
        let (janela, a) =
            gpui_kit::open_window(opcoes, cx, |window, cx| cx.new(|cx| Explorador::new(raiz, "exemplo", window, cx))).unwrap();
        (janela.downcast::<Root>().unwrap(), a)
    });
    let eventos = Rc::new(RefCell::new(Vec::new()));
    let e = eventos.clone();
    cx.update(|cx| {
        cx.subscribe(&arvore, move |_, ev: &EventoArvore, _| e.borrow_mut().push(ev.clone())).detach();
    });
    let vcx = VisualTestContext::from_window(janela.into(), cx);
    let mut m = Mesa { janela, arvore, eventos, cx: vcx, _vez: None };
    m.esperar();
    m
}

impl Mesa {
    /// Deixa o relógio da atualização correr e os pedidos ao core terminarem.
    fn esperar(&mut self) {
        for _ in 0..3 {
            self.cx.executor().advance_clock(Duration::from_millis(200));
            self.cx.run_until_parked();
            // O core roda de verdade (disco e `git`): dá tempo ao trabalho fora do executor.
            std::thread::sleep(Duration::from_millis(30));
            self.cx.run_until_parked();
        }
    }

    fn janela<R>(&mut self, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R) -> R {
        self.cx.update_window(self.janela.into(), |_, window, cx| f(window, cx)).unwrap()
    }

    fn id(caminho: &str) -> SharedString {
        format!("arvore-linha-{caminho}").into()
    }

    fn tem(&mut self, caminho: &str) -> bool {
        let id = Self::id(caminho);
        self.janela(|w, cx| {
            w.render_frame(cx);
            w.try_find(id).is_some()
        })
    }

    fn clicar(&mut self, caminho: &str) {
        let id = Self::id(caminho);
        self.janela(|w, cx| w.click(id, cx));
        self.esperar();
    }

    fn clicar_com(&mut self, caminho: &str, m: gpui_kit::Modifiers) {
        let id = Self::id(caminho);
        self.janela(|w, cx| w.click_with_modifiers(id, m, cx));
        self.esperar();
    }

    fn clicar_id(&mut self, id: &str) {
        let id = SharedString::from(id.to_string());
        self.janela(|w, cx| w.click(id, cx));
        self.esperar();
    }

    fn direito(&mut self, caminho: &str) {
        let id = Self::id(caminho);
        self.janela(|w, cx| w.right_click(id, cx));
        self.esperar();
    }

    fn menu(&mut self, rotulo: &str) {
        self.clicar_id(&format!("arvore-menu-{rotulo}"));
    }

    fn tecla(&mut self, k: &str) {
        self.janela(|w, cx| w.press(k, cx));
        self.esperar();
    }

    fn digitar(&mut self, texto: &str) {
        self.janela(|w, cx| w.input(texto, cx));
        self.esperar();
    }

    /// Troca o texto todo do campo (o `fill` do Playwright).
    fn preencher(&mut self, texto: &str) {
        self.tecla("ctrl-a");
        self.tecla("backspace");
        self.digitar(texto);
    }

    fn ler<R>(&mut self, f: impl FnOnce(&mut Explorador, &mut gpui_kit::Context<Explorador>) -> R) -> R {
        let a = self.arvore.clone();
        self.cx.update(|_, cx| a.update(cx, f))
    }

    fn selecao(&mut self) -> Vec<String> {
        self.ler(|a, _| a.selecao().to_vec())
    }

    fn campo(&mut self) -> Option<(String, String)> {
        self.ler(|a, cx| a.estado_campo(cx))
    }

    fn erro_campo(&mut self) -> Option<String> {
        self.ler(|a, cx| a.motivo_campo(cx))
    }

    fn expandir(&mut self, pastas: &[&str]) {
        let p: Vec<String> = pastas.iter().map(|s| s.to_string()).collect();
        let a = self.arvore.clone();
        self.cx.update(|window, cx| a.update(cx, |a, cx| a.expandir(p, window, cx)));
        self.esperar();
    }

    fn focado(&mut self, dialogo: bool) -> bool {
        let a = self.arvore.clone();
        self.cx.update(|window, cx| {
            let a = a.read(cx);
            if dialogo { a.foco_no_dialogo(window) } else { a.foco_no_painel(window) }
        })
    }

    fn eventos(&mut self) -> Vec<EventoArvore> {
        std::mem::take(&mut *self.eventos.borrow_mut())
    }
}

/// Abre a pasta sem compartilhar: ela continua lá, mas ninguém lê o que tem dentro até soltar.
fn travar_pasta(p: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new().read(true).share_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(p).unwrap()
}

/// Abre o arquivo sem compartilhar: mover ou apagar falha até soltar.
fn travar(p: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(p).unwrap()
}

fn mods(ctrl: bool, shift: bool) -> gpui_kit::Modifiers {
    gpui_kit::Modifiers { control: ctrl, shift, ..Default::default() }
}

#[gpui_kit::test]
fn clique_vazio_limpa_selecao_e_ctrl_a_inclui_linhas_virtuais(cx: &mut TestAppContext) {
    let tmp = Tmp::new("ctrl-a");
    exemplo(&tmp.0);
    for i in 0..180 {
        arquivo(&tmp.0, &format!("grande/item-{i:03}.md"), &format!("{i}\n"));
    }
    let mut m = montar(cx, &tmp.0);
    assert!(m.tem("grande"));
    m.clicar("README.md");
    assert_eq!(m.selecao(), ["README.md"]);
    assert!(matches!(m.eventos().last(), Some(EventoArvore::Abrir { fixo: false, .. })), "clique simples abre prévia");
    // Clique na área vazia (abaixo das linhas): foca o painel e limpa a seleção.
    m.janela(|w, cx| w.click_at("arvore-painel", gpui_kit::point(px(10.), px(520.)), cx));
    m.esperar();
    assert!(m.selecao().is_empty(), "vazio limpa a seleção");
    m.tecla("ctrl-a");
    assert!(m.selecao().contains(&"grande".to_string()), "pasta fechada entra na seleção");
    assert!(!m.selecao().iter().any(|s| s.starts_with("grande/")), "descendente fechado fica fora");
    m.expandir(&["docs", "grande"]);
    // Com a lista cheia não sobra área vazia à vista: o evento vai direto ao painel.
    let a = m.arvore.clone();
    m.cx.update(|window, cx| a.update(cx, |a, cx| a.clique_vazio(window, cx)));
    m.esperar();
    assert!(m.selecao().is_empty());
    m.tecla("ctrl-a");
    let s = m.selecao();
    assert!(s.contains(&"docs".to_string()) && s.contains(&"grande".to_string()));
    assert!(s.contains(&"grande/item-179.md".to_string()), "linha virtual (fora da tela) também selecionada");
    assert!(!m.tem("grande/item-179.md"), "último arquivo fora da tela não é desenhado");
    m.tecla("end");
    assert!(m.tem("grande/item-179.md") && m.tem("README.md"), "End rola até o fim da lista");
    m.clicar("grande/item-179.md");
    m.tecla("ctrl-a");
    assert!(m.selecao().contains(&"grande/item-179.md".to_string()), "Ctrl+A também vale com o cursor na linha");
    m.clicar("grande/item-179.md");
    m.tecla("f2");
    assert_eq!(m.campo().map(|c| c.0), Some("item-179.md".into()));
    m.preencher("outro-nome.md");
    m.tecla("ctrl-a");
    assert_eq!(m.campo().unwrap().1, "outro-nome.md", "campo conserva Ctrl+A de texto");
    m.tecla("escape");
    assert!(m.campo().is_none());
}

#[gpui_kit::test]
fn criar_na_pasta_renomear_pasta_e_excluir_cancelado(cx: &mut TestAppContext) {
    let tmp = Tmp::new("criar");
    exemplo(&tmp.0);
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["docs"]);
    m.direito("docs");
    m.menu("Nova Pasta...");
    assert_eq!(m.campo().map(|c| c.0), Some(String::new()), "o campo aparece na árvore, sem diálogo");
    m.tecla("escape");
    assert!(m.campo().is_none(), "Esc cancela");
    m.direito("docs");
    m.menu("Nova Pasta...");
    m.digitar("a:b");
    assert!(m.erro_campo().unwrap().contains("caractere que o Windows não aceita"));
    m.preencher("projeto");
    assert_eq!(m.erro_campo(), None, "nome válido tira o motivo");
    m.tecla("enter");
    assert!(tmp.0.join("docs/projeto").is_dir());
    assert!(m.tem("docs/projeto"));
    m.direito("docs/projeto");
    m.menu("Novo Arquivo...");
    m.digitar("marcador.md");
    m.tecla("enter");
    assert!(tmp.0.join("docs/projeto/marcador.md").is_file());
    assert!(m.tem("docs/projeto/marcador.md"));
    assert!(m.eventos().contains(&EventoArvore::Abrir { caminho: "docs/projeto/marcador.md".into(), fixo: true, ao_lado: false }));

    // Renomear a pasta: o evento leva a bancada a trocar o caminho das abas e dos rascunhos.
    m.direito("docs/projeto");
    m.menu("Renomear...");
    assert_eq!(m.campo().unwrap().1, "projeto", "pasta: o nome inteiro selecionado");
    m.preencher("projeto-novo");
    m.tecla("enter");
    assert!(tmp.0.join("docs/projeto-novo/marcador.md").is_file());
    assert!(m.tem("docs/projeto-novo/marcador.md"), "a pasta renomeada continua aberta");
    assert!(!m.tem("docs/projeto"));
    assert!(m.eventos().contains(&EventoArvore::Renomeado { de: "docs/projeto".into(), para: "docs/projeto-novo".into() }));

    // Excluir cancelado: nada muda.
    m.ler(|a, _| a.definir_sujos(vec!["docs/projeto-novo/marcador.md".into()]));
    m.direito("docs/projeto-novo");
    m.menu("Excluir...");
    let (pergunta, aviso) = m.ler(|a, _| a.textos_dialogo()).unwrap();
    assert_eq!(pergunta, "Tem certeza de que deseja excluir 'projeto-novo' e o conteúdo dela?");
    assert!(aviso.unwrap().contains("Há alterações não salvas em um item: docs/projeto-novo"));
    m.clicar_id("arvore-excluir-cancelar");
    assert!(m.ler(|a, _| a.textos_dialogo()).is_none());
    assert!(tmp.0.join("docs/projeto-novo/marcador.md").is_file());
    assert!(m.tem("docs/projeto-novo/marcador.md"));
}

#[gpui_kit::test]
fn renomear_inline_seleciona_base_cancela_recusa_e_renomeia(cx: &mut TestAppContext) {
    let tmp = Tmp::new("renomear");
    exemplo(&tmp.0);
    arquivo(&tmp.0, "docs/ren-a.md", "A\n");
    arquivo(&tmp.0, "docs/ren-b.md", "B\n");
    arquivo(&tmp.0, "docs/.ren-oculto", "O\n");
    std::fs::create_dir_all(tmp.0.join("docs/rn-pasta")).unwrap();
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["docs"]);

    m.clicar("docs/ren-a.md");
    m.tecla("f2");
    assert_eq!(m.campo().unwrap().1, "ren-a", "seleção inicial: só o nome base");
    m.tecla("escape");
    assert!(m.campo().is_none());
    assert!(tmp.0.join("docs/ren-a.md").is_file(), "Esc não renomeia");
    assert!(m.focado(false), "o foco volta ao painel");

    m.direito("docs/ren-a.md");
    m.menu("Renomear...");
    assert_eq!(m.campo().unwrap().1, "ren-a", "o menu também seleciona o nome base");
    m.preencher("ren-b.md");
    assert!(m.erro_campo().unwrap().starts_with("Um arquivo ou pasta ren-b.md já existe nesta localização."));
    m.tecla("enter");
    assert!(m.campo().is_some(), "colisão não fecha o campo");
    assert_eq!(std::fs::read_to_string(tmp.0.join("docs/ren-a.md")).unwrap(), "A\n");
    assert_eq!(std::fs::read_to_string(tmp.0.join("docs/ren-b.md")).unwrap(), "B\n");
    m.preencher("a:b");
    assert!(m.erro_campo().unwrap().contains("caractere que o Windows não aceita"));
    m.tecla("enter");
    assert!(m.campo().is_some(), "nome inválido não fecha o campo");
    m.preencher(" ren-a2.md ");
    assert!(m.erro_campo().unwrap().contains("espaço, nem terminar com ponto"));
    m.tecla("enter");
    assert!(m.campo().is_some());
    assert!(tmp.0.join("docs/ren-a.md").is_file());
    m.tecla("escape");

    m.clicar("docs/ren-a.md");
    m.tecla("f2");
    m.preencher("ren-c.md");
    m.tecla("enter");
    assert!(tmp.0.join("docs/ren-c.md").is_file() && !tmp.0.join("docs/ren-a.md").exists());
    assert!(m.tem("docs/ren-c.md") && !m.tem("docs/ren-a.md"));
    assert_eq!(m.selecao(), ["docs/ren-c.md"], "o item renomeado fica selecionado");
    assert!(m.focado(false), "o foco volta à linha");

    m.clicar("docs/.ren-oculto");
    m.tecla("f2");
    assert_eq!(m.campo().unwrap().1, ".ren-oculto", "arquivo que começa com ponto: nome inteiro");
    m.tecla("escape");

    m.clicar("docs/rn-pasta");
    m.tecla("f2");
    assert_eq!(m.campo().unwrap().1, "rn-pasta");
    m.preencher("rn-nova");
    m.tecla("enter");
    assert!(m.tem("docs/rn-nova") && !m.tem("docs/rn-pasta"));
}

#[gpui_kit::test]
fn excluir_delete_e_menu_abrem_o_dialogo_com_foco_e_enter_confirma(cx: &mut TestAppContext) {
    let tmp = Tmp::new("excluir");
    exemplo(&tmp.0);
    arquivo(&tmp.0, "apagar-a.md", "A");
    arquivo(&tmp.0, "apagar-b.md", "B");
    let mut m = montar(cx, &tmp.0);
    for (nome, por_tecla) in [("apagar-a.md", true), ("apagar-b.md", false)] {
        m.clicar(nome);
        if por_tecla {
            m.tecla("delete");
        } else {
            m.direito(nome);
            m.menu("Excluir...");
        }
        let (pergunta, _) = m.ler(|a, _| a.textos_dialogo()).unwrap();
        assert_eq!(pergunta, format!("Tem certeza de que deseja excluir '{nome}'?"));
        assert!(m.focado(true), "foco no diálogo: Enter confirma");
        m.tecla("enter");
        assert!(m.ler(|a, _| a.textos_dialogo()).is_none());
        assert!(!tmp.0.join(nome).exists(), "foi para a Lixeira");
        assert!(!m.tem(nome));
        assert!(m.eventos().contains(&EventoArvore::Excluidos(vec![nome.into()])));
    }
}

#[gpui_kit::test]
fn a_lista_do_dialogo_de_excluir_tem_barra(cx: &mut TestAppContext) {
    let tmp = Tmp::new("barra-excluir");
    for i in 0..15 {
        arquivo(&tmp.0, &format!("a{i:02}.txt"), "x");
    }
    let mut m = montar(cx, &tmp.0);
    let barras = |m: &mut Mesa| {
        m.janela(|w, cx| {
            w.render_frame(cx);
            w.render_frame(cx);
            let (escala, cor) = (w.scale_factor(), cor::barra_polegador());
            w.painted_quads()
                .into_iter()
                .filter(|q| q.background.as_solid().is_some_and(|c| (c.h, c.s, c.l, c.a) == (cor.h, cor.s, cor.l, cor.a)))
                .filter(|q| q.bounds.size.width.as_f32() / escala == 10.)
                .count()
        })
    };
    assert_eq!(barras(&mut m), 0, "os 15 cabem no Explorer");
    m.clicar("a00.txt");
    m.tecla("ctrl-a");
    m.tecla("delete");
    assert_eq!(barras(&mut m), 1, "a lista dos 15 itens do diálogo rola");
}

/// Ctrl+A sem cursor, com pasta aberta e uma pasta com `.git` dentro: tudo sai, e a pergunta conta só os itens de fora.
#[gpui_kit::test]
fn ctrl_a_e_delete_excluem_tudo(cx: &mut TestAppContext) {
    let tmp = Tmp::new("excluir-tudo");
    arquivo(&tmp.0, "pasta/a.md", "a");
    arquivo(&tmp.0, "repo/.git/config", "c");
    arquivo(&tmp.0, "solto.md", "s");
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["pasta"]);
    m.janela(|w, cx| w.click_at("arvore-painel", gpui_kit::point(px(10.), px(520.)), cx));
    m.esperar();
    m.tecla("ctrl-a");
    assert!(m.selecao().contains(&"pasta/a.md".to_string()));
    m.tecla("delete");
    let (pergunta, _) = m.ler(|a, _| a.textos_dialogo()).unwrap();
    assert!(pergunta.contains("os 3 arquivos/pastas"), "{pergunta}");
    m.tecla("enter");
    assert!(m.ler(|a, _| a.textos_dialogo()).is_none());
    for nome in ["pasta", "repo", "solto.md"] {
        assert!(!tmp.0.join(nome).exists(), "{nome}");
    }
}

/// O terminal imprimiu `src/x.md`, o disco tem `Src`, e a aba suja ficou com a caixa do terminal: excluir `Src` avisa que
/// a alteração se perde (o editor fecha essa aba).
#[gpui_kit::test]
fn excluir_pasta_com_aba_suja_em_outra_caixa_avisa(cx: &mut TestAppContext) {
    let tmp = Tmp::new("excluir-caixa");
    arquivo(&tmp.0, "Src/x.md", "x");
    let mut m = montar(cx, &tmp.0);
    m.ler(|a, _| a.definir_sujos(vec!["src/x.md".into()]));
    m.direito("Src");
    m.menu("Excluir...");
    let (_, aviso) = m.ler(|a, _| a.textos_dialogo()).unwrap();
    assert!(aviso.is_some_and(|a| a.contains("Há alterações não salvas em um item: Src")));
    m.clicar_id("arvore-excluir-cancelar");
    assert!(tmp.0.join("Src/x.md").is_file());
}

/// Aba aberta em `src/b.txt` e a pasta no disco é `Src`: mover `b.txt` para lá é recusado antes de mexer no disco.
#[gpui_kit::test]
fn mover_para_onde_ha_aba_em_outra_caixa_e_recusado(cx: &mut TestAppContext) {
    let tmp = Tmp::new("colisao-caixa");
    arquivo(&tmp.0, "b.txt", "b");
    arquivo(&tmp.0, "Src/a.txt", "a");
    let mut m = montar(cx, &tmp.0);
    m.ler(|a, _| a.definir_abas(vec!["src/b.txt".into()]));
    m.clicar("b.txt");
    m.janela(|w, cx| w.drag_to(Mesa::id("b.txt"), Mesa::id("Src"), cx));
    m.esperar();
    assert!(tmp.0.join("b.txt").is_file() && !tmp.0.join("Src/b.txt").exists(), "nada foi movido");
    assert!(!m.eventos().iter().any(|e| matches!(e, EventoArvore::Movidos(_))));
    let ultimo = m.cx.update(|_, cx| orquestrador_ui::avisos::visiveis(cx)).last().map(|a| a.titulo.to_string());
    assert_eq!(ultimo.as_deref(), Some("Feche a aba aberta em “Src/b.txt” antes de mover ou colar aqui."));
}

/// O que não coube na Lixeira só é apagado de vez no clique do botão próprio: Enter não basta, e Cancelar deixa como está.
#[gpui_kit::test]
fn excluir_de_vez_so_no_segundo_clique(cx: &mut TestAppContext) {
    let tmp = Tmp::new("excluir-de-vez");
    arquivo(&tmp.0, "grande.bin", "g");
    arquivo(&tmp.0, "preso.md", "p");
    let mut m = montar(cx, &tmp.0);
    let falha = |rel: &str, sem_lixeira| Falha { rel: rel.into(), motivo: "motivo".into(), sem_lixeira };
    for confirma in [false, true] {
        m.clicar("grande.bin");
        m.tecla("delete");
        let lote = Exclusao { done: vec![], falhas: vec![falha("preso.md", false), falha("grande.bin", true)] };
        m.ler(|a, cx| a.concluir_excluir(lote, false, cx));
        m.esperar();
        assert!(m.ler(|a, _| a.textos_dialogo()).unwrap().0.contains("'grande.bin' não cabe na Lixeira"));
        m.tecla("enter");
        assert!(tmp.0.join("grande.bin").exists());
        if !confirma {
            m.clicar_id("arvore-excluir-cancelar");
            assert!(tmp.0.join("grande.bin").exists() && m.ler(|a, _| a.textos_dialogo()).is_none());
            continue;
        }
        m.clicar_id("arvore-excluir-de-vez");
        assert!(!tmp.0.join("grande.bin").exists());
        assert!(tmp.0.join("preso.md").exists());
        // Sobra o outro que falhou, de volta à etapa da Lixeira.
        assert!(m.ler(|a, _| a.textos_dialogo()).unwrap().0.contains("excluir 'preso.md'"));
        m.clicar_id("arvore-excluir-confirmar");
        assert!(!tmp.0.join("preso.md").exists());
    }
}

#[gpui_kit::test]
fn selecao_shift_ctrl_e_arraste_move_com_reconciliacao(cx: &mut TestAppContext) {
    let tmp = Tmp::new("mover");
    exemplo(&tmp.0);
    for n in ["alfa", "beta", "delta", "gama"] {
        arquivo(&tmp.0, &format!("docs/{n}.md"), &n.to_uppercase());
    }
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["docs"]);
    m.clicar("docs/beta.md");
    m.clicar_com("docs/delta.md", mods(false, true));
    assert_eq!(m.selecao(), ["docs/beta.md", "docs/delta.md"], "Shift entre vizinhos pega só os dois");
    assert!(!m.selecao().contains(&"docs/alfa.md".to_string()));
    m.clicar_com("docs/delta.md", mods(true, false));
    assert_eq!(m.selecao(), ["docs/beta.md"], "Ctrl tira");
    m.clicar_com("docs/delta.md", mods(true, false));
    assert_eq!(m.selecao(), ["docs/beta.md", "docs/delta.md"], "Ctrl põe");
    assert!(!m.eventos().iter().any(|e| matches!(e, EventoArvore::Abrir { caminho, .. } if caminho == "docs/delta.md")), "Ctrl/Shift só selecionam");

    // Arraste da seleção para "dados": os dois vão, e a seleção acompanha.
    m.janela(|w, cx| w.drag_to(Mesa::id("docs/beta.md"), Mesa::id("dados"), cx));
    m.esperar();
    assert!(tmp.0.join("dados/beta.md").is_file() && tmp.0.join("dados/delta.md").is_file());
    assert!(!tmp.0.join("docs/beta.md").exists());
    assert!(!m.tem("docs/beta.md"));
    assert!(m.eventos().iter().any(|e| matches!(e, EventoArvore::Movidos(v) if v.len() == 2)));
    assert_eq!(m.selecao(), ["dados/beta.md", "dados/delta.md"]);
    assert!(m.tem("dados/beta.md"), "o destino abre");

    // Falha de I/O no meio do lote (gama travado por outro processo): alfa sai, gama fica, e a árvore reconcilia só o feito.
    let trava = travar(&tmp.0.join("docs/gama.md"));
    m.clicar("docs/alfa.md");
    m.clicar_com("docs/gama.md", mods(true, false));
    m.janela(|w, cx| w.drag_to(Mesa::id("docs/alfa.md"), Mesa::id("tests"), cx));
    m.esperar();
    drop(trava);
    assert!(tmp.0.join("tests/alfa.md").is_file(), "alfa foi feito");
    assert!(tmp.0.join("docs/gama.md").is_file() && !tmp.0.join("tests/gama.md").exists(), "gama (falhou) ficou");
    assert!(!m.tem("docs/alfa.md") && m.tem("docs/gama.md"));
    assert!(m.eventos().contains(&EventoArvore::Movidos(vec![orquestrador_core::ide::files::Moved { from: "docs/alfa.md".into(), to: "tests/alfa.md".into() }])));
    let ultimo = m.cx.update(|_, cx| orquestrador_ui::avisos::visiveis(cx)).last().map(|a| a.titulo.to_string()).unwrap();
    assert!(ultimo.ends_with("Antes disso, 1 item foi movido."), "{ultimo}");

    // Soltar na própria pasta é recusado sem mexer no disco.
    m.clicar("docs/gama.md");
    m.janela(|w, cx| w.drag_to(Mesa::id("docs/gama.md"), Mesa::id("docs/design-system.md"), cx));
    m.esperar();
    assert!(tmp.0.join("docs/gama.md").is_file());
}

#[gpui_kit::test]
fn barra_secao_ignorados_e_decoracoes(cx: &mut TestAppContext) {
    let tmp = Tmp::new("visual");
    exemplo(&tmp.0);
    std::fs::write(tmp.0.join(".gitignore"), "dist\n*.log\n").unwrap();
    let git = std::process::Command::new("git").args(["init", "-q"]).current_dir(&tmp.0).status();
    let mut m = montar(cx, &tmp.0);
    if git.is_ok_and(|s| s.success()) {
        let ignorados = m.ler(|a, _| {
            a.linhas().iter().filter(|l| l.entrada.as_ref().is_some_and(|e| e.ignored)).map(|l| l.chave.clone()).collect::<Vec<_>>()
        });
        assert_eq!(ignorados, ["dist", "debug.log"], "o .gitignore apaga dist e *.log");
    }
    // Recolher Tudo fecha as abertas.
    m.expandir(&["docs"]);
    assert!(m.tem("docs/apagado.md"));
    m.clicar_id("arvore-recolher");
    assert!(!m.tem("docs/apagado.md"));
    // Novo Arquivo da barra com a pasta docs selecionada: cria dentro dela.
    m.clicar("docs");
    m.clicar_id("arvore-novo-arquivo");
    m.digitar("pela-barra.md");
    m.tecla("enter");
    assert!(tmp.0.join("docs/pela-barra.md").is_file());
    assert!(m.tem("docs/pela-barra.md"));
    // A seção do projeto recolhe e reabre a árvore.
    m.clicar_id("arvore-secao");
    assert!(!m.tem("docs"));
    m.clicar_id("arvore-secao");
    assert!(m.tem("docs"));
}

#[gpui_kit::test]
fn pasta_grande_desenha_so_o_visivel_e_revelar_rola(cx: &mut TestAppContext) {
    let tmp = Tmp::new("grande");
    exemplo(&tmp.0);
    for i in 0..420 {
        arquivo(&tmp.0, &format!("grande/item-{i:03}.md"), "");
    }
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["grande"]);
    assert!(m.tem("grande/item-000.md"));
    assert!(!m.tem("grande/item-419.md"), "o fim da pasta não é desenhado");
    let desenhadas = m.janela(|w, cx| {
        w.render_frame(cx);
        (0..420).filter(|i| w.try_find(Mesa::id(&format!("grande/item-{i:03}.md"))).is_some()).count()
    });
    assert!(desenhadas < 100, "só as linhas à vista ({desenhadas})");
    m.clicar("grande/item-000.md");
    m.tecla("end");
    m.tecla("up");
    m.tecla("up");
    m.tecla("up");
    m.tecla("up");
    m.tecla("up");
    m.tecla("up");
    m.tecla("up");
    assert!(m.tem("grande/item-419.md"), "subindo da raiz, a seta entra no fim da pasta");
    m.tecla("home");
    assert!(!m.tem("grande/item-419.md"));
    let a = m.arvore.clone();
    m.cx.update(|window, cx| a.update(cx, |a, cx| a.revelar("grande/item-419.md".into(), window, cx)));
    m.esperar();
    assert!(m.tem("grande/item-419.md"), "Revelar rola até o item");
    assert_eq!(m.selecao(), ["grande/item-419.md"]);
}

/// A pasta que existe mas não se deixa ler por um instante continua aberta; a que saiu do disco fecha.
#[gpui_kit::test]
fn pasta_aberta_que_nao_se_le_por_um_instante_continua_aberta(cx: &mut TestAppContext) {
    let tmp = Tmp::new("presa");
    exemplo(&tmp.0);
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["docs"]);
    // A janela de teste não tem foco: a rodada é a de 10 s.
    let rodada = |m: &mut Mesa| {
        m.cx.executor().advance_clock(Duration::from_secs(11));
        m.esperar();
    };
    let presa = travar_pasta(&tmp.0.join("docs"));
    assert!(std::fs::read_dir(tmp.0.join("docs")).is_err(), "o teste não prendeu a pasta");
    rodada(&mut m);
    assert!(m.tem("docs/apagado.md"), "a pasta presa fechou sozinha");
    drop(presa);
    arquivo(&tmp.0, "docs/novo.md", "");
    rodada(&mut m);
    assert!(m.tem("docs/novo.md"), "solta, a pasta volta a ser lida");
    std::fs::remove_dir_all(tmp.0.join("docs")).unwrap();
    rodada(&mut m);
    assert!(!m.tem("docs") && !m.tem("docs/novo.md"), "a que saiu do disco sai da árvore");
}

#[gpui_kit::test]
fn falha_na_raiz_mostra_o_motivo_e_a_rodada_seguinte_recupera(cx: &mut TestAppContext) {
    let tmp = Tmp::new("falha");
    let raiz = tmp.0.join("projeto");
    exemplo(&raiz);
    let mut m = montar(cx, &raiz);
    assert!(m.tem("README.md"));
    let fora = tmp.0.join("fora");
    std::fs::rename(&raiz, &fora).unwrap();
    // A janela de teste não tem foco: a rodada é a de 10 s.
    m.cx.executor().advance_clock(Duration::from_secs(11));
    m.esperar();
    assert!(!m.ler(|a, _| a.erro().to_string()).is_empty(), "o motivo aparece");
    assert!(m.tem("README.md"), "a árvore anterior continua na tela");
    std::fs::rename(&fora, &raiz).unwrap();
    arquivo(&raiz, "novo-depois-da-falha.txt", "");
    m.cx.executor().advance_clock(Duration::from_secs(11));
    m.esperar();
    assert!(m.tem("novo-depois-da-falha.txt"));
    assert!(m.ler(|a, _| a.erro().is_empty()), "o erro some");
}

#[gpui_kit::test]
fn menus_da_raiz_e_de_varios_itens(cx: &mut TestAppContext) {
    let tmp = Tmp::new("menus");
    exemplo(&tmp.0);
    let mut m = montar(cx, &tmp.0);
    m.janela(|w, cx| w.click_with_options("arvore-painel", gpui_kit::test::ClickOptions::new().with_button(gpui_kit::MouseButton::Right).with_offset(gpui_kit::point(px(10.), px(520.))), cx));
    m.esperar();
    let rotulos = m.ler(|a, _| a.rotulos_menu());
    assert_eq!(
        rotulos,
        [
            "Novo Arquivo...", "Nova Pasta...", "-", "Revelar no Explorador de Arquivos", "Pesquisar no Projeto", "-",
            "Adicionar Pasta ao Chat", "Colar", "-", "Copiar o Caminho", "Copiar Caminho Relativo"
        ]
    );
    m.tecla("escape");
    m.ler(|a, _| a.definir_historico(true));
    m.clicar("README.md");
    m.clicar_com("package.json", mods(true, false));
    m.direito("package.json");
    let (rotulos, habilitados) = m.ler(|a, _| (a.rotulos_menu(), a.habilitados_menu()));
    assert!(rotulos.contains(&"Excluir 2 itens...".to_string()));
    assert!(rotulos.contains(&"Copiar Caminhos Relativos".to_string()));
    assert!(!habilitados.contains(&"Renomear...".to_string()), "vários itens: Renomear desabilitado");
    assert!(!habilitados.contains(&"Histórico Git".to_string()), "ação de um só item desabilitada");
    m.tecla("escape");
    m.clicar("README.md");
    m.direito("README.md");
    m.menu("Copiar Caminho Relativo");
    let texto = m.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(texto.as_deref(), Some("README.md"));
    assert_eq!(m.cx.update(|_, cx| orquestrador_ui::avisos::visiveis(cx)).last().map(|a| a.titulo.to_string()), Some("Caminho copiado".into()));
    m.direito("docs");
    m.menu("Localizar na Pasta...");
    assert!(m.eventos().contains(&EventoArvore::Pesquisar("docs".into())));
}

#[gpui_kit::test]
fn tab_leva_o_foco_para_a_arvore(cx: &mut TestAppContext) {
    let tmp = Tmp::new("tab");
    exemplo(&tmp.0);
    cx.update(crate::registrar_atalhos);
    let mut m = montar(cx, &tmp.0);
    m.janela(|w, cx| w.blur(cx));
    m.esperar();
    assert!(!m.focado(false));
    m.tecla("tab");
    assert!(m.focado(false), "Tab não chegou à árvore");
}

#[gpui_kit::test]
fn shift_f10_abre_o_menu_na_linha_focada(cx: &mut TestAppContext) {
    let tmp = Tmp::new("f10");
    exemplo(&tmp.0);
    let mut m = montar(cx, &tmp.0);
    m.expandir(&["docs"]);
    m.clicar("docs/rascunho-painel.md");
    m.tecla("shift-f10");
    let (posicao, linha) = m.ler(|a, _| (a.posicao_menu(), a.limites_linha("docs/rascunho-painel.md")));
    let linha = linha.expect("linha desenhada");
    let esperado = gpui_kit::point(linha.origin.x + px(24.), linha.origin.y + linha.size.height / 2.);
    assert_eq!(posicao, Some(esperado), "o menu do teclado sai a 24 px da esquerda, no meio da linha");
}

#[gpui_kit::test]
fn arraste_desenha_a_copia_da_linha_sob_o_ponteiro(cx: &mut TestAppContext) {
    let tmp = Tmp::new("copia");
    exemplo(&tmp.0);
    let mut m = montar(cx, &tmp.0);
    m.clicar("README.md");
    let linha = m.ler(|a, _| a.limites_linha("README.md")).expect("linha");
    let inicio = linha.origin + gpui_kit::point(px(40.), px(11.));
    let delta = gpui_kit::point(px(30.), px(90.));
    m.cx.simulate_mouse_down(inicio, gpui_kit::MouseButton::Left, Default::default());
    m.cx.simulate_mouse_move(inicio + gpui_kit::point(px(10.), px(30.)), Some(gpui_kit::MouseButton::Left), Default::default());
    m.cx.simulate_mouse_move(inicio + delta, Some(gpui_kit::MouseButton::Left), Default::default());
    m.cx.run_until_parked();
    let copia = m.cx.debug_bounds("arvore-arrasto").expect("sem imagem de arraste");
    assert_eq!(copia.size, linha.size, "a cópia tem o tamanho da linha");
    assert_eq!(copia.origin, linha.origin + delta, "a cópia acompanha o ponteiro no ponto em que foi agarrada");
    m.cx.simulate_mouse_up(inicio + delta, gpui_kit::MouseButton::Left, Default::default());
    m.esperar();
}

#[gpui_kit::test]
fn minimizada_para_a_atualizacao_e_restaurar_retoma(cx: &mut TestAppContext) {
    let tmp = Tmp::new("minimizada");
    exemplo(&tmp.0);
    let mut m = montar(cx, &tmp.0);
    crate::vista::MINIMIZADA_NO_TESTE.with(|c| c.set(true));
    m.esperar();
    assert!(m.ler(|a, _| a.rodadas_paradas()));
    arquivo(&tmp.0, "novo.txt", "x");
    for _ in 0..5 {
        m.cx.executor().advance_clock(Duration::from_secs(2));
        m.esperar();
    }
    assert!(!m.tem("novo.txt"), "minimizada não deveria reler");
    crate::vista::MINIMIZADA_NO_TESTE.with(|c| c.set(false));
    m.esperar();
    m.esperar();
    assert!(m.tem("novo.txt"), "restaurar relê na hora");
}

/// Guarda o clipboard do usuário (os formatos em memória global) e devolve tudo ao sair, mesmo com o teste falhando.
mod clipboard {
    use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError, ERROR_CLIPBOARD_NOT_OPEN, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
    // A feature das janelas vem do `orquestrador-core`, que usa o mesmo `windows-sys`.
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};

    /// O `OpenClipboard` sem janela não separa as threads do mesmo processo: duas "abrem" juntas, e o `CloseClipboard` de
    /// uma fecha o da outra no meio da leitura, que volta vazia ou com o caminho pela metade. Abrir um menu da árvore já
    /// lê o clipboard, então todo teste com a árvore na tela pede a vez aqui: os que não conferem o que foi lido, juntos;
    /// os que conferem o clipboard, sozinhos.
    static VEZ: RwLock<()> = RwLock::new(());

    pub type Junto = RwLockReadGuard<'static, ()>;
    pub type Sozinho = RwLockWriteGuard<'static, ()>;

    // Um teste que falhou com a vez na mão não derruba os seguintes.
    pub fn junto() -> Junto {
        VEZ.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn sozinho() -> Sozinho {
        VEZ.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub struct Guarda(pub Vec<(u32, Vec<u8>)>);

    /// Logo depois de uma escrita, o `OpenClipboard` pode responder que abriu sem ter aberto, e a leitura sairia vazia.
    fn aberto() -> bool {
        // SAFETY: só consultam o estado do clipboard e o último erro desta thread.
        unsafe {
            SetLastError(0);
            EnumClipboardFormats(0) != 0 || GetLastError() != ERROR_CLIPBOARD_NOT_OPEN
        }
    }

    fn abrir(janela: HWND) {
        for _ in 0..50 {
            // SAFETY: a janela é nula ou desta thread; `fechar` fecha.
            if unsafe { OpenClipboard(janela) } != 0 && aberto() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("clipboard ocupado");
    }

    fn fechar() {
        // SAFETY: aberto em `abrir`.
        unsafe { CloseClipboard() };
    }

    /// Formatos que não são memória global (bitmaps, metarquivos, paletas e os privados de GDI) ficam de fora.
    fn global(f: u32) -> bool {
        !matches!(f, 2 | 3 | 9 | 14 | 0x80..=0x8F | 0x300..=0x3FF)
    }

    pub fn ler() -> Vec<(u32, Vec<u8>)> {
        abrir(std::ptr::null_mut());
        let mut v = Vec::new();
        let mut f = 0;
        // SAFETY: clipboard aberto; cada handle é travado e destravado na hora.
        unsafe {
            loop {
                f = EnumClipboardFormats(f);
                if f == 0 {
                    break;
                }
                if !global(f) {
                    continue;
                }
                let h = GetClipboardData(f);
                if h.is_null() {
                    continue;
                }
                let n = GlobalSize(h);
                let p = GlobalLock(h) as *const u8;
                if p.is_null() {
                    continue;
                }
                v.push((f, std::slice::from_raw_parts(p, n).to_vec()));
                GlobalUnlock(h);
            }
        }
        fechar();
        v
    }

    pub fn escrever(formatos: &[(u32, Vec<u8>)]) {
        abrir(std::ptr::null_mut());
        // SAFETY: clipboard aberto; o sistema fica dono de cada bloco entregue ao `SetClipboardData`.
        unsafe {
            EmptyClipboard();
            for (f, bytes) in formatos {
                let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
                let p = GlobalLock(h) as *mut u8;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                GlobalUnlock(h);
                SetClipboardData(*f, h);
            }
        }
        fechar();
    }

    /// O clipboard preso por uma janela do teste, como por um programa que não o solta: o app não o abre até o `drop`.
    /// Outra thread com janela nula não serviria (ver [`VEZ`]). Nada é lido nem mudado.
    pub struct Preso(HWND);

    impl Preso {
        pub fn new(_vez: &Sozinho) -> Preso {
            let classe: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let nulo = std::ptr::null_mut();
            // SAFETY: classe do sistema, terminada em zero; a janela é só de mensagens, e o `drop` a destrói nesta thread.
            let janela = unsafe {
                CreateWindowExW(0, classe.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, nulo, nulo, std::ptr::null())
            };
            assert!(!janela.is_null(), "sem janela para prender o clipboard");
            abrir(janela);
            Preso(janela)
        }
    }

    impl Drop for Preso {
        fn drop(&mut self) {
            fechar();
            // SAFETY: criada em `new`, nesta thread.
            unsafe { DestroyWindow(self.0) };
        }
    }

    impl Guarda {
        /// Só quem usa o clipboard sozinho: com outro teste lendo junto, o do usuário podia ser guardado pela metade.
        pub fn new(_vez: &Sozinho) -> Guarda {
            Guarda(ler())
        }
    }

    impl Drop for Guarda {
        fn drop(&mut self) {
            escrever(&self.0);
        }
    }
}

#[gpui_kit::test]
fn copiar_recortar_e_colar_pelo_clipboard_de_arquivos(cx: &mut TestAppContext) {
    use orquestrador_core::platform;
    // A vez sai depois da guarda: o clipboard do usuário volta ainda sem ninguém lendo junto.
    let vez = clipboard::sozinho();
    let guarda = clipboard::Guarda::new(&vez);
    let tmp = Tmp::new("clipboard");
    exemplo(&tmp.0);
    let mut m = montar_sozinho(cx, &tmp.0, &vez);
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let raiz = canon(&tmp.0);
    let no_clip = || platform::snapshot().unwrap().paths.iter().map(|p| canon(p)).collect::<Vec<_>>();
    // Na falha, só a contagem: os caminhos no clipboard podem ser do usuário, se ele copiou algo no meio do teste.
    let so_tem = |rel: &str| {
        let itens = no_clip();
        assert!(itens == [raiz.join(rel)], "o clipboard devia ter só {rel}; tem {} item(ns) e não é esse", itens.len());
    };

    // Copiar: o clipboard do Windows passa a ter o arquivo, e colar numa pasta duplica.
    m.clicar("README.md");
    m.tecla("ctrl-c");
    m.esperar();
    so_tem("README.md");
    assert!(!platform::snapshot().unwrap().cut, "copiar: o clipboard ficou marcado como recorte");
    m.clicar("dados");
    m.tecla("ctrl-v");
    m.esperar();
    assert!(tmp.0.join("dados/README.md").is_file(), "copiar e colar: a cópia dados/README.md não apareceu");
    assert!(tmp.0.join("README.md").is_file(), "copiar e colar: o original README.md sumiu");
    // Colar uma cópia mantém o clipboard.
    so_tem("README.md");

    // Recortar e colar: move, avisa a bancada e esvazia o clipboard.
    m.clicar("debug.log");
    m.tecla("ctrl-x");
    m.esperar();
    assert!(platform::snapshot().unwrap().cut, "recortar: o clipboard não ficou marcado como recorte");
    m.clicar("tests");
    m.tecla("ctrl-v");
    m.esperar();
    assert!(tmp.0.join("tests/debug.log").is_file(), "recortar e colar: tests/debug.log não apareceu");
    assert!(!tmp.0.join("debug.log").exists(), "recortar e colar: debug.log continua na origem");
    let avisou = m.eventos().iter().any(|e| matches!(e, EventoArvore::Movidos(v) if v.iter().any(|x| x.from == "debug.log" && x.to == "tests/debug.log")));
    assert!(avisou, "recortar e colar: a bancada não foi avisada de que debug.log foi para tests/");
    assert!(no_clip().is_empty(), "o recorte colado sai do clipboard");

    // O conteúdo do usuário volta.
    let antes = guarda.0.clone();
    drop(guarda);
    let depois = clipboard::ler();
    for (f, bytes) in &antes {
        assert!(depois.iter().any(|(g, b)| g == f && b == bytes), "formato {f} do usuário não voltou");
    }
}

impl Mesa {
    /// O clique direito na área vazia do painel: abre o menu da raiz.
    fn direito_no_vazio(&mut self) {
        let opcoes = gpui_kit::test::ClickOptions::new()
            .with_button(gpui_kit::MouseButton::Right)
            .with_offset(gpui_kit::point(px(10.), px(520.)));
        self.janela(|w, cx| w.click_with_options("arvore-painel", opcoes, cx));
        self.esperar();
    }

    fn colar_habilitado(&mut self) -> bool {
        self.ler(|a, _| a.habilitados_menu()).iter().any(|r| r == "Colar")
    }

    /// Os títulos dos avisos que a ação deixou: os anteriores vencem antes.
    fn avisos_de(&mut self, acao: impl FnOnce(&mut Mesa)) -> Vec<String> {
        self.cx.executor().advance_clock(Duration::from_secs(8));
        self.cx.run_until_parked();
        acao(self);
        self.cx.update(|_, cx| orquestrador_ui::avisos::visiveis(cx)).iter().map(|a| a.titulo.to_string()).collect()
    }
}

/// Ocupado por outro programa não é vazio: o menu mantém `Colar`, e quem diz o que houve é a hora de colar.
#[gpui_kit::test]
fn clipboard_ocupado_nao_se_confunde_com_sem_arquivo(cx: &mut TestAppContext) {
    use orquestrador_core::platform;
    const OCUPADO: &str = "A área de transferência está ocupada. Tente de novo.";
    const SEM_ARQUIVO: &str = "Não há arquivo ou pasta copiado para colar.";
    let vez = clipboard::sozinho();
    let _guarda = clipboard::Guarda::new(&vez);
    let tmp = Tmp::new("ocupado");
    exemplo(&tmp.0);
    let mut m = montar_sozinho(cx, &tmp.0, &vez);

    let preso = clipboard::Preso::new(&vez);
    assert!(platform::snapshot().is_err(), "a janela do teste não prendeu o clipboard");
    m.direito("README.md");
    assert!(m.colar_habilitado(), "ocupado: o menu do item desabilitou Colar");
    assert_eq!(m.avisos_de(|m| m.menu("Colar")), [OCUPADO]);
    m.direito_no_vazio();
    assert!(m.colar_habilitado(), "ocupado: o menu da raiz desabilitou Colar");
    m.tecla("escape");
    assert_eq!(m.avisos_de(|m| m.tecla("ctrl-v")), [OCUPADO]);
    drop(preso);

    clipboard::escrever(&[]);
    m.direito("README.md");
    assert!(!m.colar_habilitado(), "sem arquivo: o menu do item habilitou Colar");
    m.tecla("escape");
    m.direito_no_vazio();
    assert!(!m.colar_habilitado(), "sem arquivo: o menu da raiz habilitou Colar");
    m.tecla("escape");
    assert_eq!(m.avisos_de(|m| m.tecla("ctrl-v")), [SEM_ARQUIVO]);
}

/// A limpeza do recorte colado não depende de a árvore ainda existir quando a colagem acaba.
#[gpui_kit::test]
fn recorte_colado_sai_do_clipboard_mesmo_com_a_arvore_fechada(cx: &mut TestAppContext) {
    use orquestrador_core::platform;
    let vez = clipboard::sozinho();
    let _guarda = clipboard::Guarda::new(&vez);
    let tmp = Tmp::new("fechada");
    exemplo(&tmp.0);
    let mut m = montar_sozinho(cx, &tmp.0, &vez);
    // Nas falhas, só a contagem: os caminhos no clipboard podem ser do usuário.
    let no_clip = || platform::snapshot().unwrap().paths.len();
    m.clicar("debug.log");
    m.tecla("ctrl-x");
    m.clicar("tests");
    assert_eq!(no_clip(), 1, "o recorte não chegou ao clipboard");

    // Sem `run_until_parked`, o segundo plano não anda: a árvore fecha com a colagem ainda por fazer.
    m.janela(|w, cx| w.press("ctrl-v", cx));
    let Mesa { janela, arvore, mut cx, .. } = m;
    let fechada = arvore.downgrade();
    drop(arvore);
    cx.update_window(janela.into(), |_, window, _| window.remove_window()).unwrap();
    assert!(fechada.upgrade().is_none(), "a árvore continua viva");
    assert!(tmp.0.join("debug.log").is_file(), "a colagem rodou antes de a árvore fechar");

    cx.run_until_parked();
    assert!(tmp.0.join("tests/debug.log").is_file(), "a colagem não aconteceu");
    assert_eq!(no_clip(), 0, "o recorte colado ficou no clipboard");
}

mod teclado;
