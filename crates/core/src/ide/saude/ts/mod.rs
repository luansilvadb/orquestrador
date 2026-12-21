//! O leitor de TypeScript e JavaScript. Depender é importar: `import`, `export … from`, `require()` e `import()`,
//! resolvidos até um arquivo pelo `oxc_resolver` (ESM, CommonJS, `exports`, `tsconfig` e os pacotes do próprio projeto). A
//! leitura é do `tree-sitter`: comentário e string não são código.
//!
//! **Até onde vai a garantia.** Não há o compilador nem a configuração do empacotador (`vite.config`, `webpack.config`): um
//! apelido só dali vira import não resolvido, o que tira a coesão das pastas acima e não acusa nada. A exceção é o apelido
//! que usa o nome de um pacote declarado para um caminho que não o repete (`tema/x` para `src/app/core/x`), ou o nome
//! sozinho para um arquivo fora de onde se procura (`tema` para `src/app/tema.ts`): passa por biblioteca (a regra está no
//! topo de `resolucao`). Um tsconfig referenciado que não se lê só põe em dúvida a pasta dele, mesmo que cobrisse outra.
//! Também não se veem `jest.mock`, `import.meta.glob`, `new URL(…, import.meta.url)` nem as `/// <reference>`: a
//! dependência que só passa por eles se perde. Na conascência, um nome que vem por um valor (`const g = f`) não tem
//! destino certo, e um método sobre um valor não conta.
mod fonte;
mod manifesto;
#[cfg(test)]
mod projeto_real;
mod resolucao;
#[cfg(test)]
mod testes;

use super::caminho::{nome_de, pasta_de};
use super::leitor::{Extraido, ImportBruto, Leitor, Ligacao, Preparado, Projeto, Resolucao};
use fonte::{Destino, Fonte, Tipo};
use manifesto::Manifesto;
use resolucao::Indice;
use std::collections::HashSet;
use std::sync::Arc;

pub(super) struct Ts;

const EXTENSOES: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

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
        if self.manifestos().contains(&nome) {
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

    fn ignora(&self, caminho: &str) -> bool {
        instalado(caminho)
    }

    fn preparar(&self, caminho: &str, texto: &str) -> Option<Preparado> {
        Some(Arc::new(manifesto::ler(nome_de(caminho), texto)))
    }

    fn extrair(&self, caminho: &str, texto: &str) -> Extraido {
        let (imports, fonte, com_erro) = fonte::ler(caminho, texto);
        Extraido { imports, dados: Some(Arc::new(fonte)), com_erro }
    }

    fn indexar(&self, _arquivos: &[(&str, &Preparado)], projeto: &Projeto) -> Option<Preparado> {
        Some(Arc::new(Indice::montar(projeto)))
    }

    /// O que um arquivo diz de outro vem só da resolução, que olha quais arquivos há e os manifestos; quando isso muda, o
    /// motor já refaz tudo. O conteúdo de um nunca muda o julgamento de outro.
    fn vencidas(&self, _antes: Option<&Preparado>, _depois: Option<&Preparado>, _mudados: &[&str]) -> Option<HashSet<u32>> {
        Some(HashSet::new())
    }

    fn define_pacote(&self, manifesto: &Preparado) -> bool {
        matches!(manifesto.downcast_ref::<Manifesto>(), Some(Manifesto::Pacote(_)))
    }

    fn resolver(&self, arquivo: &str, import: &ImportBruto, projeto: &Projeto) -> Resolucao {
        // `indexar` é deste leitor: o índice sempre está lá.
        let Some(indice) = projeto.indice::<Indice>() else { return Resolucao::Externa };
        let (tipo, especificador) = Tipo::decodificar(&import.especificador);
        indice.resolver(arquivo, tipo, especificador)
    }

    fn ligacoes(&self, _arquivo: &str, lido: &Extraido, resolvidos: &[Resolucao], _projeto: &Projeto) -> Vec<Ligacao> {
        let Some(fonte) = lido.dados.as_ref().and_then(|d| d.downcast_ref::<Fonte>()) else { return Vec::new() };
        let interna = |i: usize| match resolvidos.get(i) {
            Some(Resolucao::Interna(alvo)) => Some(alvo),
            _ => None,
        };
        let mut ligacoes = Vec::new();
        for uso in &fonte.nomes {
            let Some(alvo) = interna(uso.import) else { continue };
            let nome = uso.nome.clone().unwrap_or_else(|| modulo_de(alvo));
            ligacoes.push(Ligacao::Nome { alvo: alvo.clone(), nome, usos: uso.vezes });
        }
        ligacoes.extend(fonte.curingas.iter().filter_map(|&i| Some(Ligacao::Curinga { alvo: interna(i)?.clone() })));
        for chamada in &fonte.chamadas {
            let (argumentos, linha, coluna) = (chamada.argumentos, chamada.linha, chamada.coluna);
            match &chamada.destino {
                Destino::Certo { import, nome } => match resolvidos.get(*import) {
                    Some(Resolucao::Interna(alvo)) => {
                        let modulo = modulo_de(alvo);
                        let funcao = match nome {
                            Some(nome) => format!("{modulo}.{nome}"),
                            None => modulo,
                        };
                        ligacoes.push(Ligacao::Chamada { alvo: alvo.clone(), funcao, argumentos, linha, coluna });
                    }
                    Some(Resolucao::NaoResolvida(_)) => ligacoes.push(Ligacao::ChamadaIncerta { alvos: None }),
                    _ => {}
                },
                Destino::Incerto(imports) => {
                    if imports.iter().any(|&i| matches!(resolvidos.get(i), Some(Resolucao::NaoResolvida(_)))) {
                        ligacoes.push(Ligacao::ChamadaIncerta { alvos: None });
                        continue;
                    }
                    let alvos: Vec<String> = imports.iter().filter_map(|&i| interna(i).cloned()).collect();
                    if !alvos.is_empty() {
                        ligacoes.push(Ligacao::ChamadaIncerta { alvos: Some(alvos) });
                    }
                }
            }
        }
        ligacoes
    }
}

/// O que está num `node_modules` é biblioteca, mesmo quando o Git o lista (sem `.gitignore` para ele).
fn instalado(caminho: &str) -> bool {
    caminho.split('/').any(|pasta| pasta == "node_modules")
}

/// Como um arquivo se chama enquanto módulo: o nome sem a extensão de código. Um `index` é a pasta dele, e uma pasta só
/// de fonte (`src`, `lib`) não diz nada: vale a de cima.
fn modulo_de(alvo: &str) -> String {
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
