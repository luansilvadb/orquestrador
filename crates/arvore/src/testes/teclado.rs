//! O teclado da árvore pela janela: o que cada tecla faz e quando ela é consumida ou segue adiante.
use super::*;
use gpui_kit::ClipboardItem;
use std::cell::Cell;

/// `a/` (dois.txt, um.txt), `b/` (sub/x.txt, tres.txt) e c, d, e na raiz. Fechada, a árvore é a, b, c, d, e.
fn projeto(tag: &str) -> Tmp {
    let tmp = Tmp::new(tag);
    for rel in ["a/dois.txt", "a/um.txt", "b/sub/x.txt", "b/tres.txt", "c.txt", "d.txt", "e.txt"] {
        arquivo(&tmp.0, rel, rel);
    }
    tmp
}

/// Conta as teclas que chegaram ao fim sem ninguém consumir: `observe_keystrokes` não vê as de `stop_propagation`.
struct Sobras(Rc<Cell<usize>>);

impl Sobras {
    fn observar(m: &mut Mesa) -> Sobras {
        let n = Rc::new(Cell::new(0));
        let conta = n.clone();
        m.cx.update(|_, cx| {
            cx.observe_keystrokes(move |ev, _, _| {
                if ev.action.is_none() {
                    conta.set(conta.get() + 1);
                }
            })
            .detach();
        });
        Sobras(n)
    }

    /// Aperta sem deixar o relógio andar. Verdadeiro se a tecla seguiu adiante.
    fn segue(&self, m: &mut Mesa, k: &str) -> bool {
        let antes = self.0.get();
        m.apertar(k);
        self.0.get() > antes
    }
}

impl Mesa {
    /// Como [`Mesa::tecla`], mas sem avançar o relógio: o prazo do Ctrl+K fica na mão do teste.
    fn apertar(&mut self, k: &str) {
        self.janela(|w, cx| w.press(k, cx));
        self.cx.run_until_parked();
    }

    fn passar(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.cx.run_until_parked();
    }

    /// Foca o painel sem cursor, âncora nem seleção.
    fn sem_cursor(&mut self) {
        let a = self.arvore.clone();
        self.cx.update(|window, cx| a.update(cx, |a, cx| a.clique_vazio(window, cx)));
        self.cx.run_until_parked();
    }

    /// Leva o cursor à linha pelas setas, sem selecionar nada.
    fn cursor_em(&mut self, caminho: &str) {
        self.sem_cursor();
        let i = self.ler(|a, _| a.linhas().iter().position(|l| l.chave == caminho)).expect("linha à vista");
        self.apertar("home");
        for _ in 0..i {
            self.apertar("down");
        }
    }

    /// A linha do cursor: com a seleção vazia, Alt+Shift+C seleciona só ela (sem cursor, nada). Retira o acorde.
    fn cursor(&mut self) -> Option<String> {
        self.ler(|a, cx| a.selecionar(Vec::new(), cx));
        self.apertar("alt-shift-c");
        self.selecao().pop()
    }

    fn selecionar(&mut self, caminhos: &[&str]) {
        let c: Vec<String> = caminhos.iter().map(|s| s.to_string()).collect();
        self.ler(|a, cx| a.selecionar(c, cx));
    }

    /// Os pedidos de abrir arquivo desde a última leitura: caminho e se é fixo.
    fn abertos(&mut self) -> Vec<(String, bool)> {
        self.eventos()
            .into_iter()
            .filter_map(|e| match e {
                EventoArvore::Abrir { caminho, fixo, .. } => Some((caminho, fixo)),
                _ => None,
            })
            .collect()
    }

    fn zerar_clipboard(&mut self) {
        self.cx.write_to_clipboard(ClipboardItem::new_string("nada".into()));
    }

    fn clipboard_texto(&mut self) -> String {
        self.cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
    }

    fn ultimo_aviso(&mut self) -> Option<String> {
        self.cx.update(|_, cx| orquestrador_ui::avisos::visiveis(cx)).last().map(|a| a.titulo.to_string())
    }

    fn rotulos(&mut self) -> Vec<String> {
        self.ler(|a, _| a.rotulos_menu())
    }

    fn dialogo(&mut self) -> Option<String> {
        self.ler(|a, _| a.textos_dialogo()).map(|(pergunta, _)| pergunta)
    }
}

#[gpui_kit::test]
fn com_o_foco_no_campo_a_arvore_nao_trata_as_teclas(cx: &mut TestAppContext) {
    let tmp = projeto("tk-sem-foco");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.clicar("c.txt");
    m.tecla("f2");
    m.eventos();
    m.zerar_clipboard();
    assert!(!m.focado(false) && m.campo().is_some());
    assert!(s.segue(&mut m, "alt-shift-f"));
    assert!(s.segue(&mut m, "alt-shift-c"));
    assert!(m.eventos().is_empty(), "nada pedido à bancada");
    assert_eq!(m.clipboard_texto(), "nada");
}

/// A linha do nome novo é provisória. Aqui o campo perde o foco antes de ser desenhado (sem `Blur`), e ela fica.
#[gpui_kit::test]
fn com_o_cursor_na_linha_provisoria_nada_e_consumido(cx: &mut TestAppContext) {
    let tmp = projeto("tk-provisoria");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    let a = m.arvore.clone();
    m.cx.update(|window, cx| {
        a.update(cx, |a, cx| {
            a.criar(true, String::new(), window, cx);
            a.clique_vazio(window, cx);
        })
    });
    m.cx.run_until_parked();
    assert!(m.focado(false) && m.campo().is_some());
    // A pasta nova vai no topo: Home põe o cursor nela.
    assert!(!s.segue(&mut m, "home"));
    for k in ["down", "up", "home", "ctrl-a", "enter", "space", "delete", "ctrl-k", "alt-shift-f", "alt-shift-c", "shift-f10", "menu"] {
        assert!(s.segue(&mut m, k), "{k} foi consumida");
    }
    assert!(m.selecao().is_empty() && m.eventos().is_empty());
    assert!(m.rotulos().is_empty() && m.dialogo().is_none());
}

#[gpui_kit::test]
fn setas_home_e_end_dao_a_volta_e_aceitam_so_o_shift(cx: &mut TestAppContext) {
    let tmp = projeto("tk-setas");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    for (tecla, esperado) in [("down", "a"), ("up", "e.txt"), ("home", "a"), ("end", "e.txt")] {
        m.sem_cursor();
        assert!(!s.segue(&mut m, tecla), "{tecla}");
        assert_eq!(m.cursor().as_deref(), Some(esperado), "{tecla} sem cursor");
    }
    m.cursor_em("e.txt");
    for (tecla, esperado) in [
        ("down", "a"), ("up", "e.txt"), ("up", "d.txt"), ("home", "a"), ("end", "e.txt"),
        ("shift-down", "a"), ("shift-up", "e.txt"), ("shift-home", "a"), ("shift-end", "e.txt"),
    ] {
        assert!(!s.segue(&mut m, tecla), "{tecla}");
        assert_eq!(m.cursor().as_deref(), Some(esperado), "{tecla}");
    }
    m.cursor_em("c.txt");
    for tecla in ["ctrl-down", "alt-down", "win-down", "ctrl-up", "alt-home", "win-end", "ctrl-left", "alt-right", "ctrl-space"] {
        assert!(s.segue(&mut m, tecla), "{tecla} foi consumida");
    }
    assert_eq!(m.cursor().as_deref(), Some("c.txt"), "o cursor não andou");
}

#[gpui_kit::test]
fn esquerda_e_direita_fecham_abrem_sobem_e_descem(cx: &mut TestAppContext) {
    let tmp = projeto("tk-lados");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.cursor_em("a");
    assert!(!s.segue(&mut m, "right"));
    m.esperar();
    assert!(m.tem("a/um.txt"), "direita abre");
    assert_eq!(m.cursor().as_deref(), Some("a"));
    assert!(!s.segue(&mut m, "right"));
    assert_eq!(m.cursor().as_deref(), Some("a/dois.txt"), "aberta: vai ao primeiro filho");
    assert!(!s.segue(&mut m, "right"), "em arquivo não há o que fazer, mas consome");
    assert_eq!(m.cursor().as_deref(), Some("a/dois.txt"));
    assert!(!s.segue(&mut m, "left"));
    assert_eq!(m.cursor().as_deref(), Some("a"), "esquerda sobe ao pai");
    assert!(!s.segue(&mut m, "left"));
    m.esperar();
    assert!(!m.tem("a/um.txt"), "esquerda fecha");
    assert!(!s.segue(&mut m, "left"), "na raiz, fechada: consome sem fazer nada");
    assert_eq!(m.cursor().as_deref(), Some("a"));
    assert!(!s.segue(&mut m, "shift-right"));
    m.esperar();
    assert!(m.tem("a/um.txt"));
}

#[gpui_kit::test]
fn sem_cursor_esquerda_e_direita_partem_do_primeiro_marcado(cx: &mut TestAppContext) {
    let tmp = projeto("tk-marcado");
    let mut m = montar(cx, &tmp.0);
    m.sem_cursor();
    m.tecla("right");
    assert!(m.tem("a/um.txt"), "sem nada marcado, vale a primeira linha");
    m.tecla("left");
    assert!(!m.tem("a/um.txt"));
    // O primeiro da seleção que está à vista, na ordem da seleção.
    m.selecionar(&["a/um.txt", "b", "a"]);
    m.tecla("right");
    assert!(m.tem("b/tres.txt") && !m.tem("a/um.txt"));
    m.tecla("left");
    assert!(!m.tem("b/tres.txt"));
    // Sem seleção, o marcado é o arquivo aberto.
    m.expandir(&["a"]);
    m.sem_cursor();
    m.ler(|a, cx| a.definir_aberto(Some("a/um.txt".into()), cx));
    m.apertar("left");
    assert_eq!(m.cursor().as_deref(), Some("a"));
}

#[gpui_kit::test]
fn asterisco_abre_as_pastas_irmas(cx: &mut TestAppContext) {
    let tmp = projeto("tk-asterisco");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    // Pelo caractere digitado (Shift+8) e pela tecla sozinha (com `fn`, que não gera caractere).
    for tecla in ["shift-8->*", "fn-*"] {
        m.clicar_id("arvore-recolher");
        m.cursor_em("e.txt");
        assert!(!s.segue(&mut m, tecla), "{tecla}");
        m.esperar();
        assert!(m.tem("a/um.txt") && m.tem("b/tres.txt"), "{tecla} abre a e b");
        assert!(!m.tem("b/sub/x.txt"), "só as irmãs, sem descer");
    }
    m.cursor_em("b/tres.txt");
    m.tecla("shift-8->*");
    assert!(m.tem("b/sub/x.txt"), "vale o nível do cursor");
}

#[gpui_kit::test]
fn espaco_e_enter_marcam_a_linha_e_enter_ainda_abre_fixo(cx: &mut TestAppContext) {
    let tmp = projeto("tk-enter");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.cursor_em("c.txt");
    m.eventos();
    assert!(!s.segue(&mut m, "space"));
    assert_eq!(m.abertos(), [("c.txt".to_string(), false)]);
    assert_eq!(m.selecao(), ["c.txt"]);
    assert!(!s.segue(&mut m, "enter"));
    assert_eq!(m.abertos(), [("c.txt".to_string(), false), ("c.txt".to_string(), true)], "prévia e depois fixo");
    assert_eq!(m.selecao(), ["c.txt"]);
    // O clique acontece antes de a seleção ser conferida: o intervalo do Shift fica.
    for tecla in ["shift-enter", "shift-space"] {
        m.clicar("c.txt");
        m.apertar("down");
        m.apertar("down");
        m.eventos();
        assert!(!s.segue(&mut m, tecla), "{tecla}");
        assert_eq!(m.selecao(), ["c.txt", "d.txt", "e.txt"], "{tecla}");
        assert!(m.abertos().is_empty(), "{tecla} não abre");
    }
    // Com o cursor numa seleção de vários, sem Shift sobra só ele.
    m.clicar("c.txt");
    m.clicar_com("d.txt", mods(true, false));
    m.eventos();
    m.apertar("enter");
    assert_eq!(m.selecao(), ["d.txt"]);
    assert_eq!(m.abertos(), [("d.txt".to_string(), false), ("d.txt".to_string(), true)]);
    // Pasta alterna e não abre arquivo.
    m.cursor_em("a");
    m.eventos();
    assert!(!s.segue(&mut m, "enter"));
    m.esperar();
    assert!(m.tem("a/um.txt"));
    assert_eq!(m.selecao(), ["a"]);
    m.tecla("enter");
    assert!(!m.tem("a/um.txt"));
    assert!(m.abertos().is_empty());
    // Sem cursor, os dois consomem e não fazem nada.
    m.sem_cursor();
    m.eventos();
    assert!(!s.segue(&mut m, "space"));
    assert!(!s.segue(&mut m, "enter"));
    assert!(m.selecao().is_empty() && m.eventos().is_empty());
}

/// Enter com Ctrl, Alt ou Win não abre nada, mas é consumido e leva a seleção para o cursor.
#[gpui_kit::test]
fn enter_com_modificador_so_marca_o_cursor(cx: &mut TestAppContext) {
    let tmp = projeto("tk-enter-mods");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    for tecla in ["ctrl-enter", "alt-enter", "win-enter", "ctrl-shift-enter", "ctrl-alt-enter"] {
        m.cursor_em("c.txt");
        m.eventos();
        assert!(!s.segue(&mut m, tecla), "{tecla}");
        assert_eq!(m.selecao(), ["c.txt"], "{tecla}");
        assert!(m.eventos().is_empty(), "{tecla}");
    }
}

#[gpui_kit::test]
fn projeto_vazio_nao_navega(cx: &mut TestAppContext) {
    let tmp = Tmp::new("tk-vazio");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.sem_cursor();
    for tecla in ["down", "up", "home", "end", "left", "right", "space", "shift-8->*", "delete", "f2"] {
        assert!(s.segue(&mut m, tecla), "{tecla} foi consumida");
    }
    assert!(!s.segue(&mut m, "enter"));
    assert!(!s.segue(&mut m, "ctrl-a"));
}

#[gpui_kit::test]
fn teclas_que_nao_sao_da_arvore_seguem_adiante(cx: &mut TestAppContext) {
    let tmp = projeto("tk-segue");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.sem_cursor();
    // Sem cursor e sem seleção não há sobre o que agir.
    for tecla in ["f2", "delete", "ctrl-x", "ctrl-c"] {
        assert!(s.segue(&mut m, tecla), "{tecla} foi consumida");
    }
    m.cursor_em("c.txt");
    m.eventos();
    for tecla in [
        "x", "k", "escape", "pageup", "f5", "f10", "shift-delete", "ctrl-delete", "alt-delete", "shift-f2", "ctrl-f2",
        "ctrl-shift-a", "ctrl-alt-a", "ctrl-win-a", "ctrl-shift-k", "ctrl-alt-k", "ctrl-shift-c", "alt-r", "alt-f",
        "alt-c", "ctrl-alt-shift-f", "shift-win-alt-f",
    ] {
        assert!(s.segue(&mut m, tecla), "{tecla} foi consumida");
    }
    assert!(m.selecao().is_empty() && m.eventos().is_empty());
    assert!(m.campo().is_none() && m.dialogo().is_none());
}

#[gpui_kit::test]
fn ctrl_a_seleciona_as_linhas_reais_e_consome(cx: &mut TestAppContext) {
    let tmp = projeto("tk-ctrl-a");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.cursor_em("c.txt");
    assert!(!s.segue(&mut m, "ctrl-a"));
    assert_eq!(m.selecao(), ["a", "b", "c.txt", "d.txt", "e.txt"]);
}

#[gpui_kit::test]
fn ctrl_k_e_ctrl_shift_c_copiam_os_caminhos_relativos(cx: &mut TestAppContext) {
    let tmp = projeto("tk-acorde");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.clicar("c.txt");
    m.clicar_com("d.txt", mods(true, false));
    assert!(!s.segue(&mut m, "ctrl-k"));
    assert!(!s.segue(&mut m, "ctrl-shift-c"));
    assert_eq!(m.clipboard_texto(), "c.txt\nd.txt", "a seleção do cursor");
    // O acorde acabou: a mesma tecla agora não é da árvore.
    m.zerar_clipboard();
    assert!(s.segue(&mut m, "ctrl-shift-c"));
    assert_eq!(m.clipboard_texto(), "nada");
    // O Ctrl+K já leva a seleção para o cursor.
    m.cursor_em("e.txt");
    m.selecionar(&["a", "b"]);
    m.apertar("ctrl-k");
    assert_eq!(m.selecao(), ["e.txt"]);
    // Sem cursor, o Ctrl+K vale, e o Ctrl+Shift+C é engolido sem `stop_propagation`.
    m.sem_cursor();
    assert!(!s.segue(&mut m, "ctrl-k"));
    m.zerar_clipboard();
    assert!(s.segue(&mut m, "ctrl-shift-c"));
    assert_eq!(m.clipboard_texto(), "nada");
}

#[gpui_kit::test]
fn tecla_sem_acao_depois_do_ctrl_k_e_engolida_uma_vez(cx: &mut TestAppContext) {
    let tmp = projeto("tk-engole");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.cursor_em("c.txt");
    m.eventos();
    for tecla in ["f2", "delete", "alt-shift-f", "x"] {
        m.apertar("ctrl-k");
        assert!(s.segue(&mut m, tecla), "{tecla}: engolida sem stop_propagation");
        assert!(m.campo().is_none() && m.dialogo().is_none() && m.eventos().is_empty(), "{tecla} não faz nada");
    }
    // O Enter clica na linha antes de chegar ao acorde: abre a prévia, mas não fixo.
    m.apertar("ctrl-k");
    assert!(s.segue(&mut m, "enter"));
    assert_eq!(m.abertos(), [("c.txt".to_string(), false)]);
    // Só a tecla seguinte é engolida.
    m.apertar("f2");
    assert!(m.campo().is_some());
}

#[gpui_kit::test]
fn acorde_vence_em_1500_ms_e_ctrl_k_renova(cx: &mut TestAppContext) {
    let tmp = projeto("tk-prazo");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.cursor_em("c.txt");
    m.zerar_clipboard();
    m.apertar("ctrl-k");
    m.passar(1500);
    assert!(!s.segue(&mut m, "ctrl-shift-c"), "no limite ainda vale");
    assert_eq!(m.clipboard_texto(), "c.txt");
    m.zerar_clipboard();
    m.apertar("ctrl-k");
    m.passar(1501);
    assert!(s.segue(&mut m, "ctrl-shift-c"), "vencido: caminho normal");
    assert_eq!(m.clipboard_texto(), "nada");
    // Repetido, o prazo conta do último.
    m.apertar("ctrl-k");
    m.passar(1000);
    assert!(!s.segue(&mut m, "ctrl-k"));
    m.passar(1000);
    m.apertar("ctrl-shift-c");
    assert_eq!(m.clipboard_texto(), "c.txt");
    // Vencido, a tecla seguinte age normalmente.
    m.apertar("ctrl-k");
    m.passar(1501);
    m.apertar("f2");
    assert!(m.campo().is_some());
}

/// Navegação e Ctrl+A saem antes do acorde: ele continua de pé.
#[gpui_kit::test]
fn navegar_e_ctrl_a_nao_retiram_o_acorde(cx: &mut TestAppContext) {
    let tmp = projeto("tk-acorde-fica");
    let mut m = montar(cx, &tmp.0);
    m.cursor_em("c.txt");
    m.apertar("ctrl-k");
    m.apertar("down");
    m.apertar("ctrl-shift-c");
    assert_eq!(m.clipboard_texto(), "d.txt");
    m.apertar("ctrl-k");
    m.apertar("ctrl-a");
    m.apertar("ctrl-shift-c");
    assert_eq!(m.clipboard_texto(), "a\nb\nc.txt\nd.txt\ne.txt");
}

#[gpui_kit::test]
fn menu_pelo_teclado_na_linha_ou_na_raiz(cx: &mut TestAppContext) {
    let tmp = projeto("tk-menu");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    for tecla in ["shift-f10", "ctrl-shift-f10", "menu", "apps", "contextmenu", "ctrl-alt-menu"] {
        m.cursor_em("c.txt");
        assert!(!s.segue(&mut m, tecla), "{tecla}");
        assert!(m.rotulos().contains(&"Abrir à Direita".to_string()), "{tecla} abre o menu do item");
        assert_eq!(m.selecao(), ["c.txt"]);
        m.tecla("escape");
        m.sem_cursor();
        assert!(!s.segue(&mut m, tecla), "{tecla} sem cursor");
        assert!(m.rotulos().contains(&"Pesquisar no Projeto".to_string()), "{tecla} abre o menu da raiz");
        m.tecla("escape");
    }
}

#[gpui_kit::test]
fn f2_com_varios_avisa_e_a_selecao_so_muda_se_o_cursor_esta_fora(cx: &mut TestAppContext) {
    let tmp = projeto("tk-f2");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.clicar("c.txt");
    m.clicar_com("d.txt", mods(true, false));
    assert!(!s.segue(&mut m, "f2"));
    assert_eq!(m.ultimo_aviso().as_deref(), Some("Renomeie um item de cada vez."));
    assert_eq!(m.selecao(), ["c.txt", "d.txt"], "o cursor está nela: fica");
    m.apertar("down");
    m.apertar("f2");
    assert_eq!(m.selecao(), ["e.txt"], "cursor fora: avisa e passa a seleção para ele");
    assert!(m.campo().is_none());
    m.apertar("f2");
    assert_eq!(m.campo().map(|c| c.0), Some("e.txt".into()));
}

#[gpui_kit::test]
fn delete_usa_a_selecao_do_cursor_ou_so_o_cursor(cx: &mut TestAppContext) {
    let tmp = projeto("tk-delete");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.clicar("c.txt");
    m.clicar_com("d.txt", mods(true, false));
    assert!(!s.segue(&mut m, "delete"));
    assert!(m.dialogo().unwrap().contains("os 2 arquivos"));
    m.tecla("escape");
    m.apertar("down");
    m.apertar("delete");
    assert_eq!(m.dialogo().as_deref(), Some("Tem certeza de que deseja excluir 'e.txt'?"));
    assert_eq!(m.selecao(), ["e.txt"]);
}

#[gpui_kit::test]
fn delete_sem_cursor_so_exclui_o_selecionado_a_vista(cx: &mut TestAppContext) {
    let tmp = projeto("tk-delete-vista");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.expandir(&["a"]);
    m.sem_cursor();
    // `b/sub/x.txt` está em pasta fechada.
    m.selecionar(&["a/um.txt", "b/sub/x.txt", "c.txt"]);
    assert!(!s.segue(&mut m, "delete"));
    assert!(m.dialogo().unwrap().contains("os 2 arquivos"));
    m.tecla("escape");
    m.sem_cursor();
    m.selecionar(&["b/sub/x.txt"]);
    assert!(!s.segue(&mut m, "delete"), "consome mesmo sem nada à vista");
    assert!(m.dialogo().is_none());
    assert_eq!(m.selecao(), ["b/sub/x.txt"]);
}

#[gpui_kit::test]
fn alt_shift_c_e_f_agem_na_linha_ou_na_raiz(cx: &mut TestAppContext) {
    let tmp = projeto("tk-alt-shift");
    let mut m = montar(cx, &tmp.0);
    let s = Sobras::observar(&mut m);
    m.expandir(&["a"]);
    let absoluto = |rel: &str| rel.split('/').fold(tmp.0.clone(), |p, parte| p.join(parte)).to_string_lossy().replace('/', "\\");
    let raiz = tmp.0.to_string_lossy().replace('/', "\\");

    m.sem_cursor();
    m.eventos();
    assert!(!s.segue(&mut m, "alt-shift-c"));
    assert_eq!(m.clipboard_texto().replace('/', "\\"), raiz);
    assert!(!s.segue(&mut m, "alt-shift-f"));
    assert!(m.eventos().contains(&EventoArvore::Pesquisar(String::new())));
    assert!(m.selecao().is_empty());

    // A pasta do cursor: a própria, ou a que contém o arquivo.
    for (linha, pasta) in [("a", "a"), ("a/um.txt", "a"), ("c.txt", "")] {
        m.cursor_em(linha);
        m.eventos();
        assert!(!s.segue(&mut m, "alt-shift-f"), "{linha}");
        assert!(m.eventos().contains(&EventoArvore::Pesquisar(pasta.into())), "{linha}");
        assert_eq!(m.selecao(), [linha]);
    }

    m.clicar("c.txt");
    m.clicar_com("d.txt", mods(true, false));
    m.apertar("alt-shift-c");
    assert_eq!(m.clipboard_texto().replace('/', "\\"), format!("{}\n{}", absoluto("c.txt"), absoluto("d.txt")));
    m.apertar("alt-shift-f");
    assert_eq!(m.selecao(), ["c.txt", "d.txt"], "o cursor está na seleção: ela fica");
    m.apertar("down");
    m.apertar("alt-shift-c");
    assert_eq!(m.clipboard_texto().replace('/', "\\"), absoluto("e.txt"));
    assert_eq!(m.selecao(), ["e.txt"]);
}

/// O alvo some do disco antes da tecla: o core recusa com o caminho no motivo, e o Explorer não abre.
#[gpui_kit::test]
fn alt_shift_r_revela_a_linha_ou_a_raiz(cx: &mut TestAppContext) {
    let tmp = Tmp::new("tk-revelar");
    let raiz = tmp.0.join("projeto");
    arquivo(&raiz, "a/um.txt", "");
    arquivo(&raiz, "c.txt", "");
    let mut m = montar(cx, &raiz);
    let s = Sobras::observar(&mut m);

    m.cursor_em("c.txt");
    std::fs::remove_file(raiz.join("c.txt")).unwrap();
    assert!(!s.segue(&mut m, "alt-shift-r"));
    assert_eq!(m.ultimo_aviso().as_deref(), Some("Arquivo não encontrado: c.txt"));
    assert_eq!(m.selecao(), ["c.txt"]);

    m.cursor_em("a");
    std::fs::remove_dir_all(raiz.join("a")).unwrap();
    assert!(!s.segue(&mut m, "alt-shift-r"));
    assert_eq!(m.ultimo_aviso().as_deref(), Some("Pasta não encontrada: a"));

    // Um arquivo no lugar da raiz: como pasta, ela é recusada.
    m.sem_cursor();
    std::fs::remove_dir_all(&raiz).unwrap();
    std::fs::write(&raiz, "").unwrap();
    assert!(!s.segue(&mut m, "alt-shift-r"));
    let aviso = m.ultimo_aviso().unwrap();
    assert!(aviso == "Pasta não encontrada: " || aviso == "Não é uma pasta: ", "{aviso:?}");
}

/// Mexe no clipboard de arquivos do Windows de verdade: usa sozinho, como
/// `copiar_recortar_e_colar_pelo_clipboard_de_arquivos`, e devolve o conteúdo do usuário no fim.
#[gpui_kit::test]
fn ctrl_v_cola_na_pasta_do_cursor_ou_na_raiz(cx: &mut TestAppContext) {
    use orquestrador_core::platform;
    let vez = clipboard::sozinho();
    let _guarda = clipboard::Guarda::new(&vez);
    let tmp = projeto("tk-colar");
    let mut m = montar_sozinho(cx, &tmp.0, &vez);
    let s = Sobras::observar(&mut m);
    m.expandir(&["a", "b"]);
    m.cursor_em("a/um.txt");
    m.tecla("ctrl-c");
    assert_eq!(platform::snapshot().unwrap().paths.len(), 1, "o clipboard tem o que o teste copiou");

    m.sem_cursor();
    assert!(!s.segue(&mut m, "ctrl-v"));
    m.esperar();
    assert!(tmp.0.join("um.txt").is_file(), "sem cursor: na raiz");

    m.cursor_em("b/tres.txt");
    m.tecla("ctrl-v");
    assert!(tmp.0.join("b/um.txt").is_file(), "cursor num arquivo: na pasta dele");

    // Recortar leva a seleção do cursor.
    m.clicar("c.txt");
    m.clicar_com("d.txt", mods(true, false));
    assert!(!s.segue(&mut m, "ctrl-x"));
    m.esperar();
    let snap = platform::snapshot().unwrap();
    assert!(snap.cut && snap.paths.len() == 2, "recorte de 2 itens; cut={} itens={}", snap.cut, snap.paths.len());
}
