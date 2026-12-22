//! O assunto de um grupo de coesão (`medidas`), pelo nome dos itens. Os imports sozinhos acusavam demais: a lista que abre
//! o formulário pelo nome do modal, ou pela rota, não o importa. Por isso, depois deles, os grupos de nome em comum são um
//! só, e o grupo sem nome em comum não conta: a rota não sabe dizer o assunto dele. Isto só tira grupos.
use super::caminho::nome_de;
use super::medidas::{nome_base, separar, unir};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// As palavras que dizem o papel de um arquivo, e não o assunto, já com o plural reduzido (`reduzir`). As de até
/// `LETRAS_DEMAIS` letras já saem pelo tamanho.
const GENERICAS: [&str; 21] = [
    "and", "common", "component", "const", "constant", "for", "get", "helper", "index", "lib", "main", "mod", "page", "set",
    "shared", "spec", "test", "the", "type", "use", "util",
];

/// Até este tamanho a palavra não diz nada (`to`, `id`, `db`).
const LETRAS_DEMAIS: usize = 2;

/// Por que uma pasta com dois ou mais grupos pelos imports não é acusada.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Calada {
    /// O nome em comum juntou os grupos num só.
    NomeEmComum,
    /// Sobraram dois ou mais, e menos de dois deles têm nome em comum entre os próprios arquivos.
    SemMarca,
}

/// O que sobra dos grupos dos imports depois do nome.
pub(super) struct Assuntos {
    /// Os grupos que contam, cada um com os itens e as marcas, da mais frequente à menos.
    pub grupos: Vec<(Vec<usize>, Vec<String>)>,
    /// Os itens dos grupos sem marca.
    pub sem_marca: Vec<usize>,
    pub calada: Option<Calada>,
}

/// As palavras de um grupo: em quantos dos seus itens cada uma está, e quais o marcam.
#[derive(Default)]
struct Nomes {
    itens: usize,
    em: BTreeMap<String, usize>,
    marcas: BTreeSet<String>,
}

/// `grupos` são os dos imports, com itens como índices. `formados` são eles antes das páginas: as marcas se procuram em
/// cada um dali, para a página só unir e nunca criar um assunto. `nome` dá o caminho e se é pasta, e só dos itens que
/// contam e fazem parte de um grupo formado.
pub(super) fn juntar<'a>(
    grupos: Vec<Vec<usize>>,
    formados: &[Vec<usize>],
    nome: impl Fn(usize) -> Option<(&'a str, bool)>,
) -> Assuntos {
    let grupo_de: HashMap<usize, usize> = grupos.iter().enumerate().flat_map(|(g, itens)| itens.iter().map(move |&i| (i, g))).collect();
    let mut nomes: Vec<Nomes> = grupos.iter().map(|_| Nomes::default()).collect();
    // Como cada palavra se mostra: a forma mais curta que os nomes têm (`schedule`, e não `schedules`).
    let mut formas: HashMap<String, String> = HashMap::new();
    for formado in formados {
        // Por nome-base: `Foo.ts` e `foo/` são um item só.
        let mut itens: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut grupo = None;
        for (i, caminho, pasta) in formado.iter().filter_map(|&i| nome(i).map(|(caminho, pasta)| (i, caminho, pasta))) {
            grupo = grupo_de.get(&i);
            let dele = itens.entry(nome_base(caminho)).or_default();
            for (chave, forma) in palavras(caminho, pasta) {
                let mostrada = formas.entry(chave.clone()).or_insert_with(|| forma.clone());
                if (forma.len(), &forma) < (mostrada.len(), mostrada) {
                    *mostrada = forma;
                }
                dele.insert(chave);
            }
        }
        let Some(&grupo) = grupo else { continue };
        let mut em: BTreeMap<&String, usize> = BTreeMap::new();
        for palavra in itens.values().flatten() {
            *em.entry(palavra).or_default() += 1;
        }
        let dele = &mut nomes[grupo];
        dele.itens += itens.len();
        for (palavra, quantos) in em {
            *dele.em.entry(palavra.clone()).or_default() += quantos;
            // Marca: em dois ou mais itens e em pelo menos um terço deles.
            if quantos >= 2 && quantos * 3 >= itens.len() {
                dele.marcas.insert(palavra.clone());
            }
        }
    }

    // O mesmo assunto: uma marca de um grupo está em dois ou mais itens do outro.
    let tem = |a: &Nomes, b: &Nomes| a.marcas.iter().any(|marca| b.em.get(marca).is_some_and(|&n| n >= 2));
    let mut acima: Vec<usize> = (0..grupos.len()).collect();
    for a in 0..grupos.len() {
        for b in 0..a {
            if tem(&nomes[a], &nomes[b]) || tem(&nomes[b], &nomes[a]) {
                unir(&mut acima, a, b);
            }
        }
    }

    let classes = separar(&mut acima);
    let (havia, unidos) = (grupos.len(), classes.len());
    let (mut com_marca, mut sem_marca) = (Vec::new(), Vec::new());
    for classe in classes {
        let itens: Vec<usize> = classe.iter().flat_map(|&g| grupos[g].iter().copied()).collect();
        let marcas: BTreeSet<&String> = classe.iter().flat_map(|&g| &nomes[g].marcas).collect();
        if marcas.is_empty() {
            sem_marca.extend(itens);
            continue;
        }
        let em = |palavra: &String| classe.iter().filter_map(|&g| nomes[g].em.get(palavra)).sum::<usize>();
        let mut marcas: Vec<(usize, &String)> = marcas.into_iter().map(|p| (em(p), &formas[p])).collect();
        marcas.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        com_marca.push((itens, marcas.into_iter().map(|(_, forma)| forma.clone()).collect()));
    }
    let calada = (havia > 1 && com_marca.len() < 2).then_some(if unidos < 2 { Calada::NomeEmComum } else { Calada::SemMarca });
    Assuntos { grupos: com_marca, sem_marca, calada }
}

/// As palavras do nome de um item, cada uma como (chave para comparar, como se mostra). O nome do arquivo vai até o
/// primeiro ponto, e o da subpasta é inteiro. Saem as curtas e as genéricas.
fn palavras(caminho: &str, pasta: bool) -> impl Iterator<Item = (String, String)> {
    let nome = nome_de(caminho);
    let nome = match pasta || nome.starts_with('.') {
        true => nome,
        false => nome.split('.').next().unwrap_or(nome),
    };
    separar_palavras(nome).into_iter().filter_map(|forma| {
        let chave = reduzir(&forma);
        (chave.chars().count() > LETRAS_DEMAIS && !GENERICAS.contains(&chave.as_str())).then_some((chave, forma))
    })
}

/// Separa pelo que não é letra e pela troca de caixa (`camelCase`, `PascalCase`, `HTMLParser`, `userIDs`), em minúsculas e
/// sem acento.
fn separar_palavras(nome: &str) -> Vec<String> {
    // O acento solto, como o macOS grava o nome, não separa a palavra.
    let letras: Vec<char> = nome.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let mut palavras = vec![String::new()];
    for (i, &c) in letras.iter().enumerate() {
        let antes = i.checked_sub(1).map(|i| letras[i]);
        let depois = |k: usize| letras.get(i + k).copied().unwrap_or(' ');
        // Na sigla seguida de palavra, a última maiúsculas já é dela (`HTMLParser`); o `s` sozinho é o plural da sigla.
        let fim_de_sigla = depois(1).is_lowercase() && !(depois(1) == 's' && !depois(2).is_lowercase());
        let comeca = c.is_uppercase() && antes.is_some_and(|a| a.is_lowercase() || (a.is_uppercase() && fim_de_sigla));
        if comeca || !c.is_alphabetic() {
            palavras.push(String::new());
        }
        if c.is_alphabetic() {
            // `push` não falha: há sempre uma palavra aberta.
            palavras.last_mut().into_iter().for_each(|p| p.extend(c.to_lowercase().map(sem_acento)));
        }
    }
    palavras.retain(|p| !p.is_empty());
    palavras
}

/// A letra minúscula sem o acento, nas do alfabeto latino que aparecem em nome de arquivo.
fn sem_acento(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ý' | 'ÿ' => 'y',
        _ => c,
    }
}

/// O plural simples reduzido. Serve só para comparar, por isso não precisa ser uma palavra: `movie` e `movies` dão `movy`.
fn reduzir(palavra: &str) -> String {
    if let Some(raiz) = palavra.strip_suffix("ies").or_else(|| palavra.strip_suffix("ie")) {
        return format!("{raiz}y");
    }
    match palavra.strip_suffix('s') {
        Some(singular) if !singular.ends_with('s') => singular.to_string(),
        _ => palavra.to_string(),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn as_palavras_do_nome() {
        // (caminho, se é pasta, as palavras como se mostram)
        for (caminho, pasta, esperado) in [
            ("m/BalanceForecast.tsx", false, "balance forecast"),
            ("m/useBankSync.ts", false, "bank sync"),
            ("m/schedule-edit_utils.ts", false, "schedule edit"),
            ("m/HTMLParser.ts", false, "html parser"),
            ("m/parseURLs.ts", false, "parse urls"),
            ("m/userIDs.ts", false, "user"),
            ("m/Manage2FA.ts", false, "manage"),
            ("m/base64Encoder.ts", false, "base encoder"),
            ("m/SessãoUsuário.ts", false, "sessao usuario"),
            // O acento solto, como o macOS grava.
            ("m/Sessa\u{303}oAtiva.ts", false, "sessao ativa"),
            // O arquivo vai até o primeiro ponto; a subpasta é o nome dela, inteiro.
            ("m/pedido.service.ts", false, "pedido"),
            ("m/app.config", true, "app config"),
            (".eslintrc.js", false, "eslintrc"),
            // As curtas e as genéricas, também no plural.
            ("m/index.tsx", false, ""),
            ("m/useGetSet.ts", false, ""),
            ("m/page-types.ts", false, ""),
            ("m/ui_lib.helpers.ts", false, ""),
            ("m/utils", true, ""),
        ] {
            let achadas: Vec<String> = palavras(caminho, pasta).map(|(_, forma)| forma).collect();
            assert_eq!(achadas.join(" "), esperado, "{caminho}");
        }
    }

    #[test]
    fn o_plural_simples_e_a_mesma_palavra() {
        for (um, varios) in [("schedule", "schedules"), ("category", "categories"), ("pedido", "pedidos"), ("movie", "movies")] {
            assert_eq!(reduzir(um), reduzir(varios), "{um}");
        }
        assert_ne!(reduzir("class"), reduzir("clas"));
        assert_eq!(reduzir("css"), "css");
    }

    /// Os grupos dados pelos nomes dos itens, sem páginas: os que contam, cada um com os nomes em ordem e as marcas.
    fn juntados(grupos: &[&[&str]]) -> (Vec<(Vec<String>, String)>, Option<Calada>) {
        let todos: Vec<&str> = grupos.iter().flat_map(|g| g.iter().copied()).collect();
        let mut proximo = 0..;
        let indices: Vec<Vec<usize>> = grupos.iter().map(|g| proximo.by_ref().take(g.len()).collect()).collect();
        let a = juntar(indices.clone(), &indices, |i| Some((todos[i], todos[i].ends_with('/'))));
        let mut achados: Vec<(Vec<String>, String)> = a
            .grupos
            .into_iter()
            .map(|(itens, marcas)| {
                let mut itens: Vec<String> = itens.into_iter().map(|i| todos[i].to_string()).collect();
                itens.sort();
                (itens, marcas.join(" "))
            })
            .collect();
        achados.sort();
        (achados, a.calada)
    }

    fn marcas(grupo: &[&str]) -> String {
        juntados(&[grupo]).0.into_iter().map(|g| g.1).collect()
    }

    #[test]
    fn marca_e_a_palavra_em_dois_ou_mais_itens_e_em_um_terco_deles() {
        // Os nomes de duas letras não têm palavra: só fazem número.
        assert_eq!(marcas(&["pedidoXa", "pedidoXb", "cc", "dd", "ee", "ff"]), "pedido", "2 de 6 é um terço");
        assert_eq!(marcas(&["pedidoXa", "pedidoXb", "cc", "dd", "ee", "ff", "gg"]), "", "2 de 7 não é");
        assert_eq!(marcas(&["pedido", "cc", "dd"]), "", "um item só não marca, mesmo sendo um terço");
        assert_eq!(marcas(&["pedidoPedido", "cc", "dd"]), "", "nem a palavra repetida no nome dele");
        // `Foo.ts` e a pasta `foo/` são um item.
        assert_eq!(marcas(&["perfil.ts", "perfil/", "cc", "dd"]), "");
        // Da mais frequente à menos, empate pela palavra, na forma mais curta que se leu.
        let grupo = ["rotaPrazoEnvioPedidos", "pedidoEnvioPrazoRota", "pedidos"];
        assert_eq!(marcas(&grupo), "pedido envio prazo rota");
    }

    #[test]
    fn a_marca_de_um_em_dois_itens_do_outro_junta_os_dois() {
        let pedidos: &[&str] = &["pedido", "pedidoItem", "pedidoTotal"];
        // Em um item do outro, não junta; em dois, sim, mesmo não sendo marca dele (2 de 7).
        let (um, _) = juntados(&[pedidos, &["envio", "envioPedido", "envioRota"]]);
        assert_eq!(um.iter().map(|g| g.1.as_str()).collect::<Vec<_>>(), ["envio", "pedido"]);
        let dois = &["envio", "envioPedido", "envioRota", "envioPrazoPedido", "envioTaxa", "envioHora", "envioDia"];
        let (juntos, calada) = juntados(&[pedidos, dois]);
        assert_eq!((juntos.len(), juntos[0].1.as_str(), calada), (1, "envio pedido", Some(Calada::NomeEmComum)));
        // O que junta pode vir por um terceiro.
        let (juntos, _) = juntados(&[pedidos, &["cupom", "cupomPedido", "cupomPedidoValor"], &["taxa", "taxaCupom", "taxaCupomDia"]]);
        assert_eq!(juntos.len(), 1);
    }

    #[test]
    fn o_grupo_sem_marca_nao_conta() {
        let marcado: &[&str] = &["pedido", "pedidoItem", "pedidoTotal"];
        let outro: &[&str] = &["usuario", "usuarioPerfil", "usuarioSessao"];
        let solto: &[&str] = &["data", "moeda", "texto"];
        let (grupos, calada) = juntados(&[marcado, solto]);
        assert_eq!((grupos.len(), calada), (1, Some(Calada::SemMarca)));
        let (grupos, calada) = juntados(&[marcado, solto, outro]);
        assert_eq!((grupos.len(), calada), (2, None));
        let (grupos, calada) = juntados(&[solto, &["cep", "frete", "prazo"]]);
        assert_eq!((grupos.len(), calada), (0, Some(Calada::SemMarca)));
        // Um grupo só nunca é "calado": não havia o que acusar.
        assert_eq!(juntados(&[solto]).1, None);
    }

    #[test]
    fn a_ordem_dos_grupos_e_dos_itens_nao_muda_nada() {
        let grupos: [&[&str]; 4] = [
            &["pedido", "pedidoItem", "pedidoTotal"],
            &["envio", "envioPedido", "envioPedidoRota"],
            &["usuario", "usuarioPerfil", "usuarios"],
            &["data", "moeda", "texto"],
        ];
        let esperado = juntados(&grupos);
        for volta in 0..grupos.len() {
            let mut outros: Vec<Vec<&str>> = grupos.iter().map(|g| g.to_vec()).collect();
            outros.rotate_left(volta);
            outros.iter_mut().for_each(|g| g.reverse());
            let outros: Vec<&[&str]> = outros.iter().map(Vec::as_slice).collect();
            assert_eq!(juntados(&outros), esperado, "{volta}");
        }
    }
}
