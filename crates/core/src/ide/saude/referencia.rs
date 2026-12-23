//! A referência: o limite de cada pasta e de cada função é o que ela já foi de melhor. Na primeira análise é o valor do
//! dia; daí em diante só desce, e qualquer piora, mesmo de 1, aparece até ser desfeita ou aceita.
//!
//! Da função vale o que ela decide (`Funcao::peso`); da pasta, os números crus (`cru`): nomes externos, imports curinga e
//! grupos por import. As áreas ficam de fora porque mudam sem ninguém tocar na pasta (o que é comum depende do projeto
//! inteiro), e a soma das decisões porque sobe com qualquer código novo.
//!
//! **O item novo** não tem o que comparar com ele mesmo. A função aparece a partir de `COMPLEXIDADE_MINIMA`; a pasta, acima
//! da pior entre as outras, fora a que junta o app. Enquanto passa disso ele não ganha limite próprio: continua novo.
//!
//! **A pasta que sempre esteve fora** e volta não traz funções novas com ela. O corte é o commit do último registro que a
//! referência fez com a pasta fora. A função que já existia nela nesse commit começa no valor de agora. A criada depois
//! aparece como nova, mesmo que a pasta ainda estivesse excluída.
//!
//! **O limite só desce com o que está num commit.** A tela mede a cada segundo e meio, e uma função pela metade o levaria a
//! um valor que ela nunca teve. Sem Git, ele não desce.
//!
//! **O que se guarda são eventos**, cada um com o commit em que se viu, e o limite é a soma dos que estão no passado do
//! commit aberto. Trocar de branch não traz a melhora feita no outro, e voltar a traz de novo.
//!
//! **Mover e renomear** não zeram: a função é seguida pela semelhança do texto (`Historico::origens`) e a pasta pelos
//! arquivos dela (`partida::para_onde`). O limite do lugar antigo também fica guardado, e apagar uma função num commit para
//! a recriar no outro, no mesmo arquivo e com o mesmo nome, dá no limite de antes.
use super::caminho::{ate_a_raiz, excluido, pasta_de, sob};
use super::cru::Crua;
use super::decisoes::Peso;
use super::funcoes::nome_da_chave;
use super::historico::Lugar;
use super::leitura::{carimbo, Carimbo};
use super::partida::{para_onde, Arquivos};
use super::{Analisador, Historico, Modulo, SemHistorico, COMPLEXIDADE_MINIMA};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Sobe quando a conta de alguma das medidas muda: os limites de antes seriam de outra coisa, e a referência recomeça.
const CONTA: u32 = 1;

/// O máximo que uma função nova decide sem aparecer.
const FUNCAO_NOVA: usize = COMPLEXIDADE_MINIMA as usize - 1;

/// Com mais eventos que isto, os antigos viram um só.
const EVENTOS: usize = 400;

/// Os números de uma pasta que a referência acompanha, na ordem de `DAS_PASTAS`; `None` é o que não se sabe.
type Numeros = [Option<usize>; 3];

const DAS_PASTAS: [Medido; 3] = [Medido::NomesExternos, Medido::ImportsCuringa, Medido::GruposPorImport];

/// O que se compara com a referência.
#[derive(Clone, Debug, PartialEq)]
pub enum Medido {
    NomesExternos,
    ImportsCuringa,
    GruposPorImport,
    Funcao {
        arquivo: String,
        /// O nome dela no arquivo, com o tipo e o trait.
        chave: String,
        /// A partir de 1.
        linha: u32,
    },
}

/// Um valor que passou do limite.
#[derive(Clone, Debug, PartialEq)]
pub struct Piora {
    /// A pasta medida ou, da função, a que tem o arquivo.
    pub pasta: String,
    pub medido: Medido,
    pub limite: usize,
    pub atual: usize,
    /// O item ainda não tem limite próprio, e este é o dos novos.
    pub novo: bool,
}

impl Piora {
    pub fn titulo(&self) -> String {
        match &self.medido {
            Medido::NomesExternos => "Nomes externos".into(),
            Medido::ImportsCuringa => "Imports curinga".into(),
            Medido::GruposPorImport => "Grupos por import".into(),
            Medido::Funcao { chave, .. } => nome_da_chave(chave),
        }
    }

    /// "12 → 13"; do que é novo, só o valor.
    pub fn numeros(&self) -> String {
        if self.novo {
            self.atual.to_string()
        } else {
            format!("{} → {}", self.limite, self.atual)
        }
    }

    /// O que o limite de um item novo é; `None` quando ele é o próprio valor de antes.
    pub fn porque(&self) -> Option<String> {
        let texto = match self.medido {
            Medido::Funcao { .. } => format!("função nova: aparece a partir de {COMPLEXIDADE_MINIMA}"),
            _ => format!("pasta nova: o máximo entre as outras é {}", self.limite),
        };
        self.novo.then_some(texto)
    }
}

/// O que se achou ao comparar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comparacao {
    /// As pastas em ordem de caminho e, depois delas, as funções.
    pub pioras: Vec<Piora>,
    /// Por que não se comparou, ou o que não deu para guardar.
    pub aviso: Option<String>,
}

/// As pastas a mostrar com o que piorou em cada uma; no fim, as que só aparecem por isso.
pub fn com_pioras(mut modulos: Vec<Modulo>, pioras: &[Piora]) -> Vec<Modulo> {
    for piora in pioras {
        match modulos.iter_mut().find(|m| m.caminho == piora.pasta) {
            Some(modulo) => modulo.pioras.push(piora.clone()),
            None => modulos.push(Modulo { pioras: vec![piora.clone()], ..Modulo::sem_medidas(&piora.pasta) }),
        }
    }
    modulos
}

/// O que uma análise mediu para a referência.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Medida(Arc<Dados>);

#[derive(Debug, Default, PartialEq)]
struct Dados {
    pastas: BTreeMap<String, Numeros>,
    /// De quantas pastas de fora cada uma depende: diz qual é a que junta o app.
    externas: BTreeMap<String, usize>,
    funcoes: Vec<Peso>,
    /// Os arquivos de código como foram lidos; `None` no que não pôde ser.
    arquivos: BTreeMap<String, Option<Carimbo>>,
    /// Em ordem. Com outras pastas excluídas, os números das pastas são outros sem ninguém ter mexido em nada.
    excluidas: Vec<String>,
}

impl Analisador {
    /// O que a última análise, feita com as medidas cruas, tem para a referência.
    pub(super) fn medida(&self, excluidas: &[String]) -> Medida {
        let cruas = self.anterior.as_ref().and_then(|a| a.cruas.clone()).unwrap_or_default();
        let com_codigo = || cruas.iter().filter(|(_, crua)| crua.arquivos > 0);
        // Um grupo só é a pasta inteira ligada, e nenhum, a que ainda é pequena: piora é passar de um.
        let numeros = |c: &Crua| [Some(c.nomes), Some(c.curingas), c.grupos.map(|n| n.max(1))];
        let mut excluidas = super::prefixos(excluidas);
        excluidas.sort();
        excluidas.dedup();
        Medida(Arc::new(Dados {
            pastas: com_codigo().map(|(pasta, crua)| (pasta.clone(), numeros(crua))).collect(),
            externas: com_codigo().map(|(pasta, crua)| (pasta.clone(), crua.pastas)).collect(),
            funcoes: self.inventario().pesos(),
            arquivos: self.codigo.iter().map(|(rel, g)| (rel.clone(), g.carimbo.filter(|_| g.leitura.is_ok()))).collect(),
            excluidas,
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Tipo {
    /// Os valores do dia em que se começou: o que havia antes deixa de valer.
    Inicio,
    /// Só vale onde é menor que o limite, ou onde não havia nenhum.
    Desce,
    /// Alguém aceitou o valor: vale mesmo maior.
    Aceite,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Evento {
    tipo: Tipo,
    /// Em que commit se estava; `None` sem Git, e então vale em qualquer um.
    commit: Option<String>,
    /// As pastas excluídas com que as `pastas` foram medidas: só valem com as mesmas.
    excluidas: Vec<String>,
    pastas: BTreeMap<String, Numeros>,
    /// Por arquivo e chave.
    funcoes: BTreeMap<String, BTreeMap<String, usize>>,
}

impl Evento {
    fn novo(tipo: Tipo, commit: &Option<String>, medida: &Medida) -> Evento {
        Evento { tipo, commit: commit.clone(), excluidas: medida.0.excluidas.clone(), pastas: BTreeMap::new(), funcoes: BTreeMap::new() }
    }

    fn funcao(&mut self, (arquivo, chave): &Lugar, valor: usize) {
        self.funcoes.entry(arquivo.clone()).or_default().insert(chave.clone(), valor);
    }

    /// Fica com o menor de cada número: a pasta que mudou de lugar já traz os limites de lá.
    fn pasta(&mut self, pasta: String, numeros: Numeros) {
        for (tem, novo) in self.pastas.entry(pasta).or_default().iter_mut().zip(numeros) {
            *tem = tem.map_or(novo, |tem| Some(novo.map_or(tem, |novo| tem.min(novo))));
        }
    }

    /// Acrescenta os limites ao evento, substituindo os da mesma pasta ou função.
    fn limites(&mut self, limites: &Limites) {
        self.pastas.extend(limites.pastas.iter().map(|(pasta, &numeros)| (pasta.clone(), numeros)));
        for (lugar, &valor) in &limites.funcoes {
            self.funcao(lugar, valor);
        }
    }

    fn vazio(&self) -> bool {
        self.pastas.is_empty() && self.funcoes.is_empty()
    }
}

/// O arquivo da referência.
#[derive(Serialize, Deserialize)]
struct Guardada {
    conta: u32,
    eventos: Vec<Evento>,
}

/// Os limites que valem no commit aberto.
#[derive(Clone, Debug, Default)]
struct Limites {
    pastas: BTreeMap<String, Numeros>,
    funcoes: HashMap<Lugar, usize>,
}

impl Limites {
    fn aplicar(&mut self, evento: &Evento, excluidas: &[String]) {
        if evento.tipo == Tipo::Inicio {
            *self = Limites::default();
        }
        let junta = |tinha: Option<usize>, novo: usize| match tinha {
            Some(tinha) if evento.tipo != Tipo::Aceite => tinha.min(novo),
            _ => novo,
        };
        if evento.excluidas == excluidas {
            for (pasta, numeros) in &evento.pastas {
                let limites = self.pastas.entry(pasta.clone()).or_default();
                for (limite, novo) in limites.iter_mut().zip(numeros) {
                    *limite = novo.map(|novo| junta(*limite, novo)).or(*limite);
                }
            }
        }
        for (arquivo, funcoes) in &evento.funcoes {
            for (chave, &novo) in funcoes {
                let limite = self.funcoes.entry((arquivo.clone(), chave.clone())).or_insert(novo);
                *limite = junta(Some(*limite), novo);
            }
        }
    }

    /// O máximo de uma pasta nova: por medida, o maior limite entre as que existem, fora a que junta o app (a que depende de
    /// mais pastas) e as que a contêm ou estão nela. `None` quando não há outra.
    fn das_novas(&self, dados: &Dados) -> Numeros {
        let junta = dados.externas.iter().filter(|(pasta, &n)| !pasta.is_empty() && n > 0).max_by_key(|(pasta, &n)| (n, Reverse(pasta.len())));
        let da_que_junta = |pasta: &str| junta.is_some_and(|(j, _)| pasta == j || sob(pasta, j) || sob(j, pasta));
        let outras = || self.pastas.iter().filter(|(pasta, _)| dados.pastas.contains_key(*pasta) && !da_que_junta(pasta));
        std::array::from_fn(|i| outras().filter_map(|(_, numeros)| numeros[i]).max())
    }
}

/// A última comparação, que vale enquanto nada muda.
struct Anterior {
    cabeca: Option<String>,
    medida: Medida,
    limites: Limites,
    das_novas: Numeros,
    resposta: Comparacao,
    /// Algo foi aceito depois dela: a resposta é outra.
    aceitou: bool,
}

impl Anterior {
    /// O evento que faz do valor de `piora` o limite dela.
    fn aceite(&self, piora: &Piora) -> Evento {
        let Anterior { cabeca, medida, limites, das_novas, .. } = self;
        let mut evento = Evento::novo(Tipo::Aceite, cabeca, medida);
        let Some(i) = DAS_PASTAS.iter().position(|m| *m == piora.medido) else {
            if let Medido::Funcao { arquivo, chave, .. } = &piora.medido {
                evento.funcao(&(arquivo.clone(), chave.clone()), piora.atual);
            }
            return evento;
        };
        let a_mais = if piora.novo { piora.atual } else { piora.atual.saturating_sub(piora.limite) };
        for pasta in ate_a_raiz(&piora.pasta).filter(|p| *p != piora.pasta) {
            let (Some(limite), Some(atual)) = (limites.pastas.get(pasta).and_then(|l| l[i]), medida.0.pastas.get(pasta).and_then(|n| n[i])) else { continue };
            if atual > limite {
                let mut numeros = Numeros::default();
                numeros[i] = Some(atual.min(limite + a_mais));
                evento.pastas.insert(pasta.to_string(), numeros);
            }
        }
        let mut numeros = Numeros::default();
        if let (true, Some(atuais)) = (piora.novo, medida.0.pastas.get(&piora.pasta)) {
            // Com um limite próprio ela deixa de ser nova: o que mais passa continua a passar do que valia para as novas.
            numeros = std::array::from_fn(|k| atuais[k].map(|n| das_novas[k].map_or(n, |maximo| n.min(maximo))));
        }
        numeros[i] = Some(piora.atual);
        evento.pastas.insert(piora.pasta.clone(), numeros);
        evento
    }
}

/// A referência de um projeto. Guarde uma por projeto, como o `Historico`.
pub struct Referencia {
    dir: PathBuf,
    /// Sem ele, só vive na memória.
    arquivo: Option<PathBuf>,
    /// `None` até a primeira leitura do arquivo.
    eventos: Option<Vec<Evento>>,
    /// Há evento que ainda não foi ao disco.
    por_gravar: bool,
    anterior: Option<Anterior>,
}

impl Referencia {
    /// `dados` é a pasta em que o app guarda as referências, fora do projeto; sem ela, nada vai ao disco.
    pub fn nova(dir: impl Into<PathBuf>, dados: Option<&Path>) -> Referencia {
        let dir = dir.into();
        let arquivo = dados.map(|dados| dados.join(nome_do_arquivo(&dir)));
        Referencia { dir, arquivo, eventos: None, por_gravar: false, anterior: None }
    }

    /// Compara `medida` com a referência e guarda o que melhorou. Roda o Git e lê o disco: chame de uma thread de fundo.
    pub fn comparar(&mut self, medida: &Medida, historico: &Historico) -> Comparacao {
        let aviso = |motivo: String| Some(format!("Referência: {}", motivo.trim_end()));
        let mut resposta = self.tentar(medida, historico).unwrap_or_else(|motivo| Comparacao { pioras: Vec::new(), aviso: aviso(motivo) });
        if let Err(motivo) = self.gravar() {
            resposta.aviso = aviso(motivo);
        }
        resposta
    }

    fn tentar(&mut self, medida: &Medida, historico: &Historico) -> Result<Comparacao, String> {
        self.carregar()?;
        let cabeca = match historico.cabeca() {
            Ok(cabeca) => Some(cabeca),
            Err(SemHistorico::Falha(motivo)) => return Err(motivo),
            Err(_) => None,
        };
        if let Some(a) = self.anterior.as_ref().filter(|a| !a.aceitou && a.cabeca == cabeca && a.medida == *medida) {
            return Ok(a.resposta.clone());
        }
        let dados = &*medida.0;
        let noutra = self.noutra_linha(&cabeca, historico)?;
        if !self.daqui(&noutra).any(|e| e.tipo == Tipo::Inicio) {
            if cabeca.as_ref().map_or(Ok(false), |c| historico.e_passado(c, &noutra)).map_err(|e| e.texto())? {
                let aviso = "Referência: o commit aberto é anterior a ela. A comparação volta com o commit em que ela começou.";
                return Ok(Comparacao { pioras: Vec::new(), aviso: Some(aviso.into()) });
            }
            let mut inicio = Evento::novo(Tipo::Inicio, &cabeca, medida);
            inicio.pastas.clone_from(&dados.pastas);
            dados.funcoes.iter().for_each(|f| inicio.funcao(&f.lugar, f.valor));
            self.guardar(inicio);
        }

        let mut limites = Limites::default();
        self.daqui(&noutra).for_each(|e| limites.aplicar(e, &dados.excluidas));
        let base = self.daqui(&noutra).last().and_then(|e| e.commit.clone()).or_else(|| cabeca.clone());
        let mut evento = Evento::novo(Tipo::Desce, &cabeca, medida);
        if limites.pastas.is_empty() {
            evento.pastas = self.com_menos_excluidas(dados, &noutra);
            limites.aplicar(&evento, &dados.excluidas);
        }
        if let (Some(base), Some(cabeca)) = (&base, &cabeca) {
            // O commit da base pode já não existir, se a história foi reescrita.
            let mudadas = mudaram_de_lugar(dados, &limites, historico, base).or_else(|_| mudaram_de_lugar(dados, &limites, historico, cabeca))?;
            evento.limites(&mudadas);
        }
        limites.aplicar(&evento, &dados.excluidas);
        let voltaram = self.voltaram(dados, &limites, historico, &cabeca, &noutra)?;
        evento.limites(&voltaram);
        limites.aplicar(&evento, &dados.excluidas);

        let das_novas = limites.das_novas(dados);
        let Achado { pioras, melhores } = comparar(dados, &limites, &das_novas);
        if let Some(cabeca) = cabeca.as_ref().filter(|_| !melhores.vazio()) {
            let mexidos = historico.mexidos(cabeca).map_err(|e| e.texto())?;
            self.no_commit(melhores, dados, &mexidos, &mut evento);
        }
        if !evento.vazio() {
            limites.aplicar(&evento, &dados.excluidas);
            self.guardar(evento);
            self.resumir(&limites, medida, &cabeca, &noutra);
        }
        let resposta = Comparacao { pioras, aviso: None };
        self.anterior = Some(Anterior { cabeca, medida: medida.clone(), limites, das_novas, resposta: resposta.clone(), aceitou: false });
        Ok(resposta)
    }

    /// O limite de `piora` passa a ser o valor dela. O que uma pasta tem a mais as de cima também têm: nelas o limite sobe o
    /// mesmo tanto. Vale a partir da próxima comparação.
    pub fn aceitar(&mut self, piora: &Piora) -> Result<(), String> {
        let Some(anterior) = &mut self.anterior else { return Ok(()) };
        let evento = anterior.aceite(piora);
        anterior.limites.aplicar(&evento, &anterior.medida.0.excluidas);
        anterior.aceitou = true;
        self.guardar(evento);
        self.gravar()
    }

    /// Lê o arquivo na primeira vez. O que não se entende não é apagado nem trocado: seria perder a referência calado.
    fn carregar(&mut self) -> Result<(), String> {
        if self.eventos.is_some() {
            return Ok(());
        }
        let Some(arquivo) = &self.arquivo else {
            self.eventos = Some(Vec::new());
            return Ok(());
        };
        let texto = match std::fs::read_to_string(arquivo) {
            Ok(texto) => texto,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.eventos = Some(Vec::new());
                return Ok(());
            }
            Err(e) => return Err(format!("não foi possível ler {}: {e}", arquivo.display())),
        };
        let guardada: Guardada = serde_json::from_str(&texto).map_err(|e| format!("não foi possível entender {}: {e}", arquivo.display()))?;
        self.eventos = Some(if guardada.conta == CONTA { guardada.eventos } else { Vec::new() });
        Ok(())
    }

    fn guardar(&mut self, evento: Evento) {
        self.eventos.get_or_insert_default().push(evento);
        self.por_gravar = true;
    }

    /// Leva ao disco o que falta. Na falha, tudo continua na memória e a comparação seguinte tenta de novo.
    fn gravar(&mut self) -> Result<(), String> {
        let (Some(arquivo), Some(eventos), true) = (&self.arquivo, &self.eventos, self.por_gravar) else { return Ok(()) };
        let gravado = serde_json::to_vec(&serde_json::json!({ "conta": CONTA, "eventos": eventos })).map_err(std::io::Error::other).and_then(|bytes| {
            arquivo.parent().map_or(Ok(()), std::fs::create_dir_all)?;
            crate::publicar::publicar(arquivo, &bytes)
        });
        gravado.map_err(|e| format!("não foi possível gravar {}: {e}", arquivo.display()))?;
        self.por_gravar = false;
        Ok(())
    }

    /// Com eventos demais, e todos do passado de `cabeca`, eles viram um só. As pastas medidas com outras exclusões recomeçam.
    fn resumir(&mut self, limites: &Limites, medida: &Medida, cabeca: &Option<String>, noutra: &BTreeSet<String>) {
        let Some(eventos) = self.eventos.as_mut().filter(|e| e.len() > EVENTOS && noutra.is_empty()) else { return };
        let mut resumo = Evento::novo(Tipo::Inicio, cabeca, medida);
        resumo.limites(limites);
        // Excluída agora não é o mesmo que excluída desde o começo (`voltaram`): se alguma já esteve dentro, um evento
        // vazio antes do resumo guarda quais não estiveram.
        let fora = sempre_fora(eventos.iter());
        let mut ficam = Vec::new();
        if !resumo.excluidas.iter().all(|pasta| excluido(&fora, pasta)) {
            ficam.push(Evento { excluidas: fora, ..Evento::novo(Tipo::Desce, cabeca, medida) });
        }
        ficam.push(resumo);
        *eventos = ficam;
    }

    /// Os limites das pastas na primeira vez com estas excluídas: o valor de hoje, ou o limite que já havia com menos pastas
    /// excluídas, se for menor. Excluir uma pasta só tira nomes e curingas das outras, então passar daquele limite continua a
    /// ser piora. A que era nova e passava do máximo continua sem limite próprio.
    fn com_menos_excluidas(&self, dados: &Dados, noutra: &BTreeSet<String>) -> BTreeMap<String, Numeros> {
        let menos = |antes: &[String]| antes.iter().all(|a| dados.excluidas.iter().any(|e| a.starts_with(e.as_str())));
        let conjuntos: BTreeSet<&[String]> = self.daqui(noutra).map(|e| e.excluidas.as_slice()).filter(|antes| menos(antes)).collect();
        let antigos: Vec<(&[String], Limites)> = conjuntos
            .into_iter()
            .map(|antes| {
                let mut limites = Limites::default();
                self.daqui(noutra).for_each(|e| limites.aplicar(e, antes));
                (antes, limites)
            })
            .filter(|(_, limites)| !limites.pastas.is_empty())
            .collect();
        if antigos.is_empty() {
            return dados.pastas.clone();
        }
        let mut pastas = BTreeMap::new();
        for (pasta, atuais) in &dados.pastas {
            for (antes, limites) in &antigos {
                let Some(limites) = limites.pastas.get(pasta) else { continue };
                // Sem uma parte dela, os grupos de uma pasta podem ser mais: era essa parte que os ligava.
                let perdeu_parte = dados.excluidas.iter().any(|e| !antes.contains(e) && sob(e, pasta));
                let numeros: &mut Numeros = pastas.entry(pasta.clone()).or_insert(*atuais);
                for (i, (numero, limite)) in numeros.iter_mut().zip(limites).enumerate() {
                    if !(perdeu_parte && DAS_PASTAS[i] == Medido::GruposPorImport) {
                        *numero = numero.map(|n| limite.map_or(n, |limite| n.min(limite)));
                    }
                }
            }
        }
        pastas
    }

    /// As funções sem limite que estavam fora da análise desde o começo da referência e já existiam no último registro com
    /// elas fora, com o valor de agora: como os números das pastas, os delas nunca foram medidos. A que já esteve dentro não
    /// entra, mesmo que a pasta dela tenha saído e voltado.
    fn voltaram(
        &self, dados: &Dados, limites: &Limites, historico: &Historico, cabeca: &Option<String>, noutra: &BTreeSet<String>,
    ) -> Result<Limites, String> {
        let eventos: Vec<&Evento> = self.daqui(noutra).collect();
        // Por quantos eventos, do primeiro em diante, o arquivo esteve fora: o último deles diz em que commit as procurar.
        let mut fora: BTreeMap<usize, Vec<&Peso>> = BTreeMap::new();
        for f in dados.funcoes.iter().filter(|f| !limites.funcoes.contains_key(&f.lugar)) {
            let quantos = eventos.iter().take_while(|e| excluido(&e.excluidas, &f.lugar.0)).count();
            if quantos > 0 {
                fora.entry(quantos).or_default().push(f);
            }
        }
        let mut voltaram = Limites::default();
        for (quantos, mut funcoes) in fora {
            let ultimo = eventos[quantos - 1];
            match (&ultimo.commit, cabeca) {
                (Some(commit), Some(cabeca)) => {
                    let lugares: Vec<Lugar> = funcoes.iter().map(|f| f.lugar.clone()).collect();
                    // Só as pastas fora em todos eles: o que veio de uma excluída depois já tinha sido medido.
                    let pastas = sempre_fora(eventos[..quantos].iter().copied());
                    let havia = |commit: &str| historico.ja_havia(commit, &pastas, &lugares);
                    // O commit pode já não existir, como o da base em `tentar`.
                    let havia = havia(commit).or_else(|_| havia(cabeca)).map_err(|e| e.texto())?;
                    funcoes.retain(|f| havia.contains(&f.lugar));
                }
                // Sem Git não se sabe se já existiam: só valem antes de algum evento medir a pasta.
                _ if quantos < eventos.len() => funcoes.clear(),
                _ => {}
            }
            voltaram.funcoes.extend(funcoes.into_iter().map(|f| (f.lugar.clone(), f.valor)));
        }
        Ok(voltaram)
    }

    /// Os commits de eventos que não valem em `cabeca`.
    fn noutra_linha(&self, cabeca: &Option<String>, historico: &Historico) -> Result<BTreeSet<String>, String> {
        let Some(cabeca) = cabeca else { return Ok(BTreeSet::new()) };
        let commits: BTreeSet<&str> = self.eventos.iter().flatten().filter_map(|e| e.commit.as_deref()).filter(|c| c != cabeca).collect();
        historico.noutra_linha(cabeca, &commits).map_err(|e| e.texto())
    }

    /// Os eventos que valem no commit aberto, do mais antigo ao mais novo.
    fn daqui<'a>(&'a self, noutra: &'a BTreeSet<String>) -> impl Iterator<Item = &'a Evento> {
        self.eventos.iter().flatten().filter(|e| e.commit.as_ref().is_none_or(|c| !noutra.contains(c)))
    }

    /// Põe em `evento` o que de `melhores` está em arquivos iguais aos do commit e que não mudaram desde a medida.
    fn no_commit(&self, melhores: Limites, dados: &Dados, mexidos: &BTreeSet<String>, evento: &mut Evento) {
        let mut vistos: HashMap<&str, bool> = HashMap::new();
        let como_medido = |rel: &str, c: &Option<Carimbo>| c.is_some() && carimbo(&self.dir, rel) == *c;
        let mut igual = |arquivo: &str| {
            let Some((rel, medido)) = dados.arquivos.get_key_value(arquivo) else { return false };
            !mexidos.contains(arquivo) && *vistos.entry(rel.as_str()).or_insert_with(|| como_medido(rel, medido))
        };
        for (lugar, valor) in melhores.funcoes {
            if igual(&lugar.0) {
                evento.funcao(&lugar, valor);
            }
        }
        for (pasta, numeros) in melhores.pastas {
            // Também o apagado conta: a pasta sem ele ainda não está em commit nenhum.
            let limpa = !mexidos.iter().any(|m| sob(m, &pasta)) && dados.arquivos.keys().filter(|a| sob(a, &pasta)).all(|a| igual(a));
            if limpa {
                evento.pasta(pasta, numeros);
            }
        }
    }
}

/// Das pastas excluídas em algum dos `eventos`, as que estiveram fora em todos, mesmo que dentro de um prefixo mais curto.
fn sempre_fora<'a>(eventos: impl Iterator<Item = &'a Evento> + Clone) -> Vec<String> {
    let em_todos = |pasta: &&String| eventos.clone().all(|e| excluido(&e.excluidas, pasta));
    let pastas: BTreeSet<&String> = eventos.clone().flat_map(|e| &e.excluidas).filter(em_todos).collect();
    pastas.into_iter().cloned().collect()
}

/// As pastas e as funções sem limite que já existiam em `base` noutro lugar, com o limite que tinham lá.
fn mudaram_de_lugar(dados: &Dados, limites: &Limites, historico: &Historico, base: &str) -> Result<Limites, String> {
    let mut mudadas = Limites::default();
    let novas: Vec<Lugar> = dados.funcoes.iter().map(|f| &f.lugar).filter(|l| !limites.funcoes.contains_key(*l)).cloned().collect();
    if !novas.is_empty() {
        let origens = historico.origens(base, &novas).map_err(|e| e.texto())?;
        mudadas.funcoes = origens.into_iter().filter_map(|(lugar, de)| Some((lugar, *limites.funcoes.get(&de)?))).collect();
    }
    let novas: Vec<&String> = dados.pastas.keys().filter(|p| !limites.pastas.contains_key(*p)).collect();
    if !novas.is_empty() && !limites.pastas.is_empty() {
        let antes = historico.arquivos_em(base).map_err(|e| e.texto())?;
        let agora: Arquivos = dados.arquivos.iter().map(|(rel, c)| (rel.clone(), c.map_or(0, |c| c.tamanho()))).collect();
        // De trás para a frente: dos arquivos de agora, onde estavam os que sumiram de lá.
        let de = |pasta: &str| limites.pastas.get(para_onde(pasta, &agora, &antes)?.para).copied();
        mudadas.pastas = novas.into_iter().filter_map(|pasta| Some((pasta.clone(), de(pasta)?))).collect();
    }
    Ok(mudadas)
}

struct Achado {
    pioras: Vec<Piora>,
    /// Os limites a baixar e os primeiros do que é novo, se estiverem num commit.
    melhores: Limites,
}

impl Limites {
    fn vazio(&self) -> bool {
        self.pastas.is_empty() && self.funcoes.is_empty()
    }
}

/// O que em `dados` passou dos `limites` e o que ficou abaixo deles.
fn comparar(dados: &Dados, limites: &Limites, das_novas: &Numeros) -> Achado {
    let mut achado = Achado { pioras: Vec::new(), melhores: Limites::default() };
    for (pasta, atuais) in &dados.pastas {
        let proprios = limites.pastas.get(pasta);
        let novo = proprios.is_none();
        let maximos = proprios.unwrap_or(das_novas);
        let antes = achado.pioras.len();
        for ((medido, &maximo), &atual) in DAS_PASTAS.iter().zip(maximos).zip(atuais) {
            if let (Some(limite), Some(atual)) = (maximo, atual) {
                if atual > limite {
                    achado.pioras.push(Piora { pasta: pasta.clone(), medido: medido.clone(), limite, atual, novo });
                }
            }
        }
        // O que ainda não se sabia de uma pasta (a coesão estava em dúvida) ganha limite no dia em que se sabe.
        let desceu = maximos.iter().zip(atuais).any(|(limite, atual)| atual.is_some_and(|atual| limite.is_none_or(|limite| atual < limite)));
        let coube = achado.pioras.len() == antes;
        if (novo && coube) || (!novo && desceu) {
            achado.melhores.pastas.insert(pasta.clone(), *atuais);
        }
    }
    for f in &dados.funcoes {
        let proprio = limites.funcoes.get(&f.lugar).copied();
        let limite = proprio.unwrap_or(FUNCAO_NOVA);
        if f.valor > limite {
            let (arquivo, chave) = f.lugar.clone();
            let pasta = pasta_de(&arquivo).to_string();
            let medido = Medido::Funcao { arquivo, chave, linha: f.linha };
            achado.pioras.push(Piora { pasta, medido, limite, atual: f.valor, novo: proprio.is_none() });
        } else if proprio.is_none_or(|proprio| f.valor < proprio) {
            achado.melhores.funcoes.insert(f.lugar.clone(), f.valor);
        }
    }
    achado
}

/// `<pasta do projeto>-<o caminho dela em FNV-1a>.json`: o nome é para quem procura o arquivo, e o número separa projetos de
/// mesmo nome.
fn nome_do_arquivo(dir: &Path) -> String {
    let caminho = dir.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    let n = caminho.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let nome = caminho.rsplit('/').next().unwrap_or_default().replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "_");
    format!("{nome}-{n:016x}.json")
}

#[cfg(test)]
mod testes;
