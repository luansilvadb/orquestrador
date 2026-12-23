//! Cenários de `tests/check-editor-ui.mjs`, `check-editor-tabs-ui.mjs`, `check-tab-lists-ui.mjs`,
//! `check-markdown-preview-ui.mjs` e da parte de editor de `check-files-search-ui.mjs`, numa janela sem tela com um
//! projeto em pasta temporária.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{point, px, size, AppContext, Bounds, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions};
use orquestrador_editor::armazem::Chaves;
use orquestrador_editor::modelo::{Escopo, Vista};
use orquestrador_editor::{Abertura, Alvo, AreaEditor, Grupo};
use orquestrador_ui::tema::cor;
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

/// Abertura de aba permanente, não prévia.
const FIXA: Abertura = Abertura { permanente: true, linha: None, coluna: None, lado: None };

fn nao_salvos(cx: &mut TestAppContext, a: &Entity<AreaEditor>) -> Vec<String> {
    cx.read(|cx| a.read(cx).nao_salvos())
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/c.ts", Abertura::default(), w, cx));
    assert_eq!(nomes(cx, &a, Grupo::A), [("src/b.ts".into(), false), ("src/c.ts".into(), true)]);
    // Editar torna a prévia permanente e suja.
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    assert_eq!(nomes(cx, &a, Grupo::A)[1], ("src/c.ts".into(), false));
    assert_eq!(nao_salvos(cx, &a), ["src/c.ts"]);
}

#[gpui_kit::test]
fn salvar_grava_no_disco(cx: &mut TestAppContext) {
    let tmp = Tmp::new("salvar");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "const c = 3;\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), "const a = 1;\nconst b = 2;\nconst c = 3;\n");
    assert!(nao_salvos(cx, &a).is_empty());
}

/// Outro programa regrava `a.ts` só com outro fim de linha, com o rascunho sujo.
fn com_quebra_trocada(cx: &mut TestAppContext, nome: &str, de: &str, para: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    let arquivo = tmp.0.join("src/a.ts");
    std::fs::write(&arquivo, format!("um{de}dois{de}")).unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
            assert!(nao_salvos(cx, &a).is_empty());
        }
    }
}

#[gpui_kit::test]
fn salvar_tudo_nao_para_no_fim_de_linha_trocado(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_quebra_trocada(cx, "quebra-tudo", "\n", "\r\n");
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x\n");
    com(cx, j, &a, |a, w, cx| a.salvar_tudo(w, cx, |_, ok, _, _| assert!(ok)));
    assert!(nao_salvos(cx, &a).is_empty());
    assert!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap().ends_with("três\r\n"));
    assert!(std::fs::read_to_string(tmp.0.join("src/b.ts")).unwrap().ends_with("// x\n"));
}

#[gpui_kit::test]
fn salvar_nao_passa_por_cima_de_conteudo_com_outro_fim_de_linha(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_quebra_trocada(cx, "quebra-conteudo", "\n", "\r\n");
    std::fs::write(tmp.0.join("src/a.ts"), "outro\r\ndois\r\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(std::fs::read_to_string(tmp.0.join("src/a.ts")).unwrap(), "outro\r\ndois\r\n");
    assert_eq!(nao_salvos(cx, &a), ["src/a.ts"]);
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
        com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
        assert!(nao_salvos(cx, &a).is_empty(), "{nome}: aba limpa depois de salvar");
    }
}

/// `a.ts` em conflito com o disco (aberto antes) e `b.ts` sujo e salvável.
fn com_um_bloqueado(cx: &mut TestAppContext, nome: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    for f in ["src/a.ts", "src/b.ts"] {
        com(cx, j, &a, |a, w, cx| a.abrir_arquivo(f, FIXA, w, cx));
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
    assert_eq!(nao_salvos(cx, &a), ["src/a.ts"]);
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
    assert!(nao_salvos(cx, &a).is_empty());
    // O primeiro terminou com o " dois" ainda por salvar.
    assert_eq!(*fins.borrow(), [false, true]);
}

/// Abre sem deixar ninguém mais gravar, como um programa que está gravando.
fn segurar(arquivo: &std::path::Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new().read(true).share_mode(1).open(arquivo).unwrap()
}

#[gpui_kit::test]
fn salvar_arquivo_em_uso_tenta_de_novo(cx: &mut TestAppContext) {
    let tmp = Tmp::new("em-uso");
    let arquivo = tmp.0.join("src/a.ts");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    let preso = segurar(&arquivo);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(nao_salvos(cx, &a), ["src/a.ts"]);
    assert_eq!(cx.read(|cx| a.read(cx).erro_gravacao("src/a.ts").map(str::to_string)), None, "ainda tentando");
    drop(preso);
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert!(std::fs::read_to_string(&arquivo).unwrap().ends_with("// x"));
    assert!(nao_salvos(cx, &a).is_empty());
}

#[gpui_kit::test]
fn erro_de_gravacao_fica_ate_salvar(cx: &mut TestAppContext) {
    let tmp = Tmp::new("erro-fixo");
    let arquivo = tmp.0.join("src/a.ts");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let id = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().id.clone());
    com(cx, j, &a, |a, w, cx| a.dividir(&id, w, cx));
    assert_eq!(cx.read(|cx| a.read(cx).workspace().groups.len()), 2);
    // O mesmo documento nos dois grupos compartilha o editor.
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// y");
    assert_eq!(nao_salvos(cx, &a), ["src/a.ts"]);
    com(cx, j, &a, |a, _, cx| a.unir_grupos(cx));
    assert_eq!(cx.read(|cx| a.read(cx).workspace().groups.len()), 1);
    com(cx, j, &a, |a, w, cx| a.abrir_ao_lado("src/b.ts", Abertura::default(), w, cx));
    assert_eq!(nomes(cx, &a, Grupo::B), [("src/b.ts".into(), true)]);
}

#[gpui_kit::test]
fn markdown_alterna_preview(cx: &mut TestAppContext) {
    let tmp = Tmp::new("markdown");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("docs/guia.md", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("docs/vitrine.md", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("grande.json", FIXA, w, cx));
    assert!(cx.read(|cx| a.read(cx).editor_de("grande.json")).is_none(), "grande demais não abre editor");
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("bin.dat", FIXA, w, cx));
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
    assert_eq!(nao_salvos(cx, &a2), ["src/a.ts"]);
    let texto = cx.read(|cx| a2.read(cx).editor_de("src/a.ts").unwrap().read(cx).text().to_string());
    assert!(texto.ends_with("// rascunho"));
}

#[gpui_kit::test]
fn disco_alterado(cx: &mut TestAppContext) {
    let tmp = Tmp::new("disco");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_ao_lado("src/b.ts", FIXA, w, cx));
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

/// O divisor segue o mouse, para antes de sumir com um grupo e fica onde foi solto.
#[gpui_kit::test]
fn arrastar_o_divisor_muda_a_largura_dos_grupos(cx: &mut TestAppContext) {
    let tmp = Tmp::new("divisor");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_ao_lado("src/b.ts", FIXA, w, cx));
    let id = cx.read(|cx| a.read(cx).workspace().grupo(Grupo::B).unwrap().tabs[0].id.clone());
    let aba: &'static str = Box::leak(format!("aba-{id}").into_boxed_str());
    let mut vcx = VisualTestContext::from_window(j.into(), cx);
    vcx.run_until_parked();
    let largura = f32::from(vcx.update(|w, _| w.viewport_size().width));
    // A primeira aba do grupo da direita começa onde o divisor acaba.
    let inicio = |vcx: &mut VisualTestContext| f32::from(vcx.debug_bounds(aba).expect("aba do grupo B").left());
    let mover = |vcx: &mut VisualTestContext, x: f32| {
        vcx.simulate_mouse_move(point(px(x), px(200.)), Some(MouseButton::Left), Modifiers::none());
        vcx.run_until_parked();
    };
    let meio = inicio(&mut vcx);
    assert!((meio - largura / 2.).abs() < 5., "os grupos começam iguais: {meio} de {largura}");
    mover(&mut vcx, meio + 50.);
    assert_eq!(inicio(&mut vcx), meio, "sem apertar o botão no divisor, nada muda");

    let pego = meio - 2.;
    vcx.simulate_mouse_down(point(px(pego), px(200.)), MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    mover(&mut vcx, pego + 90.);
    assert!((inicio(&mut vcx) - meio - 90.).abs() < 1.5, "o divisor anda com o mouse: {}", inicio(&mut vcx));
    mover(&mut vcx, 0.);
    assert!((inicio(&mut vcx) - largura * 0.15).abs() < 5., "o grupo da esquerda fica com 15%: {}", inicio(&mut vcx));
    mover(&mut vcx, largura - 1.);
    assert!((inicio(&mut vcx) - largura * 0.85).abs() < 5., "o da direita também: {}", inicio(&mut vcx));

    mover(&mut vcx, pego - 60.);
    vcx.simulate_mouse_up(point(px(pego - 60.), px(200.)), MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    let solto = inicio(&mut vcx);
    assert!((solto - meio + 60.).abs() < 1.5, "fica onde foi solto: {solto}");
    mover(&mut vcx, pego + 90.);
    assert_eq!(inicio(&mut vcx), solto, "solto, não segue mais o mouse");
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: "src/c.ts".into() }, FIXA, w, cx));
    com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito("src/c.ts", "<<<<<<< a\n", "resolvido\n", "r1", cx));
    assert_eq!(nao_salvos(cx, &a), ["src/c.ts"], "aba de conflito suja entra no fechar com não salvos");
    assert_eq!(cx.read(|cx| a.read(cx).rascunho_conflito("src/c.ts")).map(|r| r.draft), Some("resolvido\n".into()));
    com(cx, j, &a, |a, _, cx| a.gravar_recuperacao(cx));
    assert!(mem.borrow().0.values().any(|v| v.contains("resolvido")), "o rascunho entra na recuperação");
    let relidos = Rc::new(RefCell::new(Vec::<String>::new()));
    let r = relidos.clone();
    com(cx, j, &a, |a, w, cx| {
        a.ao_descartar_conflito(Rc::new(move |c: &str, _: &mut gpui_kit::Window, _: &mut gpui_kit::App| r.borrow_mut().push(c.to_string())));
        a.descartar_tudo(w, cx);
    });
    assert!(nao_salvos(cx, &a).is_empty());
    assert_eq!(*relidos.borrow(), ["src/c.ts"], "a vista do conflito é avisada para reler");
}

#[gpui_kit::test]
fn caminho_nao_salvo_inclui_conflito_e_ignora_nome_de_rascunho(cx: &mut TestAppContext) {
    let tmp = Tmp::new("caminho-nao-salvo");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: "src/c.ts".into() }, FIXA, w, cx));
    com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito("src/c.ts", "<<<<<<< a\n", "resolvido\n", "r1", cx));
    assert!(cx.read(|cx| a.read(cx).caminho_nao_salvo("SRC/C.ts")));
    assert!(!cx.read(|cx| a.read(cx).arquivo_nao_salvo("src/c.ts")));
    assert!(!cx.read(|cx| a.read(cx).caminho_nao_salvo("src/a.ts")));

    com(cx, j, &a, |a, w, cx| a.novo_arquivo(w, cx));
    let rascunho = cx.read(|cx| a.read(cx).editor_de("")).expect("editor do rascunho");
    digitar(cx, j, &rascunho, "novo");
    assert!(nao_salvos(cx, &a).iter().any(|s| s == "Sem título-1"));
    assert!(!cx.read(|cx| a.read(cx).caminho_nao_salvo("Sem título-1")));
}

#[gpui_kit::test]
fn remapear_leva_rascunho_de_conflito(cx: &mut TestAppContext) {
    let tmp = Tmp::new("remapear-conflito");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    for (p, texto) in [("src/c.ts", "p1"), ("src2/x.ts", "p2"), ("SRC/y.ts", "p3")] {
        com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: p.into() }, FIXA, w, cx));
        com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito(p, "<<<<<<< a\n", texto, "r1", cx));
    }
    let pendentes = |cx: &mut TestAppContext| {
        let mut v = nao_salvos(cx, &a);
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
    let mut pares = cx.read(|cx| a.read(cx).pares_sob_cursor(caminho, cx));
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
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/par.ts", FIXA, w, cx));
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

// ---- Estado do documento: disco, fim de linha, recuperação e gravação ----

fn desenhar(cx: &mut TestAppContext, j: WindowHandle<Root>) {
    cx.update_window(j.into(), |_, window, cx| window.render_frame(cx)).unwrap();
    cx.run_until_parked();
}

fn clicar(cx: &mut TestAppContext, j: WindowHandle<Root>, id: &'static str) {
    desenhar(cx, j);
    cx.update_window(j.into(), |_, window, cx| window.click(id, cx)).unwrap();
    cx.run_until_parked();
}

fn existe(cx: &mut TestAppContext, j: WindowHandle<Root>, id: &'static str) -> bool {
    cx.update_window(j.into(), |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// Teclas no editor `e`, com o foco nele (os atalhos do editor dependem do contexto de teclado).
fn teclas(cx: &mut TestAppContext, j: WindowHandle<Root>, e: &Entity<gpui_kit::component::input::EditorState>, t: &str) {
    let e = e.clone();
    cx.update_window(j.into(), |_, window, cx| {
        e.update(cx, |s, cx| s.focus(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    let mut vcx = VisualTestContext::from_window(j.into(), cx);
    vcx.simulate_keystrokes(t);
    vcx.run_until_parked();
}

fn texto(cx: &mut TestAppContext, a: &Entity<AreaEditor>, caminho: &str) -> String {
    cx.read(|cx| a.read(cx).editor_de(caminho).unwrap().read(cx).text().to_string())
}

fn ler(tmp: &Tmp, rel: &str) -> String {
    std::fs::read_to_string(tmp.0.join(rel)).unwrap()
}

/// `b.ts` sujo e outro programa gravou outra versão: a faixa de comparação aparece.
fn com_disco_alterado(cx: &mut TestAppContext, nome: &str, disco: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// minha\n");
    std::fs::write(tmp.0.join("src/b.ts"), disco).unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    assert!(existe(cx, j, "usar-disco"), "faixa de comparação");
    (tmp, j, a)
}

#[gpui_kit::test]
fn duplo_clique_no_grupo_vazio_abre_um_rascunho(cx: &mut TestAppContext) {
    let tmp = Tmp::new("vazio");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    clicar(cx, j, "vazio-A");
    assert!(existe(cx, j, "vazio-A"), "um clique só não abre nada");
    cx.update_window(j.into(), |_, window, cx| window.double_click("vazio-A", cx)).unwrap();
    cx.run_until_parked();
    assert!(!existe(cx, j, "vazio-A"));
    assert_eq!(nomes(cx, &a, Grupo::A).len(), 1);
}

#[gpui_kit::test]
fn tentar_de_novo_le_o_arquivo_que_faltava(cx: &mut TestAppContext) {
    let tmp = Tmp::new("tentar");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/novo.ts", FIXA, w, cx));
    assert!(existe(cx, j, "tentar-de-novo"), "o arquivo não existe");
    std::fs::write(tmp.0.join("src/novo.ts"), "const n = 1;\n").unwrap();
    clicar(cx, j, "tentar-de-novo");
    assert!(!existe(cx, j, "tentar-de-novo"));
    assert_eq!(texto(cx, &a, "src/novo.ts"), "const n = 1;\n");
}

#[gpui_kit::test]
fn usar_disco_troca_o_texto_e_some_a_faixa(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "usar-disco", "export const b = 20;\r\n");
    clicar(cx, j, "usar-disco");
    clicar(cx, j, "cmp-confirmar");
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 20;\n");
    assert!(nao_salvos(cx, &a).is_empty());
    assert!(!existe(cx, j, "usar-disco"));
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 20;\r\n", "usar não grava");
}

#[gpui_kit::test]
fn manter_grava_sobre_a_versao_do_disco(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "manter", "export const b = 20;\n");
    clicar(cx, j, "manter-edicao");
    clicar(cx, j, "cmp-confirmar");
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 2;\n// minha\n");
    assert!(nao_salvos(cx, &a).is_empty());
    assert!(!existe(cx, j, "usar-disco"));
}

/// `a.ts` em LF com um Prettier que pede CRLF, formatado (sujo).
fn formatado_com_crlf(cx: &mut TestAppContext, nome: &str, mem: Armazem) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    std::fs::write(tmp.0.join(".prettierrc"), "{\"endOfLine\":\"crlf\"}").unwrap();
    std::fs::write(tmp.0.join("src/a.ts"), "const  x=1\n").unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), mem);
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "shift-alt-f");
    assert_eq!(texto(cx, &a, "src/a.ts"), "const x = 1;\n");
    assert_eq!(nao_salvos(cx, &a), ["src/a.ts"]);
    (tmp, j, a)
}

#[gpui_kit::test]
fn prettier_com_crlf_num_arquivo_lf(cx: &mut TestAppContext) {
    let (tmp, j, a) = formatado_com_crlf(cx, "prettier-crlf", Rc::default());
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.ts"), "const x = 1;\r\n");
    assert!(nao_salvos(cx, &a).is_empty());
}

/// A escolha do formatador e o fim de linha do arquivo voltam com o rascunho recuperado.
#[gpui_kit::test]
fn recuperacao_leva_o_fim_de_linha(cx: &mut TestAppContext) {
    let mem: Armazem = Rc::default();
    let (tmp, j, a) = formatado_com_crlf(cx, "recupera-quebra", mem.clone());
    std::fs::write(tmp.0.join("src/b.ts"), "um\r\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "dois\n");
    com(cx, j, &a, |a, _, cx| a.gravar_recuperacao(cx));
    let (_j2, a2) = montar(cx, &tmp.raiz(), mem);
    cx.run_until_parked();
    let mut pendentes = nao_salvos(cx, &a2);
    pendentes.sort();
    assert_eq!(pendentes, ["src/a.ts", "src/b.ts"]);
    com(cx, _j2, &a2, |a, w, cx| a.salvar_tudo(w, cx, |_, ok, _, _| assert!(ok)));
    assert_eq!(ler(&tmp, "src/a.ts"), "const x = 1;\r\n");
    assert_eq!(ler(&tmp, "src/b.ts"), "um\r\ndois\r\n");
}

/// B1: a 0.2.12 guardava o rascunho com `\r\n`. Recuperado, ele grava com o fim de linha do arquivo, sem CRCRLF, e a
/// aba fica limpa.
#[gpui_kit::test]
fn rascunho_recuperado_com_crlf_grava_sem_crcrlf(cx: &mut TestAppContext) {
    let tmp = Tmp::new("recupera-crlf");
    std::fs::write(tmp.0.join("src/a.ts"), "um\r\n").unwrap();
    let mem: Armazem = Rc::default();
    let (j, a) = montar(cx, &tmp.raiz(), mem.clone());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "dois\n");
    com(cx, j, &a, |a, _, cx| a.gravar_recuperacao(cx));
    {
        let mut m = mem.borrow_mut();
        let (chave, t) = m.0.iter().next().map(|(k, v)| (k.clone(), v.clone())).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&t).unwrap();
        v["buffers"][0]["dirty"]["draft"] = "um\r\ndois\r\n".into();
        m.0.insert(chave, v.to_string());
    }
    let (j2, a2) = montar(cx, &tmp.raiz(), mem);
    cx.run_until_parked();
    assert_eq!(texto(cx, &a2, "src/a.ts"), "um\ndois\n");
    com(cx, j2, &a2, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.ts"), "um\r\ndois\r\n");
    assert!(nao_salvos(cx, &a2).is_empty());
}

/// B4: formatador de linha de comando (rustfmt aqui) não escolhe fim de linha; o arquivo CRLF continua CRLF.
#[gpui_kit::test]
fn formatador_cli_mantem_o_crlf(cx: &mut TestAppContext) {
    let tmp = Tmp::new("cli-crlf");
    std::fs::write(tmp.0.join("src/a.rs"), "fn main(){}\r\n").unwrap();
    let info = orquestrador_core::ide::format::info(&tmp.0.join("src").join("a.rs"));
    if !matches!(info, Ok(orquestrador_core::ide::format::Info::Cli { .. })) {
        eprintln!("rustfmt indisponível: teste pulado");
        return;
    }
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.rs", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "shift-alt-f");
    assert_eq!(texto(cx, &a, "src/a.rs"), "fn main() {}\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.rs"), "fn main() {}\r\n");
}

/// O formatador escolheu CRLF; desfeito até o texto do disco, a escolha cai e o arquivo segue em LF.
#[gpui_kit::test]
fn texto_limpo_apaga_a_escolha_do_formatador(cx: &mut TestAppContext) {
    let (tmp, j, a) = formatado_com_crlf(cx, "limpo-apaga", Rc::default());
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-z");
    assert_eq!(texto(cx, &a, "src/a.ts"), "const  x=1\n");
    assert!(nao_salvos(cx, &a).is_empty());
    digitar(cx, j, &e, "// y\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.ts"), "const  x=1\n// y\n");
}

/// Outro programa troca só o fim de linha do arquivo: a base acompanha o disco e a escolha do formatador continua.
#[gpui_kit::test]
fn adotar_o_fim_de_linha_mantem_a_escolha_do_formatador(cx: &mut TestAppContext) {
    let (tmp, j, a) = formatado_com_crlf(cx, "adota-mantem", Rc::default());
    std::fs::write(tmp.0.join("src/a.ts"), "const  x=1\r").unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.ts"), "const x = 1;\r\n");
    assert!(nao_salvos(cx, &a).is_empty());
}

/// B2: desfeita a edição até o texto do disco, a faixa "O arquivo mudou no disco" some na hora.
#[gpui_kit::test]
fn desfazer_ate_limpo_tira_a_faixa_do_disco(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_disco_alterado(cx, "desfazer-faixa", "export const b = 20;\n");
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-z");
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 2;\n");
    assert!(nao_salvos(cx, &a).is_empty());
    assert!(!existe(cx, j, "usar-disco"));
    // A consulta seguinte, já com a aba limpa, traz a versão do disco.
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 20;\n");
}

fn esperar(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(std::time::Duration::from_millis(ms));
    cx.run_until_parked();
}

/// R3: a versão do disco que a edição substitui mudou o fim de linha; o Manter grava com o da base, como no HEAD.
#[gpui_kit::test]
fn manter_grava_com_o_fim_de_linha_da_base(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "manter-quebra", "export const b = 20;\r\n");
    clicar(cx, j, "manter-edicao");
    clicar(cx, j, "cmp-confirmar");
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 2;\n// minha\n");
    assert!(nao_salvos(cx, &a).is_empty());
}

/// Rascunho, conflito e arquivos sujos: o "não salvos" segue a ordem das abas, e quem fica limpo sai dele.
#[gpui_kit::test]
fn nao_salvos_mistura_rascunho_conflito_e_arquivo_na_ordem_das_abas(cx: &mut TestAppContext) {
    let tmp = Tmp::new("sujos-ordem");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// b\n");
    com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: "src/c.ts".into() }, FIXA, w, cx));
    com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito("src/c.ts", "<<<<<<< a\n", "resolvido\n", "r1", cx));
    com(cx, j, &a, |a, w, cx| a.novo_arquivo(w, cx));
    let rascunho = cx.read(|cx| a.read(cx).editor_de("")).expect("editor do rascunho");
    digitar(cx, j, &rascunho, "novo");
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// a\n");
    let ordem: Vec<String> = cx.read(|cx| {
        a.read(cx).workspace().abas().map(|t| t.alvo.caminho().map_or_else(|| "Sem título-1".to_string(), str::to_string)).collect()
    });
    assert_eq!(ordem.len(), 4);
    assert_eq!(nao_salvos(cx, &a), ordem);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    let sem_a: Vec<String> = ordem.iter().filter(|p| *p != "src/a.ts").cloned().collect();
    assert_eq!(nao_salvos(cx, &a), sem_a);
}


#[gpui_kit::test]
fn atualizar_ignora_pre_leitura_antiga_ao_abrir(cx: &mut TestAppContext) {
    let tmp = Tmp::new("atualizar-pre");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.pre_carregar("src/a.ts", w, cx));
    std::fs::write(tmp.0.join("src/a.ts"), "versão atual\n").unwrap();
    com(cx, j, &a, |a, w, cx| {
        a.abrir_alvo(Alvo::arquivo("doc", "src/a.ts"), Abertura::default(), w, cx);
        a.atualizar(w, cx);
    });
    assert_eq!(texto(cx, &a, "src/a.ts"), "versão atual\n");
    assert!(nao_salvos(cx, &a).is_empty());
}

#[gpui_kit::test]
fn salvar_sem_quebras_esquece_o_crlf_do_formatador(cx: &mut TestAppContext) {
    let (tmp, j, a) = formatado_com_crlf(cx, "sem-quebras", Rc::default());
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-end backspace");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.ts"), "const x = 1;");
    digitar(cx, j, &e, "\n// nova linha\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(ler(&tmp, "src/a.ts"), "const x = 1;\n// nova linha\n");
}

#[gpui_kit::test]
fn manter_obsoleto_tira_a_faixa_quando_o_disco_volta_a_base(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "manter-obsoleto", "export const b = 20;\n");
    clicar(cx, j, "manter-edicao");
    std::fs::write(tmp.0.join("src/b.ts"), "export const b = 2;\n").unwrap();
    clicar(cx, j, "cmp-confirmar");
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 2;\n");
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 2;\n// minha\n");
    assert!(!existe(cx, j, "usar-disco"));
}

#[gpui_kit::test]
fn falha_ao_salvar_binario_preserva_o_rascunho_sem_oferecer_usar(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "salvar-binario", "export const b = 20;\n");
    std::fs::write(tmp.0.join("src/b.ts"), [0, 1, 0, 255]).unwrap();
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 2;\n// minha\n");
    assert_eq!(nao_salvos(cx, &a), ["src/b.ts"]);
    assert!(!existe(cx, j, "usar-disco"));
}

#[gpui_kit::test]
fn sujar_de_novo_restaura_a_faixa_do_disco(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_disco_alterado(cx, "sujar-de-novo", "export const b = 20;\n");
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-z");
    assert!(!existe(cx, j, "usar-disco"));
    digitar(cx, j, &e, "// outra edição");
    assert!(existe(cx, j, "usar-disco"));
}

#[gpui_kit::test]
fn manter_recusado_preserva_edicao_posterior(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "manter-editado", "export const b = 20;\n");
    clicar(cx, j, "manter-edicao");
    let preso = segurar(&tmp.0.join("src/b.ts"));
    clicar(cx, j, "cmp-confirmar");
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// depois");
    drop(preso);
    esperar(cx, 300);
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 20;\n");
    assert!(texto(cx, &a, "src/b.ts").ends_with("// depois"));
}

fn salvar_como_com_destino_ocupado(cx: &mut TestAppContext, nome: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>, std::fs::File) {
    let tmp = Tmp::new(nome);
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// antes\n");
    let destino = tmp.0.join("src/b.ts");
    let preso = segurar(&destino);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa_como(w, cx));
    cx.simulate_new_path_selection(move |_| Some(destino));
    cx.run_until_parked();
    (tmp, j, a, preso)
}

#[gpui_kit::test]
fn salvar_como_recusado_preserva_edicao_posterior(cx: &mut TestAppContext) {
    let (tmp, j, a, preso) = salvar_como_com_destino_ocupado(cx, "como-editado");
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// depois");
    drop(preso);
    esperar(cx, 300);
    assert_eq!(nao_salvos(cx, &a), ["src/a.ts"]);
    assert!(texto(cx, &a, "src/a.ts").ends_with("// depois"));
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 2;\n");
}

#[gpui_kit::test]
fn salvar_como_recusado_nao_recria_destino_movido(cx: &mut TestAppContext) {
    let (tmp, j, a, preso) = salvar_como_com_destino_ocupado(cx, "como-movido");
    drop(preso);
    std::fs::rename(tmp.0.join("src/b.ts"), tmp.0.join("src/movido.ts")).unwrap();
    com(cx, j, &a, |a, _, cx| a.remapear("src/b.ts", "src/movido.ts", cx));
    esperar(cx, 300);
    assert!(!tmp.0.join("src/b.ts").exists());
    assert_eq!(ler(&tmp, "src/movido.ts"), "export const b = 2;\n");
}

#[gpui_kit::test]
fn salvar_como_recusado_nao_ativa_aba_de_outro_projeto(cx: &mut TestAppContext) {
    let (tmp, j, a, preso) = salvar_como_com_destino_ocupado(cx, "como-projeto-origem");
    let outro = Tmp::new("como-outro-projeto");
    com(cx, j, &a, |a, w, cx| a.definir_projeto(outro.raiz(), w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/b.ts", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/c.ts", FIXA, w, cx));
    drop(preso);
    esperar(cx, 300);
    assert_eq!(cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().alvo.caminho().unwrap().to_string()), "src/c.ts");
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 2;\n");
}

#[gpui_kit::test]
fn fechar_rascunho_depois_da_recusa_permite_salvar_sem_aviso(cx: &mut TestAppContext) {
    let tmp = Tmp::new("fechar-rascunho-salvando");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.novo_arquivo(w, cx));
    let e = cx.read(|cx| a.read(cx).editor_de("")).unwrap();
    digitar(cx, j, &e, "rascunho\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    let destino = tmp.0.join("src/b.ts");
    let preso = segurar(&destino);
    cx.simulate_new_path_selection({
        let destino = destino.clone();
        move |_| Some(destino)
    });
    cx.run_until_parked();
    com(cx, j, &a, |a, w, cx| a.fechar(Escopo::Todas(Grupo::A), w, cx));
    clicar(cx, j, "save");
    assert!(cx.did_prompt_for_new_path());
    drop(preso);
    cx.simulate_new_path_selection(move |_| Some(destino));
    cx.run_until_parked();
    assert_eq!(ler(&tmp, "src/b.ts"), "rascunho\n");
    assert!(nomes(cx, &a, Grupo::A).is_empty());
    assert!(cx.read(|cx| a.read(cx).aviso().is_none()));
}

#[gpui_kit::test]
fn primeiro_salvamento_promove_vista_dividida_que_ficou_aberta(cx: &mut TestAppContext) {
    let tmp = Tmp::new("primeiro-salvar-dividido");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.novo_arquivo(w, cx));
    let id = cx.read(|cx| a.read(cx).workspace().aba_focada().unwrap().id.clone());
    com(cx, j, &a, |a, w, cx| a.dividir(&id, w, cx));
    let e = cx.read(|cx| a.read(cx).editor_de("")).unwrap();
    digitar(cx, j, &e, "rascunho\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    com(cx, j, &a, |a, w, cx| a.fechar(Escopo::Todas(Grupo::A), w, cx));
    let destino = tmp.0.join("src/novo.ts");
    cx.simulate_new_path_selection(move |_| Some(destino));
    cx.run_until_parked();
    assert_eq!(ler(&tmp, "src/novo.ts"), "rascunho\n");
    assert_eq!(cx.read(|cx| a.read(cx).caminhos_abertos()), ["src/novo.ts"]);
    assert!(cx.read(|cx| a.read(cx).workspace().abas().all(|t| matches!(t.alvo, Alvo::File { .. }))));
}

fn avisos(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| orquestrador_ui::avisos::visiveis(cx).iter().map(|a| a.titulo.to_string()).collect())
}

/// "Salvar como" no próprio caminho do arquivo, que está em uso: vai pelo Ctrl+S, que tenta de novo até gravar.
#[gpui_kit::test]
fn salvar_como_no_proprio_caminho_tenta_de_novo(cx: &mut TestAppContext) {
    let tmp = Tmp::new("como-proprio");
    let arquivo = tmp.0.join("src/a.ts");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    let preso = segurar(&arquivo);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa_como(w, cx));
    let destino = arquivo.clone();
    cx.simulate_new_path_selection(move |_| Some(destino));
    cx.run_until_parked();
    esperar(cx, 300);
    drop(preso);
    esperar(cx, 300);
    assert!(ler(&tmp, "src/a.ts").ends_with("// x"));
    assert!(nao_salvos(cx, &a).is_empty());
}

/// "Salvar como" no próprio caminho com um Ctrl+S em curso: entra na fila dele, sem "ainda está sendo gravado".
#[gpui_kit::test]
fn salvar_como_no_proprio_caminho_espera_a_gravacao_em_curso(cx: &mut TestAppContext) {
    let tmp = Tmp::new("como-proprio-fila");
    let arquivo = tmp.0.join("src/a.ts");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// x");
    let preso = segurar(&arquivo);
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    digitar(cx, j, &e, " // y");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa_como(w, cx));
    let destino = arquivo.clone();
    cx.simulate_new_path_selection(move |_| Some(destino));
    cx.run_until_parked();
    drop(preso);
    esperar(cx, 300);
    assert!(ler(&tmp, "src/a.ts").ends_with("// x // y"));
    assert!(nao_salvos(cx, &a).is_empty());
    assert!(!avisos(cx).iter().any(|t| t.contains("ainda está sendo gravado")));
}

/// R2: rascunho que começa com U+FEFF salvo como arquivo novo: a base fica como a leitura a verá (BOM e o resto), e o
/// Ctrl+S seguinte grava em vez de acusar alteração externa.
#[gpui_kit::test]
fn salvar_como_texto_com_feff_registra_a_base_como_o_disco(cx: &mut TestAppContext) {
    let tmp = Tmp::new("como-feff");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.novo_arquivo(w, cx));
    let e = cx.read(|cx| a.read(cx).editor_de("")).unwrap();
    digitar(cx, j, &e, "\u{FEFF}abc");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    let destino = tmp.0.join("src/novo.ts");
    cx.simulate_new_path_selection(move |_| Some(destino));
    cx.run_until_parked();
    assert_eq!(std::fs::read(tmp.0.join("src/novo.ts")).unwrap(), "\u{FEFF}abc".as_bytes());
    digitar(cx, j, &e, "d");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert!(!existe(cx, j, "usar-disco"), "sem acusar alteração externa");
    assert_eq!(cx.read(|cx| a.read(cx).erro_gravacao("src/novo.ts").map(str::to_string)), None);
    assert!(nao_salvos(cx, &a).is_empty());
    assert_eq!(std::fs::read(tmp.0.join("src/novo.ts")).unwrap(), "\u{FEFF}\u{FEFF}abcd".as_bytes(), "o BOM e o texto do editor");
}

/// R4: renomeado com a leitura a caminho e recriado no caminho antigo: a resposta do caminho antigo é descartada, e o
/// caminho novo é lido na hora (sem esperar a consulta), com a linha e a coluna pedidas.
#[gpui_kit::test]
fn leitura_de_antes_de_renomear_e_descartada(cx: &mut TestAppContext) {
    let tmp = Tmp::new("ler-renomear");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| {
        a.abrir_arquivo("src/a.ts", Abertura { permanente: true, linha: Some(2), coluna: Some(3), ..Default::default() }, w, cx);
        std::fs::rename(tmp.0.join("src/a.ts"), tmp.0.join("src/d.ts")).unwrap();
        std::fs::write(tmp.0.join("src/a.ts"), "outro a\n").unwrap();
        a.remapear("src/a.ts", "src/d.ts", cx);
    });
    let e = cx.read(|cx| a.read(cx).editor_de("src/d.ts")).expect("src/d.ts lido na hora");
    assert_eq!(texto(cx, &a, "src/d.ts"), "const a = 1;\nconst b = 2;\n", "os bytes de src/a.ts não viram src/d.ts");
    let p = cx.read(|cx| e.read(cx).cursor_position());
    assert_eq!((p.line, p.character), (1, 2), "linha 2, coluna 3");
    assert!(nao_salvos(cx, &a).is_empty());
}

/// `Ɫ` (3 bytes) e `ɫ` (2 bytes) são o mesmo no NTFS: abas, documento e rascunho de conflito vão para o caminho novo com
/// o resto do caminho original.
#[gpui_kit::test]
fn remapear_sem_caixa_mantem_o_resto_do_caminho(cx: &mut TestAppContext) {
    let tmp = Tmp::new("remapear-caixa");
    std::fs::create_dir_all(tmp.0.join("ɫ")).unwrap();
    std::fs::write(tmp.0.join("ɫ/Ação.ts"), "a\n").unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("ɫ/Ação.ts", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_alvo(Alvo::Conflict { path: "ɫ/é.ts".into() }, FIXA, w, cx));
    com(cx, j, &a, |a, _, cx| a.definir_rascunho_conflito("ɫ/é.ts", "<<<<<<< a\n", "p1", "r1", cx));
    com(cx, j, &a, |a, _, cx| a.remapear("Ɫ", "novo", cx));
    assert_eq!(cx.read(|cx| a.read(cx).caminhos_abertos()), ["novo/Ação.ts", "novo/é.ts"]);
    assert_eq!(texto(cx, &a, "novo/Ação.ts"), "a\n", "o documento acompanha a aba");
    assert_eq!(cx.read(|cx| a.read(cx).rascunho_conflito("novo/é.ts")).map(|r| r.draft).as_deref(), Some("p1"));
}

/// A busca por caminho segue a regra de caixa dos caminhos (caractere a caractere, como o Windows): a pasta `ΟΔΟΣ` e
/// `οδοσ` são a mesma, embora o `to_lowercase` do texto todo troque o `Σ` final por `ς`.
#[gpui_kit::test]
fn abrir_com_outra_caixa_usa_o_mesmo_documento(cx: &mut TestAppContext) {
    let tmp = Tmp::new("abrir-caixa");
    std::fs::create_dir_all(tmp.0.join("ΟΔΟΣ")).unwrap();
    std::fs::write(tmp.0.join("ΟΔΟΣ/a.md"), "# a\n").unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("ΟΔΟΣ/a.md", FIXA, w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("οδοσ/a.md", FIXA, w, cx));
    assert_eq!(cx.read(|cx| a.read(cx).caminhos_abertos()), ["ΟΔΟΣ/a.md"]);
}

/// R5: a consulta viu outra versão do disco com o "Usar o disco" aberto: a comparação fecha com aviso, o rascunho fica e
/// a faixa mostra a versão de agora.
#[gpui_kit::test]
fn usar_disco_obsoleto_avisa_e_mantem_o_rascunho(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "usar-obsoleto", "export const b = 20;\n");
    clicar(cx, j, "usar-disco");
    std::fs::write(tmp.0.join("src/b.ts"), "export const b = 200;\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    clicar(cx, j, "cmp-confirmar");
    assert!(!existe(cx, j, "cmp-confirmar"), "a comparação fecha");
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 2;\n// minha\n");
    assert!(existe(cx, j, "usar-disco"), "a faixa da versão nova");
    assert!(avisos(cx).iter().any(|t| t == "O arquivo mudou no disco e você tem alterações."), "{:?}", avisos(cx));
    clicar(cx, j, "usar-disco");
    clicar(cx, j, "cmp-confirmar");
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 200;\n", "a versão nova, comparada de novo");
}

/// O disco voltou à base com o "Usar o disco" aberto: confirmar usa a versão do disco (a base), sem aviso; o rascunho sai
/// e a aba fica limpa com o texto do disco.
#[gpui_kit::test]
fn usar_disco_obsoleto_sem_aviso_quando_o_disco_volta_a_base(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "usar-volta-base", "export const b = 20;\n");
    clicar(cx, j, "usar-disco");
    std::fs::write(tmp.0.join("src/b.ts"), "export const b = 2;\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    clicar(cx, j, "cmp-confirmar");
    assert!(!existe(cx, j, "cmp-confirmar") && !existe(cx, j, "usar-disco"));
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 2;\n", "o texto do disco");
    assert!(nao_salvos(cx, &a).is_empty(), "a aba fica limpa");
    assert_eq!(ler(&tmp, "src/b.ts"), "export const b = 2;\n", "usar não grava");
    assert!(avisos(cx).is_empty(), "{:?}", avisos(cx));
}

/// Renomeado com a comparação aberta: ela fecha (os botões não agiriam mais) e o rascunho segue no caminho novo.
#[gpui_kit::test]
fn renomear_com_a_comparacao_aberta_fecha_e_mantem_o_rascunho(cx: &mut TestAppContext) {
    for botao in ["usar-disco", "manter-edicao"] {
        let (tmp, j, a) = com_disco_alterado(cx, &format!("cmp-renomear-{botao}"), "export const b = 20;\n");
        clicar(cx, j, botao);
        assert!(existe(cx, j, "cmp-confirmar"));
        std::fs::rename(tmp.0.join("src/b.ts"), tmp.0.join("src/d.ts")).unwrap();
        com(cx, j, &a, |a, _, cx| a.remapear("src/b.ts", "src/d.ts", cx));
        assert!(!existe(cx, j, "cmp-confirmar"), "{botao}: a comparação fecha");
        assert_eq!(texto(cx, &a, "src/d.ts"), "export const b = 2;\n// minha\n");
        assert_eq!(nao_salvos(cx, &a), ["src/d.ts"]);
    }
}

/// R5: o arquivo sumiu com o "Usar o disco" aberto: a comparação fecha com o motivo da leitura e o rascunho fica.
#[gpui_kit::test]
fn usar_disco_de_arquivo_que_sumiu_avisa_e_mantem_o_rascunho(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_disco_alterado(cx, "usar-sumiu", "export const b = 20;\n");
    clicar(cx, j, "usar-disco");
    std::fs::remove_file(tmp.0.join("src/b.ts")).unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    clicar(cx, j, "cmp-confirmar");
    assert!(!existe(cx, j, "cmp-confirmar"), "a comparação fecha");
    assert_eq!(texto(cx, &a, "src/b.ts"), "export const b = 2;\n// minha\n");
    assert_eq!(nao_salvos(cx, &a), ["src/b.ts"]);
    assert!(avisos(cx).iter().any(|t| t == "Arquivo não encontrado: src/b.ts"), "{:?}", avisos(cx));
}

/// A1: a pré-leitura de um projeto não abre no outro, mesmo com o mesmo caminho relativo.
#[gpui_kit::test]
fn pre_leitura_nao_passa_para_outro_projeto(cx: &mut TestAppContext) {
    let tmp = Tmp::new("pre-projeto-a");
    let outro = Tmp::new("pre-projeto-b");
    std::fs::write(outro.0.join("src/a.ts"), "do outro projeto\n").unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.pre_carregar("src/a.ts", w, cx));
    com(cx, j, &a, |a, w, cx| a.definir_projeto(outro.raiz(), w, cx));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    assert_eq!(texto(cx, &a, "src/a.ts"), "do outro projeto\n");
}

/// A2: A→B, Ctrl+S, desfeito até A e Ctrl+S de novo com a gravação em curso: o segundo espera e o disco termina em A.
#[gpui_kit::test]
fn salvar_limpo_durante_a_gravacao_espera_e_grava_o_texto(cx: &mut TestAppContext) {
    let tmp = Tmp::new("salvar-limpo-durante");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    let original = "const a = 1;\nconst b = 2;\n";
    cx.update_window(j.into(), |_, window, cx| {
        e.update(cx, |s, cx| {
            let fim = s.text().len();
            s.set_selected_range(fim..fim, cx);
            s.insert("// b", window, cx);
        });
        a.update(cx, |a, cx| a.salvar_ativa(window, cx));
        e.update(cx, |s, cx| {
            s.select_all(window, cx);
            s.replace(original, window, cx);
        });
        a.update(cx, |a, cx| a.salvar_ativa(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(ler(&tmp, "src/a.ts"), original);
    assert!(nao_salvos(cx, &a).is_empty());
}

/// A3: o byte inválido trocado por fora pelo U+FFFD válido, com o mesmo texto: o arquivo deixa de ser somente leitura e
/// a edição grava.
#[gpui_kit::test]
fn somente_leitura_acompanha_o_disco_com_o_mesmo_texto(cx: &mut TestAppContext) {
    let tmp = Tmp::new("utf8-de-volta");
    std::fs::write(tmp.0.join("src/a.ts"), b"a\xFFb\n").unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    assert_eq!(texto(cx, &a, "src/a.ts"), "a\u{FFFD}b\n");
    std::fs::write(tmp.0.join("src/a.ts"), "a\u{FFFD}b\n").unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    let e = editor_ativo(cx, &a);
    digitar(cx, j, &e, "// ok\n");
    com(cx, j, &a, |a, w, cx| a.salvar_ativa(w, cx));
    assert_eq!(cx.read(|cx| a.read(cx).erro_gravacao("src/a.ts").map(str::to_string)), None);
    assert_eq!(ler(&tmp, "src/a.ts"), "a\u{FFFD}b\n// ok\n");
    assert!(nao_salvos(cx, &a).is_empty());
}

// ---- Barras de rolagem ----

fn quadro(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
    cx.run_until_parked();
}

fn passar(cx: &mut VisualTestContext, ms: u64) {
    quadro(cx);
    cx.executor().advance_clock(std::time::Duration::from_millis(ms));
    quadro(cx);
}

/// Os polegadores à vista: os quads pintados numa das três cores dele, com alguma opacidade, e essa opacidade. A
/// sobreposição do minimapa tem a mesma cor: quem chama separa pela medida.
fn polegadores(cx: &mut VisualTestContext) -> Vec<(Bounds<Pixels>, f32)> {
    cx.update(|window, _| {
        let escala = window.scale_factor();
        let cores = [cor::barra_polegador(), cor::barra_polegador_hover(), cor::barra_polegador_arrastando()];
        window
            .painted_quads()
            .into_iter()
            .filter_map(|q| {
                let pintada = q.background.as_solid()?;
                let do_polegador = cores.iter().any(|c| (c.h, c.s, c.l) == (pintada.h, pintada.s, pintada.l));
                (do_polegador && pintada.a > 0.0).then(|| {
                    let b = q.bounds;
                    let origem = point(px(b.origin.x.as_f32() / escala), px(b.origin.y.as_f32() / escala));
                    let medida = size(px(b.size.width.as_f32() / escala), px(b.size.height.as_f32() / escala));
                    (Bounds::new(origem, medida), pintada.a)
                })
            })
            .collect()
    })
}

/// O polegador de 14 px do editor, se à vista.
fn polegador_do_editor(cx: &mut VisualTestContext) -> Option<(Bounds<Pixels>, f32)> {
    polegadores(cx).into_iter().find(|(b, _)| b.size.width == px(14.))
}

/// A barra do editor é a de 14 px na borda direita da área, por cima do minimapa: aparece com o mouse em qualquer ponto
/// do editor, o polegador e o trilho recebem o mouse, o minimapa ao lado continua com o clique dele, e sair apaga em
/// linha reta.
#[gpui_kit::test]
fn barra_do_editor_fica_por_cima_do_minimapa(cx: &mut TestAppContext) {
    let tmp = Tmp::new("barra-editor");
    let linhas: String = (1..=500).map(|i| format!("const v{i} = {i};\n")).collect();
    std::fs::write(tmp.0.join("src/longo.ts"), linhas).unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    // Como no Windows com a opção padrão: a barra esconde sozinha.
    cx.update(|cx| gpui_kit::base::Theme::global_mut(cx).scrollbar = orquestrador_ui::tema::tema_barra(true));
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/longo.ts", FIXA, w, cx));
    let e = editor_ativo(cx, &a);
    let mut v = VisualTestContext::from_window(j.into(), cx);
    let v = &mut v;
    passar(v, 2000);
    let area = v.update(|_, cx| e.read(cx).input_bounds());
    let topo = |v: &mut VisualTestContext| -v.update(|_, cx| e.read(cx).scroll_offset().y);
    assert_eq!(polegadores(v).len(), 0, "escondida sem o mouse no editor");

    v.simulate_mouse_move(area.center(), None, Modifiers::default());
    passar(v, 200);
    let (parado, _) = polegador_do_editor(v).expect("à vista com o mouse no texto");
    assert_eq!(parado.right(), px(1000.), "na borda direita da área");
    assert_eq!(polegadores(v).iter().filter(|(b, _)| b.size.width == px(14.)).count(), 1, "uma barra só");

    // Arrastar o polegador, que está sobre o minimapa.
    let de = parado.center();
    let ate = de + point(px(0.), px(200.));
    v.simulate_mouse_down(de, MouseButton::Left, Modifiers::default());
    quadro(v);
    v.simulate_mouse_move(ate, Some(MouseButton::Left), Modifiers::default());
    passar(v, 50);
    let (arrastado, alfa) = polegador_do_editor(v).expect("arrastando");
    assert_eq!(alfa, cor::barra_polegador_arrastando().a, "o polegador recebeu o mouse");
    assert!((arrastado.origin.y - parado.origin.y - px(200.)).abs() <= px(1.), "acompanha o ponteiro: {arrastado:?}");
    assert!(topo(v) > px(2000.), "o arrasto rolou o editor: {:?}", topo(v));
    v.simulate_mouse_up(ate, MouseButton::Left, Modifiers::default());
    quadro(v);

    let rolar_ao_topo = |v: &mut VisualTestContext| {
        v.update(|_, cx| e.update(cx, |s, cx| s.set_scroll_offset(Point::default(), cx)));
        quadro(v);
    };
    // Clique no trilho: o polegador vai para o ponteiro.
    rolar_ao_topo(v);
    let no_trilho = point(px(993.), area.top() + px(300.));
    v.simulate_click(no_trilho, Modifiers::default());
    quadro(v);
    let (centrado, _) = polegador_do_editor(v).expect("à vista");
    assert!((centrado.center().y - no_trilho.y).abs() <= px(1.), "trilho: {centrado:?}");

    // Ao lado da faixa o clique continua sendo do minimapa (8 px do editor por pixel, menos meia tela).
    rolar_ao_topo(v);
    let no_minimapa = point(px(970.), area.top() + px(300.));
    v.simulate_click(no_minimapa, Modifiers::default());
    quadro(v);
    let esperado = px(300. * 8.) - area.size.height / 2.;
    assert!((topo(v) - esperado).abs() <= px(2.), "minimapa: {:?} em vez de {esperado:?}", topo(v));

    // Com a busca do editor aberta, a barra começa onde o texto começa, abaixo do painel dela.
    v.update(|window, cx| e.update(cx, |s, cx| s.focus(window, cx)));
    quadro(v);
    v.simulate_keystrokes("ctrl-f");
    rolar_ao_topo(v);
    let texto = v.update(|_, cx| e.read(cx).input_bounds());
    assert!(texto.top() > area.top(), "o painel de busca abriu acima do texto");
    v.simulate_mouse_move(texto.center(), None, Modifiers::default());
    passar(v, 200);
    let (com_busca, _) = polegador_do_editor(v).expect("à vista");
    assert_eq!(com_busca.top(), texto.top());

    // Sair da área apaga na hora, e o fade é linear: na metade do tempo, metade da opacidade.
    passar(v, 100);
    v.simulate_mouse_move(point(px(500.), area.top() - px(10.)), None, Modifiers::default());
    passar(v, 400);
    let (_, alfa) = polegador_do_editor(v).expect("ainda apagando");
    let meio = cor::barra_polegador().a / 2.;
    assert!((alfa - meio).abs() < 0.03, "linear: {alfa} em vez de {meio}");
    passar(v, 400);
    assert!(polegador_do_editor(v).is_none(), "apagada aos 800 ms");
}

/// A barra da tabela larga do Preview cabe na faixa reservada embaixo dela, sem invadir as linhas.
#[gpui_kit::test]
fn barra_da_tabela_cabe_na_faixa(cx: &mut TestAppContext) {
    let tmp = Tmp::new("barra-tabela");
    let linha: String = (1..=20).map(|i| format!("| coluna número {i} ")).collect::<String>() + "|\n";
    let tabela = format!("{linha}{}|\n{linha}", "|---".repeat(20));
    std::fs::write(tmp.0.join("docs/larga.md"), tabela).unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("docs/larga.md", FIXA, w, cx));
    clicar(cx, j, "md-preview");
    let mut v = VisualTestContext::from_window(j.into(), cx);
    let v = &mut v;
    quadro(v);
    quadro(v);
    let faixa = v.debug_bounds("md-tabela-faixa").expect("a tabela não cabe");
    let na_faixa: Vec<_> = polegadores(v).into_iter().filter(|(b, _)| b.bottom() > faixa.top() && b.top() < faixa.bottom()).collect();
    assert_eq!(na_faixa.len(), 1, "{na_faixa:?}");
    let (polegador, _) = na_faixa[0];
    assert_eq!((polegador.top(), polegador.size.height), (faixa.top(), faixa.size.height), "do tamanho da faixa");
}

/// Listas, blocos de código e fórmulas que não cabem ganham a barra: cada área precisa mesmo transbordar para ela
/// aparecer. Aqui a opção do Windows é "sempre mostrar", a da plataforma de teste.
#[gpui_kit::test]
fn listas_e_blocos_que_nao_cabem_tem_barra(cx: &mut TestAppContext) {
    let tmp = Tmp::new("barra-listas");
    for i in 0..60 {
        std::fs::write(tmp.0.join(format!("src/comum{i:02}.ts")), "x\n").unwrap();
    }
    let titulos: String = (0..80).map(|i| format!("## Título {i}\n\n")).collect();
    let longa = "const nome = 'um valor bem comprido'; ".repeat(20);
    let formula = vec!["x_{1}"; 80].join(" + ");
    std::fs::write(tmp.0.join("docs/blocos.md"), format!("```ts\n{longa}\nfim\n```\n\n$$\n{formula}\n$$\n\n{titulos}")).unwrap();
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    let mut v = VisualTestContext::from_window(j.into(), cx);
    let v = &mut v;

    com(cx, j, &a, |a, w, cx| a.abrir_rapido(w, cx));
    quadro(v);
    v.simulate_input("comum");
    esperar(cx, 200);
    quadro(v);
    quadro(v);
    assert_eq!(polegadores(v).iter().filter(|(b, _)| b.size.width == px(10.)).count(), 1, "abrir rápido");
    v.simulate_keystrokes("escape");

    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("docs/blocos.md", FIXA, w, cx));
    clicar(cx, j, "md-preview");
    quadro(v);
    quadro(v);
    let de_lado: Vec<_> = polegadores(v).into_iter().filter(|(b, _)| b.size.height == px(10.)).collect();
    assert_eq!(de_lado.len(), 2, "o bloco de código e a fórmula: {de_lado:?}");

    let p = cx.read(|cx| a.read(cx).previa_ativa()).expect("Preview da aba");
    cx.update(|cx| p.update(cx, |p, cx| p.alternar_sumario(cx)));
    quadro(v);
    quadro(v);
    let no_sumario = polegadores(v).iter().filter(|(b, _)| b.size.width == px(10.)).count();
    cx.update(|cx| p.update(cx, |p, cx| p.alternar_sumario(cx)));
    assert_eq!(no_sumario, 1, "sumário");

    let de_10 = |v: &mut VisualTestContext| {
        quadro(v);
        quadro(v);
        polegadores(v).iter().filter(|(b, _)| b.size.width == px(10.)).count()
    };
    // O seletor das migalhas, na pasta `src` com os 60 arquivos.
    com(cx, j, &a, |a, w, cx| a.abrir_arquivo("src/a.ts", FIXA, w, cx));
    quadro(v);
    let e = editor_ativo(cx, &a);
    let topo_do_texto = v.update(|_, cx| e.read(cx).input_bounds()).top();
    // O nome do arquivo na linha das migalhas, logo acima do texto, abre a pasta dele.
    v.simulate_click(point(px(70.), topo_do_texto - px(11.)), Modifiers::default());
    assert_eq!(de_10(v), 1, "seletor das migalhas");
    v.simulate_click(point(px(900.), px(700.)), Modifiers::default());

    // A comparação com o disco.
    digitar(cx, j, &e, "// minha\n");
    std::fs::write(tmp.0.join("src/a.ts"), "linha do disco\n".repeat(100)).unwrap();
    com(cx, j, &a, |a, w, cx| a.atualizar(w, cx));
    clicar(cx, j, "usar-disco");
    assert_eq!(de_10(v), 1, "comparação");
}

// ---- Teclado da área ----

/// Conta as teclas que chegaram ao fim sem ninguém consumir: `observe_keystrokes` não vê as de `stop_propagation`.
struct Sobras(Rc<std::cell::Cell<usize>>);

impl Sobras {
    fn observar(cx: &mut TestAppContext) -> Sobras {
        let n = Rc::new(std::cell::Cell::new(0));
        let conta = n.clone();
        cx.update(|cx| {
            cx.observe_keystrokes(move |ev, _, _| {
                if ev.action.is_none() {
                    conta.set(conta.get() + 1);
                }
            })
            .detach();
        });
        Sobras(n)
    }

    /// Aperta `tecla` com o foco na própria área. Verdadeiro se ela seguiu adiante.
    fn segue(&self, cx: &mut TestAppContext, j: WindowHandle<Root>, a: &Entity<AreaEditor>, tecla: &str) -> bool {
        let antes = self.0.get();
        na_area(cx, j, a, tecla);
        self.0.get() > antes
    }
}

/// Aperta `tecla` com o foco na própria área: sem os atalhos do editor de texto no caminho.
fn na_area(cx: &mut TestAppContext, j: WindowHandle<Root>, a: &Entity<AreaEditor>, tecla: &str) {
    let a = a.clone();
    cx.update_window(j.into(), |_, window, cx| {
        let foco = a.read(cx).foco.clone();
        foco.focus(window, cx);
        window.press(tecla, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// `a.ts`, `b.ts` e `c.ts` permanentes, com o `c.ts` focado.
fn com_tres_abas(cx: &mut TestAppContext, nome: &str) -> (Tmp, WindowHandle<Root>, Entity<AreaEditor>) {
    let tmp = Tmp::new(nome);
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    for f in ["src/a.ts", "src/b.ts", "src/c.ts"] {
        com(cx, j, &a, |a, w, cx| a.abrir_arquivo(f, FIXA, w, cx));
    }
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("nada".into()));
    (tmp, j, a)
}

fn caminhos(cx: &mut TestAppContext, a: &Entity<AreaEditor>) -> Vec<String> {
    nomes(cx, a, Grupo::A).into_iter().map(|(c, _)| c).collect()
}

/// A aba focada: o caminho (vazio no rascunho) e se está fixa.
fn focada(cx: &mut TestAppContext, a: &Entity<AreaEditor>) -> (String, bool) {
    cx.read(|cx| {
        let t = a.read(cx).workspace().aba_focada().expect("aba focada");
        (t.alvo.caminho().unwrap_or("").to_string(), t.pinned)
    })
}

fn grupos(cx: &mut TestAppContext, a: &Entity<AreaEditor>) -> usize {
    cx.read(|cx| a.read(cx).workspace().groups.len())
}

fn clipboard(cx: &mut TestAppContext) -> String {
    cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
}

/// O foco está no editor de texto da aba focada.
fn texto_com_foco(cx: &mut TestAppContext, j: WindowHandle<Root>, a: &Entity<AreaEditor>) -> bool {
    use gpui_kit::Focusable as _;
    let e = editor_ativo(cx, a);
    cx.update_window(j.into(), |_, window, cx| e.read(cx).focus_handle(cx).is_focused(window)).unwrap()
}

#[gpui_kit::test]
fn teclado_ctrl_w_e_ctrl_f4_fecham_a_aba_focada(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-fechar");
    let s = Sobras::observar(cx);
    assert!(!s.segue(cx, j, &a, "ctrl-w"));
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "src/b.ts"]);
    assert!(!s.segue(cx, j, &a, "ctrl-f4"));
    assert_eq!(caminhos(cx, &a), ["src/a.ts"]);
    assert!(!s.segue(cx, j, &a, "ctrl-win-w"), "a tecla Win não entra na comparação");
    assert!(caminhos(cx, &a).is_empty());
    // Sem aba focada, quem pede uma não faz nada e a tecla segue adiante.
    for t in ["ctrl-w", "ctrl-f4", "alt-shift-c", "ctrl-\\", "ctrl-shift-\\", "ctrl-alt-\\"] {
        assert!(s.segue(cx, j, &a, t), "{t}");
    }
    assert_eq!(clipboard(cx), "nada");
    assert_eq!((grupos(cx, &a), caminhos(cx, &a).len()), (1, 0));
}

#[gpui_kit::test]
fn teclado_ctrl_tab_anda_pelas_abas(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-tab");
    let s = Sobras::observar(cx);
    for (t, esperada) in [
        ("ctrl-tab", "src/a.ts"),
        ("ctrl-shift-tab", "src/c.ts"),
        ("ctrl-alt-tab", "src/a.ts"),
        ("ctrl-alt-shift-tab", "src/c.ts"),
        ("ctrl-win-tab", "src/a.ts"),
    ] {
        assert!(!s.segue(cx, j, &a, t), "{t}");
        assert_eq!(focada(cx, &a).0, esperada, "{t}");
        assert!(texto_com_foco(cx, j, &a), "{t}: o foco vai ao texto da aba");
    }
}

#[gpui_kit::test]
fn teclado_ctrl_shift_t_reabre_e_ctrl_barra_divide(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-reabrir");
    let s = Sobras::observar(cx);
    na_area(cx, j, &a, "ctrl-w");
    na_area(cx, j, &a, "ctrl-w");
    assert_eq!(caminhos(cx, &a), ["src/a.ts"]);
    assert!(!s.segue(cx, j, &a, "ctrl-shift-t"));
    assert_eq!(focada(cx, &a).0, "src/b.ts");
    assert!(!s.segue(cx, j, &a, "ctrl-alt-shift-t"));
    assert_eq!(focada(cx, &a).0, "src/c.ts");
    // Sem o que reabrir, a tecla é consumida do mesmo jeito.
    assert!(!s.segue(cx, j, &a, "ctrl-shift-t"));
    assert_eq!(caminhos(cx, &a).len(), 3);

    for t in ["ctrl-\\", "ctrl-shift-\\", "ctrl-alt-\\", "ctrl-alt-shift-\\"] {
        assert!(!s.segue(cx, j, &a, t), "{t}");
        assert_eq!(grupos(cx, &a), 2, "{t}");
        com(cx, j, &a, |a, _, cx| a.unir_grupos(cx));
        assert_eq!(grupos(cx, &a), 1);
    }
}

#[gpui_kit::test]
fn teclado_ctrl_n_ctrl_p_e_alt_shift_c(cx: &mut TestAppContext) {
    let (tmp, j, a) = com_tres_abas(cx, "tec-novo");
    let s = Sobras::observar(cx);
    assert!(!s.segue(cx, j, &a, "alt-shift-c"));
    assert_eq!(clipboard(cx), format!("{}\\src\\c.ts", tmp.raiz()));

    assert!(!s.segue(cx, j, &a, "ctrl-n"));
    assert!(!s.segue(cx, j, &a, "ctrl-win-n"), "a tecla Win não entra na comparação");
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "src/b.ts", "src/c.ts", "", ""]);
    // No rascunho não há caminho a copiar, mas a tecla é consumida.
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("nada".into()));
    assert!(!s.segue(cx, j, &a, "alt-shift-c"));
    assert_eq!(clipboard(cx), "nada");

    assert!(!s.segue(cx, j, &a, "ctrl-p"));
    let mut vcx = VisualTestContext::from_window(j.into(), cx);
    vcx.simulate_input("b.ts");
    vcx.executor().advance_clock(std::time::Duration::from_millis(200));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(focada(cx, &a).0, "src/b.ts", "o abrir rápido estava aberto");
}

#[gpui_kit::test]
fn teclado_modificador_a_mais_segue_adiante(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-nada");
    let s = Sobras::observar(cx);
    for t in [
        "k", "n", "w", "p", "t", "c", "\\", "enter", "shift-enter", "f4", "alt-f4", "ctrl-shift-f4",
        "ctrl-shift-k", "ctrl-alt-k", "ctrl-shift-n", "ctrl-alt-n", "ctrl-shift-w", "ctrl-alt-w", "ctrl-shift-p",
        "ctrl-alt-p", "ctrl-t", "alt-shift-t", "alt-c", "shift-c", "ctrl-shift-c", "ctrl-alt-shift-c", "alt-tab",
    ] {
        assert!(s.segue(cx, j, &a, t), "{t}");
    }
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "src/b.ts", "src/c.ts"]);
    assert_eq!(focada(cx, &a), ("src/c.ts".into(), false));
    assert_eq!((grupos(cx, &a), clipboard(cx).as_str()), (1, "nada"));
}

#[gpui_kit::test]
fn teclado_acorde_ctrl_k(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-acorde");
    let s = Sobras::observar(cx);
    assert!(!s.segue(cx, j, &a, "ctrl-k"));
    assert!(!s.segue(cx, j, &a, "shift-enter"));
    assert_eq!(focada(cx, &a), ("src/c.ts".into(), true));
    assert!(!s.segue(cx, j, &a, "ctrl-win-k"), "a tecla Win não entra na comparação");
    assert!(!s.segue(cx, j, &a, "shift-win-enter"));
    assert_eq!(focada(cx, &a), ("src/c.ts".into(), false));

    assert!(!s.segue(cx, j, &a, "ctrl-k"));
    assert!(!s.segue(cx, j, &a, "ctrl-shift-c"));
    assert_eq!(clipboard(cx), "src\\c.ts");

    // Outro Ctrl+K mantém o acorde; o W fecha as abas do grupo focado.
    assert!(!s.segue(cx, j, &a, "ctrl-k"));
    assert!(!s.segue(cx, j, &a, "ctrl-k"));
    assert!(!s.segue(cx, j, &a, "w"));
    assert!(caminhos(cx, &a).is_empty());

    // Sem aba focada, as três continuam sendo do acorde e são consumidas.
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("nada".into()));
    for t in ["ctrl-shift-c", "shift-enter", "w"] {
        assert!(!s.segue(cx, j, &a, "ctrl-k"));
        assert!(!s.segue(cx, j, &a, t), "{t}");
    }
    assert_eq!(clipboard(cx), "nada");
}

#[gpui_kit::test]
fn teclado_outra_tecla_desfaz_o_acorde_e_segue_adiante(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-engole");
    let s = Sobras::observar(cx);
    // Nem as que sozinhas são atalho valem logo depois do Ctrl+K.
    for t in [
        "x", "c", "enter", "shift-w", "ctrl-w", "ctrl-f4", "ctrl-n", "ctrl-p", "ctrl-tab", "ctrl-\\", "ctrl-shift-t",
        "alt-shift-c", "ctrl-shift-k", "ctrl-alt-k", "ctrl-alt-shift-c", "ctrl-shift-enter", "alt-shift-enter",
    ] {
        assert!(!s.segue(cx, j, &a, "ctrl-k"));
        assert!(s.segue(cx, j, &a, t), "{t}");
        // O acorde acabou: o W já não é dele.
        assert!(s.segue(cx, j, &a, "w"), "{t}");
    }
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "src/b.ts", "src/c.ts"]);
    assert_eq!(focada(cx, &a), ("src/c.ts".into(), false));
    assert_eq!((grupos(cx, &a), clipboard(cx).as_str()), (1, "nada"));
}

/// Com o foco no texto, os atalhos do editor de texto vêm antes dos da área: o Ctrl+Shift+\ vai ao par, sem dividir. Já a
/// segunda tecla do acorde é da área, mesmo com atalho próprio: o Shift+Enter fixa e desafixa sem quebrar a linha.
#[gpui_kit::test]
fn teclado_com_o_foco_no_texto(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-texto");
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-shift-\\");
    assert_eq!(grupos(cx, &a), 1);
    teclas(cx, j, &e, "ctrl-k x");
    assert!(texto(cx, &a, "src/c.ts").contains('x'), "o que não é do acorde chega ao texto");
    for fixa in [true, false] {
        let antes = texto(cx, &a, "src/c.ts");
        teclas(cx, j, &e, "ctrl-k shift-enter");
        assert_eq!(focada(cx, &a), ("src/c.ts".into(), fixa));
        assert_eq!(texto(cx, &a, "src/c.ts"), antes);
        teclas(cx, j, &e, "w");
        assert_eq!(texto(cx, &a, "src/c.ts").len(), antes.len() + 1, "o acorde acabou: o W é do texto");
    }
    assert_eq!(caminhos(cx, &a).len(), 3);
}

#[gpui_kit::test]
fn teclado_no_texto_o_acorde_copia_o_caminho_e_fecha_tudo(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-texto-acorde");
    let e = editor_ativo(cx, &a);
    let antes = texto(cx, &a, "src/c.ts");
    teclas(cx, j, &e, "ctrl-k ctrl-shift-c");
    assert_eq!(clipboard(cx), "src\\c.ts");
    assert_eq!(texto(cx, &a, "src/c.ts"), antes);
    teclas(cx, j, &e, "ctrl-k w");
    assert!(caminhos(cx, &a).is_empty());
}

/// A tecla com atalho próprio encerra o acorde e faz o de sempre: o W seguinte é do texto.
#[gpui_kit::test]
fn teclado_no_texto_atalho_proprio_encerra_o_acorde(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-texto-atalho");
    let e = editor_ativo(cx, &a);
    let selecionar = |cx: &mut TestAppContext, r: std::ops::Range<usize>| cx.update(|cx| e.update(cx, |s, cx| s.set_selected_range(r, cx)));
    selecionar(cx, 0..0);
    teclas(cx, j, &e, "ctrl-k right w");
    assert_eq!(texto(cx, &a, "src/c.ts"), "ewxport const c = 3;\n");
    selecionar(cx, 7..7);
    teclas(cx, j, &e, "ctrl-k backspace w");
    assert_eq!(texto(cx, &a, "src/c.ts"), "ewxporw const c = 3;\n");
    selecionar(cx, 0..2);
    teclas(cx, j, &e, "ctrl-k ctrl-c");
    assert_eq!(clipboard(cx), "ew");
    teclas(cx, j, &e, "w");
    assert_eq!(texto(cx, &a, "src/c.ts"), "wxporw const c = 3;\n");
    assert_eq!(caminhos(cx, &a).len(), 3);
}

#[gpui_kit::test]
fn teclado_no_texto_ctrl_w_depois_do_acorde(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-texto-ctrl-w");
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-k ctrl-w");
    assert_eq!(caminhos(cx, &a).len(), 3, "logo depois do Ctrl+K não é atalho da área");
    teclas(cx, j, &e, "ctrl-k right ctrl-w");
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "src/b.ts"], "passada a seta, volta a ser");
}

/// Um modificador apertado e solto sozinho não é a segunda tecla.
#[gpui_kit::test]
fn teclado_modificador_sozinho_mantem_o_acorde(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-modificador");
    let e = editor_ativo(cx, &a);
    for (modificador, fixa) in [(Modifiers::shift(), true), (Modifiers::control(), false)] {
        teclas(cx, j, &e, "ctrl-k");
        let mut vcx = VisualTestContext::from_window(j.into(), cx);
        vcx.simulate_modifiers_change(modificador);
        vcx.simulate_modifiers_change(Modifiers::none());
        vcx.run_until_parked();
        teclas(cx, j, &e, "shift-enter");
        assert_eq!(focada(cx, &a), ("src/c.ts".into(), fixa));
    }
}

#[gpui_kit::test]
fn teclado_no_texto_com_o_acorde_vencido(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-texto-prazo");
    let e = editor_ativo(cx, &a);
    teclas(cx, j, &e, "ctrl-k");
    esperar(cx, 1500);
    let antes = texto(cx, &a, "src/c.ts");
    teclas(cx, j, &e, "shift-enter");
    assert_eq!(texto(cx, &a, "src/c.ts").len(), antes.len() + 1);
    assert_eq!(focada(cx, &a), ("src/c.ts".into(), false));
}

/// O acorde é da área que tem o foco: noutra janela, ou sem foco nenhum, a tecla não é dele.
#[gpui_kit::test]
fn teclado_acorde_so_vale_com_o_foco_na_area(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-fora");
    let (_tmp2, j2, b) = com_tres_abas(cx, "tec-outra");
    let (e, e2) = (editor_ativo(cx, &a), editor_ativo(cx, &b));
    let s = Sobras::observar(cx);
    teclas(cx, j, &e, "ctrl-k");
    teclas(cx, j2, &e2, "w");
    assert!(texto(cx, &b, "src/c.ts").contains('w'), "o W entra no texto da outra área");
    let antes = s.0.get();
    cx.update_window(j.into(), |_, window, cx| {
        window.blur(cx);
        window.press("w", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(s.0.get() > antes, "sem foco, o W segue adiante");
    assert_eq!(caminhos(cx, &a).len(), 3);
    // O acorde continuava de pé: de volta ao texto, o W é dele.
    teclas(cx, j, &e, "w");
    assert!(caminhos(cx, &a).is_empty());
    assert_eq!(caminhos(cx, &b).len(), 3);
}

/// No Preview vale o mesmo: o atalho dele (Ctrl+F abre a busca) roda e encerra o acorde.
#[gpui_kit::test]
fn teclado_no_preview_atalho_proprio_encerra_o_acorde(cx: &mut TestAppContext) {
    let tmp = Tmp::new("tec-preview");
    let (j, a) = montar(cx, &tmp.raiz(), Rc::default());
    for f in ["src/a.ts", "docs/guia.md"] {
        com(cx, j, &a, |a, w, cx| a.abrir_arquivo(f, FIXA, w, cx));
    }
    clicar(cx, j, "md-preview");
    desenhar(cx, j);
    let p = cx.read(|cx| a.read(cx).previa_ativa()).expect("Preview da aba");
    let mut vcx = VisualTestContext::from_window(j.into(), cx);
    vcx.simulate_click(point(px(500.), px(400.)), Modifiers::default());
    vcx.simulate_keystrokes("ctrl-k ctrl-f w");
    vcx.run_until_parked();
    assert!(cx.read(|cx| p.read(cx).busca_aberta()));
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "docs/guia.md"], "o W foi para a busca");
}

/// O prazo do Ctrl+K, no relógio falso: aos 1500 ms ele já venceu.
#[gpui_kit::test]
fn teclado_acorde_vence(cx: &mut TestAppContext) {
    let (_tmp, j, a) = com_tres_abas(cx, "tec-prazo");
    let s = Sobras::observar(cx);
    na_area(cx, j, &a, "ctrl-k");
    esperar(cx, 1500);
    assert!(s.segue(cx, j, &a, "shift-enter"));
    assert_eq!(focada(cx, &a), ("src/c.ts".into(), false));
    // Vencido, a tecla vale como se não houvesse acorde.
    na_area(cx, j, &a, "ctrl-k");
    esperar(cx, 1500);
    assert!(!s.segue(cx, j, &a, "ctrl-w"));
    assert_eq!(caminhos(cx, &a), ["src/a.ts", "src/b.ts"]);
    // Um instante antes, ainda é do acorde.
    na_area(cx, j, &a, "ctrl-k");
    esperar(cx, 1499);
    assert!(!s.segue(cx, j, &a, "shift-enter"));
    assert_eq!(focada(cx, &a), ("src/b.ts".into(), true));
    na_area(cx, j, &a, "ctrl-k");
    na_area(cx, j, &a, "shift-enter");
    // Outro Ctrl+K renova o prazo.
    na_area(cx, j, &a, "ctrl-k");
    esperar(cx, 1000);
    na_area(cx, j, &a, "ctrl-k");
    esperar(cx, 1000);
    assert!(!s.segue(cx, j, &a, "w"));
    assert!(caminhos(cx, &a).is_empty());
}
