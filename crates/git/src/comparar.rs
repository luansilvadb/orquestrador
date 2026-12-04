//! O leitor do patch: o arquivo inteiro (patch com todo o contexto) vira linhas, com o texto e os números de cada lado.
//! Cada linha de mudança aponta para a sua unidade: o bloco do Git (-U3), que é onde as ações agem, ou, sem blocos
//! (commit), cada trecho de mudança.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    Contexto,
    Removida,
    Incluida,
}

/// Uma linha do patch: os números de cada lado (`None` onde a linha não existe), o texto (sem o sinal), se o arquivo
/// acaba nela sem quebra de linha, o bloco `@@` em que está e a unidade (só nas linhas de mudança).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linha {
    pub tipo: Tipo,
    pub antiga: Option<usize>,
    pub nova: Option<usize>,
    pub texto: String,
    pub sem_quebra: bool,
    pub bloco: usize,
    pub unidade: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipoUnidade {
    Inclusao,
    Remocao,
    Troca,
}

/// Uma unidade de navegação: a primeira linha do arquivo novo e o que ela muda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unidade {
    pub linha: usize,
    pub tipo: TipoUnidade,
}

/// O patch lido: as linhas (as do cabeçalho do arquivo ficam de fora), as unidades e o que o cabeçalho diz do arquivo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    pub linhas: Vec<Linha>,
    pub unidades: Vec<Unidade>,
    pub arquivo_novo: bool,
    pub arquivo_removido: bool,
}

/// O intervalo de um bloco do patch (-U3): início e tamanho de cada lado, como no cabeçalho `@@`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intervalo {
    pub antigo: usize,
    pub antigo_n: usize,
    pub novo: usize,
    pub novo_n: usize,
}

/// Lê `@@ -a[,b] +c[,d] @@`.
pub fn cabecalho(linha: &str) -> Option<Intervalo> {
    let resto = linha.strip_prefix("@@ -")?;
    let fim = resto.find(" @@")?;
    let (velho, novo) = resto[..fim].split_once(" +")?;
    let par = |s: &str| -> Option<(usize, usize)> {
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let (antigo, antigo_n) = par(velho)?;
    let (novo, novo_n) = par(novo)?;
    Some(Intervalo { antigo, antigo_n, novo, novo_n })
}

/// Os intervalos dos blocos de um patch, na ordem em que aparecem (a mesma numeração da revisão).
pub fn intervalos(patch: &str) -> Vec<Intervalo> {
    patch.split('\n').filter_map(cabecalho).collect()
}

/// Lê um patch com o arquivo inteiro. `blocos` são os blocos (-U3) das unidades; sem eles, cada trecho de mudança (linhas
/// seguidas que não são contexto; o aviso de fim sem quebra não separa) é uma unidade.
pub fn ler(patch: &str, blocos: Option<&[Intervalo]>) -> Patch {
    let cab = cabecalho_arquivo(patch);
    let arquivo_novo = cab.lines().any(|l| l.starts_with("new file mode "));
    let arquivo_removido = cab.lines().any(|l| l.starts_with("deleted file mode "));
    let mut linhas: Vec<Linha> = Vec::new();
    let (mut o, mut n) = (0, 0);
    let mut bloco = None::<usize>;
    for bruta in patch.split('\n') {
        if let Some(h) = cabecalho(bruta) {
            o = h.antigo;
            n = h.novo;
            bloco = Some(bloco.map_or(0, |b| b + 1));
            continue;
        }
        let Some(b) = bloco else { continue };
        // Os sinais são ASCII: o texto depois do primeiro byte só é cortado nesses ramos.
        let texto = || bruta[1..].strip_suffix('\r').unwrap_or(&bruta[1..]).to_string();
        let linha = |tipo, antiga, nova| Linha { tipo, antiga, nova, texto: texto(), sem_quebra: false, bloco: b, unidade: None };
        match bruta.as_bytes().first() {
            Some(b' ') => {
                linhas.push(linha(Tipo::Contexto, Some(o), Some(n)));
                o += 1;
                n += 1;
            }
            Some(b'-') => {
                linhas.push(linha(Tipo::Removida, Some(o), None));
                o += 1;
            }
            Some(b'+') => {
                linhas.push(linha(Tipo::Incluida, None, Some(n)));
                n += 1;
            }
            Some(b'\\') => {
                if let Some(u) = linhas.last_mut() {
                    u.sem_quebra = true;
                }
            }
            _ => {}
        }
    }
    let unidades = ligar(&mut linhas, blocos);
    Patch { linhas, unidades, arquivo_novo, arquivo_removido }
}

/// Liga cada linha de mudança à sua unidade e descreve as unidades: a linha nova da primeira linha de cada uma (numa
/// remoção, a seguinte à última nova vista antes dela) e se ela inclui, remove ou troca.
fn ligar(linhas: &mut [Linha], blocos: Option<&[Intervalo]>) -> Vec<Unidade> {
    let mut trecho: isize = -1;
    let mut anterior = Tipo::Contexto;
    for l in linhas.iter_mut() {
        if l.tipo == Tipo::Contexto {
            anterior = Tipo::Contexto;
            continue;
        }
        if anterior == Tipo::Contexto {
            trecho += 1;
        }
        anterior = l.tipo;
        l.unidade = match blocos {
            None => Some(trecho as usize),
            Some(rs) => {
                if l.tipo == Tipo::Removida {
                    let v = l.antiga.unwrap_or(0);
                    rs.iter().position(|r| r.antigo_n > 0 && v >= r.antigo && v < r.antigo + r.antigo_n)
                } else {
                    let v = l.nova.unwrap_or(0);
                    rs.iter().position(|r| r.novo_n > 0 && v >= r.novo && v < r.novo + r.novo_n)
                }
            }
        };
    }
    let total = match blocos {
        Some(rs) => rs.len(),
        None => (trecho + 1) as usize,
    };
    // Primeira linha, se inclui e se remove, de cada unidade.
    let mut achadas: Vec<(Option<usize>, bool, bool)> = vec![(None, false, false); total];
    let mut ultima_nova = 0;
    for l in linhas.iter() {
        if let Some(n) = l.nova {
            ultima_nova = n;
        }
        let Some(a) = l.unidade.and_then(|u| achadas.get_mut(u)) else { continue };
        a.0.get_or_insert(l.nova.unwrap_or(ultima_nova + 1));
        a.1 |= l.tipo == Tipo::Incluida;
        a.2 |= l.tipo == Tipo::Removida;
    }
    achadas
        .into_iter()
        .map(|(linha, inclui, remove)| Unidade {
            linha: linha.unwrap_or(1),
            tipo: match (inclui, remove) {
                (true, true) => TipoUnidade::Troca,
                (true, false) => TipoUnidade::Inclusao,
                _ => TipoUnidade::Remocao,
            },
        })
        .collect()
}

/// Um bloco `@@` do patch: o cabeçalho e o texto (cabeçalho e corpo), que a tela mostra ao confirmar um descarte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlocoPatch {
    pub cabecalho: String,
    pub texto: String,
}

/// Separa o patch nos blocos `@@`, na ordem do backend.
pub fn blocos_patch(patch: &str) -> Vec<BlocoPatch> {
    let mut blocos = Vec::new();
    let mut atual: Option<Vec<&str>> = None;
    for linha in patch.split('\n') {
        if linha.starts_with("@@") {
            if let Some(a) = atual.take() {
                blocos.push(BlocoPatch { cabecalho: a[0].to_string(), texto: a.join("\n") });
            }
            atual = Some(vec![linha]);
        } else if let Some(a) = atual.as_mut() {
            a.push(linha);
        }
    }
    if let Some(a) = atual {
        blocos.push(BlocoPatch { cabecalho: a[0].to_string(), texto: a.join("\n") });
    }
    blocos
}

/// Cabeçalho do arquivo no patch (tudo antes do primeiro `@@`).
pub fn cabecalho_arquivo(patch: &str) -> &str {
    match patch.find("\n@@") {
        Some(i) => &patch[..i],
        None => patch,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const PATCH: &str = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,6 +1,7 @@\n a\n-b\n+B\n+B2\n c\n d\n-e\n f\n";

    #[test]
    fn trechos_sem_blocos() {
        let c = ler(PATCH, None);
        assert_eq!(c.unidades.len(), 2);
        assert_eq!(c.unidades[0].tipo, TipoUnidade::Troca);
        assert_eq!(c.unidades[0].linha, 2);
        assert_eq!(c.unidades[1].tipo, TipoUnidade::Remocao);
        // A remoção da linha 5 antiga: a linha nova de referência é a seguinte à última nova vista.
        assert_eq!(c.unidades[1].linha, 6);
    }

    #[test]
    fn unidades_pelos_blocos() {
        let blocos = intervalos("@@ -1,3 +1,4 @@\n@@ -4,3 +5,2 @@\n");
        assert_eq!(blocos.len(), 2);
        let c = ler(PATCH, Some(&blocos));
        assert_eq!(c.unidades.len(), 2);
        assert_eq!(c.linhas.iter().filter(|l| l.unidade == Some(1)).count(), 1);
    }

    #[test]
    fn linhas_com_texto_e_numeros() {
        let c = ler(PATCH, None);
        assert_eq!(c.linhas.len(), 8);
        let b = Linha { tipo: Tipo::Removida, antiga: Some(2), nova: None, texto: "b".into(), sem_quebra: false, bloco: 0, unidade: Some(0) };
        assert_eq!(c.linhas[1], b);
        assert_eq!(c.linhas[3].nova, Some(3));
        assert_eq!(c.linhas[4].unidade, None);
        assert!(!c.arquivo_novo && !c.arquivo_removido);
    }

    #[test]
    fn fim_sem_quebra_nao_separa_o_trecho() {
        let c = ler("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n", None);
        assert_eq!(c.unidades, [Unidade { linha: 1, tipo: TipoUnidade::Troca }]);
        assert_eq!(c.linhas.len(), 2);
        assert!(c.linhas.iter().all(|l| l.unidade == Some(0) && l.sem_quebra));
    }

    #[test]
    fn linha_de_bloco_com_sinal_nao_ascii_fica_de_fora() {
        let c = ler("@@ -1,2 +1,2 @@\n a\néx\n-b\n+c\n", None);
        assert_eq!(c.linhas.iter().map(|l| l.texto.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(c.unidades, [Unidade { linha: 2, tipo: TipoUnidade::Troca }]);
    }

    /// O arquivo de 20 linhas com as linhas 2 e 4 trocadas e a 15 removida, com todo o contexto (o patch mostrado).
    fn arquivo_inteiro() -> String {
        let mut p = String::from("diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,20 +1,19 @@\n");
        for i in 1..=20 {
            match i {
                2 | 4 => p.push_str(&format!("-l{i}\n+L{i}\n")),
                15 => p.push_str("-l15\n"),
                _ => p.push_str(&format!(" l{i}\n")),
            }
        }
        p
    }

    #[test]
    fn unidades_dos_blocos_sobre_o_arquivo_inteiro() {
        // Os blocos -U3 do mesmo diff: as linhas 2 e 4 num bloco, a remoção da 15 noutro.
        let blocos = intervalos("@@ -1,7 +1,7 @@\n@@ -12,7 +12,6 @@\n");
        let c = ler(&arquivo_inteiro(), Some(&blocos));
        assert_eq!(
            c.unidades,
            [Unidade { linha: 2, tipo: TipoUnidade::Troca }, Unidade { linha: 15, tipo: TipoUnidade::Remocao }]
        );
        assert_eq!(c.linhas.iter().filter(|l| l.unidade == Some(0)).count(), 4);
        assert_eq!(c.linhas.iter().filter(|l| l.unidade == Some(1)).count(), 1);
    }

    #[test]
    fn commit_sem_blocos_da_uma_unidade_por_trecho() {
        let c = ler(&arquivo_inteiro(), None);
        assert_eq!(
            c.unidades,
            [
                Unidade { linha: 2, tipo: TipoUnidade::Troca },
                Unidade { linha: 4, tipo: TipoUnidade::Troca },
                Unidade { linha: 15, tipo: TipoUnidade::Remocao },
            ]
        );
    }

    #[test]
    fn cabecalho_sem_contagem() {
        assert_eq!(cabecalho("@@ -1 +1 @@"), Some(Intervalo { antigo: 1, antigo_n: 1, novo: 1, novo_n: 1 }));
        assert_eq!(cabecalho("@@ -0,0 +1,3 @@ fn"), Some(Intervalo { antigo: 0, antigo_n: 0, novo: 1, novo_n: 3 }));
    }

    #[test]
    fn blocos_e_arquivo_novo() {
        let b = blocos_patch(PATCH);
        assert_eq!(b.len(), 1);
        assert!(b[0].texto.starts_with("@@ -1,6 +1,7 @@\n a"));
        assert!(!ler(PATCH, None).arquivo_novo);
        let novo = ler("diff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1 @@\n+x\n", None);
        assert!(novo.arquivo_novo && !novo.arquivo_removido);
        let removido = "diff --git a/n b/n\ndeleted file mode 100644\n--- a/n\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        assert!(ler(removido, None).arquivo_removido);
        assert_eq!(cabecalho_arquivo(PATCH), "diff --git a/x b/x\n--- a/x\n+++ b/x");
    }
}
