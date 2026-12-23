//! Regras da tela sem interface: a ordem e os textos da lista, os estados, o que cada seção do detalhe lista e a
//! preferência por projeto. A tela mostra as medidas sem veredito: quem decide se há algo a mudar é a pessoa.
use orquestrador_core::ide::saude::{
    Citacao, Comparacao, Medido, Modulo, Mudancas, Quente, Resultado, SemHistorico, COMPLEXIDADE_MINIMA, DIAS, MUDANCAS_MINIMAS,
};
use orquestrador_ui::caminhos::{mesmo_caminho, nome_arquivo, relativo_a, resto_sob};
use orquestrador_ui::colagem;
use orquestrador_ui::estado::Secao;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

pub const NAO_SUPORTADA: &str = "Linguagem ainda não suportada.";
pub const SEM_ARQUIVOS: &str = "Nenhum arquivo para analisar.";
pub const ACOPLAMENTO: &str = "Acoplamento";
pub const COESAO: &str = "Coesão";
pub const FUNCOES: &str = "Complexidade × mudança";
pub const PIORAS: &str = "Piorou desde a referência";
pub const PORQUE_PIORAS: &str = "A referência é o melhor valor que cada item já teve num commit. Ela só sobe quando você aceita.";
/// O que a medida conta, sem dizer se é muito.
pub const PORQUE_ACOPLAMENTO: &str =
    "Uma área é uma pasta de fora, com as subpastas dela. As mais usadas no projeto não entram na conta.";
pub const PORQUE_COESAO: &str = "Nenhum arquivo de um grupo importa um arquivo do outro.";
/// O rótulo do número no ⚙: o limite filtra o que se mostra, não julga. Em duas partes, para a quebra de linha não deixar
/// uma palavra sozinha.
pub const LIMITE: [&str; 2] = ["Mostrar pastas que dependem", "de mais de"];
/// O rótulo do limite das funções (`Config::corte`).
pub const CORTE: [&str; 2] = ["Mostrar funções com complexidade", "× mudança a partir de"];
/// O que o ⚙ diz de um limite que ninguém travou.
pub const AUTOMATICO: &str = "automático";
pub const SOBRE_OS_LIMITES: &str =
    "Os limites saem do próprio projeto, para a lista ter de 5 a 10 pastas. O que piorou aparece sempre, fora dessa conta.";

/// Quantas palavras em comum cabem no rótulo de um grupo, como no texto do chat.
const PALAVRAS_DO_GRUPO: usize = 3;

/// Teto do limite ajustável: acima disso o número não diz mais nada.
pub const LIMITE_MAXIMO: usize = 999;

/// O limite das funções anda de 10 em 10. O menor já mostra todas: a menor conta que há é a dos mínimos, 15 × 3.
pub const CORTE_PASSO: usize = 10;
pub const CORTE_MINIMO: usize = 40;
pub const CORTE_MAXIMO: usize = 990;

pub fn progresso(feitos: usize, total: usize) -> String {
    format!("Analisando {feitos} de {total} {}", if total == 1 { "arquivo" } else { "arquivos" })
}

/// "área" ou "áreas", para o número de `n`.
pub fn palavra_area(n: usize) -> &'static str {
    if n == 1 {
        "área"
    } else {
        "áreas"
    }
}

fn areas(n: usize) -> String {
    format!("{n} {}", palavra_area(n))
}

fn grupos_de_arquivos(n: usize) -> String {
    format!("{n} {} de arquivos", if n == 1 { "grupo" } else { "grupos" })
}

pub fn frase_acoplamento(quantas: usize) -> String {
    format!("Depende de {} do projeto.", areas(quantas))
}

pub fn frase_coesao(grupos: usize) -> String {
    format!("{} que não se importam.", grupos_de_arquivos(grupos))
}

pub fn frase_funcoes(quantas: usize) -> String {
    let (funcoes, mudaram) = if quantas == 1 { ("função", "mudou") } else { ("funções", "mudaram") };
    format!("{quantas} {funcoes} de complexidade {COMPLEXIDADE_MINIMA} ou mais {mudaram} em {MUDANCAS_MINIMAS} commits ou mais, em {DIAS} dias.")
}

pub fn porque_funcoes(corte: usize) -> String {
    format!("Conta os commits que mudaram a função. O limite é {corte} e se pode travar na Configuração.")
}

pub fn frase_pioras(quantas: usize) -> String {
    format!("{quantas} {} do limite.", if quantas == 1 { "medida passou" } else { "medidas passaram" })
}

/// O que se sabe da complexidade × mudança: ela chega depois do resto, porque lê o histórico do Git.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Cruzamento {
    #[default]
    Lendo,
    /// Com o limite (`Config::corte`) com que foi feito.
    Feito(usize, Mudancas),
    Sem(SemHistorico),
}

impl Cruzamento {
    pub fn funcoes(&self) -> &[Quente] {
        match self {
            Cruzamento::Feito(_, mudancas) => &mudancas.funcoes,
            _ => &[],
        }
    }

    /// Por que a lista ainda não diz nada das funções; `None` quando ela já diz.
    pub fn pendencia(&self) -> Option<String> {
        match self {
            Cruzamento::Lendo => Some(format!("{FUNCOES}: lendo o histórico do Git…")),
            Cruzamento::Feito(..) => None,
            Cruzamento::Sem(motivo) => {
                Some(format!("{FUNCOES}: não verificada, porque {}.", motivo.texto().trim_end().trim_end_matches('.')))
            }
        }
    }
}

/// A lista sem nenhuma pasta: o que se verificou, linha a linha, com os limites da análise que está na tela, e o que a rota
/// não vê. Não achar nada nisto não é dizer que não há o que melhorar. `nao_avaliadas` são as pastas sem coesão avaliada, e
/// `comparacao`, a com a referência, se já houve.
pub fn vazia(limite: usize, nao_avaliadas: usize, cruzamento: &Cruzamento, comparacao: Option<&Comparacao>) -> Vec<String> {
    let grupos = match nao_avaliadas {
        0 => "Grupos: nenhum encontrado.".to_string(),
        1 => "Grupos: nenhum encontrado; 1 pasta não pôde ser avaliada.".to_string(),
        n => format!("Grupos: nenhum encontrado; {n} pastas não puderam ser avaliadas."),
    };
    let funcoes = match cruzamento {
        Cruzamento::Feito(corte, m) => {
            let commits = match m.commits {
                0 => "nenhum commit".to_string(),
                1 => "1 commit".to_string(),
                n => format!("{n} commits"),
            };
            format!("{FUNCOES}: nenhuma função passou do limite de {corte} em {DIAS} dias ({commits}).")
        }
        outro => outro.pendencia().unwrap_or_default(),
    };
    let referencia = match comparacao {
        None => "Referência: comparando…".to_string(),
        Some(c) => c.aviso.clone().unwrap_or_else(|| "Referência: nenhuma pasta ou função piorou.".into()),
    };
    vec![
        "Nada passou dos limites no que foi verificado.".into(),
        format!("Dependências: nenhuma pasta usa mais de {}.", areas(limite)),
        grupos,
        funcoes,
        referencia,
        "Não verifica testes, desempenho nem erros de lógica.".into(),
    ]
}

/// O que a área abaixo do cabeçalho mostra quando não há detalhe aberto.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Estado<'a> {
    /// Ainda sem resultado e sem contagem (o projeto está sendo listado).
    Aguardando,
    Analisando(usize, usize),
    Erro(&'a str),
    NaoSuportada,
    /// Não há código a analisar e há pastas excluídas: a causa provável são elas, não a linguagem.
    SemArquivos,
    /// Há código e nenhuma pasta a mostrar.
    Vazia,
    Lista,
}

/// O erro vence o resultado antigo: uma lista velha diria o que pode não ser mais verdade. O progresso só aparece antes do
/// primeiro resultado, para as rodadas seguintes não piscarem a lista. `modulos` são as pastas a mostrar, e `ha_excluidas` é
/// da análise de `resultado`.
pub fn estado<'a>(
    resultado: Option<&Resultado>, modulos: &[Modulo], erro: Option<&'a str>, andamento: Option<(usize, usize)>, ha_excluidas: bool,
) -> Estado<'a> {
    match (erro, resultado) {
        (Some(e), _) => Estado::Erro(e),
        (None, Some(r)) if !r.linguagem_suportada && ha_excluidas => Estado::SemArquivos,
        (None, Some(r)) if !r.linguagem_suportada => Estado::NaoSuportada,
        (None, Some(_)) if modulos.is_empty() => Estado::Vazia,
        (None, Some(_)) => Estado::Lista,
        (None, None) => match andamento {
            Some((feitos, total)) if total > 0 => Estado::Analisando(feitos, total),
            _ => Estado::Aguardando,
        },
    }
}

/// O caminho da pasta como a tela o mostra: a raiz ("") leva o nome do projeto.
pub fn titulo(caminho: &str, projeto: &str) -> String {
    if caminho.is_empty() { projeto.to_string() } else { caminho.to_string() }
}

/// Entre os números da linha da lista. A tela separa por ele para quebrar a linha.
pub const ENTRE_NUMEROS: &str = " · ";

/// Os números da linha, só os que fizeram a pasta aparecer. Curtos, para caber mais de um em 280 px; os grupos só aparecem
/// a partir de dois, e por isso não têm singular.
pub fn subtitulo(m: &Modulo) -> String {
    let acoplamento = m.acoplamento.viola.then(|| format!("Depende de {}", areas(m.acoplamento.valor)));
    let coesao = m.coesao.viola.then(|| format!("{} grupos", m.coesao.valor));
    let funcoes = match m.funcoes.len() {
        0 => None,
        1 => Some("1 função complexa que muda".to_string()),
        n => Some(format!("{n} funções complexas que mudam")),
    };
    let pioras = match m.pioras.len() {
        0 => None,
        1 => Some("1 medida piorou".to_string()),
        n => Some(format!("{n} medidas pioraram")),
    };
    pioras.into_iter().chain(acoplamento).chain(coesao).chain(funcoes).collect::<Vec<_>>().join(ENTRE_NUMEROS)
}

/// Uma linha da lista.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// O caminho do módulo ("" é a raiz).
    pub modulo: String,
    pub titulo: String,
    pub subtitulo: String,
}

/// Um item por pasta: primeiro as que pioraram e depois as outras, cada parte na mesma ordem: as que passam do limite, da
/// que depende de mais áreas à de menos; depois as que só aparecem pelos
/// grupos, da que tem mais à que tem menos; por fim as que só aparecem pelas funções, da que tem a maior conta à que tem a
/// menor; no empate, por caminho (como o `localeCompare`).
pub fn lista(violacoes: &[Modulo], projeto: &str) -> Vec<Item> {
    let ordem = |m: &Modulo| {
        let a = &m.acoplamento;
        let maior_conta = m.funcoes.iter().map(Quente::conta).max().filter(|_| !a.viola && !m.coesao.viola);
        Reverse((!m.pioras.is_empty(), a.viola, m.coesao.viola && !a.viola, if a.viola { a.valor } else { m.coesao.valor }, maior_conta))
    };
    let mut ordenados: Vec<&Modulo> = violacoes.iter().collect();
    ordenados.sort_by(|a, b| ordem(a).cmp(&ordem(b)).then_with(|| colagem::comparar(&a.caminho, &b.caminho)));
    ordenados
        .into_iter()
        .map(|m| Item { modulo: m.caminho.clone(), titulo: titulo(&m.caminho, projeto), subtitulo: subtitulo(m) })
        .collect()
}

/// Um arquivo da pasta analisada que depende do destino, na primeira citação dele.
#[derive(Clone, Debug, PartialEq)]
pub struct Citante {
    pub arquivo: String,
    /// A partir de 1.
    pub linha: u32,
    /// A partir de 1, em unidades UTF-16.
    pub coluna: u32,
    pub trecho: String,
}

/// Uma área de que se depende.
#[derive(Clone, Debug, PartialEq)]
pub struct Destino {
    pub titulo: String,
    pub arquivos: Vec<Citante>,
}

/// As áreas na ordem do motor, cada arquivo uma vez, na primeira citação dele para dentro da área. As comuns ao projeto
/// não aparecem.
pub fn destinos(m: &Modulo, projeto: &str) -> Vec<Destino> {
    m.acoplamento
        .areas
        .iter()
        .map(|area| {
            // O arquivo pode citar várias pastas da área: vale a citação mais alta nele.
            let mut citacoes: Vec<&Citacao> = area.dependencias.iter().flat_map(|d| &d.citacoes).collect();
            citacoes.sort_by(|a, b| (&a.arquivo, a.linha, a.coluna).cmp(&(&b.arquivo, b.linha, b.coluna)));
            citacoes.dedup_by(|a, b| a.arquivo == b.arquivo);
            let arquivos = citacoes
                .into_iter()
                .map(|c| Citante { arquivo: c.arquivo.clone(), linha: c.linha, coluna: c.coluna, trecho: c.trecho.clone() })
                .collect();
            Destino { titulo: titulo(&area.caminho, projeto), arquivos }
        })
        .collect()
}

/// Um item de um grupo: arquivo ou subpasta direta da pasta analisada.
#[derive(Clone, Debug, PartialEq)]
pub struct Membro {
    /// Só o nome; a subpasta ganha "/".
    pub nome: String,
    pub caminho: String,
    pub pasta: bool,
}

/// Um grupo de arquivos que não importa os outros.
#[derive(Clone, Debug, PartialEq)]
pub struct Grupo {
    /// As palavras em comum, as mesmas e na mesma ordem do texto do chat: é o que diz o assunto.
    pub palavras: String,
    /// O mais citado primeiro (a ordem do motor): é o caminho dele que acompanha as palavras na linha do grupo.
    pub membros: Vec<Membro>,
}

/// Os grupos na ordem do motor.
pub fn grupos(m: &Modulo) -> Vec<Grupo> {
    let membro = |i: &orquestrador_core::ide::saude::Item| {
        let nome = nome_arquivo(&i.caminho).to_string() + if i.pasta { "/" } else { "" };
        Membro { nome, caminho: i.caminho.clone(), pasta: i.pasta }
    };
    let grupo = |(itens, marcas): (&Vec<orquestrador_core::ide::saude::Item>, &Vec<String>)| Grupo {
        palavras: marcas[..marcas.len().min(PALAVRAS_DO_GRUPO)].join(", "),
        membros: itens.iter().map(membro).collect(),
    };
    m.coesao.componentes.iter().zip(&m.coesao.marcas).map(grupo).collect()
}

/// Uma função na seção delas.
#[derive(Clone, Debug, PartialEq)]
pub struct Linha {
    pub nome: String,
    /// "27 × 13 = 351".
    pub conta: String,
    /// "mod.rs:278 · nasceu em 21/12/2026".
    pub origem: String,
    pub arquivo: String,
    pub linha: u32,
    /// O que é cada número da conta.
    pub dica: String,
}

/// As funções na ordem do motor, da maior conta à menor.
pub fn funcoes(m: &Modulo) -> Vec<Linha> {
    let linha = |f: &Quente| Linha {
        nome: f.nome.clone(),
        conta: format!("{} × {} = {}", f.complexidade, f.mudancas, f.conta()),
        origem: format!("{}:{}{ENTRE_NUMEROS}{}", nome_arquivo(&f.arquivo), f.linha, f.nasceu.texto()),
        arquivo: f.arquivo.clone(),
        linha: f.linha,
        dica: format!("Complexidade {}, mudou em {} commits nos últimos {DIAS} dias", f.complexidade, f.mudancas),
    };
    m.funcoes.iter().map(linha).collect()
}

/// Uma linha do que piorou.
#[derive(Clone, Debug, PartialEq)]
pub struct LinhaDePiora {
    pub titulo: String,
    /// "12 → 13".
    pub numeros: String,
    /// O lugar da função e, do que é novo, de onde vem o limite; `None` quando não há o que dizer.
    pub origem: Option<String>,
    /// Da função, onde ela está.
    pub lugar: Option<(String, u32)>,
}

/// O que piorou, na ordem de `Modulo::pioras`.
pub fn pioras(m: &Modulo) -> Vec<LinhaDePiora> {
    let linha = |p: &orquestrador_core::ide::saude::Piora| {
        let lugar = match &p.medido {
            Medido::Funcao { arquivo, linha, .. } => Some((arquivo.clone(), *linha)),
            _ => None,
        };
        let onde = lugar.as_ref().map(|(arquivo, linha)| format!("{}:{linha}", nome_arquivo(arquivo)));
        let origem: Vec<String> = onde.into_iter().chain(p.porque()).collect();
        LinhaDePiora { titulo: p.titulo(), numeros: p.numeros(), origem: (!origem.is_empty()).then(|| origem.join(ENTRE_NUMEROS)), lugar }
    };
    m.pioras.iter().map(linha).collect()
}

/// Põe a pasta do módulo nas excluídas (com "/" no fim) e devolve o que entrou, para o "Desfazer". `None` quando nada
/// muda: já estava, ou é a raiz, que não se exclui (seria o projeto inteiro).
pub fn excluir(excluidas: &mut Vec<String>, modulo: &str) -> Option<String> {
    let pasta = format!("{}/", modulo.trim_end_matches('/'));
    if pasta == "/" || excluidas.contains(&pasta) {
        return None;
    }
    excluidas.push(pasta.clone());
    Some(pasta)
}

/// Tira a pasta das excluídas: o "Desfazer" do aviso e o × do ⚙.
pub fn incluir(excluidas: &mut Vec<String>, pasta: &str) {
    excluidas.retain(|p| p != pasta);
}

/// Por que a pasta escolhida no seletor do ⚙ não vai para as excluídas.
#[derive(Clone, Debug, PartialEq)]
pub enum Recusa {
    Fora,
    Raiz,
    /// A pasta, relativa e com "/" no fim: ela, ou uma acima dela, já está nas excluídas.
    JaExcluida(String),
}

impl Recusa {
    pub fn texto(&self) -> String {
        match self {
            Recusa::Fora => "Esta pasta está fora do projeto.".into(),
            Recusa::Raiz => "A raiz do projeto não pode ser excluída.".into(),
            Recusa::JaExcluida(pasta) => format!("{pasta} já está fora da análise."),
        }
    }
}

/// A pasta escolhida no seletor, relativa à raiz do projeto, para [`excluir`]; ou por que nada muda.
pub fn escolhida(raiz: &str, pasta: &str, excluidas: &[String]) -> Result<String, Recusa> {
    let Some(relativa) = relativo_a(raiz, pasta) else {
        // A barra do fim não faz da raiz outra pasta.
        let barras = ['\\', '/'];
        let e_a_raiz = mesmo_caminho(raiz.trim_end_matches(barras), pasta.trim_end_matches(barras));
        return Err(if e_a_raiz { Recusa::Raiz } else { Recusa::Fora });
    };
    if excluidas.iter().any(|e| resto_sob(e.trim_end_matches('/'), &relativa).is_some()) {
        return Err(Recusa::JaExcluida(format!("{relativa}/")));
    }
    Ok(relativa)
}

/// Onde se guarda, na raiz do projeto, o código de terceiros copiado para dentro dele. Só na raiz: mais fundo, o nome pode
/// ser o de uma parte do próprio projeto.
const DE_TERCEIROS: [&str; 2] = ["vendor", "third_party"];

/// As pastas de terceiros que há em `raiz`, como as excluídas (com "/" no fim).
pub fn de_terceiros(raiz: &Path) -> Vec<String> {
    DE_TERCEIROS.iter().filter(|pasta| raiz.join(pasta).is_dir()).map(|pasta| format!("{pasta}/")).collect()
}

/// O que o usuário ajusta num projeto. O padrão não pede nada: os limites saem do próprio projeto.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ajustes {
    /// O limite de áreas travado; `None` é o automático.
    pub areas: Option<usize>,
    /// O das funções.
    pub conta: Option<usize>,
    pub excluidas: Vec<String>,
    /// As pastas de terceiros (`de_terceiros`) entram na análise.
    pub com_terceiros: bool,
    /// Como os dois limites se gravavam quando eram sempre um número. Só se leem.
    #[serde(skip_serializing)]
    pub(crate) limite: Option<usize>,
    #[serde(skip_serializing)]
    pub(crate) corte: Option<usize>,
}

/// Os padrões de quando os limites eram sempre um número: gravados, são de quem não os escolheu.
const LIMITE_DE_ANTES: usize = 10;
const CORTE_DE_ANTES: usize = 100;

impl Ajustes {
    /// As pastas fora da análise. `terceiros` são as que há no projeto (`de_terceiros`).
    pub fn fora(&self, terceiros: &[String]) -> Vec<String> {
        let terceiros = terceiros.iter().filter(|pasta| !self.com_terceiros && !self.excluidas.contains(pasta));
        self.excluidas.iter().chain(terceiros).cloned().collect()
    }

    fn validar(&mut self) {
        // O número que alguém escolheu continua valendo, agora como trava.
        self.areas = self.areas.or(self.limite.take().filter(|&n| n != LIMITE_DE_ANTES)).map(|n| n.clamp(1, LIMITE_MAXIMO));
        self.conta = self.conta.or(self.corte.take().filter(|&n| n != CORTE_DE_ANTES)).map(|n| n.clamp(CORTE_MINIMO, CORTE_MAXIMO));
        (self.limite, self.corte) = (None, None);
        let mut vistas = HashSet::new();
        self.excluidas.retain(|p| !p.trim_matches('/').is_empty() && vistas.insert(p.clone()));
    }
}

/// A seção do `interface.json`: os ajustes por projeto, pela pasta dele. Projeto no padrão não ocupa lugar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreferenciaSaude {
    pub projetos: BTreeMap<String, Ajustes>,
}

impl PreferenciaSaude {
    pub fn definir(&mut self, projeto: &str, ajustes: &Ajustes) {
        if *ajustes == Ajustes::default() {
            self.projetos.remove(projeto);
        } else {
            self.projetos.insert(projeto.to_string(), ajustes.clone());
        }
    }
}

impl Secao for PreferenciaSaude {
    const NOME: &'static str = "saude";
    const VERSAO: u32 = 1;
    fn validar(&mut self) {
        for a in self.projetos.values_mut() {
            a.validar();
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use orquestrador_core::ide::saude::{
        Acoplamento, Area, Citacao, Coesao, Dependencia, Diagnostico, Item as Filho, Localidade, Nascimento, Piora,
    };

    /// Uma pasta que depende de `areas` (acima do limite de 10 quando passa dele) e tem `grupos` (dois já a mostram).
    fn modulo(caminho: &str, areas: usize, grupos: usize) -> Modulo {
        Modulo {
            caminho: caminho.into(),
            acoplamento: Acoplamento { valor: areas, limite: 10, viola: areas > 10, areas: Vec::new(), comuns: Vec::new() },
            coesao: Coesao {
                avaliada: true,
                valor: grupos,
                viola: grupos > 1,
                componentes: Vec::new(),
                marcas: Vec::new(),
                isolados: Vec::new(),
            },
            funcoes: Vec::new(),
            pioras: Vec::new(),
        }
    }

    fn quente(arquivo: &str, nome: &str, complexidade: u32, mudancas: usize) -> Quente {
        Quente { arquivo: arquivo.into(), linha: 7, nome: nome.into(), complexidade, mudancas, nasceu: Nascimento::Em("21/12/2026".into()) }
    }

    fn resultado(violacoes: Vec<Modulo>, linguagem_suportada: bool) -> Resultado {
        Resultado { violacoes, limite: 10, linguagem_suportada, complexas: Vec::new(), diagnostico: Diagnostico::default() }
    }

    #[test]
    fn lista_vai_pelo_numero_de_areas_e_depois_pelos_grupos() {
        let violacoes = [
            modulo("src/soltos", 3, 2),
            modulo("src/Zeta", 12, 0),
            modulo("", 18, 2),
            modulo("src/muitos", 0, 4),
            modulo("src/api", 12, 5),
            modulo("src/avulsos", 0, 2),
        ];
        let itens = lista(&violacoes, "loja");
        let linhas: Vec<(&str, &str)> = itens.iter().map(|i| (i.titulo.as_str(), i.subtitulo.as_str())).collect();
        // Os grupos não desempatam quem passa do limite: `api` e `Zeta`, com 12, vão pelo caminho. Quem não passa do
        // limite vem depois de todos os que passam, mesmo com mais grupos, e sem o número de áreas na linha.
        assert_eq!(
            linhas,
            [
                ("loja", "Depende de 18 áreas · 2 grupos"),
                ("src/api", "Depende de 12 áreas · 5 grupos"),
                ("src/Zeta", "Depende de 12 áreas"),
                ("src/muitos", "4 grupos"),
                ("src/avulsos", "2 grupos"),
                ("src/soltos", "2 grupos"),
            ]
        );
        assert_eq!(itens[0].modulo, "", "a raiz segue com o caminho vazio");
    }

    #[test]
    fn quem_so_aparece_pelas_funcoes_vem_no_fim_pela_maior_conta() {
        let com = |caminho: &str, areas, grupos, contas: &[(u32, usize)]| {
            let funcoes = contas.iter().map(|&(c, m)| quente(&format!("{caminho}/a.rs"), "f", c, m)).collect();
            Modulo { funcoes, ..modulo(caminho, areas, grupos) }
        };
        let violacoes = [
            com("a", 0, 0, &[(20, 5)]),
            com("b", 0, 0, &[(27, 13), (15, 7)]),
            com("c", 0, 2, &[(50, 9)]),
            com("d", 12, 0, &[(16, 9)]),
            com("e", 0, 3, &[]),
        ];
        let itens = lista(&violacoes, "loja");
        let linhas: Vec<(&str, &str)> = itens.iter().map(|i| (i.titulo.as_str(), i.subtitulo.as_str())).collect();
        assert_eq!(
            linhas,
            [
                ("d", "Depende de 12 áreas · 1 função complexa que muda"),
                ("e", "3 grupos"),
                ("c", "2 grupos · 1 função complexa que muda"),
                ("b", "2 funções complexas que mudam"),
                ("a", "1 função complexa que muda"),
            ]
        );
    }

    #[test]
    fn o_que_piorou_vem_primeiro_na_lista_e_na_linha() {
        let piora = |medido, novo| Piora { pasta: "src/b".into(), medido, limite: 12, atual: 13, novo };
        let funcao = Medido::Funcao { arquivo: "src/b/x.rs".into(), chave: "Tela<Render>::abrir".into(), linha: 7 };
        let b = Modulo {
            pioras: vec![piora(Medido::NomesExternos, false), piora(Medido::ImportsCuringa, true), piora(funcao.clone(), false), piora(funcao, true)],
            ..modulo("src/b", 2, 0)
        };
        let uma = Modulo { pioras: vec![piora(Medido::NomesExternos, false)], ..modulo("src/c", 11, 0) };
        let itens = lista(&[modulo("src/a", 30, 0), b.clone(), uma], "loja");
        let linhas: Vec<(&str, &str)> = itens.iter().map(|i| (i.titulo.as_str(), i.subtitulo.as_str())).collect();
        assert_eq!(
            linhas,
            [("src/c", "1 medida piorou · Depende de 11 áreas"), ("src/b", "4 medidas pioraram"), ("src/a", "Depende de 30 áreas")]
        );
        let linha = |titulo: &str, numeros: &str, origem: Option<&str>, lugar: Option<(&str, u32)>| LinhaDePiora {
            titulo: titulo.into(),
            numeros: numeros.into(),
            origem: origem.map(String::from),
            lugar: lugar.map(|(arquivo, linha)| (arquivo.to_string(), linha)),
        };
        assert_eq!(
            pioras(&b),
            [
                linha("Nomes externos", "12 → 13", None, None),
                linha("Imports curinga", "13", Some("pasta nova: o máximo entre as outras é 12"), None),
                linha("Tela::abrir", "12 → 13", Some("x.rs:7"), Some(("src/b/x.rs", 7))),
                linha("Tela::abrir", "13", Some("x.rs:7 · função nova: aparece a partir de 15"), Some(("src/b/x.rs", 7))),
            ]
        );
        assert_eq!((frase_pioras(1), frase_pioras(2)), ("1 medida passou do limite.".into(), "2 medidas passaram do limite.".into()));
    }

    #[test]
    fn a_linha_de_uma_funcao_diz_a_conta_o_lugar_e_quando_nasceu() {
        let mut m = modulo("src", 0, 0);
        m.funcoes = vec![quente("src/saude/mod.rs", "Analisador::rodar", 27, 13)];
        m.funcoes.push(Quente { nasceu: Nascimento::AntesDe("01/02/2026".into()), ..quente("src/b.rs", "g", 15, 7) });
        let linhas = funcoes(&m);
        assert_eq!((linhas[0].nome.as_str(), linhas[0].conta.as_str()), ("Analisador::rodar", "27 × 13 = 351"));
        assert_eq!(linhas[0].origem, "mod.rs:7 · nasceu em 21/12/2026");
        assert_eq!(linhas[0].dica, "Complexidade 27, mudou em 13 commits nos últimos 30 dias");
        assert_eq!((linhas[0].arquivo.as_str(), linhas[0].linha), ("src/saude/mod.rs", 7), "o clique abre ali");
        assert_eq!(linhas[1].origem, "b.rs:7 · já existia em 01/02/2026", "o histórico não chega ao nascimento");
    }

    #[test]
    fn a_lista_vazia_diz_o_que_se_verificou_e_o_que_nao() {
        let feito = Cruzamento::Feito(100, Mudancas { commits: 123, funcoes: Vec::new() });
        assert_eq!(
            vazia(10, 23, &feito, Some(&Comparacao::default())),
            [
                "Nada passou dos limites no que foi verificado.",
                "Dependências: nenhuma pasta usa mais de 10 áreas.",
                "Grupos: nenhum encontrado; 23 pastas não puderam ser avaliadas.",
                "Complexidade × mudança: nenhuma função passou do limite de 100 em 30 dias (123 commits).",
                "Referência: nenhuma pasta ou função piorou.",
                "Não verifica testes, desempenho nem erros de lógica.",
            ]
        );
        let linhas = vazia(1, 1, &Cruzamento::Feito(50, Mudancas { commits: 1, funcoes: Vec::new() }), None);
        assert_eq!(linhas[1], "Dependências: nenhuma pasta usa mais de 1 área.");
        assert_eq!(linhas[2], "Grupos: nenhum encontrado; 1 pasta não pôde ser avaliada.");
        assert!(linhas[3].contains("limite de 50 em 30 dias (1 commit)."), "{}", linhas[3]);
        assert_eq!(linhas[4], "Referência: comparando…");
        let sem = Comparacao { aviso: Some("Referência: x".into()), ..Comparacao::default() };
        assert_eq!(vazia(1, 0, &feito, Some(&sem))[4], "Referência: x");
        assert_eq!(vazia(1, 0, &feito, None)[2], "Grupos: nenhum encontrado.");
        assert!(vazia(1, 0, &Cruzamento::Feito(100, Mudancas::default()), None)[3].contains("(nenhum commit)"));
    }

    #[test]
    fn sem_historico_a_tela_diz_por_que_no_lugar_do_nada_encontrado() {
        assert_eq!(vazia(10, 0, &Cruzamento::Lendo, None)[3], "Complexidade × mudança: lendo o histórico do Git…");
        let raso = Cruzamento::Sem(SemHistorico::Raso);
        let frase = "Complexidade × mudança: não verificada, porque o clone é raso e não traz os últimos 30 dias de histórico.";
        assert_eq!(vazia(10, 0, &raso, None)[3], frase);
        assert_eq!(raso.pendencia().as_deref(), Some(frase), "com pastas na lista, a mesma frase vai abaixo dela");
        let falha = Cruzamento::Sem(SemHistorico::Falha("fatal: algo.\n".into()));
        assert_eq!(falha.pendencia().as_deref(), Some("Complexidade × mudança: não verificada, porque fatal: algo."));
        assert_eq!(Cruzamento::Feito(100, Mudancas::default()).pendencia(), None);
    }

    #[test]
    fn textos_no_singular_e_no_plural() {
        assert_eq!(progresso(0, 1), "Analisando 0 de 1 arquivo");
        assert_eq!(progresso(12, 340), "Analisando 12 de 340 arquivos");
        assert_eq!(frase_acoplamento(1), "Depende de 1 área do projeto.");
        assert_eq!(frase_acoplamento(18), "Depende de 18 áreas do projeto.");
        assert_eq!(frase_coesao(1), "1 grupo de arquivos que não se importam.");
        assert_eq!(frase_coesao(2), "2 grupos de arquivos que não se importam.");
        assert_eq!(frase_funcoes(1), "1 função de complexidade 15 ou mais mudou em 3 commits ou mais, em 30 dias.");
        assert_eq!(frase_funcoes(4), "4 funções de complexidade 15 ou mais mudaram em 3 commits ou mais, em 30 dias.");
        assert_eq!(palavra_area(1), "área");
        assert_eq!(palavra_area(2), "áreas");
    }

    #[test]
    fn o_detalhe_diz_a_medida_sem_juizo() {
        assert_eq!((ACOPLAMENTO, COESAO, FUNCOES), ("Acoplamento", "Coesão", "Complexidade × mudança"));
        assert_eq!(
            porque_funcoes(100),
            "Conta os commits que mudaram a função. O limite é 100 e se pode travar na Configuração."
        );
        assert_eq!(CORTE.join(" "), "Mostrar funções com complexidade × mudança a partir de");
        assert_eq!(
            PORQUE_ACOPLAMENTO,
            "Uma área é uma pasta de fora, com as subpastas dela. As mais usadas no projeto não entram na conta."
        );
        assert_eq!(PORQUE_COESAO, "Nenhum arquivo de um grupo importa um arquivo do outro.");
        assert_eq!(LIMITE.join(" "), "Mostrar pastas que dependem de mais de");
    }

    #[test]
    fn estado_da_tela() {
        let vazio = resultado(Vec::new(), true);
        assert_eq!(estado(None, &[], None, None, false), Estado::Aguardando);
        assert_eq!(estado(None, &[], None, Some((0, 0)), false), Estado::Aguardando, "sem arquivos a ler, sem contagem");
        assert_eq!(estado(None, &[], None, Some((3, 9)), false), Estado::Analisando(3, 9));
        assert_eq!(estado(Some(&vazio), &[], None, Some((3, 9)), false), Estado::Vazia, "rodadas seguintes não piscam");
        assert_eq!(estado(Some(&vazio), &[modulo("a", 0, 0)], None, None, false), Estado::Lista, "a pasta pode vir só do histórico");
        assert_eq!(estado(Some(&vazio), &[], Some("falhou"), None, false), Estado::Erro("falhou"));
    }

    #[test]
    fn sem_codigo_a_mensagem_depende_de_haver_pastas_excluidas() {
        let sem_codigo = resultado(Vec::new(), false);
        assert_eq!(estado(Some(&sem_codigo), &[], None, None, false), Estado::NaoSuportada);
        assert_eq!(estado(Some(&sem_codigo), &[], None, None, true), Estado::SemArquivos);
        assert_eq!(estado(Some(&resultado(Vec::new(), true)), &[], None, None, true), Estado::Vazia, "resta código");
    }

    #[test]
    fn destinos_sem_repetir_o_arquivo() {
        let citacao = |arquivo: &str, linha| Citacao { arquivo: arquivo.into(), linha, coluna: 8, trecho: "import".into() };
        let dependencia = |modulo: &str, citacoes| Dependencia {
            modulo: modulo.into(),
            citacoes,
            localidade: Localidade::MesmoPacote,
            posicoes: Vec::new(),
            nomes: Vec::new(),
        };
        let area = |caminho: &str, dependencias| Area { caminho: caminho.into(), dependencias };
        let mut m = modulo("src/pedidos", 11, 0);
        m.acoplamento.areas = vec![
            area(
                "src/estoque",
                vec![dependencia("src/estoque", vec![citacao("src/pedidos/a.ts", 1), citacao("src/pedidos/a.ts", 4), citacao("src/pedidos/b.ts", 2)])],
            ),
            area("", vec![dependencia("", vec![citacao("src/pedidos/a.ts", 3)])]),
            // Duas pastas numa área: uma linha só, e de cada arquivo a citação mais alta, venha de qual das duas vier.
            area(
                "src/ui",
                vec![
                    dependencia("src/ui/botoes", vec![citacao("src/pedidos/b.ts", 7), citacao("src/pedidos/c.ts", 5)]),
                    dependencia("src/ui/icones", vec![citacao("src/pedidos/a.ts", 9), citacao("src/pedidos/b.ts", 6)]),
                ],
            ),
        ];
        let d = destinos(&m, "loja");
        assert_eq!(d.iter().map(|d| d.titulo.as_str()).collect::<Vec<_>>(), ["src/estoque", "loja", "src/ui"]);
        let arquivos = |d: &Destino| d.arquivos.iter().map(|c| (c.arquivo.clone(), c.linha)).collect::<Vec<_>>();
        let esperado = |linhas: &[(&str, u32)]| linhas.iter().map(|&(a, l)| (format!("src/pedidos/{a}"), l)).collect::<Vec<_>>();
        assert_eq!(arquivos(&d[0]), esperado(&[("a.ts", 1), ("b.ts", 2)]), "a primeira citação de cada arquivo");
        assert_eq!(arquivos(&d[2]), esperado(&[("a.ts", 9), ("b.ts", 6), ("c.ts", 5)]));
    }

    #[test]
    fn grupos_com_ate_tres_palavras_o_mais_citado_na_frente_e_a_barra_na_subpasta() {
        let item = |caminho: &str, pasta| Filho { caminho: caminho.into(), pasta };
        let palavras = |p: &[&str]| p.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let mut m = modulo("src", 0, 2);
        m.coesao.componentes = vec![
            vec![item("src/total.ts", false), item("src/api", true)],
            vec![item("src/frete", true), item("src/cep.ts", false)],
        ];
        m.coesao.marcas = vec![palavras(&["forecast", "balance", "series", "month"]), palavras(&["frete"])];
        let g = grupos(&m);
        assert_eq!(g.iter().map(|g| g.palavras.as_str()).collect::<Vec<_>>(), ["forecast, balance, series", "frete"]);
        assert_eq!(g[0].membros.iter().map(|x| x.nome.as_str()).collect::<Vec<_>>(), ["total.ts", "api/"]);
        // Na linha vai o primeiro de cada grupo, com o caminho completo; a subpasta, sem a "/" do nome.
        let citados: Vec<(&str, bool)> = g.iter().map(|g| (g.membros[0].caminho.as_str(), g.membros[0].pasta)).collect();
        assert_eq!(citados, [("src/total.ts", false), ("src/frete", true)]);
    }

    #[test]
    fn excluir_e_preferencia_por_projeto() {
        let mut excluidas = Vec::new();
        assert_eq!(excluir(&mut excluidas, "src/gerado").as_deref(), Some("src/gerado/"));
        assert_eq!(excluir(&mut excluidas, "src/gerado/"), None, "sem repetir");
        assert_eq!(excluir(&mut excluidas, ""), None, "a raiz não sai");
        assert_eq!(excluidas, ["src/gerado/"]);

        // O "Desfazer" tira só a pasta que entrou.
        let entrou = excluir(&mut excluidas, "src").expect("entrou");
        incluir(&mut excluidas, &entrou);
        assert_eq!(excluidas, ["src/gerado/"]);

        let mut p = PreferenciaSaude::default();
        p.definir("D:\\a", &Ajustes { areas: Some(0), conta: Some(0), excluidas: vec!["x/".into(), "x/".into(), "/".into()], ..Ajustes::default() });
        p.definir("D:\\b", &Ajustes { areas: Some(5000), conta: Some(5000), ..Ajustes::default() });
        p.validar();
        assert_eq!(p.projetos["D:\\a"], Ajustes { areas: Some(1), conta: Some(CORTE_MINIMO), excluidas: vec!["x/".into()], ..Ajustes::default() });
        assert_eq!((p.projetos["D:\\b"].areas, p.projetos["D:\\b"].conta), (Some(LIMITE_MAXIMO), Some(CORTE_MAXIMO)));
        p.definir("D:\\a", &Ajustes::default());
        assert!(!p.projetos.contains_key("D:\\a"), "padrão não ocupa lugar");
        assert!(CORTE_MINIMO <= COMPLEXIDADE_MINIMA as usize * MUDANCAS_MINIMAS, "o menor limite mostra todas");
    }

    #[test]
    fn o_limite_gravado_antes_vira_trava_so_se_alguem_o_escolheu() {
        // O `interface.json` como a versão de antes o gravava.
        let arquivo = std::env::temp_dir().join(format!("orq-saude-antes-{}.json", std::process::id()));
        let gravado = |ajustes: &str| {
            let texto = format!(r#"{{"saude":{{"versao":1,"dados":{{"projetos":{{"p":{ajustes}}}}}}}}}"#);
            std::fs::write(&arquivo, texto).unwrap();
            let lido: PreferenciaSaude = orquestrador_ui::estado::Estado::abrir(Some(arquivo.clone())).ler();
            lido.projetos["p"].clone()
        };
        let padrao = Ajustes { excluidas: vec!["gen/".into()], ..Ajustes::default() };
        assert_eq!(gravado(r#"{"limite":10,"corte":100,"excluidas":["gen/"]}"#), padrao, "eram os padrões");
        assert_eq!(gravado(r#"{"limite":6,"corte":60,"excluidas":[]}"#), Ajustes { areas: Some(6), conta: Some(60), ..Ajustes::default() });
        assert_eq!(gravado(r#"{"limite":7}"#), Ajustes { areas: Some(7), ..Ajustes::default() });
        assert_eq!(gravado(r#"{"areas":3,"conta":null}"#), Ajustes { areas: Some(3), ..Ajustes::default() });
        let _ = std::fs::remove_file(&arquivo);
    }

    #[test]
    fn o_codigo_de_terceiros_da_raiz_sai_sozinho() {
        let raiz = std::env::temp_dir().join(format!("orq-saude-terceiros-{}", std::process::id()));
        std::fs::create_dir_all(raiz.join("vendor")).unwrap();
        std::fs::create_dir_all(raiz.join("src/third_party")).unwrap();
        let terceiros = de_terceiros(&raiz);
        assert_eq!(terceiros, ["vendor/"], "mais fundo, o nome pode ser do projeto");
        let mut a = Ajustes { excluidas: vec!["gen/".into()], ..Ajustes::default() };
        assert_eq!(a.fora(&terceiros), ["gen/", "vendor/"]);
        a.excluidas.push("vendor/".into());
        assert_eq!(a.fora(&terceiros), ["gen/", "vendor/"], "sem repetir");
        a = Ajustes { com_terceiros: true, ..Ajustes::default() };
        assert_eq!(a.fora(&terceiros), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[test]
    fn a_pasta_do_seletor_vira_relativa_ou_e_recusada() {
        let excluidas = vec!["src/gerado/".to_string()];
        let escolher = |pasta: &str| escolhida("D:/Proj/loja", pasta, &excluidas);
        assert_eq!(escolher("D:\\Proj\\loja\\vendor"), Ok("vendor".into()));
        assert_eq!(escolher("d:\\proj\\LOJA\\src\\Pedidos"), Ok("src/Pedidos".into()));
        assert_eq!(escolher("D:\\Proj\\loja\\src\\gerado2"), Ok("src/gerado2".into()), "só o começo do nome é igual");

        assert_eq!(escolher("D:\\Proj\\loja\\src\\gerado"), Err(Recusa::JaExcluida("src/gerado/".into())));
        assert_eq!(escolher("D:\\Proj\\loja\\src\\Gerado\\api"), Err(Recusa::JaExcluida("src/Gerado/api/".into())));
        for raiz in ["D:/Proj/loja", "d:\\proj\\LOJA", "D:\\Proj\\loja\\"] {
            assert_eq!(escolher(raiz), Err(Recusa::Raiz), "{raiz}");
        }
        assert_eq!(escolhida("D:/", "D:\\", &[]), Err(Recusa::Raiz), "a raiz de uma unidade");
        for fora in ["D:\\Proj", "D:\\Proj\\loja-antiga", "C:\\Proj\\loja\\src"] {
            assert_eq!(escolher(fora), Err(Recusa::Fora), "{fora}");
        }

        assert_eq!(Recusa::Fora.texto(), "Esta pasta está fora do projeto.");
        assert_eq!(Recusa::Raiz.texto(), "A raiz do projeto não pode ser excluída.");
        assert_eq!(Recusa::JaExcluida("src/gerado/".into()).texto(), "src/gerado/ já está fora da análise.");
    }
}
