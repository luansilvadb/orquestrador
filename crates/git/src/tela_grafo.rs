//! Seção Grafo da tela Git e a lista de commits paginada e o commit aberto, comuns
//! ao grafo e ao histórico.
use crate::comum::{self, cor_faixa, cor_tipo, etiqueta, icone_arquivo, letra, palavra, Alvo};
use crate::fonte::{CommitFile, GraphCommit, RefKind, Status};
use crate::grafo::{montar_grafo, LinhaGrafo, Metade};
use crate::tela::{Detalhe, EstadoHover, EventoGit, Ocupado, Paginada, Remoto, TelaGit, GRAFO_MIN, ARQUIVOS_MIN, LINHA, PAGINA};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::{
    anchored, canvas, deferred, div, point, prelude::*, px, AnyElement, App, Bounds, ClipboardItem, Context, Hsla,
    MouseButton, PathBuilder, Pixels, Point, ScrollHandle, Window,
};
use orquestrador_ui::barra;
use orquestrador_ui::caminhos::nome_arquivo;
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::{botao_icone, Medida, TooltipTexto as _};
use std::rc::Rc;
use std::time::Duration;

/// Faixas de 11 px (a primeira começa em 11); linha de 22.
const FAIXA: f32 = 11.;
const FECHAR_HOVER: Duration = Duration::from_millis(120);
const VIZINHAS: Duration = Duration::from_millis(80);
const ESPERA_CARTAO: Duration = Duration::from_millis(500);

/// Maior altura do grafo no divisor: a atual mais o que a lista de arquivos ainda pode ceder.
fn maximo_grafo(lista: f32, grafo: f32) -> f32 {
    lista + grafo - ARQUIVOS_MIN
}

fn limitar_grafo(altura: f32, max: f32) -> f32 {
    altura.clamp(GRAFO_MIN, max.max(GRAFO_MIN))
}

fn x_faixa(f: usize) -> f32 {
    (f as f32 + 1.) * FAIXA
}

fn largura(l: &LinhaGrafo) -> f32 {
    (l.largura as f32 + 1.) * FAIXA
}

fn circulo(window: &mut Window, c: Point<Pixels>, r: f32, cor: Hsla) {
    let b = Bounds::new(point(c.x - px(r), c.y - px(r)), gpui_kit::size(px(2. * r), px(2. * r)));
    window.paint_quad(gpui_kit::fill(b, cor).corner_radii(px(r)));
}

/// Faixas de uma linha de commit: a metade de cima liga a borda de cima ao meio, a de baixo o meio à borda de baixo;
/// reta sem troca de faixa, curva com tangente vertical na troca. O ponto corta a linha com o fundo, como no VS Code.
fn faixas_commit(linha: Rc<LinhaGrafo>, head: bool) -> impl IntoElement {
    let w = largura(&linha);
    canvas(|_, _, _| (), move |b, _, window, _| {
        let o = b.origin;
        let meio = LINHA / 2.;
        for s in &linha.segmentos {
            let cima = s.metade == Metade::Cima;
            let (x1, y1, x2, y2) = (x_faixa(s.de), if cima { 0. } else { meio }, x_faixa(s.para), if cima { meio } else { LINHA });
            let mut p = PathBuilder::stroke(px(1.));
            p.move_to(o + point(px(x1), px(y1)));
            if s.de == s.para {
                p.line_to(o + point(px(x2), px(y2)));
            } else {
                let m = (y1 + y2) / 2.;
                p.cubic_bezier_to(o + point(px(x2), px(y2)), o + point(px(x1), px(m)), o + point(px(x2), px(m)));
            }
            if let Ok(p) = p.build() {
                window.paint_path(p, cor_faixa(s.cor));
            }
        }
        let c = o + point(px(x_faixa(linha.coluna)), px(meio));
        let fundo = cor::pitch_black();
        let r = if head { 7. } else { 5. };
        circulo(window, c, r + 1., fundo);
        circulo(window, c, r - 1., cor_faixa(linha.cor));
        if head {
            circulo(window, c, 4., fundo);
        }
    })
    .w(px(w))
    .h(px(LINHA))
    .flex_none()
}

/// Faixas que seguem para baixo ao lado de uma linha de arquivo do commit aberto.
fn faixas_vao(linha: Rc<LinhaGrafo>) -> impl IntoElement {
    let w = largura(&linha);
    canvas(|_, _, _| (), move |b, _, window, _| {
        for s in linha.segmentos.iter().filter(|s| s.metade == Metade::Baixo) {
            let x = px(x_faixa(s.para));
            let mut p = PathBuilder::stroke(px(1.));
            p.move_to(b.origin + point(x, px(0.)));
            p.line_to(b.origin + point(x, px(LINHA)));
            if let Ok(p) = p.build() {
                window.paint_path(p, cor_faixa(s.cor));
            }
        }
    })
    .w(px(w))
    .h(px(LINHA))
    .flex_none()
}

impl TelaGit {
    // ---- Lista paginada ----

    fn lista_mut(&mut self, grafo: bool) -> &mut Paginada {
        if grafo { &mut self.grafo } else { &mut self.historico }
    }

    fn detalhe_mut(&mut self, grafo: bool) -> &mut Detalhe {
        if grafo { &mut self.grafo_detalhe } else { &mut self.historico_detalhe }
    }

    /// Lê a página que começa em `pular`: a primeira troca a lista, as demais somam.
    fn pagina(&mut self, grafo: bool, pular: usize, cx: &mut Context<Self>) {
        let fonte = self.fonte.clone();
        let somar = pular > 0;
        let lista = self.lista_mut(grafo);
        let (seq, escopo) = (lista.seq, lista.escopo.clone());
        lista.lendo = true;
        let tarefa = cx.background_spawn(async move {
            if grafo {
                fonte.graph(PAGINA, pular)
            } else {
                fonte.history(PAGINA, pular, escopo.as_deref())
            }
        });
        self.guardar(cx.spawn(async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update(cx, |this, cx| {
                let lista = this.lista_mut(grafo);
                if lista.seq != seq {
                    return;
                }
                lista.lendo = false;
                match r {
                    Ok(v) => {
                        lista.mais = v.len() == PAGINA;
                        match (&mut lista.itens, somar) {
                            (Some(itens), true) => itens.extend(v),
                            (itens, _) => *itens = Some(v),
                        }
                        if !somar {
                            lista.erro.clear();
                        }
                    }
                    Err(e) => lista.erro = e,
                }
                if grafo {
                    let commits = this.grafo.commits().iter().map(|c| (c.commit.hash.as_str(), c.parents.as_slice()));
                    this.grafo_linhas = montar_grafo(commits).into_iter().map(Rc::new).collect();
                }
                cx.notify();
            });
        }));
    }

    /// Grafo: a lista anterior fica na tela até a nova chegar.
    pub(crate) fn recarregar_grafo(&mut self, cx: &mut Context<Self>) {
        self.grafo.seq += 1;
        self.pagina(true, 0, cx);
    }

    /// Histórico: recarregar esvazia a lista e fecha o commit aberto.
    pub(crate) fn recarregar_historico(&mut self, escopo: Option<String>, cx: &mut Context<Self>) {
        self.fechar_commit(false, cx);
        let h = &mut self.historico;
        h.seq += 1;
        h.escopo = escopo;
        h.itens = None;
        h.mais = false;
        h.erro.clear();
        self.pagina(false, 0, cx);
    }

    fn carregar_mais(&mut self, grafo: bool, cx: &mut Context<Self>) {
        let lista = self.lista_mut(grafo);
        let Some(itens) = &lista.itens else { return };
        if lista.lendo {
            return;
        }
        let n = itens.len();
        self.pagina(grafo, n, cx);
        cx.notify();
    }

    // ---- Commit aberto ----

    /// Lê o detalhe uma vez (cache de `LIMITE_CACHE`); a pré-leitura do mousedown só aquece o cache.
    pub(crate) fn pre_ler_commit(&mut self, hash: &str, cx: &mut Context<Self>) {
        if self.detalhes.contains_key(hash) || !self.lendo_detalhe.insert(hash.to_string()) {
            return;
        }
        let fonte = self.fonte.clone();
        let h = hash.to_string();
        let tarefa = cx.background_spawn(async move { fonte.commit_detail(&h) });
        let h = hash.to_string();
        self.guardar(cx.spawn(async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update(cx, |this, cx| {
                this.lendo_detalhe.remove(&h);
                let erro = match r {
                    Ok(d) => {
                        comum::abrir_vaga(&mut this.detalhes);
                        this.detalhes.insert(h.clone(), d);
                        String::new()
                    }
                    Err(e) => e,
                };
                for grafo in [true, false] {
                    let d = if grafo { &mut this.grafo_detalhe } else { &mut this.historico_detalhe };
                    if d.pendente.as_deref() == Some(&h) {
                        d.pendente = None;
                        d.aberto = Some(h.clone());
                        d.detalhe = this.detalhes.get(&h).cloned();
                        d.erro = erro.clone();
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn abrir_commit(&mut self, grafo: bool, hash: &str, cx: &mut Context<Self>) {
        let em_cache = self.detalhes.get(hash).cloned();
        let d = self.detalhe_mut(grafo);
        d.seq += 1;
        let seq = d.seq;
        if let Some(c) = em_cache {
            d.pendente = None;
            d.aberto = Some(hash.to_string());
            d.detalhe = Some(c);
            d.erro.clear();
            cx.notify();
            return;
        }
        d.pendente = Some(hash.to_string());
        // "Lendo o commit…" só aparece se a leitura passar de 150 ms.
        let h = hash.to_string();
        self.guardar(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let _ = this.update(cx, |this, cx| {
                let d = this.detalhe_mut(grafo);
                if d.seq == seq && d.pendente.as_deref() == Some(&h) {
                    d.aberto = Some(h.clone());
                    d.detalhe = None;
                    d.erro.clear();
                    cx.notify();
                }
            });
        }));
        self.pre_ler_commit(hash, cx);
    }

    pub(crate) fn fechar_commit(&mut self, grafo: bool, cx: &mut Context<Self>) {
        let d = self.detalhe_mut(grafo);
        d.seq += 1;
        d.pendente = None;
        d.aberto = None;
        d.detalhe = None;
        d.erro.clear();
        cx.notify();
    }

    pub(crate) fn alternar_commit(&mut self, grafo: bool, hash: &str, cx: &mut Context<Self>) {
        let d = self.detalhe_mut(grafo);
        if d.aberto.as_deref() == Some(hash) || d.pendente.as_deref() == Some(hash) {
            self.fechar_commit(grafo, cx);
        } else {
            self.abrir_commit(grafo, hash, cx);
        }
    }

    /// Arquivos de um commit, uma linha de 22 px cada; clique prévia, duplo clique de vez; o aberto no editor fica marcado.
    pub(crate) fn arquivos_commit(&self, hash: &str, arquivos: &[CommitFile], vao: Option<&Rc<LinhaGrafo>>, cx: &mut Context<Self>) -> AnyElement {
        let mut lista = div().flex().flex_col();
        for (i, f) in arquivos.iter().enumerate() {
            let aberto = matches!(&self.selecionado, Some(Alvo::Commit { hash: h, caminho }) if h.eq_ignore_ascii_case(hash) && *caminho == f.path);
            let completo = comum::caminho_completo(&f.path, f.orig_path.as_deref());
            let alvo = Alvo::Commit { hash: hash.to_string(), caminho: f.path.clone() };
            let c = cor_tipo(f.kind);
            lista = lista.child(
                div()
                    .flex()
                    .min_w_0()
                    .children(vao.cloned().map(faixas_vao))
                    .child(
                        div()
                            .id(("arquivo-commit", i))
                            .cursor_pointer()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h(px(LINHA))
                            .items_center()
                            .gap(px(6.))
                            .pl(px(20.))
                            .pr(px(12.))
                            .text_size(px(13.))
                            .hover(|d| d.bg(cor::fill_muted()))
                            .when(aberto, comum::marca_aberta)
                            .tooltip_texto(format!("{completo}: {}. Ver a alteração neste commit (duplo clique abre de vez)", palavra(f.kind)))
                            .on_click(cx.listener(move |_, e: &gpui_kit::ClickEvent, _, cx| {
                                let permanente = e.click_count() >= 2;
                                cx.emit(EventoGit::AbrirAlvo { alvo: alvo.clone(), permanente });
                            }))
                            .children(comum::nome_e_pasta(&f.path, c))
                            .child(div().ml_auto().flex_none().pl(px(4.)).text_size(tema::TEXTO_LABEL).text_color(c).child(letra(f.kind))),
                    ),
            );
        }
        lista.into_any_element()
    }

    // ---- Divisor ----

    pub(crate) fn mover_divisor(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some((y0, inicio, max)) = self.arrasto else { return };
        self.altura_grafo = Some(limitar_grafo(inicio - (y - y0), max));
        cx.notify();
    }

    // ---- Hover do commit ----

    fn ler_hover(&mut self, hash: &str, cx: &mut Context<Self>) {
        if matches!(self.hovers.get(hash), Some(EstadoHover::Pronto(_) | EstadoHover::Lendo)) {
            return;
        }
        self.hovers.insert(hash.to_string(), EstadoHover::Lendo);
        let fonte = self.fonte.clone();
        let h = hash.to_string();
        let tarefa = cx.background_spawn(async move { fonte.commit_hover(&h) });
        let h = hash.to_string();
        self.guardar(cx.spawn(async move |this, cx| {
            let r = tarefa.await;
            let _ = this.update(cx, |this, cx| {
                comum::abrir_vaga(&mut this.hovers);
                this.hovers.insert(h.clone(), match r {
                    Ok(d) => EstadoHover::Pronto(d),
                    Err(e) => EstadoHover::Erro(e),
                });
                // O cartão anterior fica até este chegar.
                if this.hover.ativo.as_deref() == Some(h.as_str()) {
                    this.hover.abrir = None;
                    this.hover.cartao = Some(h.clone());
                }
                cx.notify();
            });
        }));
    }

    fn entrar_hover(&mut self, hash: String, indice: usize, cx: &mut Context<Self>) {
        self.hover.abrir = None;
        self.hover.fechar = None;
        self.hover.vizinhas = None;
        self.hover.ativo = Some(hash.clone());
        let vizinhas: Vec<String> = [-1i64, 1, -2, 2]
            .iter()
            .filter_map(|d| self.grafo.itens.as_ref()?.get(usize::try_from(indice as i64 + d).ok()?))
            .map(|c| c.commit.hash.clone())
            .collect();
        // Com o cartão aberto a vizinhança é lida já; sem ele, só depois de o ponteiro parar um instante.
        if self.hover.cartao.is_some() {
            for h in vizinhas {
                self.ler_hover(&h, cx);
            }
        } else {
            self.hover.vizinhas = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(VIZINHAS).await;
                let _ = this.update(cx, |this, cx| {
                    for h in &vizinhas {
                        this.ler_hover(h, cx);
                    }
                });
            }));
        }
        if matches!(self.hovers.get(&hash), Some(EstadoHover::Pronto(_))) {
            self.hover.cartao = Some(hash);
            cx.notify();
            return;
        }
        let h = hash.clone();
        self.hover.abrir = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ESPERA_CARTAO).await;
            let _ = this.update(cx, |this, cx| {
                this.hover.cartao = Some(h);
                cx.notify();
            });
        }));
        self.ler_hover(&hash, cx);
    }

    fn sair_hover(&mut self, hash: &str, cx: &mut Context<Self>) {
        if self.hover.ativo.as_deref() != Some(hash) {
            return;
        }
        self.hover.ativo = None;
        self.hover.abrir = None;
        self.hover.vizinhas = None;
        self.fechar_hover_logo(cx);
    }

    fn fechar_hover_logo(&mut self, cx: &mut Context<Self>) {
        self.hover.fechar = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FECHAR_HOVER).await;
            let _ = this.update(cx, |this, cx| this.fechar_hover(cx));
        }));
    }

    pub(crate) fn fechar_hover(&mut self, cx: &mut Context<Self>) {
        self.hover.ativo = None;
        self.hover.abrir = None;
        self.hover.fechar = None;
        self.hover.vizinhas = None;
        self.hover.cartao = None;
        self.hover.rolagem = ScrollHandle::new();
        cx.notify();
    }

    pub(crate) fn cartao_hover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hash = self.hover.cartao.as_ref()?;
        let commit = self.grafo.itens.as_ref()?.iter().find(|c| c.commit.hash == *hash)?;
        let ancora = self.limites_linha.borrow().get(&format!("c:{hash}")).copied()?;
        let estado = self.hovers.get(hash);
        let c = &commit.commit;
        let mut corpo = comum::flutuante("cartao-commit")
            .w(px(384.))
            .max_h(px(512.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_hover(cx.listener(|this, dentro: &bool, _, cx| {
                if *dentro {
                    this.hover.fechar = None;
                } else {
                    this.fechar_hover_logo(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(c.author.clone()))
                    .child(
                        div()
                            .text_size(tema::TEXTO_LABEL)
                            .text_color(cor::text_tertiary())
                            .child(format!(" {} · {}", comum::data_relativa(&c.date), comum::quando_longo(&c.date))),
                    ),
            );
        match estado {
            Some(EstadoHover::Lendo) | None => {
                corpo = corpo.child(comum::texto("Lendo detalhes…", cor::text_tertiary()))
            }
            Some(EstadoHover::Erro(e)) => corpo = corpo.child(comum::texto(e.clone(), cor::signal_error())),
            Some(EstadoHover::Pronto(d)) => {
                let refs: Vec<_> = commit.refs.iter().filter(|r| r.kind != RefKind::Head).collect();
                let ins = if d.insertions == 1 { "inserção(+)" } else { "inserções(+)" };
                let del = if d.deletions == 1 { "remoção(-)" } else { "remoções(-)" };
                let arq = if d.files_changed == 1 { "arquivo alterado" } else { "arquivos alterados" };
                let hash_copia = c.hash.clone();
                let url = d.github_url.clone();
                corpo = corpo
                    .children(comum::coautores(&d.message).into_iter().map(|n| div().text_size(tema::TEXTO_LABEL).child(format!("{n} (coautor)"))))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .child(
                                div()
                                    .id("mensagem")
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.hover.rolagem)
                                    .text_size(px(13.))
                                    .children(d.message.split('\n').map(|l| div().min_h(px(18.)).child(l.to_string()))),
                            )
                            .child(barra::lista_vertical(&self.hover.rolagem)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .text_size(tema::TEXTO_LABEL)
                            .child(format!("{} {arq}, ", d.files_changed))
                            .child(div().text_color(cor::signal_success()).child(format!("{} {ins}", d.insertions)))
                            .child(", ")
                            .child(div().text_color(cor::signal_error()).child(format!("{} {del}", d.deletions))),
                    )
                    .when(!refs.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(4.)).children(refs.into_iter().map(|r| etiqueta(r, true)))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(div().font_family(tema::FONTE_MONO).text_size(tema::TEXTO_LABEL).child(c.short.clone()))
                            .child(
                                comum::botao("copiar-hash", "Copiar hash", true)
                                    .on_click(cx.listener(move |_, _, _, cx| copiar(&hash_copia, "Hash copiado", cx))),
                            )
                            .when_some(url, |d, url| {
                                d.child(comum::botao("abrir-github", "Abrir no GitHub", true).on_click(cx.listener(move |this, _, w, cx| {
                                    let fonte = this.fonte.clone();
                                    let url = url.clone();
                                    let t = cx.background_spawn(async move { fonte.abrir_url(&url) });
                                    this.guardar(cx.spawn_in(w, async move |this, cx| {
                                        if let Err(e) = t.await {
                                            let _ = this.update_in(cx, |_, _, cx| comum::falha(e, cx));
                                        }
                                    }));
                                })))
                            }),
                    );
            }
        }
        // `placement="right"` do Lobe: à direita da linha com 6 px de afastamento e centrado nela. O 1 px a mais mantém o
        // cartão onde ele sempre ficou: a altura usada para centrar não contava as bordas (1 px em cima e embaixo).
        let meio = ancora.top() + ancora.size.height / 2. + px(1.);
        Some(
            deferred(
                anchored()
                    .position_mode(gpui_kit::AnchoredPositionMode::Window)
                    .anchor(gpui_kit::Anchor::LeftCenter)
                    .position(point(ancora.right() + px(6.), meio))
                    .snap_to_window_with_margin(px(8.))
                    .child(corpo),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    // ---- Seção ----

    pub(crate) fn secao_grafo(&self, s: &Status, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let aberta = !self.recolhido.grafo;
        let travado = self.ocupado.is_some();
        let rodando = match self.ocupado {
            Some(Ocupado::Remoto(r)) => Some(r),
            _ => None,
        };
        let rotulo = |r: Remoto| match r {
            Remoto::Fetch => "Buscar".to_string(),
            Remoto::Pull if s.behind > 0 => format!("Receber ({})", comum::commits(s.behind)),
            Remoto::Pull => "Receber".into(),
            Remoto::Push if s.ahead > 0 => format!("Enviar ({})", comum::commits(s.ahead)),
            Remoto::Push => "Enviar".into(),
        };
        let botao_remoto = |id: &'static str, r: Remoto, caminho: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let tipo = if r == Remoto::Push { comum::Animacao::Subir } else { comum::Animacao::Descer };
            let svg = comum::icone_animado(caminho, 14., cor::text_tertiary(), self.anim(id, tipo), window);
            botao_icone(id, svg, Medida::Secao, !travado)
                .when(rodando == Some(r), |d| d.opacity(0.6))
                .tooltip_texto(rotulo(r))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.giro(id);
                    if this.ocupado.is_none() {
                        this.remoto(r, w, cx)
                    }
                    cx.notify();
                }))
        };
        let cabecalho = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(LINHA))
            .pr(px(8.))
            .child(comum::titulo_secao("secao-grafo", "Grafo", aberta).on_click(cx.listener(|this, _, _, cx| this.alternar_grafo(cx))))
            .child(botao_remoto("buscar", Remoto::Fetch, "icons/cloud-download.svg", window, cx))
            .child(botao_remoto("enviar", Remoto::Push, "icons/arrow-up-from-line.svg", window, cx))
            .child(botao_remoto("receber", Remoto::Pull, "icons/arrow-down-to-line.svg", window, cx))
            .child(
                self.botao_atualizar("atualizar-grafo", "grafo", Medida::Secao, window)
                .tooltip_texto("Atualizar o gráfico")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.giro("grafo");
                    this.grafo_carimbo = None;
                    this.talvez_carregar(cx);
                })),
            );
        let mut secao = div()
            .flex()
            .flex_col()
            .flex_none()
            .min_h_0()
            .child(cabecalho);
        if aberta {
            secao = match self.altura_grafo {
                Some(h) => secao.h(px(h)),
                None => secao.flex_1().flex_basis(px(0.)).min_h(px(GRAFO_MIN)),
            };
            let medidas = self.medidas.clone();
            let lista = div()
                .id("lista-grafo")
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.grafo_rolagem)
                .child(self.lista_grafo(s, cx))
                .child(comum::medir(move |b, _, _| {
                    let (l, _) = medidas.get();
                    medidas.set((l, f32::from(b.size.height) + LINHA));
                }));
            secao = secao.child(
                div().relative().flex().flex_col().flex_1().min_h_0().child(lista).child(barra::lista_vertical(&self.grafo_rolagem)),
            );
        }
        let mut v = Vec::new();
        if aberta {
            v.push(
                div()
                    .id("divisor-grafo")
                    .h(px(4.))
                    .flex_none()
                    .cursor_row_resize()
                    .hover(|d| d.bg(cor::hairline()))
                    .tooltip_texto("Arrastar para redimensionar (setas do teclado também)")
                    .track_focus(&self.foco_divisor)
                    .focus(|d| d.bg(cor::text_tertiary()))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &gpui_kit::MouseDownEvent, w, cx| {
                        let (lista, grafo) = this.medidas.get();
                        let inicio = this.altura_grafo.unwrap_or(grafo);
                        this.arrasto = Some((f32::from(e.position.y), inicio, maximo_grafo(lista, inicio)));
                        w.focus(&this.foco_divisor, cx);
                        cx.notify();
                    }))
                    // Setas para cima e para baixo andam de 16 em 16, entre os mínimos dos dois lados.
                    .on_key_down(cx.listener(|this, e: &gpui_kit::KeyDownEvent, _, cx| {
                        let passo = match e.keystroke.key.as_str() {
                            "up" => 16.,
                            "down" => -16.,
                            _ => return,
                        };
                        cx.stop_propagation();
                        let (lista, grafo) = this.medidas.get();
                        let atual = this.altura_grafo.unwrap_or(grafo);
                        this.altura_grafo = Some(limitar_grafo(atual + passo, maximo_grafo(lista, atual)));
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        v.push(secao.into_any_element());
        v
    }

    fn lista_grafo(&self, s: &Status, cx: &mut Context<Self>) -> AnyElement {
        let vazia = if s.head.is_empty() { "Este repositório ainda não tem commit." } else { "Nenhum commit para mostrar." };
        if let Some(nota) = comum::nota_paginada(&self.grafo, "Lendo o gráfico…", vazia) {
            return nota;
        }
        let itens = self.grafo.commits();
        let largura_painel = f32::from(self.grafo_rolagem.bounds().size.width);
        let mut lista = div().flex().flex_col();
        for (i, c) in itens.iter().enumerate() {
            let Some(linha) = self.grafo_linhas.get(i).cloned() else { continue };
            lista = lista.child(self.linha_grafo(c, i, linha, s, largura_painel, cx));
        }
        comum::fim_paginada(lista, &self.grafo, "mais-grafo", cx.listener(|this, _, _, cx| this.carregar_mais(true, cx))).into_any_element()
    }

    fn linha_grafo(&self, c: &GraphCommit, i: usize, linha: Rc<LinhaGrafo>, s: &Status, largura: f32, cx: &mut Context<Self>) -> AnyElement {
        let head = c.commit.hash == s.head;
        let aberto = self.grafo_detalhe.aberto.as_deref() == Some(&c.commit.hash);
        let hash = c.commit.hash.clone();
        let (h1, h2, h3) = (hash.clone(), hash.clone(), hash.clone());
        let assunto = assunto(&c.commit.subject);
        let (copia_hash, copia_assunto) = (c.commit.hash.clone(), c.commit.subject.clone());
        let (linha_base, foco_clique) = self.linha_com_menu(div().id(("commit-grafo", i)), format!("c:{hash}"), cx);
        let detalhe = aberto.then(|| match &self.grafo_detalhe.detalhe {
            Some(d) if d.commit.hash == c.commit.hash => {
                if d.files.is_empty() {
                    nota_vao(&linha, "Nenhum arquivo neste commit.", false)
                } else {
                    self.arquivos_commit(&c.commit.hash, &d.files, Some(&linha), cx)
                }
            }
            _ => {
                let e = &self.grafo_detalhe.erro;
                nota_vao(&linha, if e.is_empty() { "Lendo os arquivos…" } else { e }, !e.is_empty())
            }
        });
        let linha_commit = linha_base
            .cursor_pointer()
            .relative()
            .flex()
            .w_full()
            .min_w_0()
            .h(px(LINHA))
            .items_center()
            .gap(px(4.))
            .pr(px(12.))
            .hover(|d| d.bg(cor::fill_muted()))
            .when(aberto, |d| d.bg(cor::fill_muted()))
            .on_hover(cx.listener(move |this, dentro: &bool, _, cx| {
                if *dentro {
                    this.entrar_hover(h1.clone(), i, cx);
                } else {
                    this.sair_hover(&h1, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui_kit::MouseDownEvent, window, cx| {
                window.focus(&foco_clique, cx);
                if comum::sem_modificadores(e) {
                    this.pre_ler_commit(&h2, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.alternar_commit(true, &h3, cx)))
            .context_menu(move |menu, _, _| {
                let (a, b) = (copia_hash.clone(), copia_assunto.clone());
                menu.item(PopupMenuItem::new("Copiar hash").on_click(move |_, _, cx| copiar(&a, "Hash copiado", cx)))
                    .item(PopupMenuItem::new("Copiar assunto").on_click(move |_, _, cx| copiar(&b, "Assunto copiado", cx)))
            })
            .child(faixas_commit(linha, head))
            .child(
                div()
                    .flex_1()
                    .min_w(px(96.))
                    .truncate()
                    .text_size(px(13.))
                    .when(head, |d| d.font_weight(gpui_kit::FontWeight::SEMIBOLD))
                    .child(assunto),
            )
            .children(c.refs.iter().map(|r| etiqueta(r, largura >= 352.)))
            .when(largura >= 384., |d| {
                d.child(div().min_w_0().max_w(gpui_kit::relative(0.3)).truncate().text_size(px(11.7)).opacity(0.7).child(c.commit.author.clone()))
            });
        div().flex().flex_col().child(linha_commit).children(detalhe).into_any_element()
    }

    pub(crate) fn alternar_grafo(&mut self, cx: &mut Context<Self>) {
        self.recolhido.grafo = !self.recolhido.grafo;
        self.talvez_carregar(cx);
        cx.notify();
    }

    // ---- Histórico ----

    pub(crate) fn historico(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let no_detalhe = self.historico_detalhe.aberto.is_some();
        let cabecalho = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .px(px(12.))
            .py(px(6.))
            .when(no_detalhe, |d| {
                d.child(
                    comum::acao("voltar", "icons/arrow-left.svg", true)
                        .tooltip_texto("Voltar à lista")
                        .on_click(cx.listener(|this, _, _, cx| this.fechar_commit(false, cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(tema::TEXTO_LABEL)
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(cor::text_secondary())
                    .child(if no_detalhe { "Commit" } else { "Histórico" }),
            )
            .when(!no_detalhe, |d| {
                d.child(
                    self.botao_atualizar("atualizar-historico", "historico", Medida::Pequena, window)
                        .tooltip_texto("Atualizar o histórico")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.giro("historico");
                            let e = this.historico.escopo.clone();
                            this.recarregar_historico(e, cx);
                        })),
                )
            });
        let barra_escopo = self.historico.escopo.clone().filter(|_| !no_detalhe).map(|p| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .py(px(4.))
                .child(icone_arquivo(&p, 14.))
                .child(div().flex_1().min_w_0().truncate().font_family(tema::FONTE_MONO).text_size(tema::TEXTO_LABEL).child(nome_arquivo(&p).to_string()))
                .child(
                    div()
                        .id("projeto-inteiro")
                        .h(px(24.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .rounded(tema::RAIO_XS)
                        .text_size(tema::TEXTO_LABEL)
                        .cursor_pointer()
                        .hover(|d| d.bg(cor::fill_hover()))
                        .tooltip_texto("Mostrar os commits do projeto inteiro")
                        .child("Projeto inteiro")
                        .on_click(cx.listener(|this, _, _, cx| this.recarregar_historico(None, cx))),
                )
        });
        let corpo = self.corpo_historico(cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(cabecalho)
            .children(barra_escopo)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("rolagem-historico")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .py(px(4.))
                            .overflow_y_scroll()
                            .track_scroll(&self.historico_rolagem)
                            .child(corpo),
                    )
                    .child(barra::lista_vertical(&self.historico_rolagem)),
            )
            .into_any_element()
    }

    fn corpo_historico(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.historico_detalhe;
        if d.aberto.is_some() {
            let Some(det) = &d.detalhe else {
                return comum::nota(if d.erro.is_empty() { "Lendo o commit…".to_string() } else { d.erro.clone() }, !d.erro.is_empty())
                    .into_any_element();
            };
            let c = &det.commit;
            return div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(12.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(cor::hairline())
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(assunto(&c.subject)),
                        )
                        .child(div().font_family(tema::FONTE_MONO).text_size(px(11.)).text_color(cor::text_tertiary()).child(c.hash.clone()))
                        .child(div().text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary()).child(format!("{} · {}", c.author, comum::quando_medio(&c.date)))),
                )
                .when(det.files.is_empty(), |x| x.child(comum::nota("Nenhum arquivo neste commit.", false)))
                .when(!det.files.is_empty(), |x| {
                    x.child(
                        div()
                            .px(px(12.))
                            .py(px(4.))
                            .text_size(tema::TEXTO_LABEL)
                            .text_color(cor::text_tertiary())
                            .child(if det.files.len() == 1 { "1 arquivo".to_string() } else { format!("{} arquivos", det.files.len()) }),
                    )
                    .child(self.arquivos_commit(&c.hash, &det.files, None, cx))
                })
                .into_any_element();
        }
        let h = &self.historico;
        let vazia = if h.escopo.is_some() { "Nenhum commit mudou este arquivo." } else { "Nenhum commit neste repositório." };
        if let Some(nota) = comum::nota_paginada(h, "Lendo o histórico…", vazia) {
            return nota;
        }
        let itens = h.commits();
        let largura = f32::from(self.historico_rolagem.bounds().size.width);
        let mut lista = div().flex().flex_col();
        for (i, c) in itens.iter().enumerate() {
            let (h1, h2) = (c.commit.hash.clone(), c.commit.hash.clone());
            let inicial = c.commit.author.trim().chars().next().map(|x| x.to_uppercase().to_string()).unwrap_or("?".into());
            lista = lista.child(
                div()
                    .id(("commit-historico", i))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(12.))
                    .py(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(cor::fill_muted()))
                    .tooltip_texto(format!("{} · {}", c.commit.short, c.commit.subject))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui_kit::MouseDownEvent, _, cx| {
                        if comum::sem_modificadores(e) {
                            this.pre_ler_commit(&h1, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.alternar_commit(false, &h2, cx)))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(96.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .child(assunto(&c.commit.subject)),
                            )
                            .children(c.refs.iter().map(|r| etiqueta(r, largura >= 352.))),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(cor::text_secondary())
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .size(px(16.))
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(cor::fill_hover())
                                    .text_size(px(10.))
                                    .child(inicial),
                            )
                            .child(div().min_w_0().truncate().child(c.commit.author.clone()))
                            .child("·")
                            .child(div().id(("data", i)).flex_none().tooltip_texto(comum::quando_medio(&c.commit.date)).child(comum::data_relativa(&c.commit.date)))
                            .child("·")
                            .child(div().flex_none().font_family(tema::FONTE_MONO).child(c.commit.short.clone())),
                    ),
            );
        }
        comum::fim_paginada(lista, h, "mais-historico", cx.listener(|this, _, _, cx| this.carregar_mais(false, cx))).into_any_element()
    }
}

fn assunto(s: &str) -> String {
    if s.is_empty() { "(sem mensagem)".into() } else { s.to_string() }
}

fn nota_vao(linha: &Rc<LinhaGrafo>, texto: &str, perigo: bool) -> AnyElement {
    div()
        .flex()
        .min_w_0()
        .child(faixas_vao(linha.clone()))
        .child(
            div()
                .flex()
                .h(px(LINHA))
                .min_w_0()
                .items_center()
                .pl(px(20.))
                .text_size(tema::TEXTO_LABEL)
                .text_color(if perigo { cor::signal_error() } else { cor::text_tertiary() })
                .child(texto.to_string()),
        )
        .into_any_element()
}

fn copiar(texto: &str, aviso: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(texto.to_string()));
    comum::sucesso(aviso.to_string(), "", cx);
}
