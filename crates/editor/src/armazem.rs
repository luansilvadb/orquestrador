//! Buffers, rascunhos, conflitos e recuperação do editor (porte de `src/editor/workspace-store.ts`). Sem tela e sem
//! disco: quem chama lê e grava. Um buffer é do arquivo (`doc_id`), não do caminho. `raw` é o texto como veio do disco
//! (sem BOM); `draft` é o que o editor mostra, com `\n`. Sujo é `draft` diferente do `raw` normalizado.
use crate::modelo::{caminho_arquivo_seguro, caminho_seguro};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

pub const VERSAO_RECUPERACAO: u64 = 1;
/// Limites da recuperação: texto de um rascunho e total, em unidades UTF-16 como o `length` do JavaScript.
pub const MAX_RASCUNHO: usize = 2_000_000;
pub const MAX_RECUPERACAO: usize = 4_000_000;
const MAX_BUFFERS: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FimDeLinha {
    #[default]
    #[serde(rename = "\n")]
    Lf,
    #[serde(rename = "\r\n")]
    CrLf,
    #[serde(rename = "\r")]
    Cr,
}

impl FimDeLinha {
    pub fn texto(self) -> &'static str {
        match self {
            FimDeLinha::Lf => "\n",
            FimDeLinha::CrLf => "\r\n",
            FimDeLinha::Cr => "\r",
        }
    }
}

pub fn normalizar_quebras(t: &str) -> String {
    if t.contains('\r') {
        t.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        t.to_string()
    }
}

pub fn quebra_de(t: &str) -> FimDeLinha {
    if t.contains("\r\n") {
        FimDeLinha::CrLf
    } else if t.contains('\r') {
        FimDeLinha::Cr
    } else {
        FimDeLinha::Lf
    }
}

pub fn para_disco(t: &str, q: FimDeLinha) -> String {
    match q {
        FimDeLinha::Lf => t.to_string(),
        q => t.replace('\n', q.texto()),
    }
}

pub fn chave_conflito(caminho: &str) -> String {
    format!("conflict:{}", caminho.to_lowercase())
}

/// Tamanho em unidades UTF-16.
pub fn tamanho_js(t: &str) -> usize {
    if t.is_ascii() {
        t.len()
    } else {
        t.encode_utf16().count()
    }
}

/// Buffer de um documento. `path` vazio é rascunho (sem arquivo ainda). O resto só muda pelos escritores abaixo, que
/// mantêm o `draft` em LF e a sujeira em dia.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub doc_id: String,
    pub path: String,
    raw: String,
    bom: bool,
    draft: String,
    read_only: bool,
    /// Fim de linha que o formatador escolheu e ainda não foi gravado; sem ele, vale o do `raw`.
    quebra_formatador: Option<FimDeLinha>,
    sujo: bool,
}

impl Buffer {
    /// Buffer recém-lido do disco.
    pub fn do_disco(doc_id: &str, path: &str, raw: String, bom: bool, read_only: bool) -> Buffer {
        let draft = normalizar_quebras(&raw);
        Buffer { doc_id: doc_id.into(), path: path.into(), raw, bom, draft, read_only, quebra_formatador: None, sujo: false }
    }

    /// Rascunho vazio, sem caminho.
    pub fn vazio(doc_id: &str) -> Buffer {
        Buffer::do_disco(doc_id, "", String::new(), false, false)
    }

    /// Buffer de um rascunho recuperado. O `draft` volta em LF (a 0.2.12 o guardava com `\r\n`); o `newline` diferente
    /// do fim de linha do `raw` é a escolha do formatador.
    pub fn recuperado(doc_id: &str, path: &str, s: Sujeira) -> Buffer {
        let mut b = Buffer::do_disco(doc_id, path, s.raw, s.bom, s.read_only);
        b.quebra_formatador = Some(s.newline);
        b.editado(normalizar_quebras(&s.draft));
        b
    }

    /// O que a recuperação guarda.
    pub fn sujeira(&self) -> Sujeira {
        Sujeira { raw: self.raw.clone(), bom: self.bom, newline: self.quebra_sobre(&self.raw), draft: self.draft.clone(), read_only: self.read_only }
    }

    /// Texto como veio do disco (ou como foi gravado), sem BOM.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Texto do editor, em LF.
    pub fn draft(&self) -> &str {
        &self.draft
    }

    pub fn bom(&self) -> bool {
        self.bom
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn sujo(&self) -> bool {
        self.sujo
    }

    /// Fim de linha de uma gravação sobre `base`: o do formatador, senão o da base.
    pub fn quebra_sobre(&self, base: &str) -> FimDeLinha {
        self.quebra_formatador.unwrap_or_else(|| quebra_de(base))
    }

    /// O texto que vai ao disco numa gravação do rascunho sobre `base`.
    pub fn para_gravar(&self, base: &str) -> String {
        para_disco(&self.draft, self.quebra_sobre(base))
    }

    /// `texto` do disco é a base deste buffer, talvez com outro fim de linha.
    pub fn mesmo_texto(&self, texto: &str, bom: bool) -> bool {
        self.bom == bom && (self.raw == texto || normalizar_quebras(&self.raw) == normalizar_quebras(texto))
    }

    /// Versão nova do disco: base e rascunho iguais a ela.
    pub fn aplicar_disco(&mut self, texto: String, bom: bool, read_only: bool) {
        *self = Buffer::do_disco(&self.doc_id, &self.path, texto, bom, read_only);
    }

    /// `enviado` foi gravado com `bom` e vira a base.
    pub fn gravado(&mut self, enviado: String, bom: bool) {
        self.raw = enviado;
        self.bom = bom;
        self.recalcular();
    }

    /// Aceita o fim de linha e o somente leitura do disco, que tem o mesmo texto. O rascunho fica, e o que o formatador
    /// escolheu e ainda não foi salvo continua valendo.
    pub fn adotar_disco(&mut self, texto: String, read_only: bool) {
        self.raw = texto;
        self.read_only = read_only;
        self.recalcular();
    }

    /// Texto novo do editor. Igual ao disco, a escolha do formatador cai.
    pub fn editado(&mut self, texto: String) {
        self.draft = texto;
        self.recalcular();
    }

    /// O formatador pediu este fim de linha.
    pub fn escolher_quebra(&mut self, q: FimDeLinha) {
        self.quebra_formatador = (q != quebra_de(&self.raw)).then_some(q);
    }

    /// Recalcula a sujeira e descarta a escolha já satisfeita pela base.
    fn recalcular(&mut self) {
        self.sujo = difere_do_disco(&self.raw, &self.draft);
        if !self.sujo || self.quebra_formatador.is_some_and(|q| q == quebra_de(&self.raw)) {
            self.quebra_formatador = None;
        }
    }
}

/// `draft` difere de `raw` com as quebras normalizadas.
pub fn difere_do_disco(raw: &str, draft: &str) -> bool {
    if !raw.contains('\r') {
        return draft != raw;
    }
    let (r, d) = (raw.as_bytes(), draft.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < r.len() {
        let mut c = r[i];
        if c == b'\r' {
            if r.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            c = b'\n';
        }
        if d.get(j) != Some(&c) {
            return true;
        }
        i += 1;
        j += 1;
    }
    j != d.len()
}

/// Rascunho de resolução de conflito: `origin` é o texto carregado, `revision` a da pasta do Git.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RascunhoConflito {
    pub path: String,
    pub origin: String,
    pub draft: String,
    pub revision: String,
}

impl RascunhoConflito {
    pub fn sujo(&self) -> bool {
        self.draft != self.origin
    }
}

// ---- Recuperação ----

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rolagem {
    pub top: f64,
    pub left: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sujeira {
    pub raw: String,
    pub bom: bool,
    pub newline: FimDeLinha,
    pub draft: String,
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferRecuperado {
    pub doc_id: String,
    pub path: String,
    pub cursor: Option<crate::caminhos::Cursor>,
    #[serde(default)]
    pub scroll: Option<Rolagem>,
    pub dirty: Option<Sujeira>,
}

/// `split` é a proporção do grupo A (0,15 a 0,85) e `layout` o texto opaco do layout da bancada.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recuperacao {
    pub workspace: Option<String>,
    pub layout: Option<String>,
    pub split: Option<f64>,
    pub buffers: Vec<BufferRecuperado>,
    pub conflicts: Vec<RascunhoConflito>,
}

const PREFIXO: &str = "orquestrador.editor:";
pub const SEM_PROJETO: &str = "__sem-projeto__";

/// Grafia única do caminho do projeto: `D:\Proj`, `d:/proj` e `D:\Proj\.` dão o mesmo texto.
fn normalizar_projeto(p: &str) -> String {
    let mut s = p.to_lowercase().replace('/', "\\");
    loop {
        if let Some(t) = s.strip_suffix("\\.") {
            s = t.to_string();
        } else if let Some(t) = s.strip_suffix('\\') {
            s = t.to_string();
        } else {
            break;
        }
    }
    s
}

pub fn chave_recuperacao(projeto: &str) -> String {
    format!("{PREFIXO}{}", if projeto.is_empty() { SEM_PROJETO.to_string() } else { normalizar_projeto(projeto) })
}

/// Armazenamento de chave e texto, como o `localStorage`.
pub trait Chaves {
    fn ler(&self, chave: &str) -> Option<String>;
    fn gravar(&mut self, chave: &str, texto: &str) -> Result<(), String>;
    fn apagar(&mut self, chave: &str);
    fn chaves(&self) -> Vec<String>;
}

/// Lê pela chave normalizada; sem ela, migra uma chave antiga de grafia diferente (a do caminho cru primeiro). Erro
/// na cópia mantém a antiga.
pub fn ler_recuperacao(a: &mut dyn Chaves, projeto: &str) -> Option<String> {
    let chave = chave_recuperacao(projeto);
    let texto = a.ler(&chave);
    if texto.is_some() || projeto.is_empty() {
        return texto;
    }
    let alvo = normalizar_projeto(projeto);
    let mut antigas = vec![format!("{PREFIXO}{projeto}")];
    for k in a.chaves() {
        if let Some(resto) = k.strip_prefix(PREFIXO) {
            if k != chave && normalizar_projeto(resto) == alvo {
                antigas.push(k);
            }
        }
    }
    for k in antigas {
        if k == chave {
            continue;
        }
        let Some(achado) = a.ler(&k) else { continue };
        if a.gravar(&chave, &achado).is_ok() {
            a.apagar(&k);
        }
        return Some(achado);
    }
    None
}

/// Monta o texto salvo: só rascunho sujo leva texto. Passando do limite total, descarta rascunhos do fim e avisa.
pub fn codificar_recuperacao(projeto: &str, r: &Recuperacao) -> (String, Vec<String>) {
    let mut notas = Vec::new();
    let omitidos = r.buffers.iter().skip(MAX_BUFFERS).filter(|b| b.dirty.is_some()).count();
    if omitidos > 0 {
        notas.push(format!("Mais de {MAX_BUFFERS} abas: rascunhos de {omitidos} não foram guardados."));
    }
    let mut buffers: Vec<BufferRecuperado> = r
        .buffers
        .iter()
        .take(MAX_BUFFERS)
        .map(|b| match &b.dirty {
            Some(d) if tamanho_js(&d.draft) > MAX_RASCUNHO => {
                notas.push(format!("Rascunho de {} grande demais para guardar.", b.path));
                BufferRecuperado { dirty: None, ..b.clone() }
            }
            _ => b.clone(),
        })
        .collect();
    let mut conflitos: Vec<RascunhoConflito> = r
        .conflicts
        .iter()
        .filter(|c| {
            let cabe = tamanho_js(&c.draft) <= MAX_RASCUNHO;
            if !cabe {
                notas.push(format!("Rascunho do conflito de {} grande demais para guardar.", c.path));
            }
            cabe
        })
        .cloned()
        .collect();
    let montar = |b: &[BufferRecuperado], c: &[RascunhoConflito]| {
        json!({
            "version": VERSAO_RECUPERACAO, "project": projeto, "workspace": r.workspace, "layout": r.layout, "split": r.split,
            "buffers": b, "conflicts": c,
        })
        .to_string()
    };
    let mut texto = montar(&buffers, &conflitos);
    while tamanho_js(&texto) > MAX_RECUPERACAO && (!conflitos.is_empty() || buffers.iter().any(|b| b.dirty.is_some())) {
        if !conflitos.is_empty() {
            conflitos.pop();
        } else if let Some(b) = buffers.iter_mut().rev().find(|b| b.dirty.is_some()) {
            b.dirty = None;
        }
        notas.push("Espaço de recuperação cheio: alguns rascunhos não foram guardados.".into());
        texto = montar(&buffers, &conflitos);
    }
    if tamanho_js(&texto) > MAX_RECUPERACAO {
        texto = montar(&[], &[]);
    }
    let mut vistas = HashSet::new();
    notas.retain(|n| vistas.insert(n.clone()));
    (texto, notas)
}

/// Lê o texto salvo com desconfiança: versão, projeto, caminhos, tamanhos e tipos.
pub fn decodificar_recuperacao(texto: &str, projeto: &str) -> (Recuperacao, Vec<String>) {
    let vazio = |nota: Option<&str>| (Recuperacao::default(), nota.map(|n| vec![n.to_string()]).unwrap_or_default());
    let Ok(cru) = serde_json::from_str::<Value>(texto) else { return vazio(Some("Recuperação ilegível: começou vazia.")) };
    let Some(o) = cru.as_object().filter(|o| o.get("version").and_then(Value::as_f64) == Some(VERSAO_RECUPERACAO as f64)) else {
        return vazio(Some("Recuperação de outra versão: começou vazia."));
    };
    if o.get("project").and_then(Value::as_str).map(normalizar_projeto) != Some(normalizar_projeto(projeto)) {
        return vazio(None);
    }
    let mut notas = Vec::new();
    let mut buffers = Vec::new();
    let mut ids = HashSet::new();
    for e in o.get("buffers").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]).iter().take(MAX_BUFFERS) {
        let doc = e.get("docId").and_then(Value::as_str).filter(|d| !d.is_empty() && tamanho_js(d) <= 128 && !ids.contains(*d));
        let path = e.get("path").and_then(Value::as_str).filter(|p| p.is_empty() || caminho_arquivo_seguro(p));
        let (Some(doc), Some(path)) = (doc, path) else {
            notas.push("Aba de arquivo inválida descartada.".into());
            continue;
        };
        ids.insert(doc.to_string());
        let cru_sujo = e.get("dirty").filter(|v| !v.is_null());
        let dirty = cru_sujo.and_then(ler_sujeira);
        if cru_sujo.is_some() && dirty.is_none() {
            notas.push(format!("Rascunho de {path} inválido descartado."));
        }
        buffers.push(BufferRecuperado {
            doc_id: doc.into(),
            path: path.into(),
            cursor: e.get("cursor").and_then(ler_cursor),
            scroll: e.get("scroll").and_then(ler_rolagem),
            dirty,
        });
    }
    let mut conflitos = Vec::new();
    let mut caminhos = HashSet::new();
    for e in o.get("conflicts").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let s = |k: &str| e.get(k).and_then(Value::as_str);
        match (s("path"), s("origin"), s("draft"), s("revision")) {
            (Some(p), Some(origin), Some(draft), Some(revision))
                if caminho_seguro(p)
                    && !caminhos.contains(&p.to_lowercase())
                    && tamanho_js(draft) <= MAX_RASCUNHO
                    && tamanho_js(origin) <= MAX_RASCUNHO =>
            {
                caminhos.insert(p.to_lowercase());
                conflitos.push(RascunhoConflito { path: p.into(), origin: origin.into(), draft: draft.into(), revision: revision.into() });
            }
            _ => notas.push("Rascunho de conflito inválido descartado.".into()),
        }
    }
    let texto_ate = |k: &str, max: usize| o.get(k).and_then(Value::as_str).filter(|t| tamanho_js(t) <= max).map(str::to_string);
    let r = Recuperacao {
        workspace: texto_ate("workspace", 1_000_000),
        layout: texto_ate("layout", 10_000),
        split: o.get("split").and_then(Value::as_f64).filter(|s| (0.15..=0.85).contains(s)),
        buffers,
        conflicts: conflitos,
    };
    (r, notas)
}

fn ler_sujeira(v: &Value) -> Option<Sujeira> {
    v.as_object()?.get("newline")?.as_str()?;
    Sujeira::deserialize(v).ok().filter(|s| tamanho_js(&s.raw) <= MAX_RASCUNHO && tamanho_js(&s.draft) <= MAX_RASCUNHO)
}

fn ler_cursor(v: &Value) -> Option<crate::caminhos::Cursor> {
    let ok = |k: &str| v.get(k)?.as_f64().filter(|n| n.fract() == 0. && *n >= 1. && *n <= 9_007_199_254_740_991.).map(|n| n as u64);
    Some(crate::caminhos::Cursor { line: ok("line")?, col: ok("col")? })
}

fn ler_rolagem(v: &Value) -> Option<Rolagem> {
    let ok = |k: &str| v.get(k)?.as_f64().filter(|n| n.is_finite() && (0.0..=1e8).contains(n));
    Some(Rolagem { top: ok("top")?, left: ok("left")? })
}

/// Recuperação num arquivo próprio em `%LOCALAPPDATA%\orquestrador\editor-recuperacao.json`: um mapa chave → texto, com
/// a mesma semântica do `localStorage` (gravação atômica por renomeação).
pub struct ArquivoChaves {
    arquivo: Option<std::path::PathBuf>,
    mapa: BTreeMap<String, String>,
}

impl ArquivoChaves {
    pub fn abrir(arquivo: Option<std::path::PathBuf>) -> ArquivoChaves {
        let mapa = arquivo
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        ArquivoChaves { arquivo, mapa }
    }

    /// O arquivo padrão do app.
    pub fn padrao() -> ArquivoChaves {
        let arquivo = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("orquestrador").join("editor-recuperacao.json"));
        ArquivoChaves::abrir(arquivo)
    }

    fn salvar(&self) -> Result<(), String> {
        let Some(arquivo) = &self.arquivo else { return Ok(()) };
        if let Some(p) = arquivo.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let texto = serde_json::to_string(&self.mapa).map_err(|e| e.to_string())?;
        let tmp = arquivo.with_extension("json.tmp");
        std::fs::write(&tmp, texto).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, arquivo).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }
}

impl Chaves for ArquivoChaves {
    fn ler(&self, chave: &str) -> Option<String> {
        self.mapa.get(chave).cloned()
    }
    fn gravar(&mut self, chave: &str, texto: &str) -> Result<(), String> {
        let antes = self.mapa.insert(chave.into(), texto.into());
        self.salvar().inspect_err(|_| match antes {
            Some(a) => {
                self.mapa.insert(chave.into(), a);
            }
            None => {
                self.mapa.remove(chave);
            }
        })
    }
    fn apagar(&mut self, chave: &str) {
        if self.mapa.remove(chave).is_some() {
            let _ = self.salvar();
        }
    }
    fn chaves(&self) -> Vec<String> {
        self.mapa.keys().cloned().collect()
    }
}

#[cfg(test)]
mod testes {
    //! Porte de `tests/check-editor-store.mjs`.
    use super::*;

    fn buf(raw: &str, draft: &str) -> Buffer {
        let mut b = Buffer::do_disco("doc-1", "src/a.ts", raw.into(), false, false);
        b.editado(draft.into());
        b
    }

    #[test]
    fn sujeira() {
        assert!(!buf("a\nb", "a\nb").sujo());
        assert!(buf("a\nb", "a\nb!").sujo());
        assert!(!buf("a\r\nb", "a\nb").sujo());
        let raws = ["", "a\nb", "a\r\nb", "a\rb", "a\r\nb\nc\rd", "\r\n", "\r", "a\r", "a\r\n\r\n", "\r\r\n"];
        let drafts = ["", "a", "a\nb", "a\nb\nc\nd", "a\nb\nc\nd!", "\n", "\n\n", "a\n", "a\n\n", "a\n\n\n", "a\r\nb", "a\rb", "ab"];
        for raw in raws {
            let limpo = normalizar_quebras(raw);
            assert!(!buf(raw, &limpo).sujo(), "{raw:?}");
            for d in drafts {
                assert_eq!(buf(raw, d).sujo(), d != limpo, "{raw:?} {d:?}");
            }
        }
    }

    #[test]
    fn quebras() {
        assert_eq!(quebra_de("a\rb"), FimDeLinha::Cr);
        assert_eq!(quebra_de("a\r\nb"), FimDeLinha::CrLf);
        assert_eq!(para_disco("a\nb", FimDeLinha::Cr), "a\rb");
    }

    #[test]
    fn salvamento_atrasado() {
        let mut b = buf("a\nb", "a\nb\nc");
        b.gravado(para_disco("a\nb", b.sujeira().newline), false);
        assert!(b.sujo());
        b.editado("a\nb".into());
        assert!(!b.sujo());
    }

    #[test]
    fn escolha_do_formatador() {
        let mut b = buf("a\r\nb", "a\nc");
        let quebra = |b: &Buffer| b.sujeira().newline;
        assert_eq!(quebra(&b), FimDeLinha::CrLf);
        b.escolher_quebra(FimDeLinha::Lf);
        assert_eq!(quebra(&b), FimDeLinha::Lf);
        b.adotar_disco("a\rb".into(), false);
        assert_eq!(quebra(&b), FimDeLinha::Lf, "a adoção mantém a escolha");
        b.gravado("a\nc".into(), false);
        assert!(!b.sujo());
        assert_eq!(quebra(&b), FimDeLinha::Lf);
        b.escolher_quebra(FimDeLinha::CrLf);
        b.editado("a\nc".into());
        assert_eq!(quebra(&b), FimDeLinha::Lf, "texto igual ao disco apaga a escolha");
    }

    #[test]
    fn recuperacao_compativel_no_fim_de_linha() {
        let ida_e_volta = |b: &Buffer| {
            let r = Recuperacao { buffers: vec![br("d1", "a.ts", Some(b.sujeira()))], ..Default::default() };
            let (t, _) = codificar_recuperacao("/p", &r);
            let s = decodificar_recuperacao(&t, "/p").0.buffers.remove(0).dirty.unwrap();
            (t, Buffer::recuperado(&b.doc_id, &b.path, s))
        };
        let mut b = buf("a\r\nb", "a\nc");
        let (t, volta) = ida_e_volta(&b);
        assert!(t.contains(r#""newline":"\r\n""#), "{t}");
        assert_eq!((volta.sujeira().newline, volta.quebra_formatador), (FimDeLinha::CrLf, None));
        b.escolher_quebra(FimDeLinha::Lf);
        let (t, volta) = ida_e_volta(&b);
        assert!(t.contains(r#""newline":"\n""#), "{t}");
        assert_eq!(volta, b);
        let s = Sujeira { raw: "um\r\n".into(), bom: false, newline: FimDeLinha::CrLf, draft: "um\r\ndois\r\n".into(), read_only: false };
        assert_eq!(Buffer::recuperado("d1", "a.ts", s).draft(), "um\ndois\n", "rascunho da 0.2.12 volta em LF");
    }

    fn sujeira_de(raw: &str, draft: &str) -> Option<Sujeira> {
        Some(Sujeira { raw: raw.into(), bom: false, newline: FimDeLinha::Lf, draft: draft.into(), read_only: false })
    }
    fn br(doc: &str, path: &str, dirty: Option<Sujeira>) -> BufferRecuperado {
        BufferRecuperado { doc_id: doc.into(), path: path.into(), cursor: None, scroll: None, dirty }
    }
    fn exemplo() -> Recuperacao {
        Recuperacao {
            workspace: Some("{\"version\":1}".into()),
            layout: Some("layout-x".into()),
            split: Some(0.4),
            buffers: vec![
                BufferRecuperado { cursor: Some(crate::caminhos::Cursor { line: 3, col: 2 }), ..br("d1", "src/a.ts", sujeira_de("a", "a!")) },
                br("d2", "src/b.ts", None),
            ],
            conflicts: vec![RascunhoConflito { path: "src/c.ts".into(), origin: "<<<<<<< x".into(), draft: "final".into(), revision: "rev-1".into() }],
        }
    }

    #[test]
    fn recuperacao_ida_e_volta() {
        let (t, notas) = codificar_recuperacao("C:/p", &exemplo());
        assert!(notas.is_empty());
        let (r, _) = decodificar_recuperacao(&t, "C:/p");
        assert_eq!(r.layout.as_deref(), Some("layout-x"));
        assert_eq!(r.split, Some(0.4));
        assert_eq!(r.buffers[0].dirty.as_ref().unwrap().draft, "a!");
        assert_eq!(r.buffers[0].cursor, Some(crate::caminhos::Cursor { line: 3, col: 2 }));
        assert_eq!(r.buffers[1].dirty, None);
        assert_eq!(r.conflicts[0].revision, "rev-1");
    }

    #[test]
    fn recuperacao_absoluto_e_rascunho() {
        let r = Recuperacao {
            workspace: Some("{\"version\":1}".into()),
            buffers: vec![br("loose", "C:/arquivos/a.ts", sujeira_de("a", "b")), br("draft", "", sujeira_de("", "novo"))],
            ..Default::default()
        };
        let (t, _) = codificar_recuperacao("C:/p", &r);
        assert_eq!(decodificar_recuperacao(&t, "C:/p").0.buffers.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["C:/arquivos/a.ts", ""]);
    }

    #[test]
    fn recuperacao_de_outro_projeto_ou_quebrada() {
        let (t, _) = codificar_recuperacao("C:/p", &exemplo());
        let (r, _) = decodificar_recuperacao(&t, "D:/outro");
        assert!(r.buffers.is_empty() && r.conflicts.is_empty());
        assert!(decodificar_recuperacao("{não é json", "C:/p").0.buffers.is_empty());
        assert_eq!(decodificar_recuperacao("{\"version\":99,\"project\":\"C:/p\"}", "C:/p").1.len(), 1);
    }

    #[test]
    fn recuperacao_descarta_invalidos() {
        let cru = json!({"version": 1, "project": "C:/p", "workspace": null, "layout": null, "split": null, "conflicts": [],
            "buffers": [
                {"docId": "d1", "path": "../fora.ts", "cursor": null, "dirty": null},
                {"docId": "d2", "path": ".git/config", "cursor": null, "dirty": null},
                {"docId": "d3", "path": "ok.ts", "cursor": null, "dirty": null},
                {"docId": "d3", "path": "ok2.ts", "cursor": null, "dirty": null}]});
        let (r, notas) = decodificar_recuperacao(&cru.to_string(), "C:/p");
        assert_eq!(r.buffers.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["ok.ts"]);
        assert!(notas.len() >= 3);
        let cru = json!({"version": 1, "project": "P", "workspace": null, "layout": null, "split": 2, "conflicts": [],
            "buffers": [{"docId": "d1", "path": "a.ts", "cursor": {"line": 0, "col": 1}, "dirty": null}]});
        let (r, _) = decodificar_recuperacao(&cru.to_string(), "P");
        assert_eq!(r.split, None);
        assert_eq!(r.buffers[0].cursor, None);
    }

    #[test]
    fn limites() {
        let grande = "x".repeat(MAX_RASCUNHO + 1);
        let r = Recuperacao { buffers: vec![br("d1", "a.ts", sujeira_de("a", &grande))], conflicts: vec![], ..exemplo() };
        let (t, notas) = codificar_recuperacao("C:/p", &r);
        assert!(!notas.is_empty());
        assert_eq!(decodificar_recuperacao(&t, "C:/p").0.buffers[0].dirty, None);
        let pedaco = "y".repeat(MAX_RASCUNHO);
        let buffers = (0..3).map(|i| br(&format!("d{i}"), &format!("f{i}.ts"), sujeira_de("a", &pedaco))).collect();
        let (t, notas) = codificar_recuperacao("C:/p", &Recuperacao { buffers, conflicts: vec![], ..exemplo() });
        assert!(tamanho_js(&t) <= MAX_RECUPERACAO);
        assert!(!notas.is_empty());
    }

    #[test]
    fn mais_de_50_abas() {
        let buffers = (0..52).map(|i| br(&format!("d{i}"), &format!("f{i}.ts"), sujeira_de("a", "b"))).collect();
        let (t, notas) = codificar_recuperacao("/p", &Recuperacao { buffers, ..Default::default() });
        assert!(notas.iter().any(|n| n.contains("Mais de 50 abas") && n.contains("2 não foram guardados")), "{notas:?}");
        assert_eq!(serde_json::from_str::<Value>(&t).unwrap()["buffers"].as_array().unwrap().len(), 50);
        let buffers = (0..51).map(|i| br(&format!("d{i}"), &format!("f{i}.ts"), None)).collect();
        assert!(codificar_recuperacao("/p", &Recuperacao { buffers, ..Default::default() }).1.is_empty());
    }

    #[derive(Default)]
    struct Memoria {
        mapa: BTreeMap<String, String>,
        cheio: bool,
    }
    impl Chaves for Memoria {
        fn ler(&self, c: &str) -> Option<String> {
            self.mapa.get(c).cloned()
        }
        fn gravar(&mut self, c: &str, t: &str) -> Result<(), String> {
            if self.cheio {
                return Err("cheio".into());
            }
            self.mapa.insert(c.into(), t.into());
            Ok(())
        }
        fn apagar(&mut self, c: &str) {
            self.mapa.remove(c);
        }
        fn chaves(&self) -> Vec<String> {
            self.mapa.keys().cloned().collect()
        }
    }
    fn memoria(v: &[(&str, &str)]) -> Memoria {
        Memoria { mapa: v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), cheio: false }
    }

    #[test]
    fn grafias_e_migracao() {
        let chaves: HashSet<_> = ["D:\\Proj", "d:\\proj", "D:\\Proj\\.", "D:/Proj/"].iter().map(|p| chave_recuperacao(p)).collect();
        assert_eq!(chaves, ["orquestrador.editor:d:\\proj".to_string()].into_iter().collect());
        assert_eq!(normalizar_projeto("D:\\Proj\\.\\"), "d:\\proj");
        assert_eq!(chave_recuperacao(""), "orquestrador.editor:__sem-projeto__");
        let (t, _) = codificar_recuperacao("D:\\Proj\\.", &exemplo());
        assert_eq!(decodificar_recuperacao(&t, "d:\\proj").0.buffers.len(), 2);

        let mut m = memoria(&[("orquestrador.editor:D:\\Proj\\.", "antigo"), ("orquestrador.editor:E:\\outro", "x")]);
        assert_eq!(ler_recuperacao(&mut m, "D:\\Proj").as_deref(), Some("antigo"));
        assert_eq!(m.chaves(), ["orquestrador.editor:E:\\outro", "orquestrador.editor:d:\\proj"]);
        let mut ambos = memoria(&[("orquestrador.editor:d:\\proj", "novo"), ("orquestrador.editor:D:\\Proj", "velho")]);
        assert_eq!(ler_recuperacao(&mut ambos, "D:\\Proj").as_deref(), Some("novo"));
        assert_eq!(ambos.mapa.len(), 2);
        assert_eq!(ler_recuperacao(&mut Memoria::default(), "D:\\Proj"), None);
        assert_eq!(ler_recuperacao(&mut memoria(&[("orquestrador.editor:__sem-projeto__", "s")]), "").as_deref(), Some("s"));
        let mut cheio = memoria(&[("orquestrador.editor:D:\\Proj", "antigo")]);
        cheio.cheio = true;
        assert_eq!(ler_recuperacao(&mut cheio, "D:\\Proj").as_deref(), Some("antigo"));
        assert_eq!(cheio.chaves(), ["orquestrador.editor:D:\\Proj"]);
    }

    #[test]
    fn proporcao_e_layout_sem_abas() {
        let (t, _) = codificar_recuperacao("/p", &Recuperacao { split: Some(0.3), ..Default::default() });
        assert_eq!(decodificar_recuperacao(&t, "/p").0.split, Some(0.3));
        let (t, _) = codificar_recuperacao("/p", &Recuperacao { layout: Some("{\"x\":1}".into()), ..Default::default() });
        assert_eq!(decodificar_recuperacao(&t, "/p").0.layout.as_deref(), Some("{\"x\":1}"));
    }

    #[test]
    fn arquivo_chaves_grava_e_rele() {
        let pasta = std::env::temp_dir().join(format!("orq-editor-chaves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pasta);
        let arq = pasta.join("rec.json");
        let mut a = ArquivoChaves::abrir(Some(arq.clone()));
        a.gravar("k", "v").unwrap();
        assert_eq!(ArquivoChaves::abrir(Some(arq.clone())).ler("k").as_deref(), Some("v"));
        a.apagar("k");
        assert_eq!(ArquivoChaves::abrir(Some(arq)).ler("k"), None);
        let _ = std::fs::remove_dir_all(&pasta);
    }


    #[test]
    fn recuperacao_v1_rejeita_rascunho_posicional() {
        let texto = json!({"version": 1, "project": "/p", "buffers": [
            {"docId": "d", "path": "a.ts", "dirty": ["a", false, "\n", "b", false]}
        ]});
        let (r, notas) = decodificar_recuperacao(&texto.to_string(), "/p");
        assert!(r.buffers[0].dirty.is_none());
        assert_eq!(notas, ["Rascunho de a.ts inválido descartado."]);
    }

    #[test]
    fn recuperacao_v1_rejeita_quebra_que_nao_e_string() {
        let texto = json!({"version": 1, "project": "/p", "buffers": [
            {"docId": "d", "path": "a.ts", "dirty": {"raw": "a", "bom": false, "newline": {"\n": null}, "draft": "b", "readOnly": false}}
        ]});
        let (r, notas) = decodificar_recuperacao(&texto.to_string(), "/p");
        assert!(r.buffers[0].dirty.is_none());
        assert_eq!(notas, ["Rascunho de a.ts inválido descartado."]);
    }
}
