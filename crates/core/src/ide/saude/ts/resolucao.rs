//! Para onde vai um import de TS/JS: o `oxc_resolver` sobre um sistema de arquivos virtual, feito só da listagem do
//! projeto e dos textos dos manifestos. O disco não é tocado, e o resultado não muda por haver ou não `node_modules`: os
//! pacotes do projeto (workspaces, `link:` e `file:`) aparecem num `node_modules` de mentira, onde o Node os acharia, e
//! o resto de `node_modules` não existe.
//!
//! **Quem é de fora.** Um nome de pacote que não é do projeto só é `Externa` quando é embutido do Node, ou quando um
//! `package.json` acima de quem importa o declara ou um lockfile acima o diz instalado (`conhecido`), nenhum `paths` do
//! projeto faz dele um apelido e ele não coincide com um módulo do projeto (`coincide_com_caminho`). Todo o resto é
//! dúvida: não há como saber para onde o empacotador o leva. Sob um `tsconfig` que não se leu, nenhum nome é certo.
//!
//! **Só o pacote.** O pacote do projeto cujo manifesto aponta para o build que não se fez não leva a um arquivo, mas
//! diz qual pacote é (`Resolucao::Pacote`). Não vale quando o `exports` não oferece o que se pede (quem entrega é um
//! apelido ou um plugin) nem quando há dúvida sobre qual é o pacote (ver `raiz_do_pacote` e `paths_para_fora`).
//!
//! **A raiz do servidor.** O `/x` de um `import` que o `paths` não leva a um arquivo é procurado onde um empacotador o
//! serviria (`da_raiz_do_servidor`), e não no disco.
use super::super::caminho::{ate_a_raiz, juntar, nome_de, pasta_de, resolver_relativo, sob};
use super::super::leitor::{Leitor, Listagem, Projeto, Resolucao};
use super::fonte::Tipo;
use super::{codigo_ao_lado, instalado, Ts, EXTENSOES};
use super::manifesto::{Manifesto, Padroes};
use oxc_resolver::{
    FileMetadata, FileSystem, Resolution, ResolveError, ResolveOptions, ResolverGeneric, TsConfig, TsconfigDiscovery,
};
use regex::Regex;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Onde o projeto finge estar: o resolvedor só entende caminhos absolutos.
const RAIZ: &str = if cfg!(windows) { "C:\\__saude__" } else { "/__saude__" };

const NAO_LITERAL: &str = "`import()`, `require()` ou `new URL` com um caminho que não é literal";
const POR_PADRAO: &str = "`import.meta.glob` ou `require.context`: quem escolhe os arquivos é o padrão, que não se lê";
const URL_SEM_EXTENSAO: &str = "o `new URL` cita um módulo sem a extensão";
const RELATIVO: &str = "o arquivo importado não está entre os analisados";
const IMPORTS: &str = "o `imports` do package.json não leva a um arquivo";
const DO_PROJETO: &str = "o pacote do projeto não leva a um arquivo (aponta para o build?)";
const APELIDO: &str = "possível apelido do empacotador";
const AMBIGUO: &str = "mais de um pacote do projeto com este nome";
const OUTRO_LUGAR: &str = "o `require` foi criado para resolver de outro lugar";
const NAO_DECLARADO: &str = "pacote não declarado";
const COINCIDE: &str = "pacote declarado e caminho do projeto com o mesmo nome";
const ILEGIVEL: &str = "tsconfig ilegível";

/// Esquemas que nunca são arquivos do projeto.
const ESQUEMAS: [&str; 9] = ["node", "data", "http", "https", "bun", "deno", "npm", "jsr", "cloudflare"];

/// As condições de `exports` e os campos de um pacote, do mais comum ao mais raro. Só o pacote do projeto passa do
/// primeiro: o que aponta para o build (que não há) pode declarar o fonte noutra condição.
const PASSES: [(&[&str], &[&str]); 5] = [
    (&[], &["module", "main"]),
    (&["types"], &["types", "typings", "module", "main"]),
    (&["source"], &["source", "types", "typings", "module", "main"]),
    (&["development"], &["module", "main"]),
    (&["browser"], &["browser", "module", "main"]),
];

#[derive(Default)]
struct Virtual {
    listagem: Option<Listagem>,
    /// Os manifestos, como estão.
    textos: HashMap<String, Arc<str>>,
    /// `pasta/node_modules/nome` → a pasta do pacote do projeto: um link, como o dos workspaces.
    ligacoes: HashMap<String, String>,
    /// O que só há aqui: os `node_modules` e os escopos das ligações.
    pastas: HashSet<String>,
}

impl Virtual {
    fn arquivo(&self, rel: &str) -> bool {
        self.listagem.as_ref().is_some_and(|l| l.arquivos.contains(rel))
    }

    fn pasta(&self, rel: &str) -> bool {
        rel.is_empty() || self.listagem.as_ref().is_some_and(|l| l.pastas.contains_key(rel))
    }

    /// O caminho do projeto que `rel` é: o próprio, ou o de um pacote visto por um `node_modules` de mentira.
    fn real(&self, rel: &str) -> String {
        if self.arquivo(rel) || self.pasta(rel) {
            return rel.to_string();
        }
        // Do último `node_modules` para o primeiro, que é o mais de dentro.
        let mut fim = rel.len();
        while let Some(i) = rel[..fim].rfind("node_modules/") {
            let depois = i + "node_modules/".len();
            let nome = &rel[depois..];
            let pedacos = if nome.starts_with('@') { 2 } else { 1 };
            let tamanho = nome.match_indices('/').nth(pedacos - 1).map_or(nome.len(), |(j, _)| j);
            if let Some(pasta) = self.ligacoes.get(&rel[..depois + tamanho]) {
                let resto = nome[tamanho..].trim_start_matches('/');
                return match resto {
                    "" => pasta.clone(),
                    resto => juntar(pasta, resto),
                };
            }
            fim = i;
        }
        rel.to_string()
    }
}

/// O caminho do projeto de um caminho absoluto, se está dentro dele.
fn relativo(caminho: &Path) -> Option<String> {
    let partes: Option<Vec<&str>> = caminho.strip_prefix(RAIZ).ok()?.components().map(|c| c.as_os_str().to_str()).collect();
    Some(partes?.join("/"))
}

fn absoluto(rel: &str) -> PathBuf {
    let mut caminho = PathBuf::from(RAIZ);
    caminho.extend(rel.split('/').filter(|p| !p.is_empty()));
    caminho
}

#[derive(Clone, Default)]
struct Sistema(Arc<Virtual>);

fn nao_existe() -> io::Error {
    io::ErrorKind::NotFound.into()
}

impl FileSystem for Sistema {
    fn new() -> Self {
        Sistema::default()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let rel = self.0.real(&relativo(path).ok_or_else(nao_existe)?);
        match self.0.textos.get(&rel) {
            Some(texto) => Ok(texto.as_bytes().to_vec()),
            None if !self.0.arquivo(&rel) => Err(nao_existe()),
            // Um `package.json` que não se leu (o de pasta excluída) existe, e não diz nada.
            None if nome_de(&rel) == "package.json" => Ok(b"{}".to_vec()),
            // Um `tsconfig` que não se leu não pode passar por um vazio: o que falta nele é dúvida, e um texto que não é
            // JSON faz o resolvedor dizer qual foi.
            None => Ok(b"?".to_vec()),
        }
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        String::from_utf8(self.read(path)?).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        let rel = relativo(path).ok_or_else(nao_existe)?;
        let real = self.0.real(&rel);
        if self.0.arquivo(&real) {
            Ok(FileMetadata::new(true, false, false))
        } else if self.0.pasta(&real) || self.0.pastas.contains(&rel) {
            Ok(FileMetadata::new(false, true, false))
        } else {
            Err(nao_existe())
        }
    }

    /// O `node_modules/nome` de um pacote do projeto é um link: é da pasta de verdade que valem os caminhos de um
    /// `tsconfig` estendido pelo nome do pacote.
    fn symlink_metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        match relativo(path) {
            Some(rel) if self.0.ligacoes.contains_key(&rel) => Ok(FileMetadata::new(false, false, true)),
            _ => self.metadata(path),
        }
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, ResolveError> {
        let alvo = relativo(path).and_then(|rel| self.0.ligacoes.get(&rel));
        alvo.map(|alvo| absoluto(alvo)).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput).into())
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.metadata(path).map(|_| path.to_path_buf())
    }
}

type Resolvedor = ResolverGeneric<Sistema>;

/// O que um `package.json` diz a quem resolve os imports dos arquivos sob ele.
struct Declarado {
    nome: Option<String>,
    dependencias: HashMap<String, String>,
    /// É a raiz de um workspace ou um pacote dele.
    membro: bool,
    tem_imports: bool,
}

/// Todos os tsconfig e jsconfig do projeto.
#[derive(Default)]
struct Configs {
    /// Os que se leem, por caminho.
    lidos: Vec<(String, Arc<TsConfig>)>,
    /// As pastas dos que não se entendem (o próprio arquivo ou uma base). Uma referência quebrada conta pela pasta
    /// dela, não pela de quem a aponta.
    ilegiveis: HashSet<String>,
}

/// Onde um especificador pode coincidir com o projeto.
#[derive(Default)]
struct Caminhos {
    /// Como um import escreveria cada módulo que acharia, pelo último pedaço, cada um com o arquivo que é o módulo.
    por_fim: HashMap<String, Vec<(String, Arc<str>)>>,
    /// Onde os empacotadores procuram uma pasta, para qualquer arquivo: a raiz, os `src` dos pacotes e os `baseUrl`.
    bases: HashSet<String>,
}

/// O que se monta uma vez por análise: os resolvedores e os pacotes do projeto.
pub(super) struct Indice {
    sistema: Arc<Virtual>,
    /// Para `import` e para `require`, um resolvedor por passe.
    resolvedores: [Vec<Resolvedor>; 2],
    /// Para quando o tsconfig do arquivo não se lê, e para saber o que é embutido do Node.
    sem_tsconfig: [Resolvedor; 2],
    /// Só acha o tsconfig que lista o arquivo. Tem o cache dele: os outros guardam, por arquivo, o que acharam do jeito
    /// deles.
    estrito: Resolvedor,
    /// Lidos no primeiro nome que se resolve: um ilegível muda o que se sabe de todos sob ele.
    configs: OnceLock<Configs>,
    /// Montados na primeira vez que se pergunta se um nome declarado é também um caminho.
    caminhos: OnceLock<Caminhos>,
    /// Os nomes dos arquivos do projeto, fora os instalados: montados no primeiro recurso que falta.
    nomes_de_arquivo: OnceLock<HashSet<String>>,
    /// Os nomes dos pacotes do projeto.
    nomes: HashSet<String>,
    ambiguos: HashSet<String>,
    /// Pasta de cada `package.json` → o que ele diz.
    pacotes: HashMap<String, Declarado>,
    /// Pasta de cada lockfile → os nomes que ele diz instalados (mais de um quando há mais de um lockfile nela).
    lockfiles: HashMap<String, Vec<Arc<HashSet<String>>>>,
}

fn opcoes(tipo: &str, condicoes: &[&str], campos: &[&str]) -> ResolveOptions {
    let textos = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // A implementação antes: a declaração é o alvo só quando não há outro.
    let extensoes = [".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".json", ".d.ts"];
    // O TypeScript deixa escrever `./x.js` para o `./x.ts`.
    let apelidos = [
        (".js", &[".ts", ".tsx", ".js", ".jsx", ".d.ts"][..]),
        (".jsx", &[".tsx", ".jsx"]),
        (".mjs", &[".mts", ".mjs", ".d.mts"]),
        (".cjs", &[".cts", ".cjs", ".d.cts"]),
    ];
    let mut condicoes = textos(condicoes);
    condicoes.extend(textos(&[tipo, "node", "default"]));
    ResolveOptions {
        tsconfig: Some(TsconfigDiscovery::Auto),
        extensions: textos(&extensoes),
        extension_alias: apelidos.iter().map(|&(e, a)| (e.to_string(), textos(a))).collect(),
        condition_names: condicoes,
        main_fields: textos(campos),
        builtin_modules: true,
        node_path: false,
        symlinks: false,
        ..ResolveOptions::default()
    }
}

/// O nome do pacote de um especificador: `None` quando ele é um caminho.
pub(super) fn nome_de_pacote(especificador: &str) -> Option<&str> {
    let caminho = especificador.split(['?', '#']).next().unwrap_or("");
    if caminho.is_empty() || caminho.starts_with(['.', '/']) || especificador.starts_with('#') {
        return None;
    }
    let pedacos = if caminho.starts_with('@') { 2 } else { 1 };
    Some(caminho.match_indices('/').nth(pedacos - 1).map_or(caminho, |(i, _)| &caminho[..i]))
}

/// `!!raw-loader!./x` é a sintaxe de carregadores do webpack: o arquivo é o que vem depois do último `!`.
fn sem_carregadores(especificador: &str) -> &str {
    match especificador.rsplit_once('!') {
        Some((_, recurso)) if !especificador.starts_with(['.', '/']) => recurso,
        _ => especificador,
    }
}

/// O caminho sem o `.d.ts` de uma declaração.
fn sem_declaracao(caminho: &str) -> Option<&str> {
    [".d.ts", ".d.mts", ".d.cts"].iter().find_map(|fim| caminho.strip_suffix(fim))
}

/// Se a versão declarada em `pasta` pode ser a do pacote do projeto em `raiz`: um caminho tem de levar a ele, e o que
/// nomeia outra origem (`npm:`, `catalog:`, `git+…`, `workspace:outro@*`) não diz que é este.
fn pode_ser_dele(pasta: &str, versao: &str, raiz: &str) -> bool {
    if let Some(alvo) = caminho_da_versao(versao) {
        return resolver_relativo(pasta, alvo).as_deref() == Some(raiz);
    }
    match versao.strip_prefix("workspace:") {
        Some(faixa) => !faixa.contains(['@', '/']),
        // Uma faixa de versões não tem nenhum dos dois.
        None => !versao.contains([':', '/']),
    }
}

/// O caminho para onde uma versão declarada aponta: o de `link:`, `file:` e `portal:`, ou o escrito direto (`../x`), que
/// o npm aceita.
fn caminho_da_versao(versao: &str) -> Option<&str> {
    let com_prefixo = ["link:", "file:", "portal:"].iter().find_map(|p| versao.strip_prefix(p));
    com_prefixo.or_else(|| versao.starts_with('.').then_some(versao))
}

/// Se a versão declarada em `pasta` aponta para código daqui: `workspace:`, ou um caminho para dentro do projeto. Um
/// pacote empacotado (`.tgz`) e o que está fora dele são biblioteca.
fn e_daqui(pasta: &str, versao: &str) -> bool {
    let empacotado = |alvo: &str| [".tgz", ".tar.gz", ".tar"].iter().any(|fim| alvo.ends_with(fim));
    let alvo = caminho_da_versao(versao);
    versao.starts_with("workspace:") || alvo.is_some_and(|alvo| !empacotado(alvo) && resolver_relativo(pasta, alvo).is_some())
}

/// O caminho como um import o escreve sem a extensão de código; `None` no que só se importa por inteiro.
fn sem_extensao(arquivo: &str) -> Option<&str> {
    arquivo.rsplit_once('.').filter(|(_, e)| EXTENSOES.contains(e)).map(|(base, _)| base)
}

/// Se o padrão de um `paths` casa o especificador.
fn casa(padrao: &str, especificador: &str) -> bool {
    match padrao.split_once('*') {
        Some((antes, depois)) => {
            especificador.len() >= antes.len() + depois.len() && especificador.starts_with(antes) && especificador.ends_with(depois)
        }
        None => padrao == especificador,
    }
}

/// Se o especificador casa um `paths`, fora o `*`, que casa com tudo.
fn casa_paths(tsconfig: &TsConfig, especificador: &str) -> bool {
    tsconfig.compiler_options.paths.as_ref().is_some_and(|paths| paths.keys().any(|p| p != "*" && casa(p, especificador)))
}

/// Se o especificador casa um `paths`, o `*` incluído: é por qualquer um deles que o resolvedor pode tê-lo levado.
fn casa_algum_paths(tsconfig: &TsConfig, especificador: &str) -> bool {
    tsconfig.compiler_options.paths.as_ref().is_some_and(|paths| paths.keys().any(|p| casa(p, especificador)))
}

/// O especificador sem a consulta e o fragmento (`?raw`, `#x` no fim); o `#` do começo é parte do nome.
pub(super) fn sem_consulta(especificador: &str) -> &str {
    let corte = especificador.char_indices().skip(1).find(|(_, c)| matches!(c, '?' | '#'));
    corte.map_or(especificador, |(i, _)| &especificador[..i])
}

/// A dúvida que um tsconfig traz: `como` é por onde ele levaria o especificador.
fn duvida_do_tsconfig(como: &str, config: &str) -> Resolucao {
    Resolucao::NaoResolvida(format!("{como} de {config}").into())
}

/// Se o `exclude` do tsconfig, ou na falta dele as pastas de saída, tira o arquivo: um padrão tira o que casa e tudo
/// abaixo, e o `*` do `exclude` não pula o que começa por ponto.
fn excluido(tsconfig: &TsConfig, arquivo: &str) -> bool {
    let opcoes = &tsconfig.compiler_options;
    let padroes: Vec<&PathBuf> = match &tsconfig.exclude {
        Some(padroes) => padroes.iter().collect(),
        None => [&opcoes.out_dir, &opcoes.declaration_dir].into_iter().flatten().collect(),
    };
    padroes.into_iter().any(|padrao| {
        // Do que está escrito a partir de fora do projeto não se sabe o que casa.
        let Some(padrao) = relativo(padrao) else { return true };
        let partes = padrao.split('/').filter(|parte| !parte.is_empty()).map(|parte| match parte {
            "**" => "(?:/[^/]+)*".to_string(),
            nome => format!("/{}", regex::escape(nome).replace(r"\*", "[^/]*").replace(r"\?", "[^/]")),
        });
        let regex = Regex::new(&format!("(?i)^{}(?:/|$)", partes.collect::<String>()));
        regex.map_or(true, |regex| regex.is_match(&format!("/{arquivo}")))
    })
}

impl Indice {
    pub(super) fn montar(projeto: &Projeto) -> Indice {
        let listagem = projeto.listagem();
        let mut textos = HashMap::new();
        let mut pacotes = HashMap::new();
        let mut lockfiles: HashMap<String, Vec<Arc<HashSet<String>>>> = HashMap::new();
        // Raiz de cada workspace → os padrões dele, somados os do `package.json` e os do pnpm.
        let mut raizes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (caminho, manifesto) in projeto.manifestos::<Manifesto>() {
            let pasta = pasta_de(caminho).to_string();
            match manifesto {
                Manifesto::Pacote(p) => {
                    textos.insert(caminho.to_string(), p.texto.clone());
                    if !p.workspaces.is_empty() {
                        raizes.entry(pasta.clone()).or_default().extend(p.workspaces.iter().cloned());
                    }
                    let declarado = Declarado { nome: p.nome.clone(), dependencias: p.dependencias.clone(), membro: false, tem_imports: p.tem_imports };
                    pacotes.insert(pasta, declarado);
                }
                Manifesto::Config(texto) => {
                    textos.insert(caminho.to_string(), texto.clone());
                }
                Manifesto::Workspace(padroes) => raizes.entry(pasta).or_default().extend(padroes.iter().cloned()),
                Manifesto::Lockfile(nomes) => lockfiles.entry(pasta).or_default().push(nomes.clone()),
            }
        }

        let mut ligacoes = HashMap::new();
        let (mut nomes, mut ambiguos) = (HashSet::new(), HashSet::new());
        let mut pastas_com_pacote: Vec<String> = pacotes.keys().cloned().collect();
        pastas_com_pacote.sort();
        for (raiz, padroes) in &raizes {
            let padroes = Padroes::novo(padroes.iter().map(String::as_str));
            let membro = |pasta: &str| {
                let resto = if raiz.is_empty() { Some(pasta) } else { pasta.strip_prefix(raiz.as_str()).and_then(|r| r.strip_prefix('/')) };
                pasta == raiz || resto.is_some_and(|resto| !resto.split('/').any(|p| p == "node_modules") && padroes.casa(resto))
            };
            let mut por_nome: BTreeMap<String, Vec<&str>> = BTreeMap::new();
            for pasta in pastas_com_pacote.iter().filter(|p| sob(p, raiz) || *p == raiz) {
                if !membro(pasta) {
                    continue;
                }
                let Some(pacote) = pacotes.get_mut(pasta.as_str()) else { continue };
                pacote.membro = true;
                if let Some(nome) = &pacote.nome {
                    por_nome.entry(nome.clone()).or_default().push(pasta);
                }
            }
            for (nome, pastas) in por_nome {
                nomes.insert(nome.clone());
                match pastas[..] {
                    [pasta] => {
                        ligacoes.insert(juntar(raiz, &format!("node_modules/{nome}")), pasta.to_string());
                    }
                    _ => {
                        ambiguos.insert(nome);
                    }
                }
            }
        }
        // Um caminho na versão (`link:`, `file:`) diz a pasta, com workspace ou sem.
        for (pasta, pacote) in &pacotes {
            for (nome, versao) in &pacote.dependencias {
                let Some(alvo) = caminho_da_versao(versao) else { continue };
                let Some(alvo) = resolver_relativo(pasta, alvo).filter(|alvo| listagem.pastas.contains_key(alvo)) else { continue };
                ligacoes.insert(juntar(pasta, &format!("node_modules/{nome}")), alvo);
                nomes.insert(nome.clone());
            }
        }

        let mut pastas = HashSet::new();
        for chave in ligacoes.keys() {
            pastas.extend(ate_a_raiz(pasta_de(chave)).take_while(|p| nome_de(p) == "node_modules" || p.contains("node_modules/")).map(str::to_string));
        }
        let sistema = Arc::new(Virtual { listagem: Some(listagem), textos, ligacoes, pastas });

        // Os passes compartilham o que o primeiro já leu: só as condições mudam.
        let de_tipo = |tipo: &str| {
            let primeiro = Resolvedor::new_with_file_system(Sistema(sistema.clone()), opcoes(tipo, PASSES[0].0, PASSES[0].1));
            let mut todos: Vec<Resolvedor> = PASSES[1..].iter().map(|(c, m)| primeiro.clone_with_options(opcoes(tipo, c, m))).collect();
            todos.insert(0, primeiro);
            todos
        };
        let sem = |tipo: &str| {
            let opcoes = ResolveOptions { tsconfig: None, ..opcoes(tipo, PASSES[0].0, PASSES[0].1) };
            Resolvedor::new_with_file_system(Sistema(sistema.clone()), opcoes)
        };
        let (resolvedores, sem_tsconfig) = ([de_tipo("import"), de_tipo("require")], [sem("import"), sem("require")]);
        let estrito = ResolveOptions { tsconfig: Some(TsconfigDiscovery::AutoStrict), ..opcoes("import", PASSES[0].0, PASSES[0].1) };
        let estrito = Resolvedor::new_with_file_system(Sistema(sistema.clone()), estrito);
        let (configs, caminhos, nomes_de_arquivo) = (OnceLock::new(), OnceLock::new(), OnceLock::new());
        Indice { sistema, resolvedores, sem_tsconfig, estrito, configs, caminhos, nomes_de_arquivo, nomes, ambiguos, pacotes, lockfiles }
    }

    /// Os arquivos que os tsconfig e jsconfig do projeto estendem ou referenciam, em cadeia, qualquer que seja o nome
    /// deles. O que ainda não se leu não se carrega, mas o erro diz qual é. A busca parte só dos que são manifesto por
    /// si: o que se leu porque outro pediu seguraria a base dele depois de o pedido acabar.
    pub(super) fn configs_alcancadas(&self) -> Vec<String> {
        let resolvedor = &self.resolvedores[0][0];
        let raizes = self.sistema.textos.keys().filter(|c| nome_de(c) != "package.json" && Ts.e_manifesto(c));
        let mut fila: Vec<Arc<TsConfig>> = raizes.filter_map(|c| resolvedor.resolve_tsconfig(absoluto(c)).ok()).collect();
        let (mut vistas, mut achadas) = (HashSet::new(), BTreeSet::new());
        while let Some(config) = fila.pop() {
            let referencias = config.references_resolved.iter().map(|r| r.path());
            let conhecidos = config.extended_paths().iter().map(PathBuf::as_path).chain(referencias);
            for caminho in conhecidos.chain(falhas_de_leitura(&config)) {
                let Some(rel) = self.no_projeto(caminho) else { continue };
                if self.sistema.arquivo(&rel) && !instalado(&rel) {
                    achadas.insert(rel);
                }
            }
            fila.extend(config.references_resolved.iter().filter(|r| vistas.insert(r.path().to_path_buf())).cloned());
        }
        achadas.into_iter().collect()
    }

    /// O caminho do projeto, o de verdade, de um caminho que o resolvedor devolveu.
    fn no_projeto(&self, caminho: &Path) -> Option<String> {
        relativo(caminho).map(|rel| self.sistema.real(&rel))
    }

    pub(super) fn resolver(&self, arquivo: &str, tipo: Tipo, especificador: &str) -> Resolucao {
        match tipo {
            Tipo::NaoLiteral => return Resolucao::NaoResolvida(NAO_LITERAL.into()),
            Tipo::Padrao => return Resolucao::NaoResolvida(POR_PADRAO.into()),
            Tipo::Url => return self.citado_por_url(arquivo, especificador),
            Tipo::Caminho => return self.citado_por_caminho(arquivo, especificador),
            Tipo::CaminhoEmParte => return self.citado_em_parte(arquivo, especificador),
            _ => {}
        }
        // De outro lugar, o que é do projeto pode ser outro arquivo; o de fora continua de fora.
        if tipo == Tipo::RequireDeFora {
            return match self.resolver(arquivo, Tipo::Require, especificador) {
                Resolucao::Interna(_) | Resolucao::Pacote(_) => Resolucao::NaoResolvida(OUTRO_LUGAR.into()),
                outra => outra,
            };
        }
        let especificador = sem_carregadores(especificador);
        let nome = nome_de_pacote(especificador);
        let com_esquema = especificador.split_once(':').is_some_and(|(esquema, _)| ESQUEMAS.contains(&esquema));
        if com_esquema || (nome.is_none() && instalado(especificador)) {
            return Resolucao::Externa;
        }
        // Os `paths` de um tsconfig que não se leu poderiam levar um nome a qualquer lugar do projeto.
        if !especificador.starts_with(['.', '/']) && self.sob_tsconfig_ilegivel(arquivo) && !self.embutido(especificador) {
            return Resolucao::NaoResolvida(ILEGIVEL.into());
        }
        if let Some(alvo) = self.arquivo_do_node(arquivo, especificador) {
            return Resolucao::Interna(alvo);
        }
        // Um `file:` ou `link:` para fora do projeto é o que o Node instala, mesmo com um pacote daqui de mesmo nome.
        if nome.is_some_and(|nome| self.declarado_fora(arquivo, nome)) && !self.apelidado(arquivo, especificador) {
            return Resolucao::Externa;
        }
        // Fora dos workspaces, a versão declarada é a do registro, mesmo com um pacote do projeto de mesmo nome. Só o
        // tsconfig, por um `paths` ou pelo `baseUrl` que leve a um arquivo daqui, vem antes.
        if let Some(nome) = nome.filter(|nome| self.e_do_registro(arquivo, nome)) {
            if !self.apelidado(arquivo, especificador) {
                return self.de_fora(arquivo, nome, especificador);
            }
        }
        let do_projeto = especificador.starts_with('#') || nome.is_some_and(|nome| self.do_projeto(arquivo, nome));
        let oferecido = match self.pelos_passes(arquivo, tipo, especificador, do_projeto) {
            Ok(resolucao) => return resolucao,
            Err(oferecido) => oferecido,
        };
        let da_raiz = matches!(tipo, Tipo::Estatico | Tipo::Dinamico) && especificador.starts_with('/') && !especificador.starts_with("//");
        match da_raiz.then(|| self.da_raiz_do_servidor(arquivo, sem_consulta(especificador))).flatten() {
            Some(alvo) => Resolucao::Interna(alvo),
            None => self.falha(arquivo, especificador, oferecido),
        }
    }

    /// O que o `oxc_resolver` acha, passe a passe; só o que é `do_projeto` tenta o passe seguinte. Quando nenhum decide, o
    /// erro diz se algum foi até um arquivo que falta: o manifesto oferece o que se pede.
    fn pelos_passes(&self, arquivo: &str, tipo: Tipo, especificador: &str, do_projeto: bool) -> Result<Resolucao, bool> {
        let jeito = usize::from(tipo == Tipo::Require);
        let de = absoluto(arquivo);
        let mut oferecido = false;
        let falta = |erro: &ResolveError| !matches!(erro, ResolveError::PackagePathNotExported { .. });
        // O que o resolvedor devolveu, já como resolução; o erro é o que não decidiu.
        let decidir = |resultado: Result<Resolution, ResolveError>| match resultado {
            Ok(achado) => Ok(self.alvo(arquivo, achado.path(), especificador)),
            Err(ResolveError::Builtin { .. }) => Ok(Resolucao::Externa),
            Err(ResolveError::Ignored(_)) => Ok(self.fora(arquivo, especificador)),
            Err(erro) => Err(erro),
        };
        for (passe, resolvedor) in self.resolvedores[jeito].iter().enumerate() {
            match decidir(resolvedor.resolve_file(&de, especificador)) {
                Ok(resolucao) => return Ok(resolucao),
                // Com um tsconfig que não se lê, vale o que se acha sem ele.
                Err(ResolveError::TsconfigLoadFailed { .. } | ResolveError::TsconfigNotFound(_)) if passe == 0 => {
                    let sem = self.sem_tsconfig[jeito].resolve(absoluto(pasta_de(arquivo)), especificador);
                    return decidir(sem).map_err(|erro| falta(&erro));
                }
                Err(erro) if do_projeto => oferecido |= falta(&erro),
                Err(_) => break,
            }
        }
        Err(oferecido)
    }

    /// O `/x` de um import é a partir da raiz que o empacotador serve, que não se sabe: vale o arquivo, como está escrito,
    /// na raiz do projeto, na pasta do pacote de quem importa ou na `public/` dela, que o Vite e parecidos servem na raiz.
    /// Sem nenhum, é dúvida seja qual for a extensão: o `button.css` pode ser o `button.css.ts`.
    fn da_raiz_do_servidor(&self, arquivo: &str, especificador: &str) -> Option<String> {
        let caminho = especificador.trim_start_matches('/');
        let pacote = self.pacote_com_nome(arquivo).unwrap_or("");
        let publica = juntar(pacote, "public");
        let pastas = ["", pacote, publica.as_str()];
        pastas.iter().filter_map(|pasta| resolver_relativo(pasta, caminho)).find(|a| self.sistema.arquivo(a) && !instalado(a))
    }

    /// Se o projeto tem, em qualquer pasta, um arquivo com o nome de um recurso que não se achou, e que o servidor pode
    /// servir de outra raiz. `fim` é "/nome", ou só o fim dele quando um marcador esconde o começo.
    pub(super) fn ha_arquivo_com(&self, fim: &str) -> bool {
        let nomes = self.nomes_de_arquivo.get_or_init(|| {
            let arquivos = self.sistema.listagem.iter().flat_map(|l| l.arquivos.iter());
            arquivos.filter(|a| !instalado(a)).map(|a| nome_de(a).to_string()).collect()
        });
        match fim.strip_prefix('/') {
            Some(nome) => nomes.contains(nome),
            None => nomes.iter().any(|nome| nome.ends_with(fim)),
        }
    }

    /// O arquivo de um `new URL(x, import.meta.url)`. O caminho é de URL, relativo à pasta de quem o escreve (`x` é
    /// `./x`), sem a busca de extensão nem de `index` de um import; num TypeScript, o `x.js` pode ser o `x.ts`. Só o
    /// arquivo que existe é dependência: não o são uma pasta, um endereço ou o que falta (a saída que um script escreve).
    /// A pasta que contém quem a escreve vale como num `path.join`: algo dela se usa (`citado_por_caminho`).
    fn citado_por_url(&self, arquivo: &str, caminho: &str) -> Resolucao {
        let Some(alvo) = resolver_relativo(pasta_de(arquivo), sem_consulta(caminho)) else { return Resolucao::Externa };
        if self.sistema.arquivo(&alvo) && !instalado(&alvo) {
            return Resolucao::Interna(alvo);
        }
        if sob(arquivo, &alvo) && !instalado(&alvo) {
            return Resolucao::CitadaDeDentro(alvo);
        }
        let de_typescript = arquivo.rsplit_once('.').is_some_and(|(_, e)| ["ts", "tsx", "mts", "cts"].contains(&e));
        let fonte = alvo.rsplit_once('.').filter(|_| de_typescript).and_then(|(base, extensao)| {
            let fontes: &[&str] = match extensao {
                "js" => &["ts", "tsx"],
                "jsx" => &["tsx"],
                "mjs" => &["mts"],
                "cjs" => &["cts"],
                _ => &[],
            };
            fontes.iter().map(|e| format!("{base}.{e}")).find(|c| self.sistema.arquivo(c))
        });
        // Um empacotador dá ao worker sem a extensão o arquivo ao lado da pasta.
        let sem_extensao = match self.sistema.pasta(&alvo) {
            true => codigo_ao_lado(sem_consulta(caminho), &alvo, |a| self.sistema.arquivo(a)),
            false => self.existe_como_modulo(&alvo),
        };
        match fonte {
            Some(fonte) => Resolucao::Interna(fonte),
            None if sem_extensao => Resolucao::NaoResolvida(URL_SEM_EXTENSAO.into()),
            None => Resolucao::Externa,
        }
    }

    /// O arquivo ou a pasta de um `path.resolve`/`join` a partir da pasta de quem o escreve. Só o que existe é
    /// dependência, sem busca de extensão nem de `index`: a pasta são os arquivos de código diretos dela, e a que não tem
    /// nenhum é um caminho sem código do outro lado, não uma dúvida. A pasta que contém quem a escreve (a própria ou uma
    /// acima) é a base de outros caminhos (a raiz de um servidor, a do repositório) e não diz que arquivos dela se usam:
    /// não é dependência, mas algum deles se usa, e por isso a coesão dela fica em dúvida.
    fn citado_por_caminho(&self, arquivo: &str, caminho: &str) -> Resolucao {
        let Some(alvo) = resolver_relativo(pasta_de(arquivo), caminho).filter(|alvo| !instalado(alvo)) else { return Resolucao::Externa };
        if self.sistema.arquivo(&alvo) {
            return Resolucao::Interna(alvo);
        }
        if sob(arquivo, &alvo) {
            return Resolucao::CitadaDeDentro(alvo);
        }
        let de_codigo = |nome: &String| nome.rsplit_once('.').is_some_and(|(_, e)| EXTENSOES.contains(&e.to_ascii_lowercase().as_str()));
        let na_pasta = self.sistema.listagem.as_ref().and_then(|l| l.pastas.get(&alvo));
        match na_pasta.is_some_and(|arquivos| arquivos.iter().any(de_codigo)) {
            true => Resolucao::Interna(format!("{alvo}/")),
            false => Resolucao::Externa,
        }
    }

    /// Um caminho de que só se sabe o começo (`path.join(__dirname, nome)`): algo a partir dele se usa. Só fica em dúvida
    /// a coesão da menor pasta que tem quem cita e o começo, porque dali para cima os dois estão no mesmo filho. Um começo
    /// que o projeto não tem (a saída de um build) não leva a nada daqui.
    fn citado_em_parte(&self, arquivo: &str, caminho: &str) -> Resolucao {
        let Some(comeco) = resolver_relativo(pasta_de(arquivo), caminho).filter(|c| !instalado(c)) else { return Resolucao::Externa };
        if !self.sistema.arquivo(&comeco) && !self.sistema.pasta(&comeco) {
            return Resolucao::Externa;
        }
        let pasta = ate_a_raiz(pasta_de(arquivo)).find(|p| comeco == *p || sob(&comeco, p));
        Resolucao::CitadaDeDentro(pasta.unwrap_or("").to_string())
    }

    /// Num JavaScript, o caminho relativo que já é um arquivo, ou a que só falta o `.js`, é o que o Node carrega; só o
    /// TypeScript prefere o `.ts` ao lado.
    fn arquivo_do_node(&self, arquivo: &str, especificador: &str) -> Option<String> {
        let de_javascript = arquivo.rsplit_once('.').is_some_and(|(_, e)| ["js", "jsx", "mjs", "cjs"].contains(&e));
        if !de_javascript || !(especificador.starts_with("./") || especificador.starts_with("../")) {
            return None;
        }
        let exato = resolver_relativo(pasta_de(arquivo), especificador)?;
        [exato.clone(), format!("{exato}.js")].into_iter().find(|c| self.sistema.arquivo(c))
    }

    fn alvo(&self, arquivo: &str, caminho: &Path, especificador: &str) -> Resolucao {
        match relativo(caminho).map(|rel| self.sistema.real(&rel)) {
            Some(rel) if self.sistema.arquivo(&rel) && !instalado(&rel) => {
                // O `paths` só se aplica ao que não é um caminho, e o pacote do projeto não precisa dele.
                let apelido = !especificador.starts_with(['.', '/']) && !nome_de_pacote(especificador).is_some_and(|n| self.do_projeto(arquivo, n));
                if let Some(duvida) = apelido.then(|| self.sem_cobertura(arquivo, especificador)).flatten() {
                    if !self.so_o_ponto_o_tira(arquivo, caminho, especificador) {
                        return duvida;
                    }
                }
                // Quem escreveu o `.d` pediu a declaração.
                let pediu = especificador.ends_with(".d") || sem_declaracao(especificador).is_some();
                let implementacao = (!pediu).then(|| self.implementacao(&rel)).flatten();
                Resolucao::Interna(implementacao.unwrap_or(rel))
            }
            _ => self.fora(arquivo, especificador),
        }
    }

    /// A dúvida quando o alvo veio do `paths` ou do `baseUrl` de um tsconfig que não lista o arquivo, pelas regras do
    /// TypeScript: `files`, `include`, `exclude` e, no JavaScript, `allowJs`. O resolvedor usa o mais próximo mesmo
    /// assim; o alvo dele não é certo.
    fn sem_cobertura(&self, arquivo: &str, especificador: &str) -> Option<Resolucao> {
        let especificador = sem_consulta(especificador);
        let aplicado = self.tsconfig_de(arquivo)?;
        let como = if casa_algum_paths(&aplicado, especificador) {
            "casa com paths"
        } else if aplicado.compiler_options.base_url.is_some() && !especificador.starts_with('#') {
            // Um `#x` vem do `imports` do package.json, não do `baseUrl`.
            "resolve pelo baseUrl"
        } else {
            return None;
        };
        // O estrito só devolve um tsconfig que lista o arquivo, e então ele é o que se aplicou.
        if self.estrito.find_tsconfig(absoluto(arquivo)).ok().flatten().is_some() {
            return None;
        }
        let caminho = relativo(aplicado.path()).map(|rel| self.sistema.real(&rel));
        Some(duvida_do_tsconfig(como, caminho.as_deref().unwrap_or("tsconfig.json")))
    }

    /// A única exceção à cobertura: o TypeScript que o tsconfig mais próximo listaria, não fosse uma pasta que começa por
    /// ponto (`src/app/.well-known`). O `*` do `include` a pula, mas o empacotador compila o que está nela com os `paths`,
    /// de onde o alvo tem de ter vindo. O nome de um módulo do Node é o do Node, e o que não se sabe continua dúvida.
    fn so_o_ponto_o_tira(&self, arquivo: &str, alvo: &Path, especificador: &str) -> bool {
        let especificador = sem_consulta(especificador);
        let de_typescript = arquivo.rsplit_once('.').is_some_and(|(_, e)| ["ts", "tsx", "mts", "cts"].contains(&e));
        if !de_typescript || self.embutido(especificador) {
            return false;
        }
        let configs = ate_a_raiz(pasta_de(arquivo)).flat_map(|p| ["tsconfig.json", "jsconfig.json"].map(|nome| juntar(p, nome)));
        let Some(config) = configs.into_iter().find(|c| self.sistema.arquivo(c)) else { return false };
        // O que se aplicou pode ser um que o mais próximo referencia, e a base que falta pode ter um `exclude`.
        let Some(tsconfig) = self.tsconfig_de(arquivo).filter(|t| t.path() == absoluto(&config) && t.diagnostics().is_empty()) else {
            return false;
        };
        self.listaria_sem_o_ponto(&tsconfig, pasta_de(&config), arquivo)
            && !excluido(&tsconfig, arquivo)
            && self.veio_do_paths(&tsconfig, especificador, alvo)
    }

    /// Se o tsconfig de `pasta` listaria o arquivo com outra letra no lugar do ponto das pastas abaixo dela. A letra não
    /// está em padrão nenhum: só a aceita o `*` ou o `?` que aceitaria o ponto.
    fn listaria_sem_o_ponto(&self, tsconfig: &TsConfig, pasta: &str, arquivo: &str) -> bool {
        let abaixo = arquivo[pasta.len()..].trim_start_matches('/');
        let Some((pastas, nome)) = abaixo.rsplit_once('/') else { return false };
        let sem_ponto = format!("/{pastas}").replace("/.", "/\u{e000}");
        let listado = self.estrito.find_tsconfig(absoluto(&format!("{pasta}{sem_ponto}/{nome}")));
        listado.ok().flatten().is_some_and(|t| t.path() == tsconfig.path())
    }

    /// Se foi um `paths` do tsconfig, e não o `baseUrl` dele nem outro caminho, que levou o especificador ao alvo.
    fn veio_do_paths(&self, tsconfig: &TsConfig, especificador: &str, alvo: &Path) -> bool {
        let mut so_paths = tsconfig.clone();
        so_paths.compiler_options.base_url = None;
        so_paths.resolve_path_alias_or_base_url(especificador).iter().filter_map(|c| relativo(c)).any(|candidato| {
            let achado = self.sem_tsconfig[0].resolve(absoluto(""), &format!("./{candidato}"));
            achado.is_ok_and(|achado| achado.path() == alvo)
        })
    }

    /// O código do módulo que uma declaração só descreve: o arquivo ao lado, ou o `index` da pasta de mesmo nome.
    fn implementacao(&self, declaracao: &str) -> Option<String> {
        let base = sem_declaracao(declaracao)?;
        let ao_lado = EXTENSOES.iter().map(|e| format!("{base}.{e}"));
        let na_pasta = EXTENSOES.iter().map(|e| format!("{base}/index.{e}"));
        ao_lado.chain(na_pasta).find(|c| self.sistema.arquivo(c))
    }

    fn tsconfig_de(&self, arquivo: &str) -> Option<Arc<TsConfig>> {
        self.resolvedores[0][0].find_tsconfig(absoluto(arquivo)).ok().flatten()
    }

    /// Se o tsconfig do arquivo, por um `paths` que casa ou pelo `baseUrl`, leva o especificador a algo do projeto. O
    /// TypeScript procura nos dois antes de procurar em `node_modules`.
    fn apelidado(&self, arquivo: &str, especificador: &str) -> bool {
        self.tsconfig_de(arquivo).is_some_and(|tsconfig| {
            let daqui = |c: &Path| relativo(c).is_some_and(|rel| !instalado(&rel) && self.existe_como_modulo(&rel));
            let pelo_paths = casa_paths(&tsconfig, especificador)
                && tsconfig.resolve_path_alias_or_base_url(especificador).iter().any(|c| daqui(c));
            pelo_paths || tsconfig.compiler_options.base_url.as_ref().is_some_and(|base| daqui(&base.join(especificador)))
        })
    }

    /// Se a dependência declarada para quem importa é um caminho (`file:`, `link:`…) que sai do projeto.
    fn declarado_fora(&self, arquivo: &str, nome: &str) -> bool {
        self.declaracao(arquivo, nome).is_some_and(|(pasta, versao)| {
            caminho_da_versao(versao).is_some_and(|alvo| alvo.starts_with('~') || resolver_relativo(pasta, alvo).is_none())
        })
    }

    /// A pasta do `package.json` mais próximo acima do arquivo, com ou sem `name`: é o escopo do Node, onde estão o
    /// `imports` e as dependências. A fronteira entre pacotes é outra (`define_pacote`).
    fn raiz_de<'a>(&self, arquivo: &'a str) -> Option<&'a str> {
        ate_a_raiz(pasta_de(arquivo)).find(|pasta| self.pacotes.contains_key(*pasta))
    }

    /// A pasta do `package.json` com `name` mais próximo acima do arquivo: o pacote dele, como em `define_pacote`.
    fn pacote_com_nome<'a>(&self, arquivo: &'a str) -> Option<&'a str> {
        ate_a_raiz(pasta_de(arquivo)).find(|p| self.pacotes.get(*p).is_some_and(|p| p.nome.is_some()))
    }

    /// O `package.json` mais próximo acima do arquivo.
    fn pacote_de(&self, arquivo: &str) -> Option<&Declarado> {
        self.raiz_de(arquivo).map(|pasta| &self.pacotes[pasta])
    }

    /// Se a versão que vale para o arquivo é a do registro: a faixa que o `package.json` mais próximo a declarar o nome
    /// escreve, se ele não é de um workspace. Um `package.json` no meio do caminho sem a dependência não muda nenhum dos
    /// dois. O pacote que importa o próprio nome sem o declarar se auto-importa, declare o que declarar quem está acima.
    fn e_do_registro(&self, arquivo: &str, nome: &str) -> bool {
        let local = |v: &str| v.starts_with("workspace:") || caminho_da_versao(v).is_some();
        let auto_import = self.pacote_de(arquivo).is_some_and(|p| p.nome.as_deref() == Some(nome) && !p.dependencias.contains_key(nome));
        !auto_import && self.declaracao(arquivo, nome).is_some_and(|(pasta, versao)| !self.pacotes[pasta].membro && !local(versao))
    }

    /// Se o nome é de um pacote do projeto: de um workspace, ou o do próprio arquivo.
    fn do_projeto(&self, arquivo: &str, nome: &str) -> bool {
        self.nomes.contains(nome) || self.pacote_de(arquivo).is_some_and(|p| p.nome.as_deref() == Some(nome))
    }

    /// A versão do nome no `package.json` mais próximo acima que o declara, e a pasta dele.
    fn declaracao<'a>(&'a self, arquivo: &'a str, nome: &str) -> Option<(&'a str, &'a str)> {
        ate_a_raiz(pasta_de(arquivo)).find_map(|p| Some((p, self.pacotes.get(p)?.dependencias.get(nome)?.as_str())))
    }

    /// Se algum `package.json` acima do arquivo declara o nome: o Node procura a dependência subindo as pastas.
    pub(super) fn declarado(&self, arquivo: &str, nome: &str) -> bool {
        self.declaracao(arquivo, nome).is_some()
    }

    /// Se algum lockfile na pasta do arquivo ou acima diz o nome instalado.
    fn no_lockfile(&self, arquivo: &str, nome: &str) -> bool {
        ate_a_raiz(pasta_de(arquivo)).any(|p| self.lockfiles.get(p).is_some_and(|l| l.iter().any(|nomes| nomes.contains(nome))))
    }

    /// Se o nome é de um pacote que se acha subindo do arquivo: declarado ou instalado. O pacote só de tipos responde
    /// pelo nome que tipa (`@types/x` por `x`, `@types/a__b` por `@a/b`), porque o que se importa dele são os tipos.
    fn conhecido(&self, arquivo: &str, nome: &str) -> bool {
        let tipos = (!nome.starts_with("@types/")).then(|| match nome.strip_prefix('@').and_then(|n| n.split_once('/')) {
            Some((escopo, pacote)) => format!("@types/{escopo}__{pacote}"),
            None => format!("@types/{nome}"),
        });
        let vale = |n: &str| self.declarado(arquivo, n) || self.no_lockfile(arquivo, n);
        vale(nome) || tipos.is_some_and(|t| vale(&t))
    }

    /// O nome do pacote de workspace em que o arquivo está, o mais próximo acima que o tem; `None` fora deles.
    #[cfg(test)]
    pub(super) fn membro_de(&self, arquivo: &str) -> Option<String> {
        ate_a_raiz(pasta_de(arquivo)).filter_map(|pasta| self.pacotes.get(pasta)).find_map(|p| p.nome.clone().filter(|_| p.membro))
    }

    /// Os pares (pacote, dependência) que os `package.json` declaram entre pacotes de workspace.
    #[cfg(test)]
    pub(super) fn declarados_entre_membros(&self) -> std::collections::BTreeSet<(String, String)> {
        let membros: HashSet<&str> = self.pacotes.values().filter(|p| p.membro).filter_map(|p| p.nome.as_deref()).collect();
        let mut pares = std::collections::BTreeSet::new();
        for (pasta, pacote) in self.pacotes.iter().filter(|(_, p)| p.membro) {
            let Some(de) = pacote.nome.as_deref() else { continue };
            for (nome, versao) in &pacote.dependencias {
                let para = match caminho_da_versao(versao).and_then(|alvo| resolver_relativo(pasta, alvo)) {
                    Some(alvo) => self.pacotes.get(&alvo).filter(|p| p.membro).and_then(|p| p.nome.as_deref()),
                    None => membros.get(nome.as_str()).copied(),
                };
                if let Some(para) = para.filter(|para| *para != de) {
                    pares.insert((de.to_string(), para.to_string()));
                }
            }
        }
        pares
    }

    /// O pacote do projeto que o nome é, quando não há dúvida de qual: a pasta com `package.json` que o Node acharia
    /// subindo do arquivo, sem outro de mesmo nome em volta dele e sem versão declarada que diga outra coisa.
    fn raiz_do_pacote(&self, arquivo: &str, nome: &str) -> Option<&str> {
        let ligacao = |pasta: &str| self.sistema.ligacoes.get(&juntar(pasta, &format!("node_modules/{nome}")));
        let raiz = ate_a_raiz(pasta_de(arquivo)).find_map(ligacao)?;
        let em_volta = self.pacote_com_nome(arquivo);
        let homonimo = em_volta.is_some_and(|p| p != raiz && self.pacotes[p].nome.as_deref() == Some(nome));
        let outra_versao = self.declaracao(arquivo, nome).is_some_and(|(pasta, versao)| !pode_ser_dele(pasta, versao, raiz));
        (!homonimo && !outra_versao && self.pacotes.contains_key(raiz)).then_some(raiz.as_str())
    }

    /// Um tsconfig cujo `paths` pode levar o especificador para fora do pacote em `raiz`: se o empacotador o aplica, o
    /// alvo não está nele.
    fn paths_para_fora(&self, especificador: &str, raiz: &str) -> Option<&str> {
        let fora = |c: &PathBuf| relativo(c).is_none_or(|rel| !instalado(&rel) && rel != raiz && !sob(&rel, raiz));
        let desvia = |t: &TsConfig| self.apelida(t, especificador) && t.resolve_path_alias_or_base_url(especificador).iter().any(fora);
        self.configs().lidos.iter().find(|(_, t)| desvia(t)).map(|(caminho, _)| caminho.as_str())
    }

    /// Um nome do projeto que não leva a um arquivo: o pacote, se o manifesto oferece o que se pede e se sabe qual é.
    fn do_pacote(&self, arquivo: &str, nome: &str, especificador: &str, oferecido: bool) -> Resolucao {
        let Some(raiz) = self.raiz_do_pacote(arquivo, nome).filter(|_| oferecido) else {
            return Resolucao::NaoResolvida(DO_PROJETO.into());
        };
        match self.paths_para_fora(sem_consulta(especificador), raiz) {
            Some(config) => duvida_do_tsconfig("casa com paths", config),
            None => Resolucao::Pacote(raiz.to_string()),
        }
    }

    /// O que o resolvedor não achou: algo do projeto que não se sabe onde está, ou um pacote a julgar pela regra de fora.
    /// `oferecido` diz que o manifesto levou a um arquivo que falta.
    fn falha(&self, arquivo: &str, especificador: &str, oferecido: bool) -> Resolucao {
        let duvida = |motivo: &'static str| Resolucao::NaoResolvida(motivo.into());
        // Os tipos de rota que o React Router gera no build a partir do próprio arquivo: sem eles no disco, não há o que
        // ligar.
        if especificador.starts_with("./+types/") {
            return Resolucao::Externa;
        }
        if especificador.starts_with('#') {
            let tem_imports = self.pacote_de(arquivo).is_some_and(|p| p.tem_imports);
            return duvida(if tem_imports { IMPORTS } else { APELIDO });
        }
        let Some(nome) = nome_de_pacote(especificador) else { return duvida(RELATIVO) };
        if self.ambiguos.contains(nome) {
            return duvida(AMBIGUO);
        }
        // Declarado como código daqui e não se achou o arquivo: é do projeto, não biblioteca.
        if self.do_projeto(arquivo, nome) || self.declaracao(arquivo, nome).is_some_and(|(pasta, versao)| e_daqui(pasta, versao)) {
            return self.do_pacote(arquivo, nome, especificador, oferecido);
        }
        self.de_fora(arquivo, nome, especificador)
    }

    /// O que não leva a um arquivo do projeto: um caminho é de biblioteca, e um nome de pacote passa pela regra de fora.
    fn fora(&self, arquivo: &str, especificador: &str) -> Resolucao {
        match nome_de_pacote(especificador) {
            Some(nome) => self.de_fora(arquivo, nome, especificador),
            None => Resolucao::Externa,
        }
    }

    /// Se o especificador é um módulo do próprio Node.
    fn embutido(&self, especificador: &str) -> bool {
        matches!(self.sem_tsconfig[0].resolve(absoluto(""), especificador), Err(ResolveError::Builtin { .. }))
    }

    /// A regra de fora para um nome de pacote que não é do projeto: ver o topo do módulo.
    fn de_fora(&self, arquivo: &str, nome: &str, especificador: &str) -> Resolucao {
        if self.embutido(especificador) {
            return Resolucao::Externa;
        }
        let especificador = sem_consulta(especificador);
        let motivo = if let Some(config) = self.paths_que_casa(arquivo, especificador) {
            return duvida_do_tsconfig("casa com paths", config);
        } else if !self.conhecido(arquivo, nome) {
            NAO_DECLARADO
        } else if self.coincide_com_caminho(arquivo, especificador) {
            COINCIDE
        } else {
            return Resolucao::Externa;
        };
        Resolucao::NaoResolvida(motivo.into())
    }

    fn configs(&self) -> &Configs {
        self.configs.get_or_init(|| {
            let mut caminhos: Vec<&String> = self.sistema.textos.keys().filter(|c| nome_de(c) != "package.json").collect();
            caminhos.sort();
            let mut configs = Configs::default();
            // Os que perdem opções (o próprio arquivo ou uma base não se lê) e os que alguém referencia.
            let (mut quebrados, mut referenciados) = (Vec::new(), HashSet::new());
            for caminho in caminhos {
                match self.resolvedores[0][0].resolve_tsconfig(absoluto(caminho)) {
                    Ok(config) => {
                        referenciados.extend(config.references_resolved.iter().filter_map(|r| self.no_projeto(r.path())));
                        for falha in falhas_de_leitura(&config) {
                            // A base está entre os estendidos; o que não está é uma referência.
                            if config.extended_paths().iter().any(|base| base.as_path() == falha) {
                                quebrados.push(caminho.clone());
                            } else if let Some(referencia) = self.no_projeto(falha) {
                                configs.ilegiveis.insert(pasta_de(&referencia).to_string());
                            }
                        }
                        configs.lidos.push((caminho.clone(), config));
                    }
                    Err(ResolveError::TsconfigLoadFailed { .. }) => quebrados.push(caminho.clone()),
                    Err(_) => {}
                }
            }
            // A base com outro nome não é um tsconfig por si: conta por quem a estende, a não ser que a referenciem.
            for caminho in quebrados {
                let nome = nome_de(&caminho);
                if nome.contains("tsconfig") || nome.starts_with("jsconfig") || referenciados.contains(&caminho) {
                    configs.ilegiveis.insert(pasta_de(&caminho).to_string());
                }
            }
            configs
        })
    }

    /// Se o arquivo está na pasta, ou abaixo dela, de um tsconfig ou jsconfig que não se entende.
    fn sob_tsconfig_ilegivel(&self, arquivo: &str) -> bool {
        let ilegiveis = &self.configs().ilegiveis;
        ate_a_raiz(pasta_de(arquivo)).any(|pasta| ilegiveis.contains(pasta))
    }

    /// O tsconfig do projeto, qualquer um, cujo `paths` faz do especificador um apelido; havendo mais de um, o do
    /// próprio arquivo, ou o mais perto dele. O `include` e o `exclude` não contam: o empacotador pode aplicar o apelido
    /// assim mesmo.
    fn paths_que_casa(&self, arquivo: &str, especificador: &str) -> Option<&str> {
        let casam = self.configs().lidos.iter().filter(|(_, t)| self.apelida(t, especificador));
        let do_arquivo = self.tsconfig_de(arquivo).and_then(|t| relativo(t.path()).map(|rel| self.sistema.real(&rel)));
        casam
            .min_by_key(|(caminho, _)| {
                let pasta = pasta_de(caminho);
                (do_arquivo.as_ref() != Some(caminho), Reverse(sob(arquivo, pasta).then_some(pasta.len())), caminho)
            })
            .map(|(caminho, _)| caminho.as_str())
    }

    /// Se o `paths` do tsconfig faz do especificador um apelido. O que só aponta para o `node_modules` diz que é a
    /// biblioteca, e o `*`, que casa com tudo, só conta quando há algo do projeto onde ele procura.
    fn apelida(&self, tsconfig: &TsConfig, especificador: &str) -> bool {
        if casa_paths(tsconfig, especificador) {
            let biblioteca = |c: &PathBuf| c.components().any(|p| p.as_os_str() == "node_modules");
            return !tsconfig.resolve_path_alias_or_base_url(especificador).iter().all(biblioteca);
        }
        casa_algum_paths(tsconfig, especificador) && self.existe_onde_procura(tsconfig, especificador)
    }

    fn caminhos(&self) -> &Caminhos {
        self.caminhos.get_or_init(|| {
            let mut caminhos = Caminhos::default();
            let Some(listagem) = &self.sistema.listagem else { return caminhos };
            let por_fim = &mut caminhos.por_fim;
            // A declaração só descreve um módulo: não é um que o import carregue.
            for arquivo in listagem.arquivos.iter().filter(|a| !instalado(a) && sem_declaracao(a).is_none()) {
                let de: Arc<str> = arquivo.as_str().into();
                let mut anotar = |escrito: &str| por_fim.entry(nome_de(escrito).to_string()).or_default().push((escrito.to_string(), de.clone()));
                anotar(arquivo);
                let Some(sem) = sem_extensao(arquivo) else { continue };
                anotar(sem);
                // Um `index` também se importa pela pasta. A de um pacote, não: ele se importa pelo nome dele, e
                // `packages/x` não faz do `x` publicado um caminho do projeto.
                if nome_de(sem) == "index" && !self.pacotes.contains_key(pasta_de(sem)) {
                    anotar(pasta_de(sem));
                }
            }
            let dos_pacotes = self.pacotes.keys().map(|p| juntar(p, "src"));
            let dos_configs = self.configs().lidos.iter().filter_map(|(_, t)| relativo(t.compiler_options.base_url.as_deref()?));
            caminhos.bases = [String::new(), "src".to_string()].into_iter().chain(dos_pacotes).chain(dos_configs).collect();
            caminhos
        })
    }

    /// Se o nome declarado também é um módulo do projeto: um arquivo que o import acharia, escrito por inteiro, sem a
    /// extensão de código ou pela pasta do `index`. Nem uma declaração (`vitest.d.ts`) nem um nome com outro pedaço no
    /// meio (`vitest.config.mts`) é o `vitest`. Com um caminho dentro do pacote (`core/c`), ele conta onde estiver
    /// (`src/app/core/c.ts`), porque um apelido do empacotador, que não se lê, pode levar a qualquer pasta. O nome
    /// sozinho é homônimo de muito arquivo sem relação (`esbuild` e `plugins/esbuild.ts`): só conta onde os
    /// empacotadores procuram, que são as `bases`, a pasta do pacote e os `src` acima do arquivo. Quem importa fica fora:
    /// um arquivo não importa a si mesmo, e o `hono.ts` que importa `hono` quer o pacote.
    fn coincide_com_caminho(&self, arquivo: &str, especificador: &str) -> bool {
        let caminho = especificador.trim_end_matches('/');
        // No pacote com escopo, `@org/ui` é o nome sozinho.
        let dentro_do_pacote = nome_de_pacote(caminho) != Some(caminho);
        // Como no TypeScript, `./x.js` pode ser o `./x.ts`.
        let sem_js = [".js", ".jsx", ".mjs", ".cjs"].iter().find_map(|e| caminho.strip_suffix(e));
        let pacote = self.raiz_de(arquivo).unwrap_or("");
        let caminhos = self.caminhos();
        let procurada = |base: &str| base == pacote || caminhos.bases.contains(base) || (nome_de(base) == "src" && sob(arquivo, base));
        [Some(caminho), sem_js].into_iter().flatten().any(|escrito| {
            caminhos.por_fim.get(nome_de(escrito)).is_some_and(|achados| {
                achados.iter().filter(|(_, de)| de.as_ref() != arquivo).any(|(achado, _)| {
                    // O fim do caminho, em pastas inteiras.
                    let antes = achado.strip_suffix(escrito).filter(|antes| antes.is_empty() || antes.ends_with('/'));
                    antes.is_some_and(|antes| dentro_do_pacote || procurada(antes.trim_end_matches('/')))
                })
            })
        })
    }

    /// Se há uma pasta ou um arquivo no caminho, escrito com ou sem a extensão de código.
    fn existe_como_modulo(&self, rel: &str) -> bool {
        let extensoes = EXTENSOES.iter().copied().chain(["d.ts", "json"]);
        self.sistema.pasta(rel) || self.sistema.arquivo(rel) || extensoes.into_iter().any(|e| self.sistema.arquivo(&format!("{rel}.{e}")))
    }

    /// Se o primeiro pedaço do especificador é uma pasta ou um arquivo de código onde o `paths` `*` manda procurar.
    fn existe_onde_procura(&self, tsconfig: &TsConfig, especificador: &str) -> bool {
        let primeiro = especificador.split('/').next().unwrap_or(especificador);
        let candidatos = tsconfig.resolve_path_alias_or_base_url(primeiro);
        candidatos.iter().filter_map(|c| relativo(c)).any(|rel| !rel.is_empty() && !instalado(&rel) && self.existe_como_modulo(&rel))
    }
}

/// O que não se leu ao carregar o tsconfig: uma base (ou a base dela) ou uma referência dele. A que não existe, como a
/// de um pacote não instalado, não é isto.
fn falhas_de_leitura(tsconfig: &TsConfig) -> impl Iterator<Item = &Path> {
    tsconfig.diagnostics().iter().filter_map(|d| match &d.error {
        ResolveError::TsconfigLoadFailed { path, .. } => Some(path.as_path()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nome_do_pacote_de_um_especificador() {
        let casos = [("a", Some("a")), ("a/b/c", Some("a")), ("@e/a/b", Some("@e/a")), ("a?raw", Some("a")), ("./a", None), ("/a", None), ("#a", None), ("..", None)];
        for (especificador, nome) in casos {
            assert_eq!(nome_de_pacote(especificador), nome, "{especificador}");
        }
    }
}
