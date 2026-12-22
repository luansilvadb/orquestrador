//! Regras da tela sem interface: a ordem e os textos da lista, os estados, o que cada seção do detalhe lista e a
//! preferência por projeto. A tela mostra as medidas sem veredito: quem decide se há algo a mudar é a pessoa.
use orquestrador_core::ide::saude::{Citacao, Config, Modulo, Resultado};
use orquestrador_ui::caminhos::{mesmo_caminho, nome_arquivo, relativo_a, resto_sob};
use orquestrador_ui::colagem;
use orquestrador_ui::estado::Secao;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

pub const NAO_SUPORTADA: &str = "Linguagem ainda não suportada.";
pub const SEM_ARQUIVOS: &str = "Nenhum arquivo para analisar.";
pub const ACOPLAMENTO: &str = "Acoplamento";
pub const COESAO: &str = "Coesão";
/// O que a medida conta, sem dizer se é muito.
pub const PORQUE_ACOPLAMENTO: &str =
    "Uma área é uma pasta de fora, com as subpastas dela. As mais usadas no projeto não entram na conta.";
pub const PORQUE_COESAO: &str = "Nenhum arquivo de um grupo importa um arquivo do outro.";
/// O rótulo do número no ⚙: o limite filtra o que se mostra, não julga. Em duas partes, para a quebra de linha não deixar
/// uma palavra sozinha.
pub const LIMITE: [&str; 2] = ["Mostrar pastas que dependem", "de mais de"];

/// Quantas palavras em comum cabem no rótulo de um grupo, como no texto do chat.
const PALAVRAS_DO_GRUPO: usize = 3;

/// Teto do limite ajustável: acima disso o número não diz mais nada.
pub const LIMITE_MAXIMO: usize = 999;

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

/// A lista sem nenhuma pasta, com o limite da análise que está na tela.
pub fn vazia(limite: usize) -> String {
    format!("Nenhuma pasta passa do limite de {} nem tem grupos de arquivos que não se importam.", areas(limite))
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
/// primeiro resultado, para as rodadas seguintes não piscarem a lista. `ha_excluidas` é da análise de `resultado`.
pub fn estado<'a>(
    resultado: Option<&Resultado>, erro: Option<&'a str>, andamento: Option<(usize, usize)>, ha_excluidas: bool,
) -> Estado<'a> {
    match (erro, resultado) {
        (Some(e), _) => Estado::Erro(e),
        (None, Some(r)) if !r.linguagem_suportada && ha_excluidas => Estado::SemArquivos,
        (None, Some(r)) if !r.linguagem_suportada => Estado::NaoSuportada,
        (None, Some(r)) if r.violacoes.is_empty() => Estado::Vazia,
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

/// Os números da linha, só os que fizeram a pasta aparecer. Curtos, para caberem juntos em 280 px; os grupos só aparecem
/// a partir de dois, e por isso não têm singular.
pub fn subtitulo(m: &Modulo) -> String {
    let acoplamento = m.acoplamento.viola.then(|| format!("Depende de {}", areas(m.acoplamento.valor)));
    let coesao = m.coesao.viola.then(|| format!("{} grupos", m.coesao.valor));
    acoplamento.into_iter().chain(coesao).collect::<Vec<_>>().join(ENTRE_NUMEROS)
}

/// Uma linha da lista.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// O caminho do módulo ("" é a raiz).
    pub modulo: String,
    pub titulo: String,
    pub subtitulo: String,
}

/// Um item por pasta: as que passam do limite, da que depende de mais áreas à de menos; depois as que só aparecem pelos
/// grupos, da que tem mais à que tem menos; no empate, por caminho (como o `localeCompare`).
pub fn lista(violacoes: &[Modulo], projeto: &str) -> Vec<Item> {
    let ordem = |m: &Modulo| {
        let a = &m.acoplamento;
        Reverse((a.viola, if a.viola { a.valor } else { m.coesao.valor }))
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

/// O que o usuário ajusta num projeto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ajustes {
    pub limite: usize,
    pub excluidas: Vec<String>,
}

impl Default for Ajustes {
    fn default() -> Ajustes {
        let Config { limite, excluidas } = Config::default();
        Ajustes { limite, excluidas }
    }
}

impl Ajustes {
    pub fn config(&self) -> Config {
        Config { limite: self.limite, excluidas: self.excluidas.clone() }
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
            a.limite = a.limite.clamp(1, LIMITE_MAXIMO);
            let mut vistas = HashSet::new();
            a.excluidas.retain(|p| !p.trim_matches('/').is_empty() && vistas.insert(p.clone()));
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use orquestrador_core::ide::saude::{Acoplamento, Area, Citacao, Coesao, Dependencia, Diagnostico, Item as Filho, Localidade};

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
        }
    }

    fn resultado(violacoes: Vec<Modulo>, linguagem_suportada: bool) -> Resultado {
        Resultado { violacoes, linguagem_suportada, diagnostico: Diagnostico::default() }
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
    fn textos_no_singular_e_no_plural() {
        assert_eq!(progresso(0, 1), "Analisando 0 de 1 arquivo");
        assert_eq!(progresso(12, 340), "Analisando 12 de 340 arquivos");
        assert_eq!(frase_acoplamento(1), "Depende de 1 área do projeto.");
        assert_eq!(frase_acoplamento(18), "Depende de 18 áreas do projeto.");
        assert_eq!(frase_coesao(1), "1 grupo de arquivos que não se importam.");
        assert_eq!(frase_coesao(2), "2 grupos de arquivos que não se importam.");
        assert_eq!(
            vazia(10),
            "Nenhuma pasta passa do limite de 10 áreas nem tem grupos de arquivos que não se importam."
        );
        assert_eq!(vazia(1), "Nenhuma pasta passa do limite de 1 área nem tem grupos de arquivos que não se importam.");
        assert_eq!(palavra_area(1), "área");
        assert_eq!(palavra_area(2), "áreas");
    }

    #[test]
    fn o_detalhe_diz_a_medida_sem_juizo() {
        assert_eq!((ACOPLAMENTO, COESAO), ("Acoplamento", "Coesão"));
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
        assert_eq!(estado(None, None, None, false), Estado::Aguardando);
        assert_eq!(estado(None, None, Some((0, 0)), false), Estado::Aguardando, "sem arquivos a ler, sem contagem");
        assert_eq!(estado(None, None, Some((3, 9)), false), Estado::Analisando(3, 9));
        assert_eq!(estado(Some(&vazio), None, Some((3, 9)), false), Estado::Vazia, "rodadas seguintes não piscam");
        assert_eq!(estado(Some(&resultado(vec![modulo("a", 11, 0)], true)), None, None, false), Estado::Lista);
        assert_eq!(estado(Some(&vazio), Some("falhou"), None, false), Estado::Erro("falhou"));
    }

    #[test]
    fn sem_codigo_a_mensagem_depende_de_haver_pastas_excluidas() {
        let sem_codigo = resultado(Vec::new(), false);
        assert_eq!(estado(Some(&sem_codigo), None, None, false), Estado::NaoSuportada);
        assert_eq!(estado(Some(&sem_codigo), None, None, true), Estado::SemArquivos);
        assert_eq!(estado(Some(&resultado(Vec::new(), true)), None, None, true), Estado::Vazia, "resta código");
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
        p.definir("D:\\a", &Ajustes { limite: 0, excluidas: vec!["x/".into(), "x/".into(), "/".into()] });
        p.definir("D:\\b", &Ajustes { limite: 5000, excluidas: Vec::new() });
        p.validar();
        assert_eq!(p.projetos["D:\\a"], Ajustes { limite: 1, excluidas: vec!["x/".into()] });
        assert_eq!(p.projetos["D:\\b"].limite, LIMITE_MAXIMO);
        p.definir("D:\\a", &Ajustes::default());
        assert!(!p.projetos.contains_key("D:\\a"), "padrão não ocupa lugar");
        assert_eq!(Ajustes::default().limite, 10);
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
