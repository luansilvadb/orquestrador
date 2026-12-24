//! As regras de Go: do que o compilador leu, por onde o programa começa e quem precisa de quem.
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, HashSet};

/// As funções do Go que só criam um valor, das que mais se usam fora de tudo.
const SO_CRIAM: [&str; 2] = ["errors.New", "regexp.MustCompile"];

/// As ordens que citam o que está escrito em Go, ao compilador ou a um gerador.
const ORDENS: [&str; 4] = ["//go:linkname ", "//go:generate ", "//go:wasmexport ", "//export "];

/// O começo do nome das funções que o `go test` roda.
const DE_RODAR: [&str; 4] = ["Test", "Benchmark", "Fuzz", "Example"];

/// O que o `_grafo.go` leu de um pacote. No de uma biblioteca, só o que ela pode chamar sem que se veja.
#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Pacote {
    caminho: String,
    nome: String,
    /// Vazio, o pacote não é do projeto.
    modulo: String,
    /// O pacote que os testes daqui provam.
    prova: String,
    #[serde(deserialize_with = "ou_vazio")]
    importa: Vec<String>,
    /// As posições que o compilador dá podem ser de outro arquivo.
    com_c: bool,
    do_go: bool,
    no_programa: bool,
    /// Os métodos que as interfaces pedem.
    #[serde(deserialize_with = "ou_vazio")]
    pedidos: Vec<String>,
    /// As dos textos.
    #[serde(deserialize_with = "ou_vazio")]
    palavras: Vec<String>,
    /// Os tipos cujos campos se leem sem dizer o nome: destes, todos.
    #[serde(deserialize_with = "ou_vazio")]
    comparados: Vec<String>,
    /// E destes, os que se veem de fora do pacote.
    #[serde(deserialize_with = "ou_vazio")]
    expostos: Vec<String>,
    #[serde(deserialize_with = "ou_vazio")]
    pub arquivos: Vec<Arquivo>,
    #[serde(deserialize_with = "ou_vazio")]
    escritos: Vec<Escrito>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Arquivo {
    pub nome: String,
    gerado: bool,
    /// Se passa pelos métodos de um tipo sem dizer o nome.
    reflete: bool,
    #[serde(deserialize_with = "ou_vazio")]
    ordens: Vec<String>,
}

#[derive(Deserialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Especie {
    #[default]
    Funcao,
    Tipo,
    Var,
    Const,
    Campo,
}

/// Uma função, um método, um tipo, uma variável ou uma constante, escrito fora de tudo; ou um campo de um tipo.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Escrito {
    especie: Especie,
    nome: String,
    /// Quem ele é para o compilador, o mesmo em todo pacote.
    chave: String,
    /// No método e no campo, o tipo dele.
    de: String,
    /// A posição em `Pacote::arquivos`.
    arquivo: usize,
    linha: u32,
    /// Os da mesma declaração têm o mesmo número.
    grupo: u32,
    sem_corpo: bool,
    /// Se o valor é a posição na declaração (`iota`).
    conta: bool,
    /// O que calcular o valor faz além de criá-lo.
    #[serde(deserialize_with = "ou_vazio")]
    faz: Vec<String>,
    #[serde(deserialize_with = "ou_vazio")]
    usa: Vec<String>,
    /// Os campos a que dá valor.
    #[serde(deserialize_with = "ou_vazio")]
    preenche: Vec<String>,
    so_valor: bool,
    /// Se tem uma etiqueta, que se lê com o programa rodando.
    etiqueta: bool,
    /// O que só o tipo de uma variável usa.
    #[serde(deserialize_with = "ou_vazio")]
    usa_no_tipo: Vec<String>,
}

/// O Go escreve `null` na lista vazia.
fn ou_vazio<'de, D: Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::deserialize(de)?.unwrap_or_default())
}

/// O que se julga, pelo nome inteiro, com o pacote.
#[derive(Debug, Default)]
pub(super) struct Ligado<'a> {
    pub nome: String,
    pub arquivo: &'a str,
    pub linha: u32,
    /// O programa começa nele, ou tirá-lo pode mudar o que ele faz.
    pub comeco: bool,
    pub usa: HashSet<String>,
    /// Os campos a que dá valor.
    pub preenche: HashSet<String>,
    /// No campo, o tipo em que está.
    pub campo_de: Option<String>,
}

impl Escrito {
    fn exportado(&self) -> bool {
        exportado(&self.nome)
    }

    fn nome_com_o_tipo(&self) -> String {
        if self.de.is_empty() { self.nome.clone() } else { format!("{}.{}", self.de, self.nome) }
    }

    fn e_metodo(&self) -> bool {
        self.especie == Especie::Funcao && !self.de.is_empty() && self.nome != "_"
    }

    fn e_funcao_solta(&self) -> bool {
        self.especie == Especie::Funcao && self.de.is_empty()
    }

    /// Se não se cita pelo nome: roda ao carregar o pacote.
    fn sem_nome(&self, de_teste: bool) -> bool {
        self.nome == "_" || self.e_funcao_solta() && (self.nome == "init" || de_teste && self.nome == "TestMain")
    }

    fn tudo_o_que_usa(&self) -> impl Iterator<Item = String> + '_ {
        self.usa.iter().chain(&self.usa_no_tipo).cloned()
    }

    fn tem_efeito(&self) -> bool {
        self.faz.iter().any(|f| !SO_CRIAM.contains(&f.as_str()))
    }
}

fn exportado(nome: &str) -> bool {
    nome.starts_with(char::is_uppercase)
}

fn de_teste(arquivo: &Arquivo) -> bool {
    arquivo.nome.ends_with("_test.go")
}

impl Pacote {
    pub(super) fn do_projeto(&self) -> bool {
        !self.modulo.is_empty()
    }

    /// Os nomes pelos quais se cita o pacote e o que há nele.
    pub(super) fn nomes(&self) -> impl Iterator<Item = &str> {
        self.caminho.rsplit('/').next().into_iter().chain(self.escritos.iter().filter(|e| !de_teste(&self.arquivos[e.arquivo])).map(|e| e.nome.as_str()))
    }

    /// O próprio, ou o que ele prova, quando é o dos testes de outro.
    fn provado(&self) -> &str {
        if self.prova.is_empty() { &self.caminho } else { &self.prova }
    }

    fn tipo_de(&self, escrito: &Escrito) -> String {
        format!("{}.{}", self.caminho, escrito.de)
    }

    pub(super) fn do_programa(&self) -> impl Iterator<Item = &str> {
        self.arquivos.iter().filter(|a| !de_teste(a)).map(|a| a.nome.as_str())
    }

    /// Se passa pelos métodos de um tipo sem dizer o nome, no que o programa roda. O `reflect` do Go só o faz se lhe pedem.
    fn enumera(&self) -> bool {
        let reflete = |a: &Arquivo| a.reflete && !(self.do_projeto() && de_teste(a));
        self.no_programa && (self.caminho == "net/rpc" || !self.do_go && self.arquivos.iter().any(reflete))
    }
}

/// Os pacotes, vistos juntos.
struct Visao<'a> {
    pacotes: &'a [Pacote],
    /// Os que algum programa importa, ou alguém de fora pode importar.
    alcancados: HashSet<&'a str>,
    comparados: HashSet<&'a str>,
    expostos: HashSet<&'a str>,
    /// Os nomes que algum texto cita.
    citados: &'a HashSet<&'a str>,
}

impl<'a> Visao<'a> {
    fn nova(pacotes: &'a [Pacote], citados: &'a HashSet<&'a str>) -> Visao<'a> {
        let dos_tipos = |quais: fn(&Pacote) -> &Vec<String>| pacotes.iter().flat_map(quais).map(String::as_str).collect();
        let mut visao = Visao { pacotes, alcancados: HashSet::new(), comparados: dos_tipos(|p| &p.comparados), expostos: dos_tipos(|p| &p.expostos), citados };
        let so_de_teste = |p: &Pacote| p.arquivos.iter().all(de_teste);
        let mut falta: Vec<&str> = pacotes.iter().filter(|p| p.do_projeto() && (p.nome == "main" || so_de_teste(p) || visao.e_publico(p))).map(Pacote::provado).collect();
        visao.alcancados.extend(&falta);
        while let Some(este) = falta.pop() {
            let importados = pacotes.iter().filter(|p| p.do_projeto() && p.provado() == este).flat_map(|p| &p.importa);
            falta.extend(importados.map(String::as_str).filter(|i| visao.alcancados.insert(i)));
        }
        visao
    }

    /// Se ninguém o importa nem o cita.
    fn sobra(&self, pacote: &Pacote) -> bool {
        !self.alcancados.contains(pacote.provado()) && !pacote.nomes().any(|nome| self.citados.contains(nome))
    }

    /// Se alguém de fora pode usar o que o pacote exporta: ele não é um programa nem é `internal`, e o módulo pode ser baixado e
    /// não é, ele mesmo, um programa.
    fn e_publico(&self, pacote: &Pacote) -> bool {
        let dominio = pacote.modulo.split('/').next().unwrap_or_default();
        let interno = pacote.caminho.split('/').any(|parte| parte == "internal");
        let programa = || self.pacotes.iter().any(|p| p.caminho == pacote.modulo && p.nome == "main");
        pacote.nome != "main" && !interno && dominio.contains('.') && !programa()
    }

    /// Se o que o pacote exporta se usa de fora: por ser público, ou por um texto citar o que ninguém importa.
    fn usado_de_fora(&self, pacote: &Pacote) -> bool {
        self.e_publico(pacote) || !self.alcancados.contains(pacote.provado()) && !self.sobra(pacote)
    }

    /// Se, além do código escrito, algo pode ler o campo ou guardar o que está nele.
    fn se_le_sem_ver(&self, pacote: &Pacote, campo: &Escrito, publico: bool) -> bool {
        let tipo = pacote.tipo_de(campo);
        let de_fora = campo.exportado() && (self.expostos.contains(tipo.as_str()) || publico && exportado(&campo.de));
        let noutro_lugar = pacote.com_c || pacote.arquivos[campo.arquivo].ordens.iter().any(|o| o.starts_with("//line "));
        !campo.so_valor || campo.etiqueta || de_fora || noutro_lugar || self.comparados.contains(tipo.as_str())
    }
}

/// O grafo dos pacotes do projeto.
pub(super) struct Ligados<'a> {
    pub nos: BTreeMap<String, Ligado<'a>>,
    /// Os pacotes que ninguém importa.
    pub sobram: Vec<&'a Pacote>,
}

/// Quem precisa de quem nos pacotes do projeto. `citados` são os nomes que aparecem no que o compilador não leu.
pub(super) fn ligar<'a>(pacotes: &'a [Pacote], citados: &'a HashSet<&'a str>) -> Ligados<'a> {
    let visao = Visao::nova(pacotes, citados);
    let (mut nos, mut sobram) = (BTreeMap::new(), Vec::new());
    for pacote in pacotes.iter().filter(|p| p.do_projeto()) {
        let (sobra, publico) = (visao.sobra(pacote), visao.usado_de_fora(pacote));
        sobram.extend(sobra.then_some(pacote));
        for escrito in pacote.escritos.iter().filter(|e| !so_confere(e)) {
            match escrito.especie {
                Especie::Campo if escrito.nome == "_" => {}
                Especie::Campo => drop(nos.insert(escrito.chave.clone(), campo(pacote, escrito, visao.se_le_sem_ver(pacote, escrito, publico)))),
                _ => escrever(&mut nos, pacote, escrito, publico, sobra),
            }
        }
        contar_juntos(&mut nos, pacote);
    }
    ligar_os_que_conferem(&mut nos, pacotes);
    comecar_pelos_citados(&mut nos, &visao);
    ligar_metodos(&mut nos, &visao);
    Ligados { nos, sobram }
}

/// Quem se confere com uma interface precisa dela.
fn ligar_os_que_conferem(nos: &mut BTreeMap<String, Ligado>, pacotes: &[Pacote]) {
    for conferido in pacotes.iter().filter(|p| p.do_projeto()).flat_map(|p| &p.escritos).filter(|e| so_confere(e)) {
        for tipo in &conferido.usa {
            if let Some(no) = nos.get_mut(tipo) {
                no.usa.extend(conferido.usa_no_tipo.iter().cloned());
            }
        }
    }
}

/// O que uma ordem do código ou outro texto cita se usa sem que o compilador veja.
fn comecar_pelos_citados(nos: &mut BTreeMap<String, Ligado>, visao: &Visao) {
    let ordens = visao.pacotes.iter().flat_map(|p| &p.arquivos).flat_map(|a| &a.ordens);
    let palavras = |ordem: &'_ String| ordem.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|p| !p.is_empty()).map(String::from).collect::<Vec<_>>();
    let ordenados: HashSet<String> = ordens.filter(|o| ORDENS.iter().any(|ordem| o.starts_with(ordem))).flat_map(palavras).collect();
    for no in nos.values_mut() {
        no.comeco |= no.nome.rsplit('.').next().is_some_and(|nome| ordenados.contains(nome) || visao.citados.contains(nome));
    }
}

/// O método que alguém pode chamar sem que se veja vive enquanto o tipo dele viver.
fn ligar_metodos(nos: &mut BTreeMap<String, Ligado>, visao: &Visao) {
    let pacotes = visao.pacotes;
    // O `error` é da linguagem: não está escrito em nenhum pacote.
    let pedidos: HashSet<&str> = pacotes.iter().flat_map(|p| &p.pedidos).map(String::as_str).chain(["Error"]).collect();
    let ditos: HashSet<&str> = pacotes.iter().flat_map(|p| &p.palavras).map(String::as_str).collect();
    let enumera = pacotes.iter().any(Pacote::enumera);
    for pacote in pacotes.iter().filter(|p| p.do_projeto()) {
        let todos = visao.usado_de_fora(pacote) || enumera;
        for metodo in pacote.escritos.iter().filter(|e| e.e_metodo()) {
            let nome = metodo.nome.as_str();
            let de_fora = metodo.exportado() && (todos || ditos.contains(nome));
            if let Some(tipo) = nos.get_mut(&pacote.tipo_de(metodo)).filter(|_| de_fora || pedidos.contains(nome)) {
                tipo.usa.insert(metodo.chave.clone());
            }
        }
    }
}

fn campo<'a>(pacote: &'a Pacote, escrito: &Escrito, se_le_sem_ver: bool) -> Ligado<'a> {
    let arquivo = &pacote.arquivos[escrito.arquivo];
    let comeco = arquivo.gerado || se_le_sem_ver;
    Ligado { nome: escrito.nome_com_o_tipo(), arquivo: &arquivo.nome, linha: escrito.linha, comeco, campo_de: Some(pacote.tipo_de(escrito)), ..Ligado::default() }
}

/// `var _ Interface = Tipo{}` só confere se um cumpre o outro: não usa o tipo, mas o tipo precisa da interface.
fn so_confere(escrito: &Escrito) -> bool {
    escrito.especie == Especie::Var && escrito.nome == "_" && !escrito.usa_no_tipo.is_empty() && !escrito.tem_efeito()
}

fn escrever<'a>(nos: &mut BTreeMap<String, Ligado<'a>>, pacote: &'a Pacote, escrito: &Escrito, publico: bool, sobra: bool) {
    let arquivo = &pacote.arquivos[escrito.arquivo];
    let de_teste = de_teste(arquivo);
    let sem_nome = escrito.sem_nome(de_teste);
    if sem_nome || escrito.tem_efeito() {
        carregar(nos, pacote, escrito, sobra);
    }
    if sem_nome {
        return;
    }
    let mut usa: HashSet<String> = escrito.tudo_o_que_usa().collect();
    if de_teste {
        // O teste que dá valor a um campo prova algo com ele.
        usa.extend(escrito.preenche.iter().cloned());
        let roda = escrito.e_funcao_solta() && DE_RODAR.iter().any(|comeco| escrito.nome.starts_with(comeco));
        usa.extend(roda.then(|| preparo(pacote)));
    }
    let comeco = comeca(pacote, escrito, publico, sobra);
    let preenche = escrito.preenche.iter().cloned().collect();
    let no = Ligado { nome: escrito.nome_com_o_tipo(), arquivo: &arquivo.nome, linha: escrito.linha, comeco, usa, preenche, campo_de: None };
    nos.insert(escrito.chave.clone(), no);
}

/// Se `escrito` se usa sem que se veja quem o chama.
fn comeca(pacote: &Pacote, escrito: &Escrito, publico: bool, sobra: bool) -> bool {
    let arquivo = &pacote.arquivos[escrito.arquivo];
    let principal = escrito.e_funcao_solta() && escrito.nome == "main" && pacote.nome == "main";
    let de_fora = publico && escrito.de.is_empty() && escrito.exportado();
    arquivo.gerado || principal || escrito.sem_corpo || de_fora || escrito.tem_efeito() && !de_teste(arquivo) && !sobra
}

/// O que os testes do pacote fazem ao serem carregados: cada um passa por ele.
fn preparo(pacote: &Pacote) -> String {
    format!("{} preparo", pacote.prova)
}

/// Soma `escrito` ao que o pacote faz ao ser carregado.
fn carregar<'a>(nos: &mut BTreeMap<String, Ligado<'a>>, pacote: &'a Pacote, escrito: &Escrito, sobra: bool) {
    let arquivo = &pacote.arquivos[escrito.arquivo];
    let ao_carregar = if de_teste(arquivo) { preparo(pacote) } else { format!("{} solto", pacote.caminho) };
    let novo = || Ligado { arquivo: &arquivo.nome, linha: escrito.linha, comeco: !sobra, ..Ligado::default() };
    let no = nos.entry(ao_carregar).or_insert_with(novo);
    no.usa.extend(escrito.tudo_o_que_usa());
    no.preenche.extend(escrito.preenche.iter().cloned());
}

/// Tirar uma das constantes que se contam muda o valor das outras: ou saem todas, ou nenhuma.
fn contar_juntos(nos: &mut BTreeMap<String, Ligado>, pacote: &Pacote) {
    let contados: Vec<&Escrito> = pacote.escritos.iter().filter(|e| e.especie == Especie::Const && e.conta && e.nome != "_").collect();
    for juntos in contados.chunk_by(|a, b| a.grupo == b.grupo) {
        for (este, outro) in juntos.iter().zip(juntos.iter().cycle().skip(1)) {
            if let Some(no) = nos.get_mut(&este.chave) {
                no.usa.insert(outro.chave.clone());
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::{json, Value};

    /// Um pacote com um arquivo, `a.go`, e o que há nele.
    fn pacote(escritos: Value) -> Pacote {
        let arquivos = json!([{"nome": "a.go"}, {"nome": "a_test.go"}]);
        let valor = json!({"caminho": "p", "nome": "p", "modulo": "p", "prova": "p", "importa": ["p"], "no_programa": true, "arquivos": arquivos, "escritos": escritos});
        com_chaves(serde_json::from_value(valor).unwrap())
    }

    /// Como o compilador os chama.
    fn com_chaves(mut pacote: Pacote) -> Pacote {
        for e in &mut pacote.escritos {
            e.chave = format!("{}.{}", pacote.caminho, e.nome_com_o_tipo());
        }
        pacote
    }

    /// Sem nenhum texto que cite algo.
    fn ligar(pacotes: &[Pacote]) -> BTreeMap<String, Ligado<'_>> {
        super::ligar(pacotes, Box::leak(Box::default())).nos
    }

    fn usa(nos: &BTreeMap<String, Ligado>, chave: &str) -> Vec<String> {
        let mut usa: Vec<String> = nos[chave].usa.iter().cloned().collect();
        usa.sort();
        usa
    }

    fn comecos(pacotes: &[Pacote]) -> Vec<String> {
        ligar(pacotes).into_iter().filter(|(_, no)| no.comeco).map(|(chave, _)| chave).collect()
    }

    #[test]
    fn as_que_se_contam_saem_juntas() {
        let nos = [pacote(json!([
            {"especie": "const", "nome": "a", "grupo": 1, "conta": true},
            {"especie": "const", "nome": "b", "grupo": 1, "conta": true},
            {"especie": "const", "nome": "c", "grupo": 2, "conta": true},
            {"especie": "const", "nome": "d", "grupo": 2},
        ]))];
        let nos = ligar(&nos);
        assert_eq!((usa(&nos, "p.a"), usa(&nos, "p.b")), (vec!["p.b".to_string()], vec!["p.a".to_string()]));
        assert_eq!((usa(&nos, "p.c"), usa(&nos, "p.d")), (vec!["p.c".to_string()], vec![]));
    }

    #[test]
    fn conferir_que_cumpre_nao_e_usar() {
        let confere = |faz: Value| {
            [pacote(json!([
                {"especie": "tipo", "nome": "T"},
                {"especie": "var", "nome": "_", "usa": ["p.T"], "usa_no_tipo": ["p.I"], "faz": faz},
            ]))]
        };
        let so_confere = confere(json!([]));
        assert_eq!(usa(&ligar(&so_confere), "p.T"), ["p.I"]);
        assert_eq!(comecos(&so_confere), [""; 0]);
        let chama = confere(json!(["p.nova"]));
        assert_eq!(usa(&ligar(&chama), "p solto"), ["p.I", "p.T"]);
    }

    #[test]
    fn a_variavel_que_chama_algo_fica_e_a_que_so_cria_nao() {
        let mut nos = [pacote(json!([
            {"especie": "var", "nome": "chama", "faz": ["p.registra"], "usa": ["p.registra"]},
            {"especie": "var", "nome": "erro", "faz": ["errors.New"], "usa": ["errors.New"]},
        ]))];
        // Num pacote que ninguém importa, nada disso roda.
        assert_eq!(comecos(&nos), [""; 0]);
        nos[0].nome = "main".into();
        assert_eq!(comecos(&nos), ["p solto", "p.chama"]);
    }

    #[test]
    fn o_metodo_que_se_pode_pedir_vive_com_o_tipo() {
        let metodos = json!([
            {"especie": "tipo", "nome": "T"},
            {"nome": "Pedido", "de": "T"}, {"nome": "Dito", "de": "T"}, {"nome": "dito", "de": "T"},
            {"nome": "Error", "de": "T"}, {"nome": "Outro", "de": "T"},
        ]);
        let mut nos = [pacote(metodos), Pacote { pedidos: vec!["Pedido".into()], ..Pacote::default() }];
        nos[0].palavras = vec!["Dito".into(), "dito".into()];
        assert_eq!(usa(&ligar(&nos), "p.T"), ["p.T.Dito", "p.T.Error", "p.T.Pedido"]);
        // Quem passa pelos métodos sem dizer o nome só conta se o programa o usa.
        nos[1].arquivos = vec![Arquivo { reflete: true, ..Arquivo::default() }];
        assert_eq!(ligar(&nos)["p.T"].usa.len(), 3);
        nos[1].no_programa = true;
        assert_eq!(usa(&ligar(&nos), "p.T"), ["p.T.Dito", "p.T.Error", "p.T.Outro", "p.T.Pedido"]);
        nos[1].do_go = true;
        assert_eq!(ligar(&nos)["p.T"].usa.len(), 3);
    }

    #[test]
    fn o_programa_comeca_no_que_nao_se_ve_chamar() {
        let mut nos = [pacote(json!([
            {"nome": "main"}, {"nome": "init", "usa": ["p.preparada"]}, {"nome": "Exportada"}, {"nome": "semCorpo", "sem_corpo": true},
            {"nome": "ligada"}, {"nome": "citada"},
        ]))];
        nos[0].arquivos[0].ordens = vec!["//go:linkname ligada outro.nome".into(), "//go:noinline citada".into()];
        assert_eq!(comecos(&nos), ["p.ligada", "p.semCorpo"]);
        nos[0].nome = "main".into();
        assert_eq!(comecos(&nos), ["p solto", "p.ligada", "p.main", "p.semCorpo"]);
        nos[0].arquivos[0].gerado = true;
        assert_eq!(comecos(&nos).len(), 6);
    }

    #[test]
    fn o_que_se_pode_baixar_e_de_quem_esta_de_fora() {
        let publicos = |caminho: &str, nome: &str, modulo: &str| {
            let mut p = pacote(json!([{"nome": "Exportada"}, {"nome": "interna"}]));
            (p.caminho, p.nome, p.modulo, p.prova) = (caminho.into(), nome.into(), modulo.into(), String::new());
            com_chaves(p)
        };
        assert_eq!(comecos(&[publicos("x.com/m/a", "a", "x.com/m")]), ["x.com/m/a.Exportada"]);
        for (caminho, nome, modulo) in [("m/a", "a", "m"), ("x.com/m/internal/a", "a", "x.com/m"), ("x.com/m/a", "main", "x.com/m")] {
            assert_eq!(comecos(&[publicos(caminho, nome, modulo)]), [""; 0], "{caminho}");
        }
        // Na raiz do módulo há um programa: os pacotes são dele.
        assert_eq!(comecos(&[publicos("x.com/m/a", "a", "x.com/m"), publicos("x.com/m", "main", "x.com/m")]), [""; 0]);
    }

    #[test]
    fn cada_teste_passa_pelo_preparo() {
        let nos = [pacote(json!([
            {"nome": "TestMain", "arquivo": 1, "usa": ["p.monta"]}, {"nome": "TestA", "arquivo": 1}, {"nome": "ajuda", "arquivo": 1},
        ]))];
        let nos = ligar(&nos);
        assert_eq!((usa(&nos, "p preparo"), usa(&nos, "p.TestA"), usa(&nos, "p.ajuda")), (vec!["p.monta".into()], vec!["p preparo".into()], vec![]));
    }
    #[test]
    fn o_campo_se_julga_quando_so_o_codigo_o_le() {
        let campo = |mais: Value| {
            let mut campo = json!({"especie": "campo", "de": "T", "nome": "velho", "so_valor": true});
            campo.as_object_mut().unwrap().extend(mais.as_object().unwrap().clone());
            pacote(json!([{"especie": "tipo", "nome": "T"}, campo]))
        };
        let fica = |p: Pacote| ligar(&[p]).values().any(|no| no.campo_de.is_some() && no.comeco);
        assert!(!fica(campo(json!({}))));
        assert!(fica(campo(json!({"etiqueta": true}))));
        assert!(fica(campo(json!({"so_valor": false}))));
        let com = |mudar: fn(&mut Pacote), nome: &str| {
            let mut p = campo(json!({ "nome": nome }));
            mudar(&mut p);
            fica(p)
        };
        // Comparar lê todos; virar uma interface, só os que se veem de fora.
        assert!(com(|p| p.comparados = vec!["p.T".into()], "velho"));
        assert!(!com(|p| p.expostos = vec!["p.T".into()], "velho"));
        assert!(com(|p| p.expostos = vec!["p.T".into()], "Velho"));
        assert!(com(|p| p.arquivos[0].ordens = vec!["//line b.go:1".into()], "velho"));
        assert!(com(|p| p.com_c = true, "velho"));
    }

    #[test]
    fn o_pacote_que_ninguem_importa_sobra_a_menos_que_um_texto_o_cite() {
        let feito = |caminho: &str, nome: &str, importa: &[&str]| {
            let mut p = pacote(json!([{"nome": "Feita"}, {"nome": "init", "usa": ["m/so.Outra"]}]));
            (p.caminho, p.nome, p.modulo, p.prova) = (caminho.into(), nome.into(), "m".into(), String::new());
            p.importa = importa.iter().map(|i| i.to_string()).collect();
            com_chaves(p)
        };
        let pacotes = [feito("m", "main", &["m/a"]), feito("m/a", "a", &[]), feito("m/so", "so", &["m/dele"]), feito("m/dele", "dele", &[])];
        let sobram = |citados: &HashSet<&str>| super::ligar(&pacotes, citados).sobram.iter().map(|p| p.caminho.clone()).collect::<Vec<_>>();
        assert_eq!(sobram(&HashSet::new()), ["m/so", "m/dele"]);
        assert_eq!(sobram(&HashSet::from(["so"])), ["m/dele"]);
        // O que ele faria ao ser carregado nunca se faz; e o citado é usado de fora.
        assert_eq!(comecos(&pacotes), ["m solto", "m/a solto"]);
        let citado = HashSet::from(["so"]);
        assert!(super::ligar(&pacotes, &citado).nos["m/so.Feita"].comeco);
    }
}
