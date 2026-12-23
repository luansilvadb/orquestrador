//! A tela Saúde: cabeçalho com "Adicionar tudo ao Chat" e a configuração, a lista das pastas com as medidas delas e o
//! detalhe de uma. A análise roda no motor do core, fora da thread da interface, a cada rodada da sondagem, e só com a
//! rota aberta. A comparação com a referência e a complexidade × mudança vêm depois e à parte (`cruzar`): elas usam o Git, e
//! o resto não espera.
use crate::logica::{self, Ajustes, Cruzamento, Estado, PreferenciaSaude, Recusa};
use gpui_kit::base::{ObservedTextElement, TestTextExt};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::{
    div, img, prelude::*, px, relative, rgb, AnyElement, App, ClickEvent, ClipboardItem, Context, Div, ElementId,
    EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, PathPromptOptions, Pixels, ScrollHandle, SharedString,
    Stateful, Task, TestSupportExt, WeakEntity, Window,
};
use orquestrador_core::ide::saude::{
    com_funcoes, com_pioras, diagnostico_das_funcoes, Analisador, Comparacao, Config, Historico, Medida as MedidaCrua, Modulo, Mudancas, Piora, Referencia,
    Resultado, SemHistorico,
};
use orquestrador_ui::avisos::{self, Aviso};
use orquestrador_ui::estado;
use orquestrador_ui::icones_arquivo::icone_arquivo;
use orquestrador_ui::sondagem::{Sondagem, RITMO, SEM_FOCO};
use orquestrador_ui::tema::{self, cor};
use orquestrador_ui::widgets::{botao_icone, icone, Medida, TooltipTexto};
use orquestrador_ui::{barra, Gatilho};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

mod icones {
    pub const CHAT: &str = "icons/message-square-plus.svg";
    pub const CONFIGURAR: &str = "icons/sliders-horizontal.svg";
    pub const SETA: &str = "icons/chevron-right.svg";
    pub const ABERTO: &str = "icons/chevron-down.svg";
    pub const VOLTAR: &str = "icons/chevron-left.svg";
    pub const MENOS: &str = "icons/minus.svg";
    pub const MAIS: &str = "icons/plus.svg";
    pub const FECHAR: &str = "icons/x.svg";
    pub const COPIAR: &str = "icons/copy.svg";
}

/// O que a bancada trata.
#[derive(Clone, Debug, PartialEq)]
pub enum EventoSaude {
    /// Abre o arquivo na linha e na coluna (UTF-16, a partir de 1). Clique simples pede prévia; duplo, aba permanente.
    AbrirArquivo { caminho: String, linha: u32, coluna: u32, permanente: bool },
    /// As pastas escolhidas e a `config` da análise que está na tela, para a bancada registrá-las no core e pôr o texto
    /// no rascunho do Orquestrador. Até [`TelaSaude::envio_terminado`], não sai outro.
    AdicionarAoChat { config: Config, violacoes: Vec<Modulo> },
    /// Mensagem curta para o usuário.
    Aviso(String),
}

pub struct TelaSaude {
    raiz: PathBuf,
    /// O nome da pasta do projeto: o título da raiz.
    nome: String,
    ajustes: Ajustes,
    /// Fica fora daqui enquanto uma rodada o usa; guarda o estado entre elas.
    analisador: Option<Analisador>,
    resultado: Option<Rc<Resultado>>,
    /// A configuração com que `resultado` foi feito (os `ajustes` podem já ser outros), com os limites que valeram.
    config: Config,
    /// O que a análise mediu para a referência.
    medida: MedidaCrua,
    /// As pastas de terceiros que há no projeto (`logica::de_terceiros`).
    terceiros: Vec<String>,
    /// Como o `analisador`: fica fora daqui enquanto uma leitura o usa.
    historico: Option<Historico>,
    /// Como o `historico`.
    referencia: Option<Referencia>,
    /// A comparação e a leitura do histórico em curso; uma por vez.
    leitura: Option<Task<()>>,
    /// `None` até a primeira comparação.
    comparacao: Option<Comparacao>,
    /// O que a pessoa aceitou e a referência ainda não sabe.
    aceites: Vec<Piora>,
    cruzamento: Cruzamento,
    /// As pastas à vista: as de `resultado` com as funções de `cruzamento` e o que piorou.
    modulos: Vec<Modulo>,
    /// Há um "Adicionar ao Chat" em andamento.
    enviando: bool,
    erro: Option<String>,
    andamento: Option<(usize, usize)>,
    /// A pasta do detalhe aberto.
    aberto: Option<String>,
    /// As linhas expandidas do detalhe: "d" ou "g" e a posição.
    expandidos: HashSet<String>,
    /// A última pasta clicada na lista.
    marcada: Option<String>,
    config_aberta: bool,
    /// A parte do ⚙ com os limites.
    avancado: bool,
    sobre_config: Gatilho,
    /// Nasce quando a rota abre pela primeira vez e vive enquanto o projeto é o ativo.
    sondagem: Option<Sondagem>,
    /// Sem ela, nenhuma análise começa.
    rota_aberta: bool,
    rolagem_lista: ScrollHandle,
    rolagem_detalhe: ScrollHandle,
    foco: FocusHandle,
}

impl EventEmitter<EventoSaude> for TelaSaude {}

impl Focusable for TelaSaude {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl TelaSaude {
    /// `raiz` é a pasta do projeto. Nada é analisado antes de [`definir_ativa`](Self::definir_ativa).
    pub fn new(raiz: PathBuf, cx: &mut Context<Self>) -> Self {
        let nome = raiz.file_name().unwrap_or(raiz.as_os_str()).to_string_lossy().into_owned();
        TelaSaude {
            raiz,
            nome,
            ajustes: Ajustes::default(),
            analisador: None,
            resultado: None,
            config: Config::default(),
            medida: MedidaCrua::default(),
            terceiros: Vec::new(),
            historico: None,
            referencia: None,
            leitura: None,
            comparacao: None,
            aceites: Vec::new(),
            cruzamento: Cruzamento::default(),
            modulos: Vec::new(),
            enviando: false,
            erro: None,
            andamento: None,
            aberto: None,
            expandidos: HashSet::new(),
            marcada: None,
            config_aberta: false,
            avancado: false,
            sobre_config: Gatilho::default(),
            sondagem: None,
            rota_aberta: false,
            rolagem_lista: ScrollHandle::new(),
            rolagem_detalhe: ScrollHandle::new(),
            foco: cx.focus_handle(),
        }
    }

    // ---------- API da bancada ----------

    /// `projeto_ativo`: a análise é do projeto à vista; ao trocar, o estado dela é descartado.
    /// `rota_aberta`: a tela está na faixa lateral. Abri-la analisa na hora, com o resultado anterior à vista até o novo
    /// chegar; daí em diante as análises seguem o relógio. Fechada, nenhuma começa, e a que está em curso termina e
    /// guarda o resultado.
    pub fn definir_ativa(&mut self, projeto_ativo: bool, rota_aberta: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !projeto_ativo {
            self.descartar(cx);
            return;
        }
        let abriu = rota_aberta && !self.rota_aberta;
        self.rota_aberta = rota_aberta;
        match &self.sondagem {
            // Fechada a rota, a sondagem fica, espaçada e sem analisar: largá-la perderia o analisador de uma rodada em
            // curso.
            Some(s) => {
                s.definir_ritmo(if rota_aberta { RITMO } else { SEM_FOCO });
                if abriu {
                    s.cutucar();
                }
            }
            None if rota_aberta => {
                let mut pref: PreferenciaSaude = estado::ler(cx);
                self.ajustes = pref.projetos.remove(&self.chave()).unwrap_or_default();
                self.sondagem = Some(Sondagem::iniciar(RITMO, |this: &mut Self, _, cx| this.rodada(cx), window, cx));
            }
            None => {}
        }
    }

    /// Lote terminado ou arquivo salvo: uma rodada já. Com a rota fechada ela não analisa; abri-la é que o faz.
    pub fn cutucar(&self) {
        if let Some(s) = &self.sondagem {
            s.cutucar();
        }
    }

    /// O envio pedido por `AdicionarAoChat` acabou, colado ou com erro: o botão volta a valer.
    pub fn envio_terminado(&mut self, cx: &mut Context<Self>) {
        self.enviando = false;
        cx.notify();
    }

    // ---------- análise ----------

    fn descartar(&mut self, cx: &mut Context<Self>) {
        // Largar a sondagem cancela a rodada em curso, e o analisador dela vai junto.
        if self.sondagem.take().is_none() {
            return;
        }
        self.analisador = None;
        self.resultado = None;
        self.historico = None;
        self.referencia = None;
        self.leitura = None;
        self.comparacao = None;
        // Os `aceites` ficam: os que a referência ainda não levou valem quando o projeto voltar.
        self.cruzamento = Cruzamento::default();
        self.modulos.clear();
        self.erro = None;
        self.andamento = None;
        self.aberto = None;
        self.expandidos.clear();
        self.marcada = None;
        self.config_aberta = false;
        self.avancado = false;
        self.rota_aberta = false;
        cx.notify();
    }

    fn rodada(&mut self, cx: &mut Context<Self>) -> Task<()> {
        // Toda análise passa por aqui, venha a rodada do relógio, do foco ou de `cutucar`.
        if !self.rota_aberta {
            return Task::ready(());
        }
        let mut analisador = self.analisador.take().unwrap_or_else(|| Analisador::novo(self.raiz.clone()));
        self.terceiros = logica::de_terceiros(&self.raiz);
        let (limite, excluidas) = (self.ajustes.areas, self.ajustes.fora(&self.terceiros));
        let usadas = excluidas.clone();
        let (envio, recebo) = async_channel::unbounded();
        let analise = cx.background_spawn(async move {
            let resultado = analisador.analisar_com_medida(limite, &excluidas, |feitos, total| {
                let _ = envio.try_send((feitos, total));
            });
            drop(envio);
            (analisador, resultado)
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            // O canal fecha quando a análise acaba.
            while let Ok(mut passo) = recebo.recv().await {
                while let Ok(mais) = recebo.try_recv() {
                    passo = mais;
                }
                if this.update(cx, |this, cx| this.avancar(passo, cx)).is_err() {
                    return;
                }
            }
            let (analisador, resultado) = analise.await;
            let _ = this.update(cx, |this, cx| this.receber(analisador, usadas, resultado, cx));
        })
    }

    fn avancar(&mut self, passo: (usize, usize), cx: &mut Context<Self>) {
        self.andamento = Some(passo);
        // Com resultado na tela, o andamento não aparece.
        if self.resultado.is_none() {
            cx.notify();
        }
    }

    fn receber(&mut self, analisador: Analisador, excluidas: Vec<String>, resposta: Result<(Resultado, MedidaCrua), String>, cx: &mut Context<Self>) {
        self.analisador = Some(analisador);
        self.andamento = None;
        match resposta {
            Ok((novo, medida)) => {
                // O corte das funções só se sabe com o histórico; até lá vale o da leitura anterior.
                let config = Config { limite: novo.limite, corte: self.ajustes.conta.unwrap_or(self.config.corte), excluidas };
                let igual = self.erro.is_none()
                    // Mudam a mensagem no lugar da lista: a vazia diz o limite e quantas pastas não se avaliaram, e sem código
                    // as excluídas dizem por quê.
                    && self.config.limite == config.limite
                    && self.config.excluidas.is_empty() == config.excluidas.is_empty()
                    && self.resultado.as_ref().is_some_and(|a| {
                        let nao_avaliadas = |r: &Resultado| r.diagnostico.coesao_nao_avaliada.len();
                        a.linguagem_suportada == novo.linguagem_suportada && nao_avaliadas(a) == nao_avaliadas(&novo)
                    });
                self.erro = None;
                // Sempre o mais novo, pelo diagnóstico; a tela só redesenha quando muda o que ela mostra.
                self.resultado = Some(Rc::new(novo));
                self.config = config;
                self.medida = medida;
                let mudaram = self.juntar(cx);
                self.cruzar(cx);
                if igual && !mudaram {
                    return;
                }
            }
            Err(e) => {
                if self.erro.as_ref() == Some(&e) {
                    return;
                }
                self.erro = Some(e);
            }
        }
        cx.notify();
    }

    /// Compara a última análise com a referência e, depois, lê no Git quanto mudaram as funções complexas dela, o que na
    /// primeira vez demora. Com uma leitura em curso não começa outra: a rodada seguinte pede de novo. Sem commit nem mudança,
    /// as respostas são as que já havia.
    fn cruzar(&mut self, cx: &mut Context<Self>) {
        let Some(resultado) = self.resultado.clone().filter(|_| self.leitura.is_none()) else { return };
        let historico = self.historico.take().unwrap_or_else(|| Historico::novo(self.raiz.clone()));
        let mut referencia = self.referencia.take().unwrap_or_else(|| {
            let dados = estado::pasta(cx).map(|pasta| pasta.join("saude"));
            Referencia::nova(self.raiz.clone(), dados.as_deref())
        });
        let (medida, aceites) = (self.medida.clone(), self.aceites.clone());
        let (complexas, corte) = (resultado.complexas.clone(), self.ajustes.conta);
        let mostradas = resultado.violacoes.iter().map(|m| m.caminho.clone()).collect();
        let comparacao = cx.background_spawn(async move {
            let mut comparacao = referencia.comparar(&medida, &historico);
            if !aceites.is_empty() {
                // O que não foi ao disco fica na memória, e a comparação diz por quê.
                for piora in &aceites {
                    let _ = referencia.aceitar(piora);
                }
                comparacao = referencia.comparar(&medida, &historico);
            }
            (referencia, historico, comparacao, aceites.len())
        });
        self.leitura = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let (referencia, mut historico, comparacao, aceitos) = comparacao.await;
            if this.update(cx, |this, cx| this.receber_comparacao(referencia, comparacao, aceitos, cx)).is_err() {
                return;
            }
            let leitura = cx.background_spawn(async move {
                let resposta = match corte {
                    Some(corte) => historico.cruzar(&complexas, corte).map(|m| (corte, m)),
                    None => historico.cruzar_calibrado(&complexas, mostradas),
                };
                (historico, resposta)
            });
            let (historico, resposta) = leitura.await;
            let _ = this.update(cx, |this, cx| this.receber_mudancas(historico, resposta, cx));
        }));
    }

    /// `aceitos` são quantos dos `aceites`, do começo, a referência já levou.
    fn receber_comparacao(&mut self, referencia: Referencia, nova: Comparacao, aceitos: usize, cx: &mut Context<Self>) {
        self.referencia = Some(referencia);
        self.aceites.drain(..aceitos);
        if aceitos > 0 || self.comparacao.as_ref() != Some(&nova) {
            self.comparacao = Some(nova);
            self.juntar(cx);
            cx.notify();
        }
    }

    fn receber_mudancas(&mut self, historico: Historico, resposta: Result<(usize, Mudancas), SemHistorico>, cx: &mut Context<Self>) {
        self.historico = Some(historico);
        self.leitura = None;
        if let Ok((corte, _)) = &resposta {
            self.config.corte = *corte;
        }
        let novo = resposta.map_or_else(Cruzamento::Sem, |(corte, m)| Cruzamento::Feito(corte, m));
        if self.cruzamento != novo {
            self.cruzamento = novo;
            self.juntar(cx);
            cx.notify();
        }
        if !self.aceites.is_empty() {
            self.cruzar(cx);
        }
    }

    /// O limite do que piorou passa a ser o valor de agora.
    fn aceitar(&mut self, piora: Piora, cx: &mut Context<Self>) {
        cx.emit(EventoSaude::Aviso(format!("Aceito: {} {}.", piora.titulo(), piora.numeros())));
        self.aceites.push(piora);
        self.juntar(cx);
        self.cruzar(cx);
        cx.notify();
    }

    /// Refaz as pastas à vista e diz se mudaram. Até a leitura seguinte, valem as funções da anterior, sem as dos arquivos que
    /// não têm mais nenhuma complexa: foram simplificados, apagados ou excluídos da análise.
    fn juntar(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(r) = &self.resultado else { return false };
        let arquivos: HashSet<&str> = r.complexas.iter().map(|c| c.arquivo.as_str()).collect();
        let funcoes: Vec<_> = self.cruzamento.funcoes().iter().filter(|f| arquivos.contains(f.arquivo.as_str())).cloned().collect();
        let pioras = self.comparacao.iter().flat_map(|c| &c.pioras).filter(|p| !self.aceites.contains(p));
        let modulos = com_pioras(com_funcoes(&r.violacoes, &funcoes), &pioras.cloned().collect::<Vec<_>>());
        if modulos == self.modulos {
            return false;
        }
        self.modulos = modulos;
        if self.aberto.as_ref().is_some_and(|m| self.modulo(m).is_none()) {
            self.voltar(cx);
        }
        true
    }

    fn modulo(&self, caminho: &str) -> Option<&Modulo> {
        self.modulos.iter().find(|m| m.caminho == caminho)
    }

    // ---------- ações ----------

    fn chave(&self) -> String {
        self.raiz.to_string_lossy().into_owned()
    }

    /// Muda os ajustes do projeto, grava e analisa de novo.
    fn ajustar(&mut self, mudar: impl FnOnce(&mut Ajustes), cx: &mut Context<Self>) {
        let antes = self.ajustes.clone();
        mudar(&mut self.ajustes);
        if self.ajustes == antes {
            return;
        }
        let mut pref: PreferenciaSaude = estado::ler(cx);
        pref.definir(&self.chave(), &self.ajustes);
        estado::gravar(&pref, cx);
        self.cutucar();
        cx.notify();
    }

    fn abrir(&mut self, modulo: String, window: &mut Window, cx: &mut Context<Self>) {
        self.marcada = Some(modulo.clone());
        self.aberto = Some(modulo);
        self.expandidos.clear();
        self.config_aberta = false;
        self.rolagem_detalhe = ScrollHandle::new();
        self.foco.focus(window, cx);
        cx.notify();
    }

    fn voltar(&mut self, cx: &mut Context<Self>) {
        self.aberto = None;
        self.expandidos.clear();
        cx.notify();
    }

    fn alternar(&mut self, chave: String, cx: &mut Context<Self>) {
        if !self.expandidos.remove(&chave) {
            self.expandidos.insert(chave);
        }
        cx.notify();
    }

    /// Todas as pastas da lista (`None`) ou uma.
    fn adicionar_ao_chat(&mut self, modulo: Option<&str>, cx: &mut Context<Self>) {
        if self.enviando {
            return;
        }
        let escolhidas = self.modulos.iter().filter(|m| modulo.is_none_or(|c| m.caminho == c));
        let violacoes: Vec<Modulo> = escolhidas.cloned().collect();
        if violacoes.is_empty() {
            return;
        }
        self.enviando = true;
        cx.emit(EventoSaude::AdicionarAoChat { config: self.config.clone(), violacoes });
        cx.notify();
    }

    fn copiar(&mut self, texto: String, aviso: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(texto));
        cx.emit(EventoSaude::Aviso(aviso.to_string()));
    }

    fn excluir(&mut self, modulo: &str, cx: &mut Context<Self>) {
        let mut entrou = None;
        self.ajustar(|a| entrou = logica::excluir(&mut a.excluidas, modulo), cx);
        let Some(pasta) = entrou else { return };
        let eu = cx.weak_entity();
        let aviso = Aviso::sucesso(format!("{pasta} excluída da análise."), 6000).com_acao("Desfazer", move |cx| {
            let _ = eu.update(cx, |t, cx| t.incluir(&pasta, cx));
        });
        avisos::mostrar(aviso, cx);
    }

    fn incluir(&mut self, pasta: &str, cx: &mut Context<Self>) {
        let de_terceiros = self.terceiros.iter().any(|t| t == pasta);
        self.ajustar(
            |a| {
                logica::incluir(&mut a.excluidas, pasta);
                a.com_terceiros |= de_terceiros;
            },
            cx,
        );
    }

    /// O "Excluir pasta…" do ⚙: qualquer pasta do projeto, apareça ela na lista ou não. O ⚙ fica aberto, e a pasta
    /// entra à vista nas excluídas.
    fn escolher_excluida(&mut self, cx: &mut Context<Self>) {
        let escolha = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Excluir da análise".into()),
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let Ok(resposta) = escolha.await else { return };
            let _ = this.update(cx, |this, cx| match resposta {
                Ok(caminhos) => {
                    if let Some(pasta) = caminhos.and_then(|c| c.into_iter().next()) {
                        this.excluir_escolhida(&pasta, cx);
                    }
                }
                Err(e) => avisos::mostrar(Aviso::erro(format!("Não foi possível abrir o seletor de pastas: {e}"), 7000), cx),
            });
        })
        .detach();
    }

    fn excluir_escolhida(&mut self, pasta: &Path, cx: &mut Context<Self>) {
        match logica::escolhida(&self.chave(), &pasta.to_string_lossy(), &self.ajustes.fora(&self.terceiros)) {
            Ok(modulo) => self.excluir(&modulo, cx),
            Err(recusa @ Recusa::JaExcluida(_)) => avisos::mostrar(Aviso::info(recusa.texto(), 4000), cx),
            Err(recusa) => avisos::mostrar(Aviso::alerta(recusa.texto(), 4000), cx),
        }
    }

    fn copiar_diagnostico(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.resultado else { return };
        let mut texto = r.diagnostico.texto();
        match &self.cruzamento {
            Cruzamento::Lendo => {}
            Cruzamento::Feito(_, mudancas) => texto.push_str(&diagnostico_das_funcoes(r.complexas.len(), Ok(mudancas))),
            Cruzamento::Sem(motivo) => texto.push_str(&diagnostico_das_funcoes(r.complexas.len(), Err(motivo))),
        }
        self.config_aberta = false;
        self.copiar(texto, "Diagnóstico copiado.", cx);
        cx.notify();
    }

    fn tecla(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "escape" if self.config_aberta => {
                self.config_aberta = false;
                cx.notify();
            }
            "escape" | "backspace" if self.aberto.is_some() => self.voltar(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---------- desenho ----------

    fn cabecalho(&self, cx: &mut Context<Self>) -> Div {
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(tema::FAIXA)
            .pl(px(12.))
            .pr(px(6.))
            .border_b_1()
            .border_color(cor::hairline());
        if self.aberto.is_some() {
            return base.child(
                div()
                    .id("saude-voltar")
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .h(px(26.))
                    .pl(px(2.))
                    .pr(px(8.))
                    .ml(px(-6.))
                    .rounded(tema::RAIO_SM)
                    .text_size(tema::TEXTO_LABEL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cor::text_secondary())
                    .cursor_pointer()
                    .hover(|s| s.bg(cor::fill_muted()).text_color(cor::text_primary()))
                    .on_click(cx.listener(|this, _, _, cx| this.voltar(cx)))
                    .child(icone(icones::VOLTAR, 15., cor::text_secondary()))
                    .child("Saúde")
                    .test_support(),
            );
        }
        let acao = |id: &'static str, caminho: &'static str| {
            botao_icone(id, icone(caminho, 15., cor::text_secondary()), Medida::Secao, true)
        };
        base.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(tema::TEXTO_LABEL)
                .font_weight(FontWeight::MEDIUM)
                .text_color(cor::text_secondary())
                .child("Saúde"),
        )
        .when(!self.modulos.is_empty() && self.erro.is_none(), |d| {
            d.child(
                botao_icone("saude-tudo", icone(icones::CHAT, 15., cor::text_secondary()), Medida::Secao, !self.enviando)
                    .tooltip_texto("Adicionar tudo ao Chat")
                    .on_click(cx.listener(|this, _, _, cx| this.adicionar_ao_chat(None, cx)))
                    .test_support(),
            )
        })
        .child(
            self.sobre_config
                .marcar(acao("saude-configurar", icones::CONFIGURAR))
                .tooltip_texto("Configuração")
                .when(self.config_aberta, |d| d.bg(cor::fill_hover()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.config_aberta = !this.config_aberta;
                    cx.notify();
                }))
                .test_support(),
        )
    }

    fn lista(&self, cx: &mut Context<Self>) -> Div {
        let eu = cx.weak_entity();
        let mut lista = div().flex().flex_col();
        for (i, item) in logica::lista(&self.modulos, &self.nome).into_iter().enumerate() {
            let marcada = self.marcada.as_ref() == Some(&item.modulo);
            let (modulo, titulo, eu) = (item.modulo.clone(), item.titulo.clone(), eu.clone());
            lista = lista.child(
                div()
                    .id(("saude-item", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(cor::hairline_soft())
                    .cursor_pointer()
                    .when(marcada, |d| d.bg(cor::fill_hover()))
                    .when(!marcada, |d| d.hover(|s| s.bg(cor::fill_muted())))
                    .on_click(cx.listener(move |this, _, w, cx| this.abrir(modulo.clone(), w, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                caminho_cortado(item.titulo)
                                    .text_size(tema::TEXTO_MENU)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cor::aba_ativa_texto()),
                            )
                            .child(
                                numeros(&item.subtitulo)
                                    .mt(px(2.))
                                    .text_size(tema::TEXTO_LABEL)
                                    .text_color(cor::text_secondary()),
                            ),
                    )
                    .child(icone(icones::SETA, 15., cor::text_tertiary()))
                    .test_support()
                    .context_menu(move |m: PopupMenu, _, _| menu_do_item(m, &eu, &item.modulo, &titulo)),
            );
        }
        // Sem esta linha, uma lista sem funções pareceria dizer que não há nenhuma.
        let aviso = self.comparacao.as_ref().and_then(|c| c.aviso.clone());
        lista.children(aviso.into_iter().chain(self.cruzamento.pendencia()).map(|texto| {
            let texto = SharedString::from(texto);
            nota(texto.clone()).test_text(texto)
        }))
    }

    fn detalhe(&self, m: &Modulo, cx: &mut Context<Self>) -> Div {
        let titulo = logica::titulo(&m.caminho, &self.nome);
        let mut corpo = div().flex().flex_col().px(px(14.)).pt(px(16.)).pb(px(18.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .pb(px(12.))
                .border_b_1()
                .border_color(cor::hairline())
                .text_size(tema::TEXTO_MENU)
                .font_weight(FontWeight::MEDIUM)
                .text_color(cor::aba_ativa_texto())
                .child(img(icone_arquivo(&titulo, true, false)).size(px(15.)).flex_none())
                .child(caminho_cortado(titulo.clone()).flex_1()),
        );
        let risco = || div().mt(px(10.)).h(px(1.)).bg(cor::hairline());
        let mut antes = false;
        if !m.pioras.is_empty() {
            corpo = corpo
                .child(secao(logica::PIORAS, logica::frase_pioras(m.pioras.len()), logica::PORQUE_PIORAS, "Medidas"))
                .children(self.pioras(m, cx));
            antes = true;
        }
        if m.acoplamento.viola {
            let frase = logica::frase_acoplamento(m.acoplamento.valor);
            corpo = corpo
                .when(antes, |d| d.child(risco()))
                .child(secao(logica::ACOPLAMENTO, frase, logica::PORQUE_ACOPLAMENTO, "Dependências"))
                .children(self.dependencias(m, cx));
            antes = true;
        }
        if m.coesao.viola {
            let frase = logica::frase_coesao(m.coesao.valor);
            corpo = corpo
                .when(antes, |d| d.child(risco()))
                .child(secao(logica::COESAO, frase, logica::PORQUE_COESAO, "Arquivos"))
                .children(self.grupos(m, cx));
            antes = true;
        }
        if !m.funcoes.is_empty() {
            let frase = logica::frase_funcoes(m.funcoes.len());
            corpo = corpo
                .when(antes, |d| d.child(risco()))
                .child(secao(logica::FUNCOES, frase, logica::porque_funcoes(self.config.corte), "Funções"))
                .children(self.funcoes(m, cx));
        }
        let modulo = m.caminho.clone();
        corpo.child(
            botao_largo("saude-chat", icones::CHAT, "Adicionar ao Chat")
                .mt(px(20.))
                .when(self.enviando, |d| d.opacity(0.35).cursor_default())
                .on_click(cx.listener(move |this, _, _, cx| this.adicionar_ao_chat(Some(&modulo), cx)))
                .test_support(),
        )
    }

    /// Uma linha por medida que passou da referência: o que é e os números, e abaixo o lugar. O clique na função abre o arquivo
    /// nela, e o "Aceitar" faz do valor de agora o limite.
    fn pioras(&self, m: &Modulo, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let desenhar = |(i, (piora, p)): (usize, (&Piora, logica::LinhaDePiora))| {
            let numeros = SharedString::from(p.numeros);
            let nome = div().flex().items_baseline().gap(px(8.)).child(caminho_cortado(p.titulo).flex_1()).child(
                div().flex_none().text_color(cor::text_secondary()).child(numeros.clone()).test_text(numeros),
            );
            let origem = p.origem.map(SharedString::from).map(|origem| {
                div().min_w_0().truncate().text_size(px(11.5)).text_color(cor::text_tertiary()).child(origem.clone()).test_text(origem)
            });
            let piora = piora.clone();
            let aceitar = div()
                .id(("saude-aceitar", i))
                .flex_none()
                .px(px(7.))
                .py(px(2.))
                .rounded(tema::RAIO_SM)
                .border_1()
                .border_color(cor::borda_botao())
                .text_size(px(11.5))
                .text_color(cor::text_secondary())
                .cursor_pointer()
                .hover(|s| s.bg(cor::fill_hover()).text_color(cor::text_primary()))
                .tooltip_texto("O limite passa a ser o valor de agora")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.aceitar(piora.clone(), cx);
                }))
                .child("Aceitar")
                .test_support();
            linha(("saude-piora", i))
                .h_auto()
                .py(px(5.))
                .map(|d| match p.lugar {
                    Some((caminho, linha)) => d.on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
                        cx.emit(EventoSaude::AbrirArquivo { caminho: caminho.clone(), linha, coluna: 1, permanente: ev.click_count() >= 2 })
                    })),
                    None => d.cursor_default(),
                })
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(nome).children(origem))
                .child(aceitar)
                .test_support()
                .into_any_element()
        };
        m.pioras.iter().zip(logica::pioras(m)).enumerate().map(desenhar).collect()
    }

    /// Uma linha por área de destino; expandida, os arquivos da pasta analisada que dependem dela.
    fn dependencias(&self, m: &Modulo, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut linhas = Vec::new();
        for (i, destino) in logica::destinos(m, &self.nome).into_iter().enumerate() {
            let chave = format!("d{i}");
            let aberta = self.expandidos.contains(&chave);
            linhas.push(
                linha(("saude-destino", i))
                    .on_click(cx.listener(move |this, _, _, cx| this.alternar(chave.clone(), cx)))
                    .child(img(icone_arquivo(&destino.titulo, true, false)).size(px(16.)).flex_none())
                    .child(caminho_cortado(destino.titulo).flex_1())
                    .test_support()
                    .into_any_element(),
            );
            if !aberta {
                continue;
            }
            for (j, c) in destino.arquivos.into_iter().enumerate() {
                let dica = format!("{}:{}\n{}", c.arquivo, c.linha, c.trecho);
                let caminho = c.arquivo.clone();
                linhas.push(
                    linha(SharedString::from(format!("saude-citante-{i}-{j}")))
                        .pl(px(26.))
                        .text_color(cor::text_secondary())
                        .tooltip_texto(dica)
                        .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
                            cx.emit(EventoSaude::AbrirArquivo {
                                caminho: caminho.clone(),
                                linha: c.linha,
                                coluna: c.coluna,
                                permanente: ev.click_count() >= 2,
                            })
                        }))
                        .child(img(icone_arquivo(&c.arquivo, false, false)).size(px(16.)).flex_none())
                        .child(caminho_cortado(c.arquivo).flex_1())
                        .test_support()
                        .into_any_element(),
                );
            }
        }
        linhas
    }

    /// Uma linha por grupo: as palavras em comum e, ao lado, o caminho do item mais citado dele (a pasta analisada seria a
    /// mesma em todas); expandida, os nomes de todos os itens do grupo.
    fn grupos(&self, m: &Modulo, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut linhas = Vec::new();
        for (i, grupo) in logica::grupos(m).into_iter().enumerate() {
            let Some(citado) = grupo.membros.first() else { continue };
            let chave = format!("g{i}");
            let aberta = self.expandidos.contains(&chave);
            linhas.push(
                linha(("saude-grupo", i))
                    .on_click(cx.listener(move |this, _, _, cx| this.alternar(chave.clone(), cx)))
                    .child(img(icone_arquivo(&citado.caminho, citado.pasta, false)).size(px(16.)).flex_none())
                    .child(palavras_do_grupo(grupo.palavras))
                    .child(caminho_cortado(citado.caminho.clone()).flex_1().text_color(cor::text_secondary()))
                    .test_support()
                    .into_any_element(),
            );
            if !aberta {
                continue;
            }
            for (j, membro) in grupo.membros.into_iter().enumerate() {
                let base = linha(SharedString::from(format!("saude-membro-{i}-{j}")))
                    .pl(px(26.))
                    .text_color(cor::text_secondary())
                    .child(img(icone_arquivo(&membro.caminho, membro.pasta, false)).size(px(16.)).flex_none())
                    .child(div().flex_1().min_w_0().truncate().child(membro.nome));
                // Subpasta não abre no editor.
                let base = if membro.pasta {
                    base.cursor_default()
                } else {
                    let caminho = membro.caminho;
                    base.on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
                        cx.emit(EventoSaude::AbrirArquivo {
                            caminho: caminho.clone(),
                            linha: 1,
                            coluna: 1,
                            permanente: ev.click_count() >= 2,
                        })
                    }))
                };
                linhas.push(base.test_support().into_any_element());
            }
        }
        linhas
    }

    /// Uma linha por função: o nome e a conta, e abaixo o lugar e quando ela nasceu. O clique abre o arquivo nela.
    fn funcoes(&self, m: &Modulo, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let desenhar = |(i, f): (usize, logica::Linha)| {
            let (conta, origem) = (SharedString::from(f.conta), SharedString::from(f.origem));
            let nome = div().flex().items_baseline().gap(px(8.)).child(caminho_cortado(f.nome).flex_1()).child(
                div().flex_none().text_color(cor::text_secondary()).child(conta.clone()).test_text(conta),
            );
            let origem = div().min_w_0().truncate().text_size(px(11.5)).text_color(cor::text_tertiary()).child(origem.clone()).test_text(origem);
            let (caminho, linha_dela) = (f.arquivo, f.linha);
            linha(("saude-funcao", i))
                .h_auto()
                .py(px(5.))
                .tooltip_texto(f.dica)
                .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
                    cx.emit(EventoSaude::AbrirArquivo {
                        caminho: caminho.clone(),
                        linha: linha_dela,
                        coluna: 1,
                        permanente: ev.click_count() >= 2,
                    })
                }))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(nome).child(origem))
                .test_support()
                .into_any_element()
        };
        logica::funcoes(m).into_iter().enumerate().map(desenhar).collect()
    }

    fn conteudo(&self, cx: &mut Context<Self>) -> Div {
        let ha_excluidas = !self.config.excluidas.is_empty();
        match logica::estado(self.resultado.as_deref(), &self.modulos, self.erro.as_deref(), self.andamento, ha_excluidas) {
            Estado::Aguardando => div(),
            Estado::Analisando(feitos, total) => nota(logica::progresso(feitos, total)).child(
                div()
                    .mt(px(8.))
                    .h(px(2.))
                    .bg(cor::fill_muted())
                    .child(div().h_full().w(relative(feitos as f32 / total as f32)).bg(rgb(0x555555))),
            ),
            Estado::Erro(e) => nota(e.to_string()).text_color(cor::signal_error()),
            Estado::NaoSuportada => nota(logica::NAO_SUPORTADA),
            Estado::SemArquivos => nota(logica::SEM_ARQUIVOS),
            Estado::Vazia => {
                let nao_avaliadas = self.resultado.as_ref().map_or(0, |r| r.diagnostico.coesao_nao_avaliada.len());
                let linhas = logica::vazia(self.config.limite, nao_avaliadas, &self.cruzamento, self.comparacao.as_ref()).into_iter().map(SharedString::from);
                div().children(linhas.map(|texto| nota(texto.clone()).test_text(texto)))
            }
            Estado::Lista => self.lista(cx),
        }
    }

    /// Um limite do ⚙: o rótulo e o número entre os botões, que o travam; ao lado, se é o automático ou como voltar a ele.
    fn limite(&self, cx: &mut Context<Self>, l: Limite) -> Div {
        let Limite { botoes, rotulo, unidade, usado, faixa: (menor, maior), passo, campo } = l;
        let travado = *campo(&mut self.ajustes.clone());
        let valor = travado.unwrap_or(usado);
        let botao = |id: &'static str, caminho: &'static str, para: Option<usize>, cx: &mut Context<Self>| {
            botao_icone(id, icone(caminho, 13., cor::text_secondary()), Medida::Pequena, para.is_some())
                .border_1()
                .border_color(cor::borda_botao())
                .when_some(para, |d, para| d.on_click(cx.listener(move |this, _, _, cx| this.ajustar(|a| *campo(a) = Some(para), cx))))
                .test_support()
        };
        let [menos, mais, automatico] = botoes;
        let menos = botao(menos, icones::MENOS, (valor > menor).then(|| valor.saturating_sub(passo).max(menor)), cx);
        let mais = botao(mais, icones::MAIS, (valor < maior).then(|| (valor + passo).min(maior)), cx);
        let numero = div().min_w(px(30.)).flex().justify_center().text_size(tema::TEXTO_BODY).text_color(cor::text_primary());
        let ao_lado = div().id(automatico).ml_auto().text_size(px(11.5)).text_color(cor::text_tertiary());
        let ao_lado = match travado {
            None => ao_lado.child(logica::AUTOMATICO),
            Some(_) => ao_lado
                .cursor_pointer()
                .hover(|s| s.text_color(cor::text_primary()))
                .on_click(cx.listener(move |this, _, _, cx| this.ajustar(|a| *campo(a) = None, cx)))
                .child("voltar ao automático"),
        };
        let rotulo = em_partes(rotulo).mb(px(6.)).text_size(tema::TEXTO_LABEL).font_weight(FontWeight::MEDIUM);
        div().child(rotulo.text_color(cor::text_secondary())).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(menos)
                .child(numero.child(valor.to_string()))
                .child(mais)
                .child(div().ml(px(2.)).child(unidade))
                .child(ao_lado.test_support()),
        )
    }

    /// O popover do ⚙.
    fn configuracao(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let titulo = |t: &'static str| {
            div().mb(px(6.)).text_size(tema::TEXTO_LABEL).font_weight(FontWeight::MEDIUM).text_color(cor::text_secondary()).child(t)
        };
        let limite = self.limite(cx, Limite {
            botoes: ["saude-menos", "saude-mais", "saude-automatico"],
            rotulo: logica::LIMITE,
            unidade: logica::palavra_area(self.ajustes.areas.unwrap_or(self.config.limite)),
            usado: self.config.limite,
            faixa: (1, logica::LIMITE_MAXIMO),
            passo: 1,
            campo: |a| &mut a.areas,
        });
        let corte = self.limite(cx, Limite {
            botoes: ["saude-corte-menos", "saude-corte-mais", "saude-corte-automatico"],
            rotulo: logica::CORTE,
            unidade: "",
            usado: self.config.corte,
            faixa: (logica::CORTE_MINIMO, logica::CORTE_MAXIMO),
            passo: logica::CORTE_PASSO,
            campo: |a| &mut a.conta,
        });
        let escolha = div().text_size(px(11.5)).text_color(cor::text_tertiary()).child(logica::SOBRE_OS_LIMITES);
        let mut excluidas = div().id("saude-excluidas").flex().flex_col().max_h(px(192.)).overflow_y_scroll();
        let fora = self.ajustes.fora(&self.terceiros);
        for (i, pasta) in fora.iter().enumerate() {
            let alvo = pasta.clone();
            excluidas = excluidas.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .font_family(tema::FONTE_MONO)
                    .text_size(tema::TEXTO_LABEL)
                    .child(caminho_cortado(pasta.clone()).flex_1())
                    .child(
                        botao_icone(("saude-incluir", i), icone(icones::FECHAR, 12., cor::text_secondary()), Medida::Secao, true)
                            .size(px(20.))
                            .tooltip_texto("Incluir de novo")
                            .on_click(cx.listener(move |this, _, _, cx| this.incluir(&alvo, cx))),
                    ),
            );
        }
        div()
            .id("saude-config")
            .absolute()
            .top(px(40.))
            .left(px(8.))
            .right(px(8.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(12.))
            .rounded(tema::RAIO_MD)
            .bg(cor::raised_black())
            .border_1()
            .border_color(cor::hairline())
            .text_size(px(12.5))
            .text_color(cor::titlebar_text())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if !this.sobre_config.sobre() {
                    this.config_aberta = false;
                    cx.notify();
                }
            }))
            .child(
                div().child(titulo("Pastas excluídas")).child(excluidas).child(
                    botao_largo("saude-excluir-pasta", icones::MAIS, "Excluir pasta…")
                        .when(!fora.is_empty(), |d| d.mt(px(6.)))
                        .on_click(cx.listener(|this, _, _, cx| this.escolher_excluida(cx)))
                        .test_support(),
                ),
            )
            .child(
                div()
                    .id("saude-avancado")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .text_size(tema::TEXTO_LABEL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cor::text_secondary())
                    .hover(|s| s.text_color(cor::text_primary()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.avancado = !this.avancado;
                        cx.notify();
                    }))
                    .child(icone(if self.avancado { icones::ABERTO } else { icones::SETA }, 13., cor::text_tertiary()))
                    .child("Avançado: travar um limite")
                    .test_support(),
            )
            .when(self.avancado, |d| d.child(limite).child(div().child(corte).child(escolha.mt(px(8.)))))
            .child(
                botao_largo("saude-diagnostico", icones::COPIAR, "Copiar diagnóstico")
                    .when(self.resultado.is_none(), |d| d.opacity(0.35))
                    .on_click(cx.listener(|this, _, _, cx| this.copiar_diagnostico(cx))),
            )
            .child(
                div()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(cor::hairline())
                    .text_size(px(11.5))
                    .text_color(cor::text_tertiary())
                    .child("Salvo no estado do app, por projeto."),
            )
    }
}

/// Um número do ⚙ (`TelaSaude::limite`).
struct Limite {
    /// O de menos, o de mais e o de voltar ao automático.
    botoes: [&'static str; 3],
    rotulo: [&'static str; 2],
    unidade: &'static str,
    /// O da análise à vista: é o que se mostra sem nenhum travado.
    usado: usize,
    faixa: (usize, usize),
    passo: usize,
    campo: fn(&mut Ajustes) -> &mut Option<usize>,
}

/// Item do menu de contexto que roda na tela.
fn item_menu_tela(
    eu: &WeakEntity<TelaSaude>,
    rotulo: &'static str,
    f: impl Fn(&mut TelaSaude, &mut Context<TelaSaude>) + 'static,
) -> PopupMenuItem {
    let eu = eu.clone();
    PopupMenuItem::new(rotulo).on_click(move |_, _, cx| {
        let _ = eu.update(cx, |t, cx| f(t, cx));
    })
}

/// O clique direito num item da lista.
fn menu_do_item(m: PopupMenu, eu: &WeakEntity<TelaSaude>, modulo: &str, titulo: &str) -> PopupMenu {
    let (chat, excluir, caminho) = (modulo.to_string(), modulo.to_string(), titulo.to_string());
    let m = m
        .item(item_menu_tela(eu, "Adicionar ao Chat", move |t, cx| t.adicionar_ao_chat(Some(&chat), cx)))
        .separator()
        .item(item_menu_tela(eu, "Copiar caminho", move |t, cx| t.copiar(caminho.clone(), "Caminho copiado", cx)));
    // Excluir a raiz seria excluir o projeto inteiro.
    if modulo.is_empty() {
        m
    } else {
        m.item(item_menu_tela(eu, "Excluir da análise", move |t, cx| t.excluir(&excluir, cx)))
    }
}

/// A largura do lugar do "·" antes de cada número de `numeros`.
const SEPARADOR: Pixels = px(12.);

/// Os números de um item da lista, numa linha quando cabem; num painel estreito, o segundo desce inteiro. Cada número leva
/// um "·" antes, e o de quem começa uma linha fica fora do recorte: não sobra separador em nenhuma das duas.
fn numeros(subtitulo: &str) -> Div {
    let parte = |texto: &str| {
        let texto = SharedString::from(texto.to_string());
        let ponto = div().flex().flex_none().justify_center().w(SEPARADOR).child("·").test_text("·");
        div()
            .flex()
            .max_w_full()
            .child(ponto)
            .child(div().min_w_0().truncate().child(texto.clone()).test_text(texto))
    };
    let partes = subtitulo.split(logica::ENTRE_NUMEROS).map(parte);
    div().overflow_hidden().child(div().flex().flex_wrap().ml(-SEPARADOR).children(partes))
}

/// Um texto que só quebra de linha entre as partes; a que sozinha não cabe é cortada no fim.
fn em_partes(partes: impl IntoIterator<Item = impl Into<SharedString>>) -> Div {
    let parte = |p: SharedString| div().max_w_full().truncate().child(p);
    div().flex().flex_wrap().gap_x(px(3.)).children(partes.into_iter().map(|p| parte(p.into())))
}

/// As palavras de um grupo: vêm inteiras enquanto sobra lugar para o caminho ao lado.
fn palavras_do_grupo(palavras: String) -> ObservedTextElement<Div> {
    let palavras = SharedString::from(palavras);
    div().flex_none().max_w(relative(0.65)).truncate().child(palavras.clone()).test_text(palavras)
}

/// O caminho numa linha só, cortado no começo ("…/terminal/escolha.rs"): o fim é o que diz qual é. Os testes leem o
/// que foi desenhado.
fn caminho_cortado(caminho: String) -> ObservedTextElement<Div> {
    let caminho = SharedString::from(caminho);
    div().min_w_0().truncate().text_ellipsis_start().child(caminho.clone()).test_text(caminho)
}

/// Linha clicável do detalhe; o fundo do hover passa 6 px do texto de cada lado.
fn linha(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(6.))
        .mx(px(-6.))
        .rounded(tema::RAIO_MENU)
        .text_size(px(12.5))
        .text_color(cor::titlebar_text())
        .cursor_pointer()
        .hover(|s| s.bg(cor::fill_muted()))
}

/// O começo de uma seção do detalhe: a medida, o número, o que ele conta e o título da lista.
fn secao(medida: &'static str, frase: String, porque: impl Into<SharedString>, lista: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .pt(px(14.))
        .child(div().text_size(tema::TEXTO_BODY).font_weight(FontWeight::SEMIBOLD).text_color(cor::ink_white()).child(medida))
        .child(div().mt(px(8.)).text_size(px(12.5)).line_height(px(19.)).text_color(cor::titlebar_text()).child(frase))
        .child(div().mt(px(4.)).text_size(px(12.5)).line_height(px(19.)).text_color(cor::text_tertiary()).child(porque.into()))
        .child(
            div()
                .mt(px(20.))
                .mb(px(6.))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cor::text_tertiary())
                .child(lista),
        )
}

/// O botão de largura inteira ("Adicionar ao Chat", "Excluir pasta…", "Copiar diagnóstico").
fn botao_largo(id: &'static str, caminho: &'static str, rotulo: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(30.))
        .rounded(tema::RAIO_SM)
        .bg(cor::fill_muted())
        .border_1()
        .border_color(cor::borda_botao())
        .text_size(px(12.5))
        .text_color(cor::titlebar_text())
        .cursor_pointer()
        .hover(|s| s.bg(cor::fill_hover()))
        .child(icone(caminho, 14., cor::titlebar_text()))
        .child(rotulo)
}

/// A linha de estado no lugar da lista.
fn nota(texto: impl Into<SharedString>) -> Div {
    div().px(px(12.)).py(px(10.)).text_size(tema::TEXTO_LABEL).text_color(cor::text_tertiary()).child(texto.into())
}

impl Render for TelaSaude {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cabecalho = self.cabecalho(cx);
        let detalhe = self.aberto.as_deref().filter(|_| self.erro.is_none()).and_then(|c| self.modulo(c).cloned());
        let (rolagem, conteudo) = match &detalhe {
            Some(m) => (self.rolagem_detalhe.clone(), self.detalhe(m, cx)),
            None => (self.rolagem_lista.clone(), self.conteudo(cx)),
        };
        let area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(div().id("saude-conteudo").size_full().overflow_y_scroll().track_scroll(&rolagem).child(conteudo))
            .child(barra::lista_vertical(&rolagem));
        let config = self.config_aberta.then(|| self.configuracao(cx));
        div()
            .id("saude")
            .relative()
            .track_focus(&self.foco)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.tecla(ev, cx)))
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .font_family(tema::FONTE)
            .text_color(cor::text_primary())
            .child(cabecalho)
            .child(area)
            .children(config)
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use gpui_kit::base::test_support::texts;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{size, Entity, TestAppContext, VisualTestContext};
    use std::cell::RefCell;
    use std::path::Path;

    /// Projeto TS com `src/pedidos` a depender de 11 áreas, acima do limite de 10, e `src/soltos` com dois grupos que não se
    /// importam, cada um com o seu nome em comum: sem ele a rota não mostra o grupo.
    fn projeto(tag: &str) -> PathBuf {
        let raiz = std::env::temp_dir().join(format!("orq-saude-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let escrever = |caminho: &str, texto: &str| {
            let p = raiz.join(caminho);
            std::fs::create_dir_all(p.parent().expect("pasta")).expect("criar");
            std::fs::write(p, texto).expect("gravar");
        };
        for i in 0..11 {
            escrever(&format!("src/m{i}/x.ts"), "export const x = 1;\n");
        }
        let imports: String = (0..11).map(|i| format!("import {{ x as x{i} }} from '../m{i}/x';\n")).collect();
        escrever("src/pedidos/criar.ts", &imports);
        for par in ["aviso", "boleto"] {
            escrever(&format!("src/soltos/{par}.ts"), &format!("export const {par} = 1;\n"));
            escrever(&format!("src/soltos/usa-{par}.ts"), &format!("import {{ {par} }} from './{par}';\nexport const u{par} = {par};\n"));
            // O terceiro do grupo: com dois não há grupo.
            escrever(&format!("src/soltos/mais-{par}.ts"), &format!("import {{ {par} }} from './{par}';\nexport const m{par} = {par};\n"));
        }
        raiz
    }

    type Eventos = Rc<RefCell<Vec<EventoSaude>>>;

    /// A tela do projeto, ainda sem `definir_ativa`.
    fn criar<'a>(raiz: &Path, cx: &'a mut TestAppContext) -> (Entity<TelaSaude>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            orquestrador_ui::tema::aplicar(cx);
            // Em memória: é o que guarda os ajustes por projeto entre a troca e a volta.
            estado::instalar(Rc::new(RefCell::new(estado::Estado::abrir(None))), cx);
        });
        let raiz = raiz.to_path_buf();
        cx.add_window_view(|_, cx| TelaSaude::new(raiz, cx))
    }

    /// A tela com a rota aberta e a primeira análise feita.
    fn montar<'a>(raiz: &Path, cx: &'a mut TestAppContext) -> (Entity<TelaSaude>, Eventos, &'a mut VisualTestContext) {
        let (tela, vcx) = criar(raiz, cx);
        let eventos = Eventos::default();
        let e = eventos.clone();
        vcx.update(|_, cx| cx.subscribe(&tela, move |_, ev: &EventoSaude, _| e.borrow_mut().push(ev.clone())).detach());
        ativar(&tela, vcx, true, true);
        (tela, eventos, vcx)
    }

    fn ativar(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext, projeto_ativo: bool, rota_aberta: bool) {
        vcx.update(|w, cx| tela.update(cx, |t, cx| t.definir_ativa(projeto_ativo, rota_aberta, w, cx)));
        desenhar(vcx);
    }

    /// Deixa passar mais que o intervalo sem foco, cutuca e espera o que tiver começado.
    fn passar_o_tempo(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext) {
        vcx.executor().advance_clock(SEM_FOCO * 2);
        desenhar(vcx);
        vcx.update(|_, cx| tela.read(cx).cutucar());
        desenhar(vcx);
    }

    /// Faz `src/pedidos` depender de `n` áreas: com 2 ela fica abaixo do limite e sai da lista.
    fn importar(raiz: &Path, n: usize) {
        let imports: String = (0..n).map(|i| format!("import {{ x as x{i} }} from '../m{i}/x';\n")).collect();
        std::fs::write(raiz.join("src/pedidos/criar.ts"), imports).expect("gravar");
    }

    /// Nem resultado, nem analisador, nem contagem: nenhuma análise chegou a começar.
    fn nada_analisado(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext) -> bool {
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            t.resultado.is_none() && t.analisador.is_none() && t.andamento.is_none()
        })
    }

    /// Deixa a rodada em curso acabar e redesenha.
    fn desenhar(vcx: &mut VisualTestContext) {
        vcx.run_until_parked();
        vcx.update(|w, cx| w.draw(cx).clear(cx));
    }

    fn clicar(vcx: &mut VisualTestContext, id: impl Into<ElementId>) {
        let id = id.into();
        vcx.update(|w, cx| w.click(id, cx));
        desenhar(vcx);
    }

    /// As pastas de cada `AdicionarAoChat` emitido.
    fn enviadas(eventos: &Eventos) -> Vec<Vec<String>> {
        let eventos = eventos.borrow();
        let pastas = |e: &EventoSaude| match e {
            EventoSaude::AdicionarAoChat { violacoes, .. } => Some(violacoes.iter().map(|m| m.caminho.clone()).collect()),
            _ => None,
        };
        eventos.iter().filter_map(pastas).collect()
    }

    fn titulos(tela: &Entity<TelaSaude>, vcx: &mut VisualTestContext) -> Vec<String> {
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            logica::lista(&t.modulos, &t.nome).into_iter().map(|i| i.titulo).collect()
        })
    }

    #[gpui_kit::test]
    fn detalhe_abre_o_arquivo_na_linha_e_manda_ao_chat(cx: &mut TestAppContext) {
        let raiz = projeto("detalhe");
        let (tela, eventos, vcx) = montar(&raiz, cx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);

        clicar(vcx, ("saude-item", 0_usize));
        clicar(vcx, ("saude-destino", 0_usize));
        clicar(vcx, "saude-citante-0-0");
        let aberto = eventos.borrow().last().cloned();
        assert_eq!(
            aberto,
            Some(EventoSaude::AbrirArquivo { caminho: "src/pedidos/criar.ts".into(), linha: 1, coluna: 25, permanente: false })
        );

        clicar(vcx, "saude-chat");
        assert_eq!(enviadas(&eventos), [["src/pedidos"].to_vec()], "só a pasta aberta");

        // Enquanto o envio não termina, nenhum dos botões dispara outro.
        clicar(vcx, "saude-chat");
        clicar(vcx, "saude-voltar");
        clicar(vcx, "saude-tudo");
        assert_eq!(enviadas(&eventos).len(), 1);
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.envio_terminado(cx)));
        desenhar(vcx);
        clicar(vcx, "saude-tudo");
        assert_eq!(enviadas(&eventos).last(), Some(&vec!["src/pedidos".to_string(), "src/soltos".to_string()]));

        clicar(vcx, ("saude-item", 1_usize));
        clicar(vcx, ("saude-grupo", 0_usize));
        clicar(vcx, "saude-membro-0-0");
        let ultimo = eventos.borrow().last().cloned();
        assert!(
            matches!(&ultimo, Some(EventoSaude::AbrirArquivo { caminho, linha: 1, .. }) if caminho.starts_with("src/soltos/")),
            "{ultimo:?}"
        );
        let _ = std::fs::remove_dir_all(&raiz);
    }

    /// Os textos desenhados dentro do elemento `id`.
    fn textos_em(vcx: &mut VisualTestContext, id: impl Into<ElementId>) -> Vec<String> {
        let id = id.into();
        vcx.update(|w, _| {
            let dentro = texts(w).into_iter().filter(|t| t.path().contains(&id));
            dentro.map(|t| t.text().to_string()).collect()
        })
    }

    /// A linha do grupo diz as palavras em comum e o item mais citado dele, e não a pasta analisada, que seria a mesma em
    /// todas.
    #[gpui_kit::test]
    fn a_linha_do_grupo_mostra_as_palavras_e_o_item_mais_citado(cx: &mut TestAppContext) {
        let raiz = projeto("rotulo");
        let (_, _, vcx) = montar(&raiz, cx);
        clicar(vcx, ("saude-item", 1_usize));
        for (i, palavras) in [(0_usize, "aviso"), (1, "boleto")] {
            // O coletor repete cada texto: vale a ordem em que aparecem.
            let mut textos = Vec::new();
            for t in textos_em(vcx, ("saude-grupo", i)) {
                if !textos.contains(&t) {
                    textos.push(t);
                }
            }
            assert_eq!(textos, [palavras.to_string(), format!("src/soltos/{palavras}.ts")], "grupo {i}");
        }
        let _ = std::fs::remove_dir_all(&raiz);
    }

    fn desenhado(vcx: &mut VisualTestContext, texto: &str) -> bool {
        vcx.update(|w, _| texts(w).into_iter().any(|t| t.text() == texto))
    }

    /// Na largura do painel os dois números vão na mesma linha; estreitando, o segundo desce. O "·" só se vê entre dois
    /// números na mesma linha.
    #[gpui_kit::test]
    fn o_ponto_entre_os_numeros_nao_sobra_na_linha_quebrada(cx: &mut TestAppContext) {
        let raiz = projeto("ponto");
        // `pedidos` passa a ter os dois números: as 11 áreas e dois grupos.
        for par in ["cupom", "frete"] {
            let pasta = raiz.join("src/pedidos");
            std::fs::write(pasta.join(format!("{par}.ts")), format!("export const {par} = 1;\n")).expect("gravar");
            for quem in ["usa", "mais"] {
                let texto = format!("import {{ {par} }} from './{par}';\nexport const {quem}{par} = {par};\n");
                std::fs::write(pasta.join(format!("{quem}-{par}.ts")), texto).expect("gravar");
            }
        }
        let (tela, _, vcx) = montar(&raiz, cx);
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            let m = t.modulo("src/pedidos").expect("pedidos");
            assert_eq!(logica::subtitulo(m), "Depende de 11 áreas · 2 grupos");
        });
        // De cada número, a altura dele e se o "·" que o precede se vê.
        let linha = |vcx: &mut VisualTestContext, largura: f32| {
            vcx.simulate_resize(size(px(largura), px(600.)));
            desenhar(vcx);
            let item = ElementId::from(("saude-item", 0_usize));
            vcx.update(|w, _| {
                let textos: Vec<_> = texts(w).into_iter().filter(|t| t.path().contains(&item)).collect();
                // Sem o `Root` os quadros se acumulam no coletor: vale o último registro de cada um.
                ["Depende de 11 áreas", "2 grupos"].map(|numero| {
                    let i = textos.iter().rposition(|t| t.text() == numero).expect("número");
                    let ponto = textos[..i].iter().rfind(|t| t.text() == "·").expect("ponto");
                    (textos[i].bounds().origin.y, ponto.visible())
                })
            })
        };
        let [(areas, antes), (grupos, meio)] = linha(vcx, 280.);
        assert_eq!(areas, grupos, "numa linha só");
        assert_eq!((antes, meio), (false, true), "só o do meio aparece");
        let [(areas, antes), (grupos, meio)] = linha(vcx, 150.);
        assert!(grupos > areas, "o segundo desce: {areas:?} {grupos:?}");
        assert_eq!((antes, meio), (false, false), "nenhum sobra");
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn a_lista_vazia_diz_o_limite_do_projeto(cx: &mut TestAppContext) {
        let raiz = projeto("vazia");
        let (tela, _, vcx) = montar(&raiz, cx);
        // Sobra `pedidos`, e com o limite em 11 nem ele.
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.excluir("src/soltos", cx)));
        desenhar(vcx);
        clicar(vcx, "saude-configurar");
        clicar(vcx, "saude-avancado");
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.ajustar(|a| a.areas = Some(10), cx)));
        desenhar(vcx);
        clicar(vcx, "saude-mais");
        // A pasta do teste não está num repositório: a tela diz que não leu o histórico, e não que nada passou.
        let sem_git = Cruzamento::Sem(SemHistorico::ForaDeRepositorio);
        let linhas = |limite| logica::vazia(limite, 0, &sem_git, Some(&Comparacao::default()));
        assert!(linhas(11)[3].ends_with("não verificada, porque a pasta não está num repositório Git."));
        for linha in linhas(11) {
            assert!(desenhado(vcx, &linha), "{linha}");
        }

        // Vazia antes e depois: a tela tem de se redesenhar mesmo assim quando chega a análise com o limite novo.
        let vistos = Rc::new(RefCell::new(Vec::new()));
        let v = vistos.clone();
        vcx.update(|_, cx| cx.observe(&tela, move |t, cx| v.borrow_mut().push(t.read(cx).config.limite)).detach());
        clicar(vcx, "saude-mais");
        assert_eq!(vistos.borrow().last(), Some(&12));
        assert!(desenhado(vcx, &linhas(12)[1]));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    fn git(raiz: &Path, args: &[&str]) {
        let fixo = ["-c", "user.name=teste", "-c", "user.email=teste@teste", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"];
        let saida = std::process::Command::new("git").current_dir(raiz).args(fixo).args(args).output().expect("git");
        assert!(saida.status.success(), "{}", String::from_utf8_lossy(&saida.stderr));
    }

    /// `src/regras/decidir.ts` com uma função de complexidade 35, na linha 2.
    fn decidir(raiz: &Path, versao: usize) {
        let ramos: String = (0..34).map(|i| format!("  if (a === {i}) return {};\n", i + versao)).collect();
        std::fs::create_dir_all(raiz.join("src/regras")).expect("criar");
        std::fs::write(raiz.join("src/regras/decidir.ts"), format!("// regras\nexport function decidir(a: number) {{\n{ramos}}}\n")).expect("gravar");
    }

    /// O `projeto` num repositório em que `decidir` nasceu e depois mudou `mudancas` vezes, um commit cada.
    fn projeto_com_historico(tag: &str, mudancas: usize) -> PathBuf {
        let raiz = projeto(tag);
        git(&raiz, &["init", "-q"]);
        for versao in 0..=mudancas {
            decidir(&raiz, versao);
            git(&raiz, &["add", "-A"]);
            git(&raiz, &["commit", "-q", "-m", "versão"]);
        }
        raiz
    }

    #[gpui_kit::test]
    fn o_resto_aparece_antes_e_as_funcoes_chegam_do_historico(cx: &mut TestAppContext) {
        let raiz = projeto_com_historico("funcoes", 3);
        let (tela, vcx) = criar(&raiz, cx);
        let eventos = Eventos::default();
        let e = eventos.clone();
        vcx.update(|_, cx| cx.subscribe(&tela, move |_, ev: &EventoSaude, _| e.borrow_mut().push(ev.clone())).detach());
        vcx.update(|w, cx| tela.update(cx, |t, cx| t.definir_ativa(true, true, w, cx)));
        while vcx.update(|_, cx| tela.read(cx).resultado.is_none()) {
            assert!(vcx.executor().tick(), "a rodada não começou");
        }
        // A análise chegou e o histórico não: a lista já está à vista, e diz o que falta.
        vcx.update(|w, cx| w.draw(cx).clear(cx));
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        assert!(desenhado(vcx, "Complexidade × mudança: lendo o histórico do Git…"));

        desenhar(vcx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos", "src/regras"]);
        vcx.update(|_, cx| assert_eq!(tela.read(cx).cruzamento.pendencia(), None));
        clicar(vcx, ("saude-item", 2_usize));
        let textos = textos_em(vcx, ("saude-funcao", 0_usize));
        assert!(textos.contains(&"decidir".into()) && textos.contains(&"35 × 3 = 105".into()), "{textos:?}");
        assert!(textos.iter().any(|t| t.starts_with("decidir.ts:2 · nasceu em ")), "{textos:?}");
        clicar(vcx, ("saude-funcao", 0_usize));
        let aberto = eventos.borrow().last().cloned();
        let esperado = EventoSaude::AbrirArquivo { caminho: "src/regras/decidir.ts".into(), linha: 2, coluna: 1, permanente: false };
        assert_eq!(aberto, Some(esperado));
        clicar(vcx, "saude-chat");
        let com_funcoes = matches!(eventos.borrow().last(), Some(EventoSaude::AdicionarAoChat { violacoes, .. }) if violacoes[0].funcoes.len() == 1);
        assert!(com_funcoes, "o chat recebe as funções");

        // Simplificada no disco, ela sai antes de qualquer commit, e o detalhe dela fecha.
        std::fs::write(raiz.join("src/regras/decidir.ts"), "export function decidir(a: number) { return a; }\n").expect("gravar");
        passar_o_tempo(&tela, vcx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        vcx.update(|_, cx| assert_eq!(tela.read(cx).aberto, None));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn o_limite_das_funcoes_se_ajusta_no_projeto(cx: &mut TestAppContext) {
        let raiz = projeto_com_historico("corte", 3);
        let (tela, _, vcx) = montar(&raiz, cx);
        assert_eq!(titulos(&tela, vcx).len(), 3);
        // Sem ninguém o travar, o corte desce até o menor que diz algo, porque a lista tem espaço.
        vcx.update(|_, cx| assert_eq!((tela.read(cx).config.limite, tela.read(cx).config.corte), (1, 45)));
        clicar(vcx, "saude-configurar");
        clicar(vcx, "saude-avancado");
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.ajustar(|a| a.conta = Some(100), cx)));
        desenhar(vcx);
        // 35 × 3 = 105: com o limite em 110 ela não aparece mais, e as outras medidas continuam.
        clicar(vcx, "saude-corte-mais");
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        clicar(vcx, "saude-corte-automatico");
        assert_eq!(titulos(&tela, vcx).len(), 3);
        vcx.update(|_, cx| assert_eq!(tela.read(cx).ajustes, Ajustes::default()));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn o_que_piorou_aparece_ate_ser_aceito(cx: &mut TestAppContext) {
        let raiz = projeto_com_historico("piorou", 0);
        let (tela, eventos, vcx) = montar(&raiz, cx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"], "a primeira análise é a referência");

        // Um `if` a mais em `decidir`, e um nome a mais em `m0`, que não dependia de ninguém.
        let texto = std::fs::read_to_string(raiz.join("src/regras/decidir.ts")).expect("ler");
        std::fs::write(raiz.join("src/regras/decidir.ts"), texto.replacen("  if", "  if (a < 0) return 9;\n  if", 1)).expect("gravar");
        std::fs::write(raiz.join("src/m0/x.ts"), "import { x as y } from '../m1/x';\nexport const x = y;\n").expect("gravar");
        passar_o_tempo(&tela, vcx);
        assert_eq!(titulos(&tela, vcx), ["src/m0", "src/regras", "src/pedidos", "src/soltos"], "o que piorou vem primeiro");

        clicar(vcx, ("saude-item", 1_usize));
        let textos = textos_em(vcx, ("saude-piora", 0_usize));
        for esperado in ["decidir", "35 → 36", "decidir.ts:2"] {
            assert!(textos.contains(&esperado.to_string()), "{textos:?}");
        }
        clicar(vcx, ("saude-piora", 0_usize));
        let aberto = EventoSaude::AbrirArquivo { caminho: "src/regras/decidir.ts".into(), linha: 2, coluna: 1, permanente: false };
        assert_eq!(eventos.borrow().last(), Some(&aberto));
        clicar(vcx, "saude-chat");
        let com_pioras = matches!(eventos.borrow().last(), Some(EventoSaude::AdicionarAoChat { violacoes, .. }) if violacoes[0].pioras.len() == 1);
        assert!(com_pioras, "o chat recebe o que piorou");

        let antes = eventos.borrow().len();
        clicar(vcx, ("saude-aceitar", 0_usize));
        let depois = eventos.borrow()[antes..].to_vec();
        assert_eq!(depois, [EventoSaude::Aviso("Aceito: decidir 35 → 36.".into())], "o botão não abre o arquivo");
        assert_eq!(titulos(&tela, vcx), ["src/m0", "src/pedidos", "src/soltos"]);
        passar_o_tempo(&tela, vcx);
        assert_eq!(titulos(&tela, vcx).len(), 3, "a rodada seguinte não a traz de volta");
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn o_aceite_vale_mesmo_que_o_projeto_seja_trocado_logo_depois(cx: &mut TestAppContext) {
        let raiz = projeto_com_historico("aceite-troca", 0);
        // Com o estado em disco, para a referência sobreviver à troca.
        let dados = projeto("aceite-troca-dados");
        let (tela, vcx) = criar(&raiz, cx);
        let interface = dados.join("interface.json");
        vcx.update(|_, cx| estado::instalar(Rc::new(RefCell::new(estado::Estado::abrir(Some(interface)))), cx));
        ativar(&tela, vcx, true, true);
        std::fs::write(raiz.join("src/m0/x.ts"), "import { x as y } from '../m1/x';\nexport const x = y;\n").expect("gravar");
        passar_o_tempo(&tela, vcx);
        assert_eq!(titulos(&tela, vcx)[0], "src/m0");
        assert_eq!(std::fs::read_dir(dados.join("saude")).expect("a pasta das referências").count(), 1);

        // Trocar sem a comparação ter rodado, e voltar.
        vcx.update(|w, cx| {
            tela.update(cx, |t, cx| {
                let piora = t.modulo("src/m0").expect("na lista").pioras[0].clone();
                t.aceitar(piora, cx);
                t.definir_ativa(false, true, w, cx);
            })
        });
        desenhar(vcx);
        ativar(&tela, vcx, true, true);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        passar_o_tempo(&tela, vcx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        vcx.update(|_, cx| assert!(tela.read(cx).aceites.is_empty(), "a referência já o levou"));
        let _ = (std::fs::remove_dir_all(&raiz), std::fs::remove_dir_all(&dados));
    }

    #[gpui_kit::test]
    fn a_pasta_de_terceiros_sai_sozinha_e_pode_voltar(cx: &mut TestAppContext) {
        let raiz = projeto("terceiros");
        let imports: String = (0..3).map(|i| format!("import {{ x as x{i} }} from '../../src/m{i}/x';\n")).collect();
        std::fs::create_dir_all(raiz.join("vendor/lib")).expect("criar");
        std::fs::write(raiz.join("vendor/lib/a.ts"), imports).expect("gravar");
        let (tela, _, vcx) = montar(&raiz, cx);
        let analisa = |vcx: &mut VisualTestContext| vcx.update(|_, cx| tela.read(cx).medida.clone());
        let sem = analisa(vcx);
        vcx.update(|_, cx| assert_eq!(tela.read(cx).config.excluidas, ["vendor/"]));
        clicar(vcx, "saude-configurar");
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.incluir("vendor/", cx)));
        desenhar(vcx);
        vcx.update(|_, cx| assert!(tela.read(cx).config.excluidas.is_empty()));
        assert_ne!(analisa(vcx), sem);
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn com_pastas_na_lista_o_clone_raso_tambem_e_dito(cx: &mut TestAppContext) {
        let raiz = projeto_com_historico("raso-origem", 3);
        let clone = raiz.with_extension("clone");
        let _ = std::fs::remove_dir_all(&clone);
        let origem = format!("file://{}", raiz.to_string_lossy().replace('\\', "/"));
        git(&raiz, &["clone", "-q", "--depth", "2", &origem, &clone.to_string_lossy()]);
        let (tela, _, vcx) = montar(&clone, cx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        let frase = "Complexidade × mudança: não verificada, porque o clone é raso e não traz os últimos 30 dias de histórico.";
        assert!(desenhado(vcx, frase));
        for pasta in [raiz, clone] {
            let _ = std::fs::remove_dir_all(pasta);
        }
    }

    #[gpui_kit::test]
    fn desfazer_traz_de_volta_e_sem_codigo_a_mensagem_muda(cx: &mut TestAppContext) {
        let raiz = projeto("desfazer");
        let (tela, _, vcx) = montar(&raiz, cx);
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.excluir("src", cx)));
        desenhar(vcx);
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            let r = t.resultado.as_deref().expect("resultado");
            assert!(!r.linguagem_suportada);
            assert_eq!(logica::estado(Some(r), &t.modulos, None, None, !t.config.excluidas.is_empty()), Estado::SemArquivos);
        });

        let aviso = vcx.update(|_, cx| avisos::visiveis(cx)).pop().expect("aviso");
        assert_eq!(aviso.titulo, "src/ excluída da análise.");
        let desfazer = aviso.acao.expect("botão");
        assert_eq!(desfazer.rotulo, "Desfazer");
        vcx.update(|_, cx| desfazer.rodar(cx));
        desenhar(vcx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        vcx.update(|_, cx| assert_eq!(tela.read(cx).ajustes, Ajustes::default()));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    /// Clica em "Excluir pasta…" e responde o seletor; `None` é cancelar.
    fn escolher_no_seletor(vcx: &mut VisualTestContext, pasta: Option<PathBuf>) {
        assert!(!vcx.did_prompt_for_paths());
        clicar(vcx, "saude-excluir-pasta");
        assert!(vcx.did_prompt_for_paths(), "o seletor não abriu");
        vcx.simulate_path_prompt_response(|opcoes| {
            assert!(opcoes.directories && !opcoes.files && !opcoes.multiple, "uma pasta só");
            pasta.map(|p| vec![p])
        });
        desenhar(vcx);
    }

    fn titulos_dos_avisos(vcx: &mut VisualTestContext) -> Vec<String> {
        vcx.update(|_, cx| avisos::visiveis(cx).iter().map(|a| a.titulo.to_string()).collect())
    }

    #[gpui_kit::test]
    fn a_configuracao_exclui_uma_pasta_que_nao_esta_na_lista(cx: &mut TestAppContext) {
        let raiz = projeto("seletor");
        let (tela, _, vcx) = montar(&raiz, cx);
        let ajustes = |vcx: &mut VisualTestContext| vcx.update(|_, cx| tela.read(cx).ajustes.clone());
        clicar(vcx, "saude-configurar");

        escolher_no_seletor(vcx, None);
        assert_eq!(ajustes(vcx), Ajustes::default());
        assert_eq!(titulos_dos_avisos(vcx), Vec::<String>::new(), "cancelar não diz nada");
        escolher_no_seletor(vcx, Some(std::env::temp_dir()));
        escolher_no_seletor(vcx, Some(raiz.clone()));
        assert_eq!(ajustes(vcx), Ajustes::default());
        assert_eq!(
            titulos_dos_avisos(vcx),
            ["Esta pasta está fora do projeto.", "A raiz do projeto não pode ser excluída."]
        );

        assert!(!titulos(&tela, vcx).contains(&"src/m0".to_string()), "não está na lista");
        escolher_no_seletor(vcx, Some(raiz.join("src").join("m0")));
        assert_eq!(ajustes(vcx).excluidas, ["src/m0/"]);
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            assert_eq!(t.config.excluidas, ["src/m0/"], "a análise seguinte já a usa");
            assert!(t.config_aberta, "o ⚙ continua aberto");
            let aviso = avisos::visiveis(cx).pop().expect("aviso");
            assert_eq!(aviso.titulo, "src/m0/ excluída da análise.");
            assert_eq!(aviso.acao.expect("botão").rotulo, "Desfazer");
        });

        // O botão continua lá com a lista das excluídas preenchida, e a mesma pasta não entra de novo.
        escolher_no_seletor(vcx, Some(raiz.join("src").join("m0")));
        assert_eq!(ajustes(vcx).excluidas, ["src/m0/"]);
        assert_eq!(titulos_dos_avisos(vcx).last().map(String::as_str), Some("src/m0/ já está fora da análise."));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn ajustes_valem_por_projeto_e_trocar_de_projeto_descarta(cx: &mut TestAppContext) {
        let raiz = projeto("ajustes");
        let (tela, _, vcx) = montar(&raiz, cx);
        clicar(vcx, "saude-configurar");
        clicar(vcx, "saude-avancado");
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.ajustar(|a| a.areas = Some(10), cx)));
        desenhar(vcx);
        // Limite 11: as 11 áreas deixam de passar dele.
        clicar(vcx, "saude-mais");
        assert_eq!(titulos(&tela, vcx), ["src/soltos"]);

        // Excluir a pasta do detalhe aberto: ela sai da lista, e o detalhe fecha.
        clicar(vcx, ("saude-item", 0_usize));
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.excluir("src/soltos", cx)));
        desenhar(vcx);
        assert_eq!(titulos(&tela, vcx), Vec::<String>::new());
        vcx.update(|_, cx| assert_eq!(tela.read(cx).aberto, None));

        // Fechar ou trocar o projeto descarta; ao voltar à rota, os ajustes gravados valem.
        ativar(&tela, vcx, false, false);
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            assert!(t.resultado.is_none() && t.analisador.is_none() && t.sondagem.is_none());
            assert!(t.historico.is_none() && t.leitura.is_none() && t.modulos.is_empty() && t.cruzamento == Cruzamento::Lendo);
        });
        ativar(&tela, vcx, true, true);
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            assert_eq!(t.ajustes, Ajustes { areas: Some(11), excluidas: vec!["src/soltos/".into()], ..Ajustes::default() });
            let r = t.resultado.as_deref().expect("analisado ao voltar");
            assert!(r.violacoes.is_empty());
        });
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn so_analisa_com_a_rota_aberta(cx: &mut TestAppContext) {
        let raiz = projeto("rota");
        let (tela, vcx) = criar(&raiz, cx);
        // Com o limite automático, a pasta continuaria na lista com 2 áreas.
        vcx.update(|_, cx| tela.update(cx, |t, cx| t.ajustar(|a| a.areas = Some(10), cx)));
        // Projeto aberto com a rota fechada: nem ao abrir, nem pelo relógio, nem por `cutucar`.
        ativar(&tela, vcx, true, false);
        passar_o_tempo(&tela, vcx);
        assert!(nada_analisado(&tela, vcx));

        // Abrir analisa na hora, e aberta o relógio traz o que mudou no disco.
        ativar(&tela, vcx, true, true);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);
        importar(&raiz, 2);
        vcx.executor().advance_clock(SEM_FOCO);
        desenhar(vcx);
        assert_eq!(titulos(&tela, vcx), ["src/soltos"]);

        // Fechar pára.
        ativar(&tela, vcx, true, false);
        importar(&raiz, 11);
        passar_o_tempo(&tela, vcx);
        assert_eq!(titulos(&tela, vcx), ["src/soltos"]);

        // Reabrir mostra o resultado anterior, sem passar pelo progresso, e depois o novo.
        vcx.update(|w, cx| tela.update(cx, |t, cx| t.definir_ativa(true, true, w, cx)));
        vcx.update(|_, cx| {
            let t = tela.read(cx);
            let anterior = logica::estado(t.resultado.as_deref(), &t.modulos, t.erro.as_deref(), t.andamento, false);
            assert_eq!(anterior, Estado::Lista);
        });
        assert_eq!(titulos(&tela, vcx), ["src/soltos"]);
        desenhar(vcx);
        assert_eq!(titulos(&tela, vcx), ["src/pedidos", "src/soltos"]);

        // Fechar com uma rodada em curso: ela termina e guarda o resultado.
        importar(&raiz, 2);
        vcx.update(|_, cx| tela.read(cx).cutucar());
        while vcx.update(|_, cx| tela.read(cx).analisador.is_some()) {
            assert!(vcx.executor().tick(), "a rodada não começou");
        }
        ativar(&tela, vcx, true, false);
        vcx.update(|_, cx| assert!(tela.read(cx).analisador.is_some()));
        assert_eq!(titulos(&tela, vcx), ["src/soltos"]);
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[gpui_kit::test]
    fn trocar_de_projeto_analisa_o_novo_e_para_o_antigo(cx: &mut TestAppContext) {
        let (antiga, nova) = (projeto("troca-antigo"), projeto("troca-novo"));
        let (antigo, _, vcx) = montar(&antiga, cx);
        let raiz = nova.clone();
        let novo = vcx.update(|_, cx| cx.new(|cx| TelaSaude::new(raiz, cx)));
        // Como a bancada faz na troca, com a rota Saúde nos dois.
        ativar(&antigo, vcx, false, false);
        ativar(&novo, vcx, true, true);
        assert_eq!(titulos(&novo, vcx), ["src/pedidos", "src/soltos"]);

        passar_o_tempo(&antigo, vcx);
        assert!(nada_analisado(&antigo, vcx));
        vcx.update(|_, cx| assert!(antigo.read(cx).sondagem.is_none()));
        let _ = std::fs::remove_dir_all(&antiga);
        let _ = std::fs::remove_dir_all(&nova);
    }
}
