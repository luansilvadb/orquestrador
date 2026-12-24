//! O que o compilador respondeu, ligado ao que há em cada arquivo: daqui sai o grafo.
use super::pontos::{de_nome, Citado, Como, Fonte, Modulo, Papel, Ponto, Traz};
use super::tipos::Bibliotecas;
use crate::ide::saude::caminho::{ate_a_raiz, nome_de, pasta_de};
use crate::ide::saude::fallow::Imports;
use crate::ide::saude::grafo::citados_em;
use crate::ide::saude::grafo::julgar::{alcancados, Grafo, No};
use crate::ide::saude::grafo::lsp::{Alvo, Conversa, Falha};
use crate::ide::saude::lingua::Lingua;
use crate::ide::saude::{Ferramenta, Item, Lugar};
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
    /// Quem do programa traz um módulo que não é do projeto, e o caminho dele.
    de_bibliotecas: Vec<(usize, String)>,
    /// Os arquivos do programa que alguém de fora traz, ou roda.
    comecam: HashSet<usize>,
}

impl<'a> Ligacoes<'a> {
    pub(super) fn novas(dir: &Path, fontes: &'a [Fonte], arquivos: &[String]) -> Result<Ligacoes<'a>, String> {
        let no = |nome: &str, fonte: &Fonte, linha: u32, comeco: bool, de_teste: bool| No {
            nome: nome.into(),
            lugar: Lugar { arquivo: fonte.caminho.clone(), linha },
            campo_de: None,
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
            let daqui = nos.len();
            primeiro.push(daqui);
            for (i, ponto) in fonte.pontos.iter().enumerate() {
                if ponto.papel != Papel::Teste {
                    por_nome.entry(&ponto.nome).or_default().push(nos.len());
                }
                if ponto.exportado {
                    exporta[arquivo].insert(nos.len());
                }
                let mut novo = no(&ponto.nome, fonte, ponto.linha, ponto.papel == Papel::Fica, fonte.de_teste);
                // O que o arquivo de teste prepara vale para cada teste dele.
                novo.usa.extend((ponto.papel == Papel::Teste).then_some(arquivo));
                if let Some(membro) = ponto.membro {
                    let classe = daqui + membro.classe;
                    novo.nome = format!("{}.{}", nos[classe].nome, ponto.nome);
                    novo.campo_de = membro.campo.then_some(classe);
                    novo.usa.insert(classe);
                    if membro.nasce_preenchido && membro.campo {
                        nos[classe].preenche.insert(daqui + i);
                    }
                }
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
            de_bibliotecas: Vec::new(),
            comecam: HashSet::new(),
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
        for i in citados_em(dir, &outros, &self.por_nome)? {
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
        let de_teste = self.fontes[arquivo].de_teste;
        let achou = if do_projeto.is_empty() { !self.pode_ser_daqui(modulo, alvos) } else { !do_projeto.iter().any(so_declara) };
        self.traz_qualquer[usize::from(de_teste)] |= !achou && modulo.traz == Traz::Tudo;
        let de_biblioteca = !modulo.caminho.starts_with(['.', '/']) && e_de_codigo(&modulo.caminho);
        if do_projeto.is_empty() && !de_teste && modulo.traz != Traz::Nada && de_biblioteca {
            self.de_bibliotecas.push((arquivo, modulo.caminho.clone()));
        }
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
                self.comecam.insert(i);
            } else if !importados.contains(&i) {
                self.comecam.insert(i);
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
        // Do que já se sabe que fica, só interessa a classe de quem outra herda.
        let maes: HashSet<&str> = self.fontes.iter().flat_map(|f| f.maes.values()).flatten().map(String::as_str).collect();
        let interessa: Vec<bool> = self.nos.iter().map(|no| !no.comeco || maes.contains(no.nome.as_str())).collect();
        self.nomes(conversa, &do_programa, |citado, deste_nome| citado.como != Como::Exporta && deste_nome.iter().any(|&i| interessa[i]))
    }

    /// Os módulos que o programa traz de fora do projeto.
    pub(super) fn de_bibliotecas(&self) -> impl Iterator<Item = &str> {
        self.de_bibliotecas.iter().map(|(_, caminho)| caminho.as_str())
    }

    /// Liga cada classe aos métodos públicos que alguém pode chamar nela sem que se veja: um objeto serve para tudo o que pede a
    /// forma dele.
    pub(super) fn ligar_membros(&mut self, conversa: &Conversa, bibliotecas: &Bibliotecas) -> Result<(), Falha> {
        let pedidos: HashSet<&str> = self.fontes.iter().flat_map(|f| &f.pedidos).chain(&bibliotecas.pedidos).map(String::as_str).collect();
        let mut classes: HashMap<&str, HashSet<(usize, usize)>> = HashMap::new();
        for (arquivo, fonte) in self.fontes.iter().enumerate() {
            for (classe, nome) in &fonte.das_classes {
                classes.entry(nome).or_default().insert((arquivo, *classe));
            }
        }
        let (entregues, sem_tipos) = (self.entregues(conversa)?, self.perto_de_uma_sem_tipos(bibliotecas));
        for (arquivo, fonte) in self.fontes.iter().enumerate() {
            for (i, ponto) in fonte.pontos.iter().enumerate() {
                let Some(membro) = ponto.membro.filter(|m| !m.privado) else { continue };
                let (classe, nome) = (self.primeiro[arquivo] + membro.classe, ponto.nome.as_str());
                if entregues.contains(&classe) || sem_tipos.contains(&arquivo) || pedidos.contains(nome) || classes[nome].len() > 1 || self.herda_de_fora(classe) {
                    self.nos[classe].usa.insert(self.primeiro[arquivo] + i);
                }
            }
        }
        Ok(())
    }

    /// O que vai parar na mão de quem está de fora, que chama nele o que quiser: o que o tipo do que se exporta diz.
    fn entregues(&self, conversa: &Conversa) -> Result<HashSet<usize>, Falha> {
        let (mut entregues, mut perguntas) = (HashSet::new(), Vec::new());
        for &arquivo in &self.comecam {
            let exportados = self.tudo_de(arquivo);
            if self.publicos.contains(&arquivo) {
                // Quem usa o pacote chega a tudo o que ele devolve.
                entregues.extend(alcancados(&self.nos, exportados.into_iter().chain([arquivo])));
                continue;
            }
            for outro in self.repassados(arquivo) {
                perguntas.extend(self.fontes[outro].exportados.iter().map(|&byte| (outro, self.fontes[outro].posicao(byte))));
            }
            // O que se exporta sem ser um ponto é o próprio arquivo, e já se perguntou por ele onde se exporta.
            perguntas.extend(exportados.into_iter().filter(|&no| no >= self.fontes.len()).map(|no| {
                let (arquivo, ponto) = self.ponto(no);
                (arquivo, self.fontes[arquivo].posicao(ponto.nome_em))
            }));
        }
        let tipos = conversa.tipos(&perguntas)?;
        let ditos = tipos.iter().flat_map(|tipo| tipo.split(|c| !de_nome(c)));
        let mut falta: Vec<usize> = ditos.filter_map(|nome| self.por_nome.get(nome)).flatten().copied().collect();
        while let Some(no) = falta.pop() {
            if entregues.insert(no) && self.ponto(no).1.so_tipo {
                falta.extend(self.nos[no].usa.iter().filter(|&&usado| usado >= self.fontes.len()));
            }
        }
        Ok(entregues)
    }

    /// Se a classe herda de uma que não é do projeto, que pode chamar o que os tipos dela não dizem: o navegador chama o
    /// `connectedCallback` de um `HTMLElement`.
    fn herda_de_fora(&self, classe: usize) -> bool {
        let (mut classe, mut vistas) = (classe, HashSet::new());
        while vistas.insert(classe) {
            let (arquivo, _) = self.ponto(classe);
            let mae = match self.fontes[arquivo].maes.get(&(classe - self.primeiro[arquivo])) {
                Some(None) => return false,
                Some(Some(mae)) => self.por_nome.get(mae.as_str()),
                None => None,
            };
            let Some(mae) = mae.and_then(|deste_nome| deste_nome.iter().find(|no| self.nos[classe].usa.contains(no))) else { return true };
            classe = *mae;
        }
        true
    }

    /// O arquivo e o ponto de um nó que não é um arquivo.
    fn ponto(&self, no: usize) -> (usize, &'a Ponto) {
        let arquivo = self.primeiro.partition_point(|&primeiro| primeiro <= no) - 1;
        (arquivo, &self.fontes[arquivo].pontos[no - self.primeiro[arquivo]])
    }

    /// Os arquivos a que chega uma biblioteca que não se sabe o que pede: os que têm algum caminho de imports até quem a traz.
    fn perto_de_uma_sem_tipos(&self, bibliotecas: &Bibliotecas) -> HashSet<usize> {
        let mut vizinhos: Vec<Vec<usize>> = vec![Vec::new(); self.fontes.len()];
        for (i, trazidos) in self.traz.iter().enumerate().filter(|(i, _)| !self.fontes[*i].de_teste) {
            for &trazido in trazidos {
                vizinhos[i].push(trazido);
                vizinhos[trazido].push(i);
            }
        }
        let mut falta: Vec<usize> = self.de_bibliotecas.iter().filter(|(_, caminho)| !bibliotecas.conhece(caminho)).map(|(i, _)| *i).collect();
        let mut perto: HashSet<usize> = falta.iter().copied().collect();
        while let Some(i) = falta.pop() {
            falta.extend(vizinhos[i].iter().filter(|v| perto.insert(**v)));
        }
        perto
    }

    /// Pergunta de quem é cada nome dos testes que podem alcançar algo que o programa não alcança: deles se quer saber tudo.
    pub(super) fn testes(&mut self, conversa: &Conversa) -> Result<(), Falha> {
        let vivos = alcancados(&self.nos, (0..self.nos.len()).filter(|&i| self.nos[i].comeco && !self.nos[i].de_teste));
        let morto = |i: &usize| !vivos.contains(i) && !self.nos[*i].de_teste;
        let nomes: HashSet<&str> = (0..self.nos.len()).filter(morto).map(|i| self.nos[i].nome.rsplit('.').next().unwrap_or_default()).collect();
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
        let de = self.no_em(arquivo, citado.trecho.start);
        if sabe && citado.preenche {
            let (campos, outros): (Vec<usize>, Vec<usize>) = donos.into_iter().partition(|&i| self.nos[i].campo_de.is_some());
            self.nos[de].preenche.extend(campos);
            donos = outros;
        }
        // Pode ser qualquer um com este nome, também quando se traz um arquivo que não se sabe qual é.
        if !sabe || self.traz_qualquer[usize::from(self.fontes[arquivo].de_teste)] {
            donos.extend(&self.por_nome[&self.fontes[arquivo].texto[citado.trecho.clone()]]);
        }
        self.nos[de].usa.extend(donos);
    }

    /// Se um módulo que não é nenhum dos arquivos lidos pode ser um deles, por um caminho que o compilador não entende.
    fn pode_ser_daqui(&self, modulo: &Modulo, alvos: &[Alvo]) -> bool {
        let caminho = modulo.caminho.as_str();
        if let Some(alvo) = alvos.first() {
            return matches!(self.dono(alvo), Dono::NaoSabe);
        }
        let do_projeto = caminho.starts_with(['.', '/', '~', '#']) || caminho.starts_with("@/") || self.de_um_pacote_daqui(caminho);
        do_projeto && e_de_codigo(caminho)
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
        self.repassados(arquivo).into_iter().flat_map(|i| &self.exporta[i]).copied().collect()
    }

    /// O arquivo e os que ele passa adiante.
    fn repassados(&self, arquivo: usize) -> HashSet<usize> {
        let (mut falta, mut vistos) = (vec![arquivo], HashSet::from([arquivo]));
        while let Some(i) = falta.pop() {
            falta.extend(self.repassa[i].iter().filter(|r| vistos.insert(**r)));
        }
        vistos
    }

    /// As tarefas, na ordem dos arquivos.
    pub(super) fn julgar(self) -> Vec<Item> {
        Grafo { nos: self.nos, ferramenta: Ferramenta::Tsc }.julgar(|_| Vec::new())
    }
}

/// Se o caminho de um módulo pode ser de código: `./estilo.css` não é.
fn e_de_codigo(caminho: &str) -> bool {
    !nome_de(caminho).contains('.') || Lingua::de(caminho).is_some()
}

/// Se o pacote é feito para outros o usarem: o que o npm pede para publicar, sem o `private` que o proíbe, e o que se importa dele.
fn publicavel(manifesto: &Value) -> bool {
    let tem = |campo: &str| manifesto.get(campo).is_some();
    let de_importar = ["main", "module", "exports", "types", "typings", "files", "publishConfig"];
    manifesto["private"] != true && tem("name") && tem("version") && de_importar.into_iter().any(tem)
}
