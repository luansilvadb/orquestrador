//! O que o compilador respondeu, ligado ao que há em cada arquivo: daqui sai o grafo.
use super::pontos::{Citado, Como, Fonte, Modulo, Papel, Traz};
use crate::ide::files;
use crate::ide::saude::caminho::{ate_a_raiz, nome_de, pasta_de};
use crate::ide::saude::fallow::Imports;
use crate::ide::saude::grafo::julgar::{alcancados, Grafo, No};
use crate::ide::saude::grafo::lsp::{Alvo, Conversa, Falha};
use crate::ide::saude::leitura::{em_paralelo, ler};
use crate::ide::saude::lingua::Lingua;
use crate::ide::saude::{Ferramenta, Item, Lugar, TETO_DO_TEXTO};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// De quem é um nome.
enum Dono {
    /// Deste nó.
    De(usize),
    /// De uma biblioteca, ou da linguagem.
    DeFora,
    /// O compilador não sabe, ou aponta para o que só repete o que está escrito noutro lugar.
    NaoSabe,
}

pub(super) struct Ligacoes<'a> {
    fontes: &'a [Fonte],
    /// Os primeiros são os arquivos, cada um o que faz ao ser carregado; depois, os pontos, na ordem dos arquivos.
    nos: Vec<No>,
    /// O número do primeiro ponto de cada arquivo.
    primeiro: Vec<usize>,
    /// Em minúsculas: o disco não as diferencia, e o compilador pode responder com outras.
    por_caminho: HashMap<String, usize>,
    por_nome: HashMap<&'a str, Vec<usize>>,
    /// O que cada arquivo exporta, e os arquivos que ele passa adiante inteiros.
    exporta: Vec<HashSet<usize>>,
    repassa: Vec<Vec<usize>>,
    /// Quem usa um arquivo como um valor, e qual.
    inteiros: Vec<(usize, usize)>,
    /// Os arquivos que cada um traz.
    traz: Vec<HashSet<usize>>,
    /// Os que são de um pacote feito para ser publicado: o que eles exportam é de quem está de fora.
    publicos: HashSet<usize>,
    /// Os nomes dos pacotes do projeto.
    pacotes: Vec<String>,
    /// Se o programa, e se os testes, trazem inteiro um arquivo que não se sabe qual é.
    traz_qualquer: [bool; 2],
}

impl<'a> Ligacoes<'a> {
    pub(super) fn novas(dir: &Path, fontes: &'a [Fonte], arquivos: &[String]) -> Result<Ligacoes<'a>, String> {
        let no = |nome: &str, fonte: &Fonte, linha: u32, comeco: bool, de_teste: bool| No {
            nome: nome.into(),
            lugar: Lugar { arquivo: fonte.caminho.clone(), linha },
            campo: false,
            de_teste,
            comeco,
            visto: true,
            usa: HashSet::new(),
            preenche: HashSet::new(),
        };
        let mut nos: Vec<No> = fontes.iter().map(|f| no("", f, 1, true, f.de_teste)).collect();
        let (mut primeiro, mut exporta) = (Vec::with_capacity(fontes.len()), vec![HashSet::new(); fontes.len()]);
        let mut por_nome: HashMap<&str, Vec<usize>> = HashMap::new();
        for (arquivo, fonte) in fontes.iter().enumerate() {
            primeiro.push(nos.len());
            for ponto in &fonte.pontos {
                if ponto.papel != Papel::Teste {
                    por_nome.entry(&ponto.nome).or_default().push(nos.len());
                }
                if ponto.exportado {
                    exporta[arquivo].insert(nos.len());
                }
                let mut novo = no(&ponto.nome, fonte, ponto.linha, ponto.papel == Papel::Fica, fonte.de_teste);
                // O que o arquivo de teste prepara vale para cada teste dele.
                novo.usa.extend((ponto.papel == Papel::Teste).then_some(arquivo));
                nos.push(novo);
            }
        }
        let mut ligacoes = Ligacoes {
            fontes,
            primeiro,
            por_caminho: fontes.iter().enumerate().map(|(i, f)| (f.caminho.to_lowercase(), i)).collect(),
            por_nome,
            repassa: vec![Vec::new(); fontes.len()],
            inteiros: Vec::new(),
            traz: vec![HashSet::new(); fontes.len()],
            publicos: HashSet::new(),
            pacotes: Vec::new(),
            traz_qualquer: [false, true].map(|de_teste| fontes.iter().any(|f| f.traz_qualquer && f.de_teste == de_teste)),
            exporta,
            nos,
        };
        ligacoes.ler_pacotes(dir, arquivos);
        ligacoes.procurar_noutros_textos(dir, arquivos)?;
        Ok(ligacoes)
    }

    fn ler_pacotes(&mut self, dir: &Path, arquivos: &[String]) {
        let ler = |rel: &String| Some((pasta_de(rel).to_string(), serde_json::from_slice::<Value>(&std::fs::read(dir.join(rel)).ok()?).ok()?));
        let manifestos: HashMap<String, Value> = arquivos.iter().filter(|a| nome_de(a) == "package.json").filter_map(ler).collect();
        self.pacotes = manifestos.values().filter_map(|m| m["name"].as_str()).map(String::from).collect();
        for (i, fonte) in self.fontes.iter().enumerate() {
            let manifesto = ate_a_raiz(pasta_de(&fonte.caminho)).find_map(|pasta| manifestos.get(pasta));
            self.publicos.extend(manifesto.is_some_and(publicavel).then_some(i));
        }
    }

    /// O que o compilador não lê pode usar qualquer nome que cite.
    fn procurar_noutros_textos(&mut self, dir: &Path, arquivos: &[String]) -> Result<(), String> {
        let lidos: HashSet<&str> = self.fontes.iter().map(|f| f.caminho.as_str()).collect();
        let outros: Vec<&String> = arquivos.iter().filter(|a| !lidos.contains(a.as_str()) && Ferramenta::Tsc.le(a)).collect();
        let base = files::base_projeto(dir);
        let citados = em_paralelo(&outros, |rel| {
            let texto = ler(dir, &base, rel, TETO_DO_TEXTO).unwrap_or_default();
            let palavras = texto.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'));
            palavras.filter_map(|p| self.por_nome.get(p)).flatten().copied().collect::<HashSet<usize>>()
        }, |_| {})?;
        for i in citados.into_iter().flatten() {
            self.nos[i].comeco = true;
        }
        Ok(())
    }

    /// Pergunta que arquivos cada um traz, e o que ele passa adiante pelo nome.
    pub(super) fn modulos(&mut self, conversa: &Conversa) -> Result<(), Falha> {
        let fontes = self.fontes;
        self.nomes(conversa, &(0..fontes.len()).collect::<Vec<_>>(), |citado, _| citado.como == Como::Exporta)?;
        let todos: Vec<(usize, &Modulo)> = fontes.iter().enumerate().flat_map(|(i, f)| f.modulos.iter().map(move |m| (i, m))).collect();
        let em: Vec<_> = todos.iter().map(|&(arquivo, modulo)| (arquivo, fontes[arquivo].posicao(modulo.em))).collect();
        for ((arquivo, modulo), alvos) in todos.into_iter().zip(conversa.de_quem(&em)?) {
            self.modulo(arquivo, modulo, &alvos);
        }
        for (de, trazido) in std::mem::take(&mut self.inteiros) {
            let tudo = self.tudo_de(trazido);
            self.nos[de].usa.extend(tudo);
            self.nos[de].usa.insert(trazido);
        }
        Ok(())
    }

    fn modulo(&mut self, arquivo: usize, modulo: &Modulo, alvos: &[Alvo]) {
        let do_projeto: Vec<usize> = alvos.iter().filter_map(|a| self.por_caminho.get(&a.arquivo.to_lowercase()).copied()).collect();
        let de = self.no_em(arquivo, modulo.onde);
        for &trazido in &do_projeto {
            self.traz[arquivo].insert(trazido);
            match modulo.traz {
                Traz::Nomes => {}
                Traz::Nada => drop(self.nos[de].usa.insert(trazido)),
                Traz::Repassa => self.repassa[arquivo].push(trazido),
                Traz::Tudo => self.inteiros.push((de, trazido)),
            }
        }
        let so_declara = |i: &usize| self.fontes[*i].so_declara;
        let achou = if do_projeto.is_empty() { !self.pode_ser_daqui(modulo, alvos) } else { !do_projeto.iter().any(so_declara) };
        self.traz_qualquer[usize::from(self.fontes[arquivo].de_teste)] |= !achou && modulo.traz == Traz::Tudo;
    }

    /// Marca o que se usa de fora do que está escrito aqui.
    pub(super) fn comecar_por(&mut self, imports: &Imports) {
        let do_programa: Vec<usize> = (0..self.fontes.len()).filter(|&i| !self.fontes[i].de_teste).collect();
        let importados: HashSet<usize> = do_programa.iter().flat_map(|&i| self.traz[i].iter().copied().filter(move |&outro| outro != i)).collect();
        let sem_uso = |no: &usize| imports.sem_uso.contains(&(self.nos[*no].lugar.arquivo.clone(), self.nos[*no].nome.clone()));
        let mut de_fora = HashSet::new();
        for i in do_programa {
            if imports.comecos.contains(&self.fontes[i].caminho) || self.publicos.contains(&i) {
                de_fora.extend(self.tudo_de(i));
            } else if !importados.contains(&i) {
                // Quem o traz usa um atalho que o compilador não entende, ou o acha pela pasta. O fallow pode saber quem é.
                de_fora.extend(self.tudo_de(i).into_iter().filter(|no| !sem_uso(no)));
            }
        }
        for i in de_fora {
            self.nos[i].comeco = true;
        }
    }

    /// Pergunta de quem é cada nome que o programa cita, dos que se julgam.
    pub(super) fn programa(&mut self, conversa: &Conversa) -> Result<(), Falha> {
        let do_programa: Vec<usize> = (0..self.fontes.len()).filter(|&i| !self.fontes[i].de_teste).collect();
        let comeco: Vec<bool> = self.nos.iter().map(|no| no.comeco).collect();
        self.nomes(conversa, &do_programa, |citado, deste_nome| citado.como != Como::Exporta && deste_nome.iter().any(|&i| !comeco[i]))
    }

    /// Pergunta de quem é cada nome dos testes que podem alcançar algo que o programa não alcança: deles se quer saber tudo.
    pub(super) fn testes(&mut self, conversa: &Conversa) -> Result<(), Falha> {
        let vivos = alcancados(&self.nos, (0..self.nos.len()).filter(|&i| self.nos[i].comeco && !self.nos[i].de_teste));
        let morto = |i: &usize| !vivos.contains(i) && !self.nos[*i].de_teste;
        let nomes: HashSet<&str> = (0..self.nos.len()).filter(morto).map(|i| self.nos[i].nome.as_str()).collect();
        let cita = |f: &Fonte| f.citados.iter().any(|c| nomes.contains(&f.texto[c.trecho.clone()]));
        let usa = |i: usize| (i..=i).chain(self.primeiro[i]..self.primeiro[i] + self.fontes[i].pontos.len()).any(|no| self.nos[no].usa.iter().any(morto));
        let de_teste: Vec<usize> = (0..self.fontes.len()).filter(|&i| self.fontes[i].de_teste).collect();
        let mut alcancam: HashSet<usize> = de_teste.iter().copied().filter(|&i| cita(&self.fontes[i]) || usa(i)).collect();
        // E os que os usam, por meio deles.
        loop {
            let antes = alcancam.len();
            let por_eles: Vec<usize> = de_teste.iter().copied().filter(|&i| !self.traz[i].is_disjoint(&alcancam)).collect();
            alcancam.extend(por_eles);
            if alcancam.len() == antes {
                break;
            }
        }
        self.nomes(conversa, &alcancam.into_iter().collect::<Vec<_>>(), |citado, _| citado.como != Como::Exporta)
    }

    /// Pergunta de quem são os nomes citados em `arquivos` que `interessa` aceita, vendo também o que há com cada nome.
    fn nomes(&mut self, conversa: &Conversa, arquivos: &[usize], interessa: impl Fn(&Citado, &[usize]) -> bool) -> Result<(), Falha> {
        let fontes = self.fontes;
        let mut perguntas = Vec::new();
        for &arquivo in arquivos {
            let fonte = &fontes[arquivo];
            let onde_se_escreve: HashSet<usize> = fonte.pontos.iter().map(|p| p.nome_em).collect();
            for citado in fonte.citados.iter().filter(|c| !onde_se_escreve.contains(&c.trecho.start)) {
                let Some(deste_nome) = self.por_nome.get(&fonte.texto[citado.trecho.clone()]).filter(|n| interessa(citado, n)) else { continue };
                if citado.como == Como::Texto {
                    let de = self.no_em(arquivo, citado.trecho.start);
                    self.nos[de].usa.extend(deste_nome);
                } else {
                    perguntas.push((arquivo, citado));
                }
            }
        }
        let em: Vec<_> = perguntas.iter().map(|&(arquivo, citado)| (arquivo, fontes[arquivo].posicao(citado.trecho.start))).collect();
        for ((arquivo, citado), alvos) in perguntas.into_iter().zip(conversa.de_quem(&em)?) {
            self.nome(arquivo, citado, &alvos);
        }
        Ok(())
    }

    fn nome(&mut self, arquivo: usize, citado: &Citado, alvos: &[Alvo]) {
        let mut donos: Vec<usize> = Vec::new();
        let mut sabe = !alvos.is_empty();
        for alvo in alvos {
            match self.dono(alvo) {
                Dono::De(no) => donos.push(no),
                Dono::DeFora => {}
                Dono::NaoSabe => sabe = false,
            }
        }
        if sabe && citado.como == Como::Exporta {
            self.exporta[arquivo].extend(donos);
            return;
        }
        // Pode ser qualquer um com este nome, também quando se traz um arquivo que não se sabe qual é.
        if !sabe || self.traz_qualquer[usize::from(self.fontes[arquivo].de_teste)] {
            donos.extend(&self.por_nome[&self.fontes[arquivo].texto[citado.trecho.clone()]]);
        }
        let de = self.no_em(arquivo, citado.trecho.start);
        self.nos[de].usa.extend(donos);
    }

    /// Se um módulo que não é nenhum dos arquivos lidos pode ser um deles, por um caminho que o compilador não entende.
    fn pode_ser_daqui(&self, modulo: &Modulo, alvos: &[Alvo]) -> bool {
        let caminho = modulo.caminho.as_str();
        if let Some(alvo) = alvos.first() {
            return matches!(self.dono(alvo), Dono::NaoSabe);
        }
        let de_codigo = !nome_de(caminho).contains('.') || Lingua::de(caminho).is_some();
        let do_projeto = caminho.starts_with(['.', '/', '~', '#']) || caminho.starts_with("@/") || self.de_um_pacote_daqui(caminho);
        do_projeto && de_codigo
    }

    fn de_um_pacote_daqui(&self, caminho: &str) -> bool {
        self.pacotes.iter().any(|p| caminho.strip_prefix(p.as_str()).is_some_and(|resto| resto.is_empty() || resto.starts_with('/')))
    }

    fn dono(&self, alvo: &Alvo) -> Dono {
        if let Some(&arquivo) = self.por_caminho.get(&alvo.arquivo.to_lowercase()) {
            let fonte = &self.fontes[arquivo];
            return match fonte.byte(alvo.em).filter(|byte| !fonte.de_fora.iter().any(|t| t.contains(byte))) {
                Some(byte) => Dono::De(self.no_em(arquivo, byte)),
                None => Dono::NaoSabe,
            };
        }
        // Nas bibliotecas instaladas pode haver um atalho para um pacote do próprio projeto.
        match alvo.arquivo.rsplit_once("node_modules/") {
            Some((_, pacote)) if self.de_um_pacote_daqui(pacote) => Dono::NaoSabe,
            Some(_) => Dono::DeFora,
            // Fora do projeto, o caminho vem inteiro. Dentro, é o que o Git ignora, montado a partir do que está aqui.
            None if alvo.arquivo.contains(':') || alvo.arquivo.starts_with("file://") => Dono::DeFora,
            None => Dono::NaoSabe,
        }
    }

    /// O nó que está em volta: o ponto mais de dentro, ou o próprio arquivo.
    fn no_em(&self, arquivo: usize, byte: usize) -> usize {
        self.fontes[arquivo].pontos.iter().rposition(|p| p.trecho.contains(&byte)).map_or(arquivo, |i| self.primeiro[arquivo] + i)
    }

    /// Tudo o que se tem ao trazer o arquivo inteiro.
    fn tudo_de(&self, arquivo: usize) -> HashSet<usize> {
        let (mut falta, mut vistos, mut tudo) = (vec![arquivo], HashSet::from([arquivo]), HashSet::new());
        while let Some(i) = falta.pop() {
            tudo.extend(&self.exporta[i]);
            falta.extend(self.repassa[i].iter().filter(|r| vistos.insert(**r)));
        }
        tudo
    }

    /// As tarefas, na ordem dos arquivos.
    pub(super) fn julgar(self) -> Vec<Item> {
        Grafo { nos: self.nos, ferramenta: Ferramenta::Tsc }.julgar(|_| Vec::new())
    }
}

/// Se o pacote é feito para outros o usarem: o que o npm pede para publicar, sem o `private` que o proíbe, e o que se importa dele.
fn publicavel(manifesto: &Value) -> bool {
    let tem = |campo: &str| manifesto.get(campo).is_some();
    let de_importar = ["main", "module", "exports", "types", "typings", "files", "publishConfig"];
    manifesto["private"] != true && tem("name") && tem("version") && de_importar.into_iter().any(tem)
}
