//! O que as bibliotecas pedem: os nomes dos métodos e dos campos de cada tipo que o compilador lê com o projeto, os da linguagem
//! também. Um objeto do projeto que tem um deles pode estar lá para isso.
use crate::ide::saude::baixado::Pacote;
use crate::ide::saude::ferramenta::executar;
use crate::ide::saude::grafo::percorrer;
use crate::ide::saude::leitura::em_paralelo;
use crate::ide::saude::lingua::Lingua;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// O que o Node pede. Ele é a biblioteca de quem escreve JavaScript fora do navegador, e um projeto pode não ter os tipos dele.
const NODE: Pacote = Pacote {
    nome: "tipos-do-node",
    versao: "26.6.12",
    endereco: "https://registry.npmjs.org/@types/node/-/node-26.6.12.tgz",
    sha512: "87aeacd1e04e5377edd74887e38e6fcf9c6420dafba714ada98530aca0ec4cf952157f1ca6bf7936f3cbefffc45d1652587012e65850329fac4563b96b7b5e5e",
    programa: "index.d.ts",
};

const PRAZO: Duration = Duration::from_secs(5 * 60);

/// O que se sabe das bibliotecas do projeto.
#[derive(Default)]
pub(super) struct Bibliotecas {
    /// Os nomes dos métodos e dos campos que os tipos delas pedem.
    pub pedidos: HashSet<String>,
    /// Os módulos cujos tipos se leram.
    modulos: HashSet<String>,
}

impl Bibliotecas {
    /// Lê os tipos que `arquivos`, os do projeto em `dir`, trazem, e os que faltam a `trazidos`, se são do Node. `tsc` é o
    /// compilador.
    pub(super) fn ler<'a>(tsc: impl Fn() -> Command, dir: &Path, arquivos: impl Iterator<Item = &'a str>, mut trazidos: impl Iterator<Item = &'a str>) -> Result<Bibliotecas, String> {
        let mut bibliotecas = Bibliotecas::default();
        bibliotecas.juntar(tsc(), dir, arquivos)?;
        if !bibliotecas.modulos.contains("fs") && trazidos.any(|caminho| !bibliotecas.conhece(caminho)) {
            bibliotecas.juntar(tsc(), dir, NODE.programa()?.to_str().into_iter())?;
        }
        Ok(bibliotecas)
    }

    /// Se os tipos do módulo de `caminho` foram lidos: `ws`, `node:fs`, `@escopo/pacote/parte`.
    pub(super) fn conhece(&self, caminho: &str) -> bool {
        let partes = if caminho.starts_with('@') { 2 } else { 1 };
        let pacote = caminho.match_indices('/').nth(partes - 1).map_or(caminho, |(i, _)| &caminho[..i]);
        self.modulos.contains(caminho) || self.modulos.contains(pacote)
    }

    fn juntar<'a>(&mut self, tsc: Command, dir: &Path, arquivos: impl Iterator<Item = &'a str>) -> Result<(), String> {
        let de_tipos = de_tipos(tsc, dir, arquivos)?;
        let ler = |arquivo: &PathBuf| std::fs::read_to_string(arquivo).map(|texto| dos_tipos(&texto)).map_err(|e| format!("{} não foi lido ({e})", arquivo.display()));
        for lido in em_paralelo(&de_tipos, ler, |_| {})? {
            let (pedidos, modulos) = lido?;
            self.pedidos.extend(pedidos);
            self.modulos.extend(modulos);
        }
        self.modulos.extend(de_tipos.iter().filter_map(|arquivo| pacote(arquivo.to_str()?)));
        Ok(())
    }
}

/// Os arquivos de tipos que o compilador lê com `arquivos`.
fn de_tipos<'a>(mut tsc: Command, dir: &Path, arquivos: impl Iterator<Item = &'a str>) -> Result<Vec<PathBuf>, String> {
    // São muitos para caber num comando.
    let lista = std::env::temp_dir().join(format!("orquestrador-saude-{}-{:?}.txt", std::process::id(), std::thread::current().id()));
    let nomes: Vec<String> = arquivos.map(|a| format!("\"{}\"", a.replace('\\', "/"))).collect();
    std::fs::write(&lista, nomes.join("\n")).map_err(|e| format!("não deu para gravar {} ({e})", lista.display()))?;
    tsc.args(["--ignoreConfig", "--listFilesOnly", "--allowJs", "--noEmit", "--skipLibCheck", "--module", "esnext", "--moduleResolution", "bundler"]);
    tsc.args(["--jsx", "preserve", "--types", "*"]).arg(format!("@{}", lista.display())).current_dir(dir);
    let saida = executar(tsc, "TypeScript", PRAZO);
    let _ = std::fs::remove_file(&lista);
    let saida = String::from_utf8_lossy(&saida?.out).into_owned();
    let de_tipos: Vec<PathBuf> = saida.lines().map(str::trim).filter(|l| [".d.ts", ".d.mts", ".d.cts"].iter().any(|fim| l.ends_with(fim))).map(PathBuf::from).collect();
    // Os da linguagem vêm sempre.
    if de_tipos.is_empty() {
        return Err("o TypeScript não disse que tipos o projeto usa".into());
    }
    Ok(de_tipos)
}

/// O pacote de um arquivo de tipos: `node_modules/@types/escopo__pacote/index.d.ts` é do `@escopo/pacote`.
fn pacote(arquivo: &str) -> Option<String> {
    let arquivo = arquivo.replace('\\', "/");
    let mut partes = arquivo.rsplit_once("node_modules/")?.1.split('/');
    let (primeira, segunda) = (partes.next()?, partes.next()?);
    Some(match primeira {
        "@types" => segunda.split_once("__").map_or(segunda.to_string(), |(escopo, nome)| format!("@{escopo}/{nome}")),
        _ if primeira.starts_with('@') => format!("{primeira}/{segunda}"),
        _ => primeira.to_string(),
    })
}

/// Os nomes que os tipos de `texto` pedem, e os módulos que ele declara.
fn dos_tipos(texto: &str) -> (HashSet<String>, HashSet<String>) {
    let (mut pedidos, mut modulos) = (HashSet::new(), HashSet::new());
    if let Some(arvore) = Lingua::Ts.analisar(texto) {
        percorrer(arvore.root_node(), |no| {
            let nome = || no.child_by_field_name("name").map(|nome| &texto[nome.byte_range()]);
            match no.kind() {
                "property_signature" | "method_signature" | "abstract_method_signature" | "public_field_definition" => pedidos.extend(nome().map(String::from)),
                // Sem corpo, ele só diz que o módulo existe.
                "module" if no.child_by_field_name("body").is_some() => modulos.extend(nome().and_then(|n| n.strip_prefix(['"', '\'']))
                    .map(|n| n.trim_end_matches(['"', '\'']).to_string())),
                _ => {}
            }
            true
        });
    }
    (pedidos, modulos)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_que_cada_tipo_pede_e_os_modulos_que_se_declaram() {
        let texto = "interface A { um(): void; dois?: () => void }\ndeclare class B { tres(x: { quatro: number }): void; static cinco: string }\n\
            declare function seis(sete: number): void;\ndeclare module 'fs' { interface C { oito: number } }\ndeclare module \"so-o-nome\";\ndeclare namespace N {}";
        let (pedidos, modulos) = dos_tipos(texto);
        let mut pedidos: Vec<String> = pedidos.into_iter().collect();
        pedidos.sort();
        assert_eq!(pedidos, ["cinco", "dois", "oito", "quatro", "tres", "um"]);
        assert_eq!(modulos, HashSet::from(["fs".to_string()]));
    }

    #[test]
    fn um_modulo_e_do_pacote_dele() {
        let arquivos = ["D:/p/node_modules/ws/index.d.ts", r"D:\p\node_modules\@types\a__b\x.d.ts", "/p/node_modules/.pnpm/c@1/node_modules/@d/e/f.d.ts", "/p/tipos.d.ts"];
        let bibliotecas = Bibliotecas { modulos: arquivos.iter().filter_map(|a| pacote(a)).chain(["node:fs".into()]).collect(), ..Default::default() };
        let conhece = |caminho: &&str| bibliotecas.conhece(caminho);
        assert!(["ws", "ws/parte", "@a/b", "@a/b/c", "@d/e", "node:fs"].iter().all(conhece));
        assert!(!["w", "@a/c", "@d", "node:path", "electron", "tipos"].iter().any(conhece));
    }
}
