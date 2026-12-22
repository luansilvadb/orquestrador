//! Regras da tela sem interface: a ordem e os textos da lista, os estados, o que cada seção do detalhe lista e a
//! preferência por projeto. A tela é para leigos: cada problema é uma frase fixa, sem o termo técnico nem a medida.
use orquestrador_core::ide::saude::{Citacao, Config, Modulo, Resultado};
use orquestrador_ui::caminhos::nome_arquivo;
use orquestrador_ui::colagem;
use orquestrador_ui::estado::Secao;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

pub const SEM_PROBLEMAS: &str = "Nenhum problema encontrado.";
pub const NAO_SUPORTADA: &str = "Linguagem ainda não suportada.";
pub const SEM_ARQUIVOS: &str = "Nenhum arquivo para analisar.";
pub const ACOPLAMENTO: &str = "Acoplamento alto";
pub const COESAO: &str = "Coesão baixa";
pub const PORQUE_ACOPLAMENTO: &str =
    "Quanto mais dependências, maior a chance de uma mudança em outro lugar quebrar este código.";
pub const PORQUE_COESAO: &str = "Assuntos misturados dificultam entender e alterar o código.";

/// Teto do limite ajustável: acima disso o número não diz mais nada.
pub const LIMITE_MAXIMO: usize = 999;

pub fn progresso(feitos: usize, total: usize) -> String {
    format!("Analisando {feitos} de {total} {}", if total == 1 { "arquivo" } else { "arquivos" })
}

pub fn frase_acoplamento(dependencias: usize) -> String {
    match dependencias {
        1 => "Foi encontrada 1 dependência, acima do limite.".into(),
        n => format!("Foram encontradas {n} dependências, acima do limite."),
    }
}

pub fn frase_coesao(grupos: usize) -> String {
    match grupos {
        1 => "Foi encontrado 1 grupo de arquivos sem relação entre si, acima do limite.".into(),
        n => format!("Foram encontrados {n} grupos de arquivos sem relação entre si, acima do limite."),
    }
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
    SemProblemas,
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
        (None, Some(r)) if r.violacoes.is_empty() => Estado::SemProblemas,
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

pub fn subtitulo(m: &Modulo) -> String {
    let problemas = [(m.acoplamento.viola, ACOPLAMENTO), (m.coesao.viola, COESAO)];
    problemas.iter().filter(|p| p.0).map(|p| p.1).collect::<Vec<_>>().join(" · ")
}

/// Uma linha da lista.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// O caminho do módulo ("" é a raiz).
    pub modulo: String,
    pub titulo: String,
    pub subtitulo: String,
}

/// Um item por pasta com violação: as com os dois problemas primeiro, depois por caminho (como o `localeCompare`).
pub fn lista(violacoes: &[Modulo], projeto: &str) -> Vec<Item> {
    let quantos = |m: &Modulo| u8::from(m.acoplamento.viola) + u8::from(m.coesao.viola);
    let mut ordenados: Vec<&Modulo> = violacoes.iter().collect();
    ordenados.sort_by(|a, b| {
        Reverse(quantos(a)).cmp(&Reverse(quantos(b))).then_with(|| colagem::comparar(&a.caminho, &b.caminho))
    });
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

/// Os grupos sem relação entre si, cada um com o mais citado primeiro (a ordem do motor): é o caminho dele que dá o
/// rótulo da linha do grupo.
pub fn grupos(m: &Modulo) -> Vec<Vec<Membro>> {
    let membro = |i: &orquestrador_core::ide::saude::Item| {
        let nome = nome_arquivo(&i.caminho).to_string() + if i.pasta { "/" } else { "" };
        Membro { nome, caminho: i.caminho.clone(), pasta: i.pasta }
    };
    m.coesao.componentes.iter().map(|g| g.iter().map(membro).collect()).collect()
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

    fn modulo(caminho: &str, acoplamento: bool, coesao: bool) -> Modulo {
        Modulo {
            caminho: caminho.into(),
            acoplamento: Acoplamento { valor: 0, limite: 10, viola: acoplamento, areas: Vec::new(), comuns: Vec::new() },
            coesao: Coesao { avaliada: true, valor: 0, viola: coesao, componentes: Vec::new(), marcas: Vec::new(), isolados: Vec::new() },
        }
    }

    fn resultado(violacoes: Vec<Modulo>, linguagem_suportada: bool) -> Resultado {
        Resultado { violacoes, linguagem_suportada, diagnostico: Diagnostico::default() }
    }

    #[test]
    fn lista_poe_as_pastas_com_os_dois_problemas_primeiro_e_depois_o_caminho() {
        let violacoes = [
            modulo("src/utils", false, true),
            modulo("src/Zeta", true, true),
            modulo("", true, false),
            modulo("src/pedidos", true, true),
            modulo("src/api", true, false),
        ];
        let itens = lista(&violacoes, "loja");
        let titulos: Vec<&str> = itens.iter().map(|i| i.titulo.as_str()).collect();
        assert_eq!(titulos, ["src/pedidos", "src/Zeta", "loja", "src/api", "src/utils"]);
        assert_eq!(itens[0].subtitulo, "Acoplamento alto · Coesão baixa");
        assert_eq!(itens[2].subtitulo, "Acoplamento alto");
        assert_eq!(itens[4].subtitulo, "Coesão baixa");
        assert_eq!(itens[2].modulo, "", "a raiz segue com o caminho vazio");
    }

    #[test]
    fn textos_no_singular_e_no_plural() {
        assert_eq!(progresso(0, 1), "Analisando 0 de 1 arquivo");
        assert_eq!(progresso(12, 340), "Analisando 12 de 340 arquivos");
        assert_eq!(frase_acoplamento(1), "Foi encontrada 1 dependência, acima do limite.");
        assert_eq!(frase_acoplamento(13), "Foram encontradas 13 dependências, acima do limite.");
        assert_eq!(frase_coesao(1), "Foi encontrado 1 grupo de arquivos sem relação entre si, acima do limite.");
        assert_eq!(frase_coesao(2), "Foram encontrados 2 grupos de arquivos sem relação entre si, acima do limite.");
    }

    #[test]
    fn estado_da_tela() {
        let vazio = resultado(Vec::new(), true);
        assert_eq!(estado(None, None, None, false), Estado::Aguardando);
        assert_eq!(estado(None, None, Some((0, 0)), false), Estado::Aguardando, "sem arquivos a ler, sem contagem");
        assert_eq!(estado(None, None, Some((3, 9)), false), Estado::Analisando(3, 9));
        assert_eq!(estado(Some(&vazio), None, Some((3, 9)), false), Estado::SemProblemas, "rodadas seguintes não piscam");
        assert_eq!(estado(Some(&resultado(vec![modulo("a", true, false)], true)), None, None, false), Estado::Lista);
        assert_eq!(estado(Some(&vazio), Some("falhou"), None, false), Estado::Erro("falhou"));
    }

    #[test]
    fn sem_codigo_a_mensagem_depende_de_haver_pastas_excluidas() {
        let sem_codigo = resultado(Vec::new(), false);
        assert_eq!(estado(Some(&sem_codigo), None, None, false), Estado::NaoSuportada);
        assert_eq!(estado(Some(&sem_codigo), None, None, true), Estado::SemArquivos);
        assert_eq!(estado(Some(&resultado(Vec::new(), true)), None, None, true), Estado::SemProblemas, "resta código");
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
        let mut m = modulo("src/pedidos", true, false);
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
    fn grupos_com_o_mais_citado_na_frente_os_nomes_e_a_barra_na_subpasta() {
        let item = |caminho: &str, pasta| Filho { caminho: caminho.into(), pasta };
        let mut m = modulo("src", false, true);
        m.coesao.componentes = vec![
            vec![item("src/total.ts", false), item("src/api", true)],
            vec![item("src/frete", true), item("src/cep.ts", false)],
        ];
        let g = grupos(&m);
        assert_eq!(g[0].iter().map(|x| x.nome.as_str()).collect::<Vec<_>>(), ["total.ts", "api/"]);
        // O rótulo da linha é o primeiro de cada grupo, com o caminho completo; a subpasta, sem a "/" do nome.
        let rotulos: Vec<(&str, bool)> = g.iter().map(|g| (g[0].caminho.as_str(), g[0].pasta)).collect();
        assert_eq!(rotulos, [("src/total.ts", false), ("src/frete", true)]);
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
}
