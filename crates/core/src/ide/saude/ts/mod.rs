//! O leitor de TypeScript e JavaScript. Depender é carregar como código: `import`, `export … from`, `require()`,
//! `import()`, `require.resolve` e `new URL(…, import.meta.url)`, resolvidos até um arquivo pelo `oxc_resolver` (ESM,
//! CommonJS, `exports`, `tsconfig` e os pacotes do próprio projeto). Os dois últimos só contam quando levam a código, e o
//! mesmo vale para o `require` e o `import()` de um caminho montado (`require(path.resolve(__dirname, "./x.js"))`).
//!
//! O caminho escrito em texto não é dependência. São dele o `path.resolve`/`join` a partir da pasta do arquivo (ou de uma
//! `const` que a guarda), com o resto em textos fixos, escritos no lugar ou guardados em `const`, e o `new URL` e o
//! `require.resolve` que só se leem (`readFile`, `chdir`; o `new URL` também pela `const` que o guarda) ou levam a
//! não-código: apenas ligam os arquivos na coesão, como o que uma página cita (`Leitor::so_liga`). O que leva a uma pasta em volta do próprio arquivo, ou que só se sabe em
//! parte (`path.join(__dirname, nome)`), só deixa a coesão de uma pasta sem avaliar. A leitura é do `tree-sitter`:
//! comentário e string não são código.
//!
//! **Até onde vai a garantia.** Não há o compilador nem a configuração do empacotador (`vite.config`, `webpack.config`): um
//! apelido só dali vira import não resolvido, o que tira a coesão das pastas acima e não acusa nada. A exceção é o apelido
//! que usa o nome de um pacote declarado ou instalado para um caminho que não o repete (`tema/x` para `src/app/core/x`), o
//! nome sozinho para um arquivo fora de onde se procura (`tema` para `src/app/tema.ts`) ou para uma pasta sem `index`:
//! passa por biblioteca (a regra está no topo de `resolucao`). Um tsconfig referenciado que não se lê só põe em dúvida a
//! pasta dele, mesmo que cobrisse outra.
//! O `import.meta.glob`, o `require.context` e o caminho não literal são dúvida, e os componentes (`.vue`, `.svelte`…),
//! que não se leem, tiram a coesão das pastas até a raiz. O HTML é lido e só une o que cita (`html`). Não se veem
//! `jest.mock`, as `/// <reference>` nem o caminho montado fora daquelas formas (concatenação, `path.posix.join`, `let`,
//! a constante de outro arquivo, um template solto que não sobe): a dependência que só passa por eles se perde. Na
//! conascência, um nome que vem por um valor (`const g = f`) não tem destino certo, e um método sobre um valor não conta.
mod fonte;
mod html;
mod lockfile;
mod manifesto;
#[cfg(test)]
mod projeto_real;
mod resolucao;
#[cfg(test)]
mod testes;
#[cfg(test)]
mod testes_html;

use super::caminho::{nome_de, pasta_de, sob};
use super::extensao;
use super::funcoes::Gramatica;
use super::leitor::{Extraido, ImportBruto, Leitor, Ligacao, Oferta, Ponto, Preparado, Projeto, Resolucao, TETO_DO_CODIGO};
use crate::ide::files;
use fonte::{Chamada, Destino, Exportado, Fonte, Marca, Tipo};
use manifesto::Manifesto;
use resolucao::{sem_consulta, Indice};
use std::collections::HashSet;
use std::sync::Arc;
use tree_sitter::Node;

pub(super) struct Ts;

const EXTENSOES: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Até quantos bytes se lê um JavaScript. O que passa disso é quase sempre um pacote montado, como o Yarn que o projeto
/// guarda em `.yarn/releases`: leva segundos para ler e não tem dentro nenhuma dependência do projeto.
const TETO_DO_JS: u64 = 1024 * 1024;

/// O que embute código ou um `<script src>` e não se lê. Os modelos de servidor (`ejs`, `pug`, `php`) ficam fora, porque o que citam
/// são endereços, e o Markdown também, ou quase toda pasta com um README ficaria sem avaliação.
const CITAM_SEM_LER: [&str; 8] = ["xhtml", "vue", "svelte", "astro", "mdx", "marko", "gjs", "gts"];

/// Extensões do que não é código (`e_recurso`). A lista é fechada: em `./app.module`, o que vem depois do ponto não é
/// extensão, e o arquivo é código.
const RECURSOS: [&str; 33] = [
    "css", "scss", "sass", "less", "styl", "pcss", "svg", "ico", "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp",
    "woff", "woff2", "ttf", "otf", "eot", "mp3", "mp4", "webm", "ogg", "wav", "pdf", "txt", "xml", "md", "json",
    "webmanifest", "wasm", "map",
];

impl Leitor for Ts {
    fn extensoes(&self) -> &'static [&'static str] {
        &EXTENSOES
    }

    fn manifestos(&self) -> &'static [&'static str] {
        &["package.json", "tsconfig.json", "jsconfig.json", "pnpm-workspace.yaml", "lerna.json"]
    }

    /// Os `tsconfig` têm nomes livres (`tsconfig.app.json`, `base.tsconfig.json`, `typescript-config/base.json`). O que
    /// outro estende ou referencia com um nome que não diz nada vem por `manifestos_referidos`.
    fn e_manifesto(&self, caminho: &str) -> bool {
        let nome = nome_de(caminho);
        if instalado(caminho) {
            return false;
        }
        if self.manifestos().contains(&nome) || lockfile::ARQUIVOS.contains(&nome) {
            return true;
        }
        let de_config = |s: &str| s.contains("tsconfig") || s.contains("typescript-config");
        nome.ends_with(".json") && (nome.starts_with("jsconfig") || caminho.split('/').any(de_config))
    }

    fn manifestos_referidos(&self, projeto: &Projeto) -> Vec<String> {
        let mut manifestos = projeto.manifestos::<Manifesto>();
        if !manifestos.any(|(_, manifesto)| matches!(manifesto, Manifesto::Config(_))) {
            return Vec::new();
        }
        Indice::montar(projeto).configs_alcancadas()
    }

    fn teto_do_codigo(&self, caminho: &str) -> u64 {
        match extensao(caminho).as_str() {
            "js" | "jsx" | "mjs" | "cjs" => TETO_DO_JS,
            _ => TETO_DO_CODIGO,
        }
    }

    fn teto_do_manifesto(&self, caminho: &str) -> u64 {
        match lockfile::ARQUIVOS.contains(&nome_de(caminho)) {
            true => lockfile::TETO,
            false => files::MAX_FILE,
        }
    }

    fn ignora(&self, caminho: &str) -> bool {
        instalado(caminho)
    }

    fn citam_sem_ler(&self) -> &'static [&'static str] {
        &CITAM_SEM_LER
    }

    fn paginas(&self) -> &'static [&'static str] {
        &html::EXTENSOES
    }

    fn preparar(&self, caminho: &str, texto: &str) -> Option<Preparado> {
        Some(Arc::new(manifesto::ler(nome_de(caminho), texto)))
    }

    fn extrair(&self, caminho: &str, texto: &str) -> Extraido {
        if html::e_pagina(caminho) {
            return html::extrair(texto).into();
        }
        let Some(arvore) = fonte::analisar(caminho, texto) else {
            return Extraido { dados: Some(Arc::new(Fonte::default())), com_erro: true, ..Vec::new().into() };
        };
        let raiz = arvore.root_node();
        let (imports, fonte) = fonte::ler(caminho, texto, raiz);
        let funcoes = Arc::new(fonte::gramatica(caminho).funcoes(caminho, texto, raiz));
        Extraido { imports, dados: Some(Arc::new(fonte)), com_erro: raiz.has_error(), funcoes }
    }

    fn ver_arvore(&self, caminho: &str, texto: &str, f: &mut dyn FnMut(&Gramatica, Node)) {
        if let Some(arvore) = fonte::analisar(caminho, texto) {
            f(fonte::gramatica(caminho), arvore.root_node());
        }
    }

    fn indexar(&self, _arquivos: &[(&str, &Preparado)], projeto: &Projeto) -> Option<Preparado> {
        Some(Arc::new(Indice::montar(projeto)))
    }

    /// O que um arquivo diz de outro vem só da resolução, que olha quais arquivos há e os manifestos; quando isso muda, o
    /// motor já refaz tudo. O conteúdo de um nunca muda o julgamento de outro.
    fn vencidas(&self, _antes: Option<&Preparado>, _depois: Option<&Preparado>, _mudados: &[&str]) -> Option<HashSet<u32>> {
        Some(HashSet::new())
    }

    /// Um `package.json` só com `type` ou `private` configura a pasta e não separa um pacote do outro: é preciso o `name`.
    fn define_pacote(&self, manifesto: &Preparado) -> bool {
        matches!(manifesto.downcast_ref::<Manifesto>(), Some(Manifesto::Pacote(p)) if p.nome.is_some())
    }

    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao {
        // `indexar` é deste leitor: o índice sempre está lá.
        let Some(indice) = projeto.indice::<Indice>() else { return Resolucao::Externa };
        if html::e_pagina(arquivo) {
            return html::resolver(indice, arquivo, &import.especificador, projeto);
        }
        let (tipo, especificador) = Tipo::decodificar(&import.especificador);
        let do_require_resolve = matches!(tipo, Tipo::Require | Tipo::RequireDeFora)
            && matches!(Marca::de(&import.especificador), Marca::SoCaminho | Marca::Lido);
        match indice.resolver(arquivo, tipo, especificador) {
            // Do `require.resolve` só se usa o que se acha: o que ele não acha não é um módulo carregado daqui.
            Resolucao::NaoResolvida(_) if do_require_resolve => Resolucao::Externa,
            outra => outra,
        }
    }

    fn so_liga(&self, arquivo: &str, import: &ImportBruto, alvo: &str) -> bool {
        // O que uma página cita o motor já trata assim.
        if html::e_pagina(arquivo) {
            return false;
        }
        let e_codigo = || EXTENSOES.contains(&extensao(alvo).as_str());
        let marca = Marca::de(&import.especificador);
        match Tipo::decodificar(&import.especificador).0 {
            Tipo::Caminho => true,
            _ if marca == Marca::Lido => true,
            Tipo::Url => !e_codigo(),
            // `require(path.join(__dirname, "package.json"))` lê um dado, e o montado só carrega o que é código.
            _ if marca == Marca::Montado => !e_codigo(),
            Tipo::Require => marca == Marca::SoCaminho && !e_codigo(),
            _ => false,
        }
    }

    fn ligacoes(&self, arquivo: &str, lido: &Extraido, resolvidos: &[Resolucao], _projeto: &Projeto) -> Vec<Ligacao> {
        let Some(fonte) = lido.dados.as_ref().and_then(|d| d.downcast_ref::<Fonte>()) else { return Vec::new() };
        let destinos = Destinos { arquivo, imports: &lido.imports, resolvidos };
        let mut ligacoes = Vec::new();
        for uso in &fonte.nomes {
            let Some(alvo) = destinos.certo(uso.import) else { continue };
            let usado = |dentro: &[String]| Ponto { lugar: alvo.clone(), caminho: uso.nome.iter().chain(dentro).cloned().collect() };
            match uso.dentro.as_slice() {
                [] => ligacoes.push(Ligacao::Usado(usado(&[]))),
                dentro => ligacoes.extend(dentro.iter().map(|d| Ligacao::Usado(usado(d)))),
            }
            let nome = uso.nome.clone().unwrap_or_else(|| destinos.modulo(uso.import, &alvo));
            ligacoes.push(Ligacao::Nome { alvo, nome, usos: uso.vezes });
        }
        for Exportado { nome, de } in &fonte.exportados {
            let de = de.as_ref().and_then(|(i, caminho)| Some(Ponto { lugar: destinos.certo(*i)?, caminho: caminho.clone() }));
            // Um `export *` do que não é do projeto não dá nome nenhum que se conheça.
            if nome.is_some() || de.is_some() {
                // O `export *` não leva o `default`.
                let aberta = nome.as_deref() != Some("default");
                ligacoes.push(Ligacao::Oferta(Oferta { lugar: arquivo.to_string(), nome: nome.clone(), de, aberta }));
            }
        }
        ligacoes.extend(fonte.curingas.iter().filter_map(|&i| Some(Ligacao::Curinga { alvo: destinos.certo(i)? })));
        // Um import pode ter mais de um uso sem nome. Eles vêm em ordem.
        let mut abertos = fonte.curingas.clone();
        abertos.dedup();
        ligacoes.extend(abertos.into_iter().filter_map(|i| Some(Ligacao::Tudo(Ponto::tudo(destinos.certo(i)?)))));
        ligacoes.extend(fonte.chamadas.iter().filter_map(|chamada| destinos.chamada(chamada)));
        ligacoes
    }
}

/// Para onde foram os imports de um arquivo, cada um pela posição.
struct Destinos<'a> {
    arquivo: &'a str,
    imports: &'a [ImportBruto],
    resolvidos: &'a [Resolucao],
}

impl Destinos<'_> {
    /// Onde o alvo de um import está; o pacote, pela pasta dele.
    fn lugar(&self, i: usize) -> Option<String> {
        match self.resolvidos.get(i)? {
            Resolucao::Interna(alvo) => (!Ts.so_liga(self.arquivo, self.imports.get(i)?, alvo)).then(|| alvo.clone()),
            Resolucao::Pacote(raiz) => Some(format!("{raiz}/")),
            Resolucao::Externa | Resolucao::CitadaDeDentro(_) | Resolucao::NaoResolvida(_) | Resolucao::RecursoAusente(_) => None,
        }
    }

    /// O alvo certo: de dentro da raiz de um pacote, importá-lo não diz se a ligação cruza a fronteira de uma pasta.
    fn certo(&self, i: usize) -> Option<String> {
        match self.resolvidos.get(i)? {
            Resolucao::Pacote(raiz) if sob(self.arquivo, raiz) => None,
            _ => self.lugar(i),
        }
    }

    /// O nome do alvo enquanto módulo; o de um pacote é o que o import escreve.
    fn modulo(&self, i: usize, alvo: &str) -> String {
        match self.resolvidos.get(i) {
            Some(Resolucao::Pacote(_)) => modulo_de(sem_consulta(Tipo::decodificar(&self.imports[i].especificador).1)),
            _ => modulo_de(alvo),
        }
    }

    fn chamada(&self, Chamada { destino, argumentos, linha, coluna }: &Chamada) -> Option<Ligacao> {
        let (import, nome) = match destino {
            Destino::Incerto(imports) => return self.incerta(imports),
            Destino::Certo { import, nome } => (*import, nome),
        };
        let Some(alvo) = self.certo(import) else { return self.incerta(&[import]) };
        let modulo = self.modulo(import, &alvo);
        let funcao = match nome {
            Some(nome) => format!("{modulo}.{nome}"),
            None => modulo,
        };
        Some(Ligacao::Chamada { alvo, funcao, argumentos: *argumentos, linha: *linha, coluna: *coluna })
    }

    /// A chamada que passa por estes imports sem um destino certo; o que não se resolveu pode levar a qualquer lugar.
    fn incerta(&self, imports: &[usize]) -> Option<Ligacao> {
        if imports.iter().any(|&i| matches!(self.resolvidos.get(i), Some(Resolucao::NaoResolvida(_)))) {
            return Some(Ligacao::ChamadaIncerta { alvos: None });
        }
        let alvos: Vec<String> = imports.iter().filter_map(|&i| self.lugar(i)).collect();
        (!alvos.is_empty()).then_some(Ligacao::ChamadaIncerta { alvos: Some(alvos) })
    }
}

/// O que está num `node_modules` é biblioteca, mesmo quando o Git o lista (sem `.gitignore` para ele).
fn instalado(caminho: &str) -> bool {
    caminho.split('/').any(|pasta| pasta == "node_modules")
}

/// Um estilo, uma imagem, uma fonte: o que se cita e não é código.
fn e_recurso(caminho: &str) -> bool {
    RECURSOS.contains(&extensao(caminho).as_str())
}

/// Se o endereço `escrito`, que leva à pasta `alvo`, também pode ser um código escrito sem a extensão: ao lado da pasta há
/// um arquivo com o nome dela, que é o que um empacotador carrega. `.`, `..` e a raiz são só pasta.
fn codigo_ao_lado(escrito: &str, alvo: &str, tem_arquivo: impl Fn(&str) -> bool) -> bool {
    let escrito = escrito.replace('\\', "/");
    let nome = nome_de(escrito.trim_end_matches('/'));
    !matches!(nome, "" | "." | "..") && EXTENSOES.iter().any(|e| tem_arquivo(&format!("{alvo}.{e}")))
}

/// Como um arquivo se chama enquanto módulo: o nome sem a extensão de código. Um `index` é a pasta dele, e uma pasta só
/// de fonte (`src`, `lib`) não diz nada: vale a de cima.
fn modulo_de(alvo: &str) -> String {
    // A pasta citada por um caminho vem com a barra.
    let alvo = alvo.trim_end_matches('/');
    let nome = nome_de(alvo);
    let codigo = nome.rsplit_once('.').filter(|(_, e)| EXTENSOES.contains(e));
    let Some((sem, _)) = codigo else { return nome.to_string() };
    let sem = sem.strip_suffix(".d").unwrap_or(sem);
    if sem != "index" {
        return sem.to_string();
    }
    let mut pasta = pasta_de(alvo);
    while matches!(nome_de(pasta), "src" | "lib") && !pasta_de(pasta).is_empty() {
        pasta = pasta_de(pasta);
    }
    Some(nome_de(pasta)).filter(|p| !p.is_empty()).unwrap_or(sem).to_string()
}
