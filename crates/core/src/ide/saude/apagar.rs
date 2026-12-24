//! O que ninguém usa, em Rust: a função cujo nome só aparece no projeto uma vez, onde ela é escrita. Vale qualquer aparição, em
//! código, macro, texto ou configuração: sem saber quem é quem, o nome citado conta como uso, e o erro é sempre para o lado de
//! não apontar.
use super::caminho::{ate_a_raiz, juntar, pasta_de};
use super::funcoes::{marca, ultimo_nome, Alcance, Funcao};
use super::lingua::Lingua;
use super::{do_programa, lugar, Etapa, Item, Lido};
use std::collections::HashMap;
use std::path::Path;

pub(super) const NINGUEM_USA: &str = "ninguém usa";

/// Uma função que nenhum outro `.rs` cita. Falta saber do resto do projeto.
pub(super) type Candidata<'a> = (&'a Lido<'a>, &'a Funcao);

pub(super) fn candidatas<'a>(dir: &Path, arquivos: &[String], lidos: &'a [Lido<'a>]) -> Vec<Candidata<'a>> {
    let chamavel = |f: &Funcao| f.nome_unico && f.alcance != Alcance::Incerto && ultimo_nome(&f.chave) != "main";
    let mut achadas: Vec<Candidata> = do_programa(lidos).filter(|(l, f)| l.lingua == Lingua::Rust && chamavel(f)).collect();
    so_as_citadas(&mut achadas, lidos.iter().map(|l| &l.funcoes.nomes), 1);
    let mut pacotes = Pacotes::novo(dir, arquivos);
    achadas.retain(|(l, f)| f.alcance == Alcance::Projeto || pacotes.so_o_projeto_usa(l.caminho));
    achadas
}

/// As que também não aparecem em `textos`, as palavras de cada arquivo que não é de Rust.
pub(super) fn sem_uso<'a>(mut candidatas: Vec<Candidata>, textos: impl Iterator<Item = &'a Vec<u32>>) -> Vec<Item> {
    so_as_citadas(&mut candidatas, textos, 0);
    let item = |(lido, funcao): Candidata| Item {
        etapa: Etapa::Apagar,
        nome: super::nome_da_chave(&funcao.chave),
        lugares: vec![lugar(lido, funcao)],
        nota: NINGUEM_USA.into(),
        ferramenta: None,
    };
    candidatas.into_iter().map(item).collect()
}

/// Deixa só as que têm o nome em exatamente `vezes` arquivos.
fn so_as_citadas<'a>(funcoes: &mut Vec<Candidata>, arquivos: impl Iterator<Item = &'a Vec<u32>>, vezes: usize) {
    let marca_de = |f: &Funcao| marca(ultimo_nome(&f.chave));
    let mut citada: HashMap<u32, usize> = funcoes.iter().map(|(_, f)| (marca_de(f), 0)).collect();
    if citada.is_empty() {
        return;
    }
    for nome in arquivos.flatten() {
        if let Some(n) = citada.get_mut(nome) {
            *n += 1;
        }
    }
    funcoes.retain(|(_, f)| citada[&marca_de(f)] == vezes);
}

/// Quem mais pode chamar o que é `pub`.
pub(super) struct Pacotes<'a> {
    dir: &'a Path,
    arquivos: &'a [String],
    tem_programa: Option<bool>,
    /// Por `Cargo.toml`, se o pacote pode ser publicado.
    publicos: HashMap<String, bool>,
}

impl<'a> Pacotes<'a> {
    pub(super) fn novo(dir: &'a Path, arquivos: &'a [String]) -> Pacotes<'a> {
        Pacotes { dir, arquivos, tem_programa: None, publicos: HashMap::new() }
    }

    /// Se o que é `pub` em `arquivo` só pode ser usado daqui: o projeto faz um programa, e o pacote não é feito para ser
    /// publicado. Uma biblioteca sem programa existe para quem está de fora.
    pub(super) fn so_o_projeto_usa(&mut self, arquivo: &str) -> bool {
        let manifestos = || self.arquivos.iter().filter(|a| *a == "Cargo.toml" || a.ends_with("/Cargo.toml"));
        let tem_programa = *self.tem_programa.get_or_insert_with(|| {
            let e_programa = |a: &String| format!("/{a}").ends_with("/src/main.rs") || format!("/{a}").contains("/src/bin/");
            self.arquivos.iter().any(e_programa) || manifestos().any(|m| ler(self.dir, m).is_some_and(|t| t.contains_key("bin")))
        });
        if !tem_programa {
            return false;
        }
        let tem = |manifesto: &String| self.arquivos.binary_search(manifesto).is_ok();
        let Some(manifesto) = ate_a_raiz(pasta_de(arquivo)).map(|pasta| juntar(pasta, "Cargo.toml")).find(tem) else { return false };
        !*self.publicos.entry(manifesto).or_insert_with_key(|manifesto| ler(self.dir, manifesto).is_none_or(|t| publicavel(&t, || herdado(self.dir, manifesto))))
    }
}

/// O `publish` que os pacotes de um workspace herdam: o do primeiro `Cargo.toml` com `[workspace]`, de `manifesto` para cima.
fn herdado(dir: &Path, manifesto: &str) -> Option<toml::Value> {
    let workspace = ate_a_raiz(pasta_de(manifesto)).find_map(|pasta| ler(dir, &juntar(pasta, "Cargo.toml"))?.remove("workspace"))?;
    workspace.get("package")?.get("publish").cloned()
}

fn ler(dir: &Path, manifesto: &str) -> Option<toml::Table> {
    std::fs::read_to_string(dir.join(manifesto)).ok()?.parse().ok()
}

/// O que o crates.io pede para publicar, sem o `publish = false` que o proíbe; `herdado` é o do workspace.
fn publicavel(manifesto: &toml::Table, herdado: impl FnOnce() -> Option<toml::Value>) -> bool {
    let Some(pacote) = manifesto.get("package").and_then(|p| p.as_table()) else { return true };
    let publish = match pacote.get("publish") {
        Some(p) if p.get("workspace").is_some() => herdado(),
        outro => outro.cloned(),
    };
    let proibido = publish.is_some_and(|p| p.as_bool() == Some(false) || p.as_array().is_some_and(Vec::is_empty));
    !proibido && pacote.contains_key("description") && (pacote.contains_key("license") || pacote.contains_key("license-file"))
}
