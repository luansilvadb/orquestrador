//! Cenários de `tests/check-editor-ui.mjs`, `check-editor-tabs-ui.mjs`, `check-tab-lists-ui.mjs`,
//! `check-markdown-preview-ui.mjs` e da parte de editor de `check-files-search-ui.mjs`, numa janela sem tela com um
//! projeto em pasta temporária.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{px, size, AppContext, Bounds, Entity, Point, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions};
use orquestrador_editor::armazem::Chaves;
use orquestrador_editor::modelo::{Escopo, Vista};
use orquestrador_editor::{Abertura, Alvo, AreaEditor, Grupo};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("orq-editor-teste-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "const a = 1;\nconst b = 2;\n").unwrap();
        std::fs::write(dir.join("src/b.ts"), "export const b = 2;\n").unwrap();
        std::fs::write(dir.join("src/c.ts"), "export const c = 3;\n").unwrap();
        std::fs::write(dir.join("docs/guia.md"), "# Guia\n\ntexto\n").unwrap();
        std::fs::write(dir.join("grande.json"), vec![b' '; 1_100_000]).unwrap();
        std::fs::write(dir.join("bin.dat"), [0u8, 1, 2, 0, 255]).unwrap();
        Tmp(dir)
    }
    fn raiz(&self) -> String {
        self.0.to_string_lossy().to_string()
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Memoria(BTreeMap<String, String>);
impl Chaves for Memoria {
    fn ler(&self, c: &str) -> Option<String> {
        self.0.get(c).cloned()
    }
    fn gravar(&mut self, c: &str, t: &str) -> Result<(), String> {
        self.0.insert(c.into(), t.into());
        Ok(())
    }
    fn apagar(&mut self, c: &str) {
        self.0.remove(c);
    }
    fn chaves(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
}

type Armazem = Rc<RefCell<Memoria>>;

fn montar(cx: &mut TestAppContext, raiz: &str, mem: Armazem) -> (WindowHandle<Root>, Entity<AreaEditor>) {
    let raiz = raiz.to_string();
    cx.update(|cx| {
        gpui_kit::init(cx);
        orquestrador_ui::tema::aplicar(cx);
        let opcoes = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(1000.), px(800.)) })),
            ..Default::default()
        };
        let (janela, area) =
            gpui_kit::open_window(opcoes, cx, |window, cx| cx.new(|cx| AreaEditor::com_armazenamento(raiz, mem, window, cx))).expect("janela");
        (janela.downcast::<Root>().expect("Root"), area)
    })
}

fn com<R>(cx: &mut TestAppContext, j: WindowHandle<Root>, a: &Entity<AreaEditor>, f: impl FnOnce(&mut AreaEditor, &mut gpui_kit::Window, &mut gpui_kit::Context<AreaEditor>) -> R) -> R {
    let a = a.clone();
    let r = cx.update_window(j.into(), |_, window, cx| a.update(cx, |a, cx| f(a, window, cx))).expect("janela");
    cx.run_until_parked();
    r
}

fn nomes(cx: &mut TestAppContext, a: &Entity<AreaEditor>, g: Grupo) -> Vec<(String, bool)> {
    cx.read(|cx| {
        a.read(cx)
            .workspace()
            .grupo(g)
            .map(|g| g.tabs.iter().map(|t| (t.alvo.caminho().unwrap_or("").to_string(), t.preview)).collect())
            .unwrap_or_default()
    })
}

fn editor_ativo(cx: &mut TestAppContext, a: &Entity<AreaEditor>) -> Entity<gpui_kit::component::input::EditorState> {
    cx.read(|cx| {
        let area = a.read(cx);
        let alvo = area.workspace().aba_focada().unwrap().alvo.clone();
        area.editor_de(alvo.caminho().unwrap()).expect("editor")
    })
}

fn digitar(cx: &mut TestAppContext, j: WindowHandle<Root>, e: &Entity<gpui_kit::component::input::EditorState>, texto: &str) {
    let e = e.clone();
    let t = texto.to_string();
    cx.update_window(j.into(), |_, window, cx| {
        e.update(cx, |s, cx| {
            let fim = s.text().len();
            s.set_selected_range(fim..fim, cx);
            s.insert(t, window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn previa_e_permanente(cx: &mut TestAppContext) {
    let tmp = Tmp::new("previa");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura::default(), w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", Abertura::default(), w, cx));
    assert_eq!(nomes(cx, &a, Grupo::A), [("src/b.ts".into(), true)], "um clique substitui a prévia");
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/c.ts", Abertura::default(), w, cx));
    assert_eq!(nomes(cx, &a, Grupo::A), [("src/b.ts".into(), false), ("src/c.ts".into(), true)]);
    // Editar torna a prévia permanente e suja.
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    assert_eq!(nomes(cx, &a, Grupo::A)[1], ("src/c.ts".into(), false));
    assert_eq!(cx.read(|cx| a.read(cx).nao_salvos()), ["src/c.ts"]);
}

#[gpui_kit::test]
fn salvar_grava_no_disco(cx: &mut TestAppContext) {
    let tmp = Tmp::new("salvar");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "const c = 3;\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), "const a = 1;\nconst b = 2;\nconst c = 3;\n");
    assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty());
}

/// Outro programa regrava `a.ts` só com outro fim de linha, com o rascunho sujo.
fn com_quebra_trocada(cx: &mut TestAppContext, nome: &str, de: &str, para: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    let arquivo = tmp.0.join("src/a.ts");
    std::fs::write(&arquivo, format!("um{de}dois{de}")).unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "três\n");
    std::fs::write(&arquivo, format!("um{para}dois{para}")).unwrap();
    (tmp, j, a)
}

#[gpui_kit::test]
fn salvar_aceita_o_fim_de_linha_do_disco(cx: &mut TestAppContext) {
    for (de, para) in [("\n", "\r\n"), ("\r\n", "\n")] {
        // Com e sem a releitura periódica entre a troca e o salvar.
        for reler in [false, true] {
            let (tmp, j, a) = com_quebra_trocada(cx, "quebra", de, para);
            if reler {
                com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
            }
            com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
            assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), format!("um{para}dois{para}três{para}"));
            assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty());
        }
    }
}

#[gpui_kit::test]
fn salvar_tudo_nao_para_no_fim_de_linha_trocado(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_quebra_trocada(cx, "quebra-tudo", "\n", "\r\n");
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x\n");
    com(cx, j, &a, |a, w, cx| a.salvar_tudo(w, cx, |_, ok, _, _| assert!(ok)));
    assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty());
    assert!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap().ends_with("três\r\n"));
    assert!(std::fs::read_to_string(tmp.0.join("src/b.ts")).unwrap().ends_with("// x\n"));
}

#[gpui_kit::test]
fn salvar_nao_passa_por_cima_de_conteudo_com_outro_fim_de_linha(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_quebra_trocada(cx, "quebra-conteudo", "\n", "\r\n");
    std::fs::write(tmp.0.join("src/a.ts"), "outro\r\ndois\r\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), "outro\r\ndois\r\n");
    assert_eq!(cx.read(|cx| a.read(cx).nao_salvos()), ["src/a.ts"]);
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("manter-edicao").is_some(), "faixa de comparação");
    })
    .unwrap();
}

/// Texto copiado no Windows (CRLF ou CR solto) colado com Ctrl+V: grava com o fim de linha do arquivo, sem CRCRLF, e
/// a aba fica limpa (antes ficava suja para sempre e o fechamento era recusado).
#[gpui_kit::test]
fn colar_crlf_grava_com_o_fim_de_linha_do_arquivo(cx: &mut TestAppContext) {
    for (nome, quebra) in [("colar-crlf", "\r\n"), ("colar-lf", "\n")] {
        let tmp = Tmp::new(nome);
        std::fs::write(tmp.0.join("src/a.ts"), format!("um{quebra}")).unwrap();
        let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
        com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
        let e = editor_ativo(cx, &a);
        cx.update_window(j.into(), |_, window, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("dois\r\ntrês\rquatro\r\n".into()));
            e.update(cx, |s, cx| {
                let fim = s.text().len();
                s.set_selected_range(fim..fim, cx);
                s.focus(window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        let mut vcx = VisualTestContext::from_window(j.into(), cx);
        vcx.simulate_keystrokes("ctrl-v");
        vcx.run_until_parked();
        com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
        assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), ["um", "dois", "três", "quatro", ""].join(quebra));
        assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty(), "{nome}: aba limpa depois de salvar");
    }
}

/// `a.ts` em conflito com o disco (aberto antes) e `b.ts` sujo e salvável.
fn com_um_bloqueado(cx: &mut TestAppContext, nome: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    for f in ["src/a.ts", "src/b.ts"] {
        com(cx, j, &a, |a, w, cx| a.abrir_arquivo(f, Abertura { permanente: true, ..Default::default() }, w, cx));
        let e = editor_ativo(cx, &a);
        digitar(cx, j, &e, "// x");
    }
    std::fs::write(tmp.0.join("src/a.ts"), "outro").unwrap();
    (tmp, j, a)
}

#[gpui_kit::test]
fn salvar_tudo_salva_os_que_der_e_lista_os_outros(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_um_bloqueado(cx, "tudo-parcial");
    com(cx, j, &a, |a, w, cx| a.salvar_tudo(w, cx, |_, ok, _, _| assert!(!ok)));
    assert_eq!(cx.read(|cx| a.read(cx).nao_salvos()), ["src/a.ts"]);
    assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), "outro");
    assert!(std::fs::read_to_string(tmp.0.join("src/b.ts")).unwrap().ends_with("// x"));
    let aviso = cx.read(|cx| a.read(cx).aviso().map(str::to_string));
    assert_eq!(aviso.as_deref(), Some("Não foi possível salvar: a.ts (mudou no disco; compare na aba)."));
    // Salvo depois, o aviso sai.
    std::fs::write(tmp.0.join("src/a.ts"), "const a = 1;\nconst b = 2;\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.salvar_tudo(w, cx, |_, ok, _, _| assert!(ok)));
    assert_eq!(cx.read(|cx| a.read(cx).aviso().map(str::to_string)), None);
}

#[gpui_kit::test]
fn fechar_salvando_com_um_bloqueado_nao_fecha_nada(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_um_bloqueado(cx, "fechar-parcial");
    com(cx, j, &a, |a, w, cx| a.fechar(Escopo::Todas(Grupo::A), w, cx));
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("save", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(nomes(cx, &a, Grupo::A).len(), 2);
    assert!(std::fs::read_to_string(tmp.0.join("src/b.ts")).unwrap().ends_with("// x"));
    let aviso = cx.read(|cx| a.read(cx).aviso().map(str::to_string)).unwrap();
    assert!(aviso.contains("a.ts") && !aviso.contains("b.ts") && aviso.ends_with("Nada foi fechado."), "{aviso}");
}

#[gpui_kit::test]
fn segundo_salvar_espera_e_grava_o_que_mudou(cx: &mut TestAppContext) {
    let tmp = Tmp::new("salvar-dois");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// um");
    let fins: Rc<RefCell<Vec<bool>>> = Rc::default();
    cx.update_window(j.into(), |_, window, cx| {
        let salvar = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            let fins = fins.clone();
            a.update(cx, |a, cx| a.salvar_tudo(window, cx, move |_, ok, _, _| fins.borrow_mut().push(ok)));
        };
        salvar(window, cx);
        e.update(cx, |s, cx| {
            let fim = s.text().len();
            s.set_selected_range(fim..fim, cx);
            s.insert(" dois", window, cx);
        });
        salvar(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap().ends_with("// um dois"));
    assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty());
    // O primeiro terminou com o " dois" ainda por salvar.
    assert_eq!(*fins.borrow(), [false, true]);
}

/// Abre sem deixar ninguém mais gravar, como um programa que está gravando.
#[cfg(windows)]
fn segurar(arquivo: &std::path::Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new().read(true).share_mode(1).open(arquivo).unwrap()
}

#[cfg(windows)]
#[gpui_kit::test]
fn salvar_arquivo_em_uso_tenta_de_novo(cx: &mut TestAppContext) {
    let tmp = Tmp::new("em-uso");
    let arquivo = tmp.0.join("src/a.ts");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    let preso = segurar(&arquivo);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| a.read(cx).nao_salvos()), ["src/a.ts"]);
    assert_eq!(cx.read(|cx| a.read(cx).erro_gravacao("src/a.ts").map(str::to_string)), None, "ainda tentando");
    drop(preso);
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(std::fs::read_to_string(&arquivo).unwrap().ends_with("// x"));
    assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty());
}

#[cfg(windows)]
#[gpui_kit::test]
fn erro_de_gravacao_fica_ate_salvar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("erro-fixo");
    let arquivo = tmp.0.join("src/a.ts");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    let preso = segurar(&arquivo);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    for _ in 0..15 {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
    }
    let erro = |cx: &mut TestAppContext| cx.read(|cx| a.read(cx).erro_gravacao("src/a.ts").map(str::to_string));
    assert!(erro(cx).is_some_and(|e| e.starts_with("Outro programa")));
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    assert!(erro(cx).is_some(), "a releitura não apaga o erro");
    drop(preso);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(erro(cx), None);
    assert!(std::fs::read_to_string(&arquivo).unwrap().ends_with("// x"));
}

#[gpui_kit::test]
fn fechar_sujo_pergunta_e_descartar_fecha(cx: &mut TestAppContext) {
    let tmp = Tmp::new("fechar");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "x");
    let id = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().id.clone());
    com(cx, j, &a, |a, w, cx| a.fechar(Escopo::Uma(id), w, cx));
    assert_eq!(nomes(cx, &a, Grupo::A).len(), 1, "a pergunta segura o fechamento");
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("discard", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(nomes(cx, &a, Grupo::A).is_empty());
    assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), "const a = 1;\nconst b = 2;\n", "descartar não grava");
}

#[gpui_kit::test]
fn dividir_mover_e_unir(cx: &mut TestAppContext) {
    let tmp = Tmp::new("dividir");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let id = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().id.clone());
    com(cx, j, &a, |a, w, cx| a.dividir(&id, w, cx));
    assert_eq!(cx.read(|cx| a.read(cx).workspace().groups.len()), 2);
    // O mesmo documento nos dois grupos compartilha o editor.
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// y");
    assert_eq!(cx.read(|cx| a.read(cx).nao_salvos()), ["src/a.ts"]);
    com(cx, j, &a, |a, _, cx| a.unir_grupos(cx));
    assert_eq!(cx.read(|cx| a.read(cx).workspace().groups.len()), 1);
    com(cx, j, &a, |a, w, cx| a.abrir_ao_lado("src/b.ts", Abertura::default(), w, cx));
    assert_eq!(nomes(cx, &a, Grupo::B), [("src/b.ts".into(), true)]);
}

#[gpui_kit::test]
fn markdown_alterna_preview(cx: &mut TestAppContext) {
    let tmp = Tmp::new("markdown");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("docs/guia.md", Abertura { permanente: true, ..Default::default() }, w, cx));
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("md-preview", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let vista = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().view);
    assert_eq!(vista, Some(Vista::Preview));
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("md-codigo", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().view), None);
}

#[gpui_kit::test]
fn preview_sumario_busca_e_voltar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("vitrine");
    std::fs::write(tmp.0.join("docs/vitrine.md"), include_str!("dados/vitrine.md")).unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("docs/vitrine.md", Abertura { permanente: true, ..Default::default() }, w, cx));
    let desenhar = |cx: &mut TestAppContext| {
        cx.update_window(j.into(), |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
    };
    desenhar(cx);
    cx.update_window(j.into(), |_, window, cx| window.click("md-preview", cx)).unwrap();
    cx.run_until_parked();
    desenhar(cx);
    desenhar(cx);
    let p = cx.read(|cx| a.read(cx).previa_ativa()).expect("Preview da aba");

    // Sumário: os títulos ATX, sem os de dentro de blocos cercados e com o texto sem as marcas.
    let titulos: Vec<String> = cx.read(|cx| p.read(cx).titulos().iter().map(|t| t.texto.clone()).collect());
    assert_eq!(titulos.first().map(String::as_str), Some("Vitrine do Preview de Markdown"));
    assert!(titulos.iter().any(|t| t == "Notas de rodapé"));
    let notas = titulos.iter().position(|t| t == "Notas de rodapé").unwrap();

    // Busca sem caixa nem acento: "tabela" acha "Tabelas", "tabelas" e as três frases "Tabela ...".
    cx.update_window(j.into(), |_, window, cx| p.update(cx, |p, cx| p.buscar("TABELA", window, cx))).unwrap();
    desenhar(cx);
    let (termo, n, atual) = cx.read(|cx| p.read(cx).achados()).expect("busca aberta");
    assert_eq!((termo.as_str(), n, atual), ("TABELA", 6, Some(0)));
    cx.update_window(j.into(), |_, window, cx| p.update(cx, |p, cx| p.andar(-1, window, cx))).unwrap();
    assert_eq!(cx.read(|cx| p.read(cx).achados()).unwrap().2, Some(5), "anterior dá a volta");
    cx.update_window(j.into(), |_, window, cx| p.update(cx, |p, cx| p.buscar("não existe no texto", window, cx))).unwrap();
    assert_eq!(cx.read(|cx| p.read(cx).achados()).unwrap().1, 0);
    cx.update_window(j.into(), |_, window, cx| window.click("md-busca-fechar", cx)).unwrap();
    cx.run_until_parked();
    assert!(!cx.read(|cx| p.read(cx).busca_aberta()));

    // Sumário pelo botão da migalha; um título leva até ele e o "voltar" aparece e devolve.
    desenhar(cx);
    cx.update_window(j.into(), |_, window, cx| window.click("md-sumario", cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| p.read(cx).sumario_aberto()));
    desenhar(cx);
    assert!(!cx.read(|cx| p.read(cx).pode_voltar()));
    cx.update_window(j.into(), |_, window, cx| window.click(gpui_kit::SharedString::from(format!("md-sumario-{notas}")), cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| p.read(cx).pode_voltar()));
    desenhar(cx);
    cx.update_window(j.into(), |_, window, cx| window.click("md-voltar", cx)).unwrap();
    cx.run_until_parked();
    assert!(!cx.read(|cx| p.read(cx).pode_voltar()));
    cx.update(|cx| p.update(cx, |p, cx| p.alternar_sumario(cx)));
    assert!(!cx.read(|cx| p.read(cx).sumario_aberto()));
}

#[gpui_kit::test]
fn binario_e_grande(cx: &mut TestAppContext) {
    let tmp = Tmp::new("binario");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("grande.json", Abertura { permanente: true, ..Default::default() }, w, cx));
    assert!(cx.read(|cx| a.read(cx).editor_de("grande.json")).is_none(), "grande demais não abre editor");
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("bin.dat", Abertura { permanente: true, ..Default::default() }, w, cx));
    assert!(cx.read(|cx| a.read(cx).editor_de("bin.dat")).is_none());
}

#[gpui_kit::test]
fn recuperacao_devolve_rascunho(cx: &mut TestAppContext) {
    let tmp = Tmp::new("recuperacao");
    let mem: Armazem = Rc::default();
    let (j, a) = montar(cx, &tmp.raiz(), mem.clone());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, linha: Some(2), coluna: Some(3), ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// rascunho");
    com(cx, j, &a, |a, _, cx| a.gravar_recuperacao(cx));
    assert_eq!(mem.borrow().0.len(), 1);
    // Outra área com o mesmo armazenamento: o rascunho volta sujo.
    let (j2, a2) = montar(cx, &tmp.raiz(), mem.clone());
    cx.run_until_parked();
    let _ = j2;
    assert_eq!(cx.read(|cx| a2.read(cx).nao_salvos()), ["src/a.ts"]);
    let texto = cx.read(|cx| a2.read(cx).editor_de("src/a.ts").unwrap().read(cx).text().to_string());
    assert!(texto.ends_with("// rascunho"));
}

#[gpui_kit::test]
fn disco_alterado(cx: &mut TestAppContext) {
    let tmp = Tmp::new("disco");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    // Limpo: relê do disco.
    std::fs::write(tmp.0.join("src/b.ts"), "export const b = 20;\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    let t = cx.read(|cx| a.read(cx).editor_de("src/b.ts").unwrap().read(cx).text().to_string());
    assert_eq!(t, "export const b = 20;\n");
    // Sujo: não troca o texto; mostra o aviso de versão do disco.
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// minha");
    std::fs::write(tmp.0.join("src/b.ts"), "export const b = 200;\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    let t = cx.read(|cx| a.read(cx).editor_de("src/b.ts").unwrap().read(cx).text().to_string());
    assert!(t.ends_with("// minha"));
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("usar-disco").is_some(), "botão de comparar com o disco");
    })
    .unwrap();
}

#[gpui_kit::test]
fn rascunho_novo_e_reabrir_fechada(cx: &mut TestAppContext) {
    let tmp = Tmp::new("rascunho");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.novo_arquivo(w, cx));
    let alvo = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().alvo.clone());
    assert!(matches!(alvo, Alvo::Draft { num: 1, .. }));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let id = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().id.clone());
    com(cx, j, &a, |a, w, cx| a.fechar(Escopo::Uma(id), w, cx));
    com(cx, j, &a, |a, w, cx| a.reabrir_fechada(w, cx));
    assert!(nomes(cx, &a, Grupo::A).iter().any(|(p, _)| p == "src/a.ts"));
    assert!(cx.read(|cx| a.read(cx).editor_de("src/a.ts")).is_some(), "reaberta lê o arquivo de novo");
}

#[gpui_kit::test]
fn abrir_rapido_encontra_e_abre(cx: &mut TestAppContext) {
    let tmp = Tmp::new("rapido");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_rapido(w, cx));
    cx.update_window(j.into(), |_, window, cx| window.render_frame(cx)).unwrap();
    let mut vcx = VisualTestContext::from_window(j.into(), cx);
    vcx.simulate_input("b.ts");
    vcx.executor().advance_clock(std::time::Duration::from_millis(200));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(nomes(cx, &a, Grupo::A), [("src/b.ts".into(), true)]);
}

#[gpui_kit::test]
fn texto_selecionado_e_caminhos(cx: &mut TestAppContext) {
    let tmp = Tmp::new("selecao");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, linha: Some(1), coluna: Some(8), ..Default::default() }, w, cx));
    assert_eq!(cx.read(|cx| a.read(cx).texto_selecionado(cx)), "a", "sem seleção, a palavra sob o cursor");
    assert_eq!(cx.read(|cx| a.read(cx).caminhos_abertos()), ["src/a.ts"]);
    com(cx, j, &a, |a, _, cx| a.remapear("src", "lib", cx));
    assert_eq!(cx.read(|cx| a.read(cx).caminhos_abertos()), ["lib/a.ts"]);
    com(cx, j, &a, |a, _, cx| a.remover(&["lib".to_string()], cx));
    assert!(cx.read(|cx| a.read(cx).caminhos_abertos()).is_empty());
}

#[gpui_kit::test]
fn esc_no_arrasto_entre_grupos_nao_move(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton};
    let tmp = Tmp::new("arrasto-esc");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_ao_lado("src/b.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let id = cx.read(|cx| a.read(cx).workspace().grupo(Grupo::A).unwrap().tabs[0].id.clone());
    let mut vcx = VisualTestContext::from_window(j.into(), cx);
    // A faixa cancela o arrasto com a janela inativa.
    vcx.update(|w, _| w.activate_window());
    vcx.run_until_parked();
    let arrastar = |vcx: &mut VisualTestContext, esc: bool| {
        let aba = vcx.debug_bounds(Box::leak(format!("aba-{id}").into_boxed_str())).expect("aba").center();
        let faixa = vcx.debug_bounds("faixa-vazia-B").expect("faixa B");
        let alvo = gpui_kit::point(faixa.right() - px(20.), faixa.center().y);
        vcx.simulate_mouse_down(aba, MouseButton::Left, Modifiers::none());
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        for p in [aba + gpui_kit::point(px(10.), px(0.)), alvo - gpui_kit::point(px(5.), px(0.)), alvo] {
            vcx.simulate_mouse_move(p, Some(MouseButton::Left), Modifiers::none());
            vcx.run_until_parked();
        }
        if esc {
            vcx.simulate_keystrokes("escape");
            vcx.run_until_parked();
            vcx.simulate_mouse_move(alvo + gpui_kit::point(px(2.), px(0.)), Some(MouseButton::Left), Modifiers::none());
            vcx.run_until_parked();
        }
        vcx.simulate_mouse_up(alvo, MouseButton::Left, Modifiers::none());
        vcx.run_until_parked();
    };
    arrastar(&mut vcx, true);
    assert_eq!(nomes(&mut vcx, &a, Grupo::A), [("src/a.ts".into(), false)], "Esc cancela o arrasto");
    arrastar(&mut vcx, false);
    assert!(nomes(&mut vcx, &a, Grupo::A).is_empty(), "sem Esc, a aba vai para o outro grupo");
}

#[gpui_kit::test]
fn pre_carregar_le_antes_de_abrir(cx: &mut TestAppContext) {
    // Sem o `orquestrador-midia`, a tabela de teste do core diz o que é mídia.
    orquestrador_core::ide::midia::teste::registrar();
    let tmp = Tmp::new("pre");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.pre_carregar("src/a.ts", w, cx));
    assert!(cx.read(|cx| a.read(cx).pre_carregado("src/a.ts")));
    // Abrir logo depois usa o que já foi lido, mesmo que o disco mude no meio.
    std::fs::write(tmp.0.join("src/a.ts"), "mudou\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    let e = editor_ativo(cx, &a);
    assert_eq!(cx.read(|cx| e.read(cx).text().to_string()), "const a = 1;\nconst b = 2;\n");
    assert!(!cx.read(|cx| a.read(cx).pre_carregado("src/a.ts")), "a entrada é consumida ao abrir");
    // Aberto, mídia e caminho vazio não pré-carregam.
    com(cx, j, &a, |a, w, cx| {
        a.pre_carregar("src/a.ts", w, cx);
        a.pre_carregar("assets/logo.png", w, cx);
        a.pre_carregar("", w, cx);
    });
    assert!(!cx.read(|cx| a.read(cx).pre_carregado("src/a.ts")));
    assert!(!cx.read(|cx| a.read(cx).pre_carregado("assets/logo.png")));
}

#[gpui_kit::test]
fn rascunho_de_conflito_marca_sujo_recupera_e_descarta(cx: &mut TestAppContext) {
    let tmp = Tmp::new("conflito");
    let mem: Armazem = Rc::default();
    let (j, a) = montar(cx, &tmp.raiz(), mem.clone());
    com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: "src/c.ts".into() }, Abertura { permanente: true, ..Default::default() }, w, cx));
    com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito("src/c.ts", "<<<<<<< a\n", "resolvido\n", "r1", cx));
    assert_eq!(cx.read(|cx| a.read(cx).nao_salvos()), ["src/c.ts"], "aba de conflito suja entra no fechar com não salvos");
    assert_eq!(cx.read(|cx| a.read(cx).rascunho_conflito("src/c.ts")).map(|r| r.draft), Some("resolvido\n".into()));
    com(cx, j, &a, |a, _, cx| a.gravar_recuperacao(cx));
    assert!(mem.borrow().0.values().any(|v| v.contains("resolvido")), "o rascunho entra na recuperação");
    let relidos = Rc::new(RefCell::new(Vec::<String>::new()));
    let r = relidos.clone();
    com(cx, j, &a, |a, w, cx| {
        a.ao_descartar_conflito(Rc::new(move |c: &str, _: &mut gpui_kit::Window, _: &mut gpui_kit::App| r.borrow_mut().push(c.to_string())));
        a.descartar_tudo(w, cx);
    });
    assert!(cx.read(|cx| a.read(cx).nao_salvos()).is_empty());
    assert_eq!(*relidos.borrow(), ["src/c.ts"], "a vista do conflito é avisada para reler");
}

#[gpui_kit::test]
fn remapear_leva_rascunho_de_conflito(cx: &mut TestAppContext) {
    let tmp = Tmp::new("remapear-conflito");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    for (p, texto) in [("src/c.ts", "p1"), ("src2/x.ts", "p2"), ("SRC/y.ts", "p3")] {
        com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: p.into() }, Abertura { permanente: true, ..Default::default() }, w, cx));
        com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito(p, "<<<<<<< a\n", texto, "r1", cx));
    }
    let pendentes = |cx: &mut TestAppContext| {
        let mut v = cx.read(|cx| a.read(cx).nao_salvos());
        v.sort();
        v
    };
    let rascunho = |cx: &mut TestAppContext, p: &str| cx.read(|cx| a.read(cx).rascunho_conflito(p)).map(|r| r.draft);

    com(cx, j, &a, |a, _, cx| a.remapear("src", "../fora", cx));
    assert_eq!(pendentes(cx), ["SRC/y.ts", "src/c.ts", "src2/x.ts"], "destino inseguro não muda nada");
    assert_eq!(rascunho(cx, "src/c.ts").as_deref(), Some("p1"));

    com(cx, j, &a, |a, _, cx| a.remapear("src", "lib", cx));
    assert_eq!(pendentes(cx), ["lib/c.ts", "lib/y.ts", "src2/x.ts"], "src2/ fica, SRC/ (outra caixa) vai junto");
    assert_eq!(rascunho(cx, "lib/c.ts").as_deref(), Some("p1"), "a chave conflict: é refeita e o rascunho fica");
    assert_eq!(rascunho(cx, "lib/y.ts").as_deref(), Some("p3"));
    assert_eq!(rascunho(cx, "src2/x.ts").as_deref(), Some("p2"));
    assert_eq!(rascunho(cx, "src/c.ts"), None, "a chave antiga sai");
}

// Lacunas do porte de tests/check-editor-style.mjs.

fn par_no_cursor(cx: &mut TestAppContext, j: WindowHandle<Root>, a: &Entity<AreaEditor>, caminho: &str, sel: std::ops::Range<usize>) -> (Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>) {
    let ed = cx.read(|cx| a.read(cx).editor_de(caminho)).expect("editor");
    cx.update_window(j.into(), |_, window, cx| {
        ed.update(cx, |s, cx| s.set_selected_range(sel, cx));
        window.render_frame(cx);
    })
    .expect("janela");
    cx.run_until_parked();
    cx.update_window(j.into(), |_, window, cx| window.render_frame(cx)).expect("janela");
    let mut pares = cx.read(|cx| a.read(cx).decoracoes(caminho).expect("doc").pares.get_ranges(cx));
    let mut sem = cx.read(|cx| a.read(cx).colchetes_sem_par(caminho));
    pares.sort_by_key(|r| r.start);
    sem.sort_by_key(|r| r.start);
    (pares, sem)
}

#[gpui_kit::test]
fn caixa_no_par_sob_o_cursor_e_vermelho_sem_par(cx: &mut TestAppContext) {
    let tmp = Tmp::new("par-cursor");
    std::fs::write(tmp.0.join("src/par.ts"), "f(a[1]);\ng(\"(\", 1);\nx = (]\n").unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/par.ts", Abertura { permanente: true, ..Default::default() }, w, cx));
    cx.update_window(j.into(), |_, window, cx| window.render_frame(cx)).expect("janela");
    cx.run_until_parked();
    // `f|(a[1]);`: a abertura depois do cursor casa com o `)`.
    assert_eq!(par_no_cursor(cx, j, &a, "src/par.ts", 1..1), (vec![1..2, 6..7], vec![]));
    // `f(a[1]|);`: o `]` antes do cursor casa com o `[`.
    assert_eq!(par_no_cursor(cx, j, &a, "src/par.ts", 5..5), (vec![3..4, 5..6], vec![]));
    // Com seleção, sem par.
    assert_eq!(par_no_cursor(cx, j, &a, "src/par.ts", 1..3), (vec![], vec![]));
    // Longe de colchete, nada.
    assert_eq!(par_no_cursor(cx, j, &a, "src/par.ts", 16..16), (vec![], vec![]));
    // `x = (]`: tipos diferentes, os dois em vermelho e sem caixa.
    let t = "f(a[1]);\ng(\"(\", 1);\nx = (]\n";
    let abre = t.rfind('(').unwrap();
    assert_eq!(par_no_cursor(cx, j, &a, "src/par.ts", abre..abre), (vec![], vec![abre..abre + 1, abre + 1..abre + 2]));
    // O `(` da string não casa com o `)` de fora: só ele, sem par.
    let na_string = t.find("\"(").unwrap() + 1;
    let (caixas, sem) = par_no_cursor(cx, j, &a, "src/par.ts", na_string..na_string);
    assert!(caixas.is_empty());
    assert_eq!(sem, vec![na_string..na_string + 1]);
}

#[test]
fn selecao_sem_foco_e_cursor_na_coluna_0() {
    use gpui_kit::component::input::{caret_beside_gutter, selection_color};
    use gpui_kit::{point, Hsla};
    let com_foco: Hsla = orquestrador_editor::documento::cor::selecao();
    let sem_foco: Hsla = orquestrador_editor::documento::cor::selecao_inativa();
    assert_eq!(com_foco, gpui_kit::rgb(0x264f78).into());
    assert_eq!(sem_foco, gpui_kit::rgb(0x3a3d41).into());
    assert_eq!(selection_color(true, true, com_foco, Some(sem_foco)), Some(com_foco));
    assert_eq!(selection_color(false, true, com_foco, Some(sem_foco)), Some(sem_foco), "editor sem foco");
    assert_eq!(selection_color(false, false, com_foco, Some(sem_foco)), Some(sem_foco), "janela inativa");
    assert_eq!(selection_color(false, false, com_foco, None), None, "sem a cor, o comportamento original do Kit");
    // Medianiz até x = 50,4: o cursor da coluna 0 (x = 50,4) arredondado para 50 ficaria sob ela; vai a 51.
    let cursor = |x: f32| Bounds::new(point(px(x), px(0.)), size(px(1.), px(16.)));
    let r = caret_beside_gutter(cursor(50.4), cursor(50.), px(50.4), 1.);
    assert_eq!(r.origin.x, px(51.));
    assert!(r.origin.x >= px(50.4), "inteiro à direita da medianiz");
    // Na coluna 3, nada muda; rolado para baixo da medianiz, também não.
    assert_eq!(caret_beside_gutter(cursor(80.6), cursor(81.), px(50.4), 1.).origin.x, px(81.));
    assert_eq!(caret_beside_gutter(cursor(20.), cursor(20.), px(50.4), 1.).origin.x, px(20.));
    // Em 150%, o pixel do dispositivo seguinte à medianiz.
    let r = caret_beside_gutter(cursor(50.4), cursor(50.), px(50.4), 1.5);
    assert!((f32::from(r.origin.x) - 76. / 1.5).abs() < 1e-4);
}
