//! O diagnóstico de uma análise, para quem mantém a rota: a tela e o relatório não o mostram.
use super::{Citacao, Contagem};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::time::Duration;

/// Um import que pode ser do projeto e cujo alvo não se sabe.
#[derive(Clone, Debug, PartialEq)]
pub struct NaoResolvido {
    pub citacao: Citacao,
    pub motivo: Cow<'static, str>,
}

/// Um arquivo que não pôde ser lido como texto, e por quê.
#[derive(Clone, Debug, PartialEq)]
pub struct Pulado {
    pub arquivo: String,
    pub motivo: Cow<'static, str>,
}

/// O que a análise viu e o que deixou de fora.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagnostico {
    /// Arquivos com leitor, fora das pastas excluídas.
    pub arquivos_analisados: usize,
    /// Arquivos e manifestos que precisaram ser lidos nesta rodada: 0 quando nada mudou.
    pub arquivos_lidos: usize,
    /// Pares distintos (arquivo, alvo interno).
    pub dependencias_resolvidas: usize,
    /// Os deles que só os testes usam, fora da conta do acoplamento.
    pub so_nos_testes: usize,
    pub nao_resolvidos: Vec<NaoResolvido>,
    /// Imports de um pacote do projeto cujo arquivo não se sabe (o build que o manifesto aponta não existe): valem pelo
    /// pacote.
    pub ate_o_pacote: usize,
    /// Pastas sem coesão avaliada ("" é a raiz).
    pub coesao_nao_avaliada: Vec<String>,
    /// Das pastas sem coesão avaliada, as que um arquivo de dentro delas cita por um caminho (algo delas é usado e não se
    /// sabe o quê), cada uma com a primeira citação. Não é um import não resolvido.
    pub citadas_de_dentro: BTreeMap<String, Citacao>,
    /// Pastas com dois ou mais grupos pelos imports que o nome em comum junta num só, e por isso não aparecem.
    pub caladas_pelo_nome: Vec<String>,
    /// As que não aparecem porque menos de dois grupos delas têm nome em comum entre os próprios arquivos (`assunto`).
    pub caladas_sem_marca: Vec<String>,
    /// Quantos HTML (`Leitor::paginas`) foram lidos.
    pub paginas_lidas: usize,
    /// Por que cada HTML em dúvida deixa a pasta dele e as de cima sem coesão avaliada: um por citação que não se
    /// resolveu, e o que não se leu com a linha 0.
    pub paginas_em_duvida: Vec<NaoResolvido>,
    /// Quantos arquivos há de cada extensão que pode citar código e não é lida, da mais numerosa à menos: a pasta de cada
    /// um e as de cima estão entre as sem coesão avaliada.
    pub citam_sem_ler: Vec<(String, usize)>,
    /// Quantos arquivos há de cada extensão sem leitor, da mais numerosa à menos; "" é sem extensão.
    pub sem_leitor: Vec<(String, usize)>,
    /// Arquivos de código e manifestos que não puderam ser lidos como texto.
    pub pulados: Vec<Pulado>,
    /// Arquivos que a gramática não entendeu por inteiro: as chamadas que neles não se reconhecem não foram avaliadas.
    pub com_erro_de_sintaxe: Vec<String>,
    /// As áreas comuns ao projeto que ficaram fora da conta de acoplamento de alguma pasta, da mais usada à menos, cada uma
    /// com a porcentagem das pastas com dependência de fora que a usam.
    pub areas_comuns: Vec<(String, usize)>,
    /// As pastas que montam o projeto e passariam do limite de áreas, cada uma com quantas usa: não aparecem por isso.
    pub montam: Vec<(String, usize)>,
    /// Trios (pasta de origem, módulo de destino, nome) que cruzam fronteira, no projeto inteiro.
    pub conascencia_de_nome: Contagem,
    /// Chamadas com muitos argumentos posicionais que cruzam fronteira, no projeto inteiro.
    pub conascencia_de_posicao: Contagem,
    /// Chamadas que seriam de Posição, sem destino certo.
    ///
    /// Limites em Rust, detalhados no topo de `rust::nomes`. Podem não ser contadas: num arquivo que a gramática não
    /// reconhece por inteiro, as de guarda de `match`, `f(…) | x` e bloco `const` de `impl`; e as que têm metavariável ou
    /// repetição de `macro_rules!` nos argumentos. Podem contar a mais: `Tipo::f` sem `impl` à vista e `$f(…)`.
    pub chamadas_incertas: usize,
    /// Imports curinga de outro módulo, cujos nomes não se sabem.
    pub curingas_sem_nomes: usize,
    /// Quanto cada fase levou. A leitura do disco e o parsing se intercalam nas threads: o tempo da etapa é repartido
    /// entre os dois na proporção do que elas gastaram em cada um.
    pub tempos: Vec<(&'static str, Duration)>,
}

/// Como uma pasta sai nas listas do diagnóstico: a raiz ("") não tem nome.
fn ou_raiz(pasta: &str) -> &str {
    if pasta.is_empty() {
        "(raiz)"
    } else {
        pasta
    }
}

/// Põe em `t` uma lista do diagnóstico: a contagem, e cada item recuado abaixo dela.
fn lista(t: &mut String, titulo: &str, quantos: usize, itens: impl Iterator<Item = String>) {
    // `writeln!` numa `String` não falha.
    let _ = writeln!(t, "{titulo}: {quantos}");
    for item in itens {
        let _ = writeln!(t, "  {item}");
    }
}

/// Quantos arquivos há ao todo, somadas as extensões.
fn arquivos(por_extensao: &[(String, usize)]) -> usize {
    por_extensao.iter().map(|(_, n)| n).sum()
}

impl Diagnostico {
    /// O texto de "Copiar diagnóstico": uma informação por linha, e os itens de cada lista recuados abaixo da contagem.
    pub fn texto(&self) -> String {
        let mut t = String::new();
        let _ = writeln!(t, "Arquivos analisados: {}", self.arquivos_analisados);
        let _ = writeln!(t, "Arquivos lidos nesta rodada: {}", self.arquivos_lidos);
        let _ = writeln!(t, "Dependências resolvidas: {}", self.dependencias_resolvidas);
        let _ = writeln!(t, "Dependências só dos testes, fora da conta do acoplamento: {}", self.so_nos_testes);
        let _ = writeln!(t, "Imports resolvidos só até o pacote (sem build): {}", self.ate_o_pacote);
        let nao_resolvidos = self.nao_resolvidos.iter();
        let nao_resolvidos = nao_resolvidos.map(|NaoResolvido { citacao: c, motivo }| format!("{}:{}  {}  ({motivo})", c.arquivo, c.linha, c.trecho));
        lista(&mut t, "Imports internos não resolvidos", self.nao_resolvidos.len(), nao_resolvidos);
        self.pastas(&mut t);
        self.arquivos_de_fora(&mut t);
        let comuns = self.areas_comuns.iter().map(|(area, porcentagem)| format!("{}  (usada por {porcentagem}% das pastas)", ou_raiz(area)));
        lista(&mut t, "Áreas comuns ao projeto, fora da conta do acoplamento", self.areas_comuns.len(), comuns);
        let nome = self.conascencia_de_nome;
        let _ = writeln!(t, "Conascência de nome: {} ({} fora das pastas mostradas)", nome.total, nome.fora_das_violacoes);
        let posicao = self.conascencia_de_posicao;
        let (chamadas, fora) = (posicao.total, posicao.fora_das_violacoes);
        let _ = writeln!(t, "Conascência de posição: {chamadas} chamadas ({fora} fora das pastas mostradas)");
        let _ = writeln!(t, "Chamadas descartadas por destino incerto: {}", self.chamadas_incertas);
        let _ = writeln!(t, "Imports curinga com nomes não resolvidos: {}", self.curingas_sem_nomes);
        for (fase, tempo) in &self.tempos {
            let _ = writeln!(t, "Tempo de {fase}: {} ms", tempo.as_millis());
        }
        t
    }

    /// As pastas que não aparecem na tela por algum motivo que não é o limite.
    fn pastas(&self, t: &mut String) {
        let sem_coesao = self.coesao_nao_avaliada.iter().map(|pasta| {
            let motivo = self.citadas_de_dentro.get(pasta).map_or(String::new(), |c| {
                format!("  (um arquivo de dentro dela a cita por um caminho, e não se sabe o que usa: {}:{})", c.arquivo, c.linha)
            });
            format!("{}{motivo}", ou_raiz(pasta))
        });
        lista(t, "Pastas com coesão não avaliada", self.coesao_nao_avaliada.len(), sem_coesao);
        for (porque, pastas) in [("por nome em comum", &self.caladas_pelo_nome), ("por grupo sem marca", &self.caladas_sem_marca)] {
            let titulo = format!("Pastas com grupos não mostrados, {porque}");
            lista(t, &titulo, pastas.len(), pastas.iter().map(|pasta| ou_raiz(pasta).to_string()));
        }
        let montam = self.montam.iter().map(|(pasta, areas)| format!("{pasta} ({areas})"));
        lista(t, "Pastas que montam o projeto, não mostradas pelas áreas", self.montam.len(), montam);
    }

    /// Os arquivos que não foram lidos por inteiro, ou que deixam dúvida.
    fn arquivos_de_fora(&self, t: &mut String) {
        let _ = writeln!(t, "HTML lidos: {}", self.paginas_lidas);
        let em_duvida: BTreeSet<&str> = self.paginas_em_duvida.iter().map(|n| n.citacao.arquivo.as_str()).collect();
        let citacoes = self.paginas_em_duvida.iter().map(|NaoResolvido { citacao: c, motivo }| match c.linha {
            0 => format!("{}  ({motivo})", c.arquivo),
            linha => format!("{}:{linha}  {}  ({motivo})", c.arquivo, c.trecho),
        });
        lista(t, "HTML em dúvida (a pasta de cada um e as de cima ficam sem coesão)", em_duvida.len(), citacoes);
        let citam = self.citam_sem_ler.iter().map(|(extensao, n)| format!("arquivo que pode citar código e não é lido: .{extensao} ({n})"));
        lista(t, "Arquivos que deixam pastas sem coesão", arquivos(&self.citam_sem_ler), citam);
        let sem_leitor = self.sem_leitor.iter().map(|(extensao, n)| match extensao.as_str() {
            "" => format!("(sem extensão): {n}"),
            _ => format!(".{extensao}: {n}"),
        });
        lista(t, "Arquivos sem leitor", arquivos(&self.sem_leitor), sem_leitor);
        lista(t, "Arquivos pulados", self.pulados.len(), self.pulados.iter().map(|p| format!("{}  ({})", p.arquivo, p.motivo)));
        let com_erro = self.com_erro_de_sintaxe.iter().cloned();
        lista(t, "Arquivos que a gramática não reconheceu por inteiro", self.com_erro_de_sintaxe.len(), com_erro);
    }
}
