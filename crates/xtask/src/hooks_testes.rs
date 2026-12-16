//! Regras do instalador. No `hooks.nsh`: só mexe em HKCU (o instalador é por usuário); nada de registro por extensão
//! (um app novo no `OpenWithProgids` faz o Windows 11 abrir o seletor de apps no duplo clique) nem do ProgID que ele
//! usava; limpeza do que as versões antigas gravaram, sempre, nos dois hooks; e o "Abrir com" do clique direito. No
//! `empacotar.ps1`: sem associações de arquivo do cargo-packager. Só as instruções contam: os comentários do
//! `hooks.nsh` citam o que ele não pode fazer. Cada regra devolve os problemas do texto que recebe, para o teste
//! também conferir cópias quebradas dos arquivos.
use std::path::Path;

/// Extensões que as versões antigas registravam.
const ANTIGAS: &str = "txt md json jsonc yaml yml toml ini cfg conf env xml csv log js jsx mjs cjs ts tsx css scss less \
    html htm vue py rs go java kt c h cpp hpp cs rb php sh ps1 bat cmd sql gitignore editorconfig properties lock \
    dockerfile makefile swift dart scala";

const HOOKS: [&str; 2] = ["NSIS_HOOK_POSTINSTALL", "NSIS_HOOK_PREUNINSTALL"];

/// Instrução e argumentos, já sem aspas.
type Instrucao = Vec<String>;

/// Separa uma linha NSIS e para no comentário (`;` ou `#` fora de aspas).
fn tokens(linha: &str) -> Instrucao {
    let mut saida = Vec::new();
    let mut resto = linha.trim_start();
    while let Some(c) = resto.chars().next().filter(|c| !matches!(c, ';' | '#')) {
        let (token, depois) = match c {
            '"' | '\'' | '`' => resto[1..].split_once(c).unwrap_or((&resto[1..], "")),
            _ => resto.split_once(char::is_whitespace).unwrap_or((resto, "")),
        };
        saida.push(token.to_string());
        resto = depois.trim_start();
    }
    saida
}

/// Um arquivo do empacotamento, com fim de linha `\n`.
fn ler(nome: &str) -> String {
    let arquivo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/empacotamento").join(nome);
    std::fs::read_to_string(arquivo).unwrap().replace("\r\n", "\n")
}

/// O que a macro executa, com os `!insertmacro` abertos e os parâmetros trocados pelos argumentos.
fn expandir(arquivo: &[Instrucao], nome: &str, args: &[String]) -> Vec<Instrucao> {
    let inicio = arquivo.iter().position(|t| t[0] == "!macro" && t[1] == nome);
    let inicio = inicio.unwrap_or_else(|| panic!("a macro {nome} não está no hooks.nsh"));
    let params = &arquivo[inicio][2..];
    assert_eq!(params.len(), args.len(), "argumentos de {nome}");
    let trocar = |token: &String| params.iter().zip(args).fold(token.clone(), |s, (p, a)| s.replace(&format!("${{{p}}}"), a));
    let corpo = arquivo[inicio + 1..].iter().take_while(|t| t[0] != "!macroend");
    corpo
        .flat_map(|t| {
            let t: Instrucao = t.iter().map(trocar).collect();
            match t[0].as_str() {
                "!insertmacro" => expandir(arquivo, &t[1], &t[2..]),
                _ => vec![t],
            }
        })
        .collect()
}

/// Chave e nome do valor de uma instrução de registro que começa com `prefixo`, sem as flags (`/ifempty`) e a raiz.
fn registro<'a>(t: &'a [String], prefixo: &str) -> Option<(&'a str, &'a str)> {
    if !t[0].to_ascii_lowercase().starts_with(prefixo) {
        return None;
    }
    let mut args = t[1..].iter().filter(|a| !a.starts_with('/')).skip(1);
    Some((args.next()?, args.next().map_or("", String::as_str)))
}

/// A gravação ou remoção no registro, mesmo que venha no meio da linha (`${IfThen} ... ${|} WriteRegStr ...`).
fn de_registro(t: &[String]) -> Option<&[String]> {
    let inicio = t.iter().position(|a| {
        let a = a.to_ascii_lowercase();
        a.starts_with("writereg") || a.starts_with("deletereg")
    })?;
    Some(&t[inicio..])
}

/// Regras que valem para toda linha do arquivo: raiz, registro por extensão, ProgID antigo e escolha do usuário.
fn instrucoes_proibidas(arquivo: &[Instrucao]) -> Vec<String> {
    let mut problemas = Vec::new();
    // Como escritas e com as macros abertas: uma chave montada por parâmetro só aparece na segunda forma.
    let abertas = HOOKS.iter().flat_map(|h| expandir(arquivo, h, &[]));
    for t in arquivo.iter().cloned().chain(abertas) {
        let linha = t.join(" ");
        let minuscula = linha.to_ascii_lowercase();
        let mut problema = |motivo: &str| problemas.push(format!("{motivo}\n    em: {linha}"));
        if minuscula.contains("userchoice") || minuscula.contains("fileexts") {
            problema("mexe em UserChoice/FileExts: o app padrão é escolha do usuário");
        }
        let Some(instrucao) = de_registro(&t) else { continue };
        let raiz = instrucao[1..].iter().find(|a| !a.starts_with('/')).map_or("", String::as_str);
        if !raiz.eq_ignore_ascii_case("HKCU") && !raiz.eq_ignore_ascii_case("HKEY_CURRENT_USER") {
            problema("raiz do registro fora do HKCU: só HKCU é permitido, porque o instalador é por usuário");
        }
        let resto = instrucao.join(" ").to_ascii_lowercase();
        if let Some((chave, _)) = registro(instrucao, "writereg") {
            if ["openwithprogids", "supportedtypes", r"software\classes\."].iter().any(|p| resto.contains(p)) {
                problema("registro por extensão: o Windows 11 troca o duplo clique de scripts pelo seletor de apps");
            }
            let chave = chave.to_ascii_lowercase();
            let sob_o_progid = chave.strip_prefix(r"software\classes\${productname}.file");
            if sob_o_progid.is_some_and(|s| s.is_empty() || s.starts_with('\\')) {
                problema("recria o ProgID ${PRODUCTNAME}.File, do registro por extensão antigo: ele só pode ser apagado");
            }
        } else if resto.contains(r"software\classes\.") {
            let so_o_nosso = resto.starts_with("deleteregvalue") && resto.ends_with(r"\openwithprogids ${productname}.file");
            if !so_o_nosso {
                problema("apaga o que é de outros apps: na chave de uma extensão só sai o nosso valor em OpenWithProgids");
            }
        }
    }
    // A linha de um hook aparece nas duas formas.
    problemas.sort_unstable();
    problemas.dedup();
    problemas
}

/// Os dois hooks apagam tudo o que as versões antigas gravaram, e nada pode desviar disso.
fn limpeza_incompleta(arquivo: &[Instrucao]) -> Vec<String> {
    let mut problemas = Vec::new();
    let mut antigas: Vec<&str> = ANTIGAS.split_whitespace().collect();
    antigas.sort_unstable();
    assert_eq!(antigas.len(), 52);
    for hook in HOOKS {
        let feito = expandir(arquivo, hook, &[]);
        // Em linha reta: um desvio (`${If}`, `${Unless}`, `StrCmp`, `IntCmp`, `Goto`, rótulo) pode pular a limpeza.
        // Vale a lista do que é aceito, porque a do que desvia nunca fica completa.
        for t in &feito {
            let nome = t[0].to_ascii_lowercase();
            if !(nome.starts_with("writereg") || nome.starts_with("deletereg") || nome == "system::call") {
                problemas.push(format!(
                    "{hook}: o hook tem de rodar em linha reta, para a limpeza acontecer sempre; aceitos só \
                     WriteReg*, DeleteReg* e System::Call\n    em: {}",
                    t.join(" ")
                ));
            }
        }
        let mut limpas: Vec<&str> = feito
            .iter()
            .filter_map(|t| registro(t, "deleteregvalue"))
            .filter(|(_, valor)| *valor == "${PRODUCTNAME}.File")
            .filter_map(|(chave, _)| chave.strip_prefix(r"Software\Classes\.")?.strip_suffix(r"\OpenWithProgids"))
            .collect();
        limpas.sort_unstable();
        if limpas != antigas {
            problemas.push(format!(
                "{hook}: a limpeza das extensões antigas não bate com as 52 registradas, e instalação antiga fica com o \
                 seletor de apps\n    limpas: {limpas:?}"
            ));
        }
        let apagadas: Vec<&str> = feito.iter().filter_map(|t| registro(t, "deleteregkey")).map(|(chave, _)| chave).collect();
        if !apagadas.contains(&r"Software\Classes\${PRODUCTNAME}.File") {
            problemas.push(format!("{hook}: não apaga o ProgID antigo ${{PRODUCTNAME}}.File, que ficaria no registro"));
        }
        if !apagadas.contains(&r"Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes") {
            problemas.push(format!("{hook}: não apaga o SupportedTypes antigo, que ficaria no registro"));
        }
    }
    problemas
}

/// O item do clique direito entra e sai, e o Explorer é avisado nos dois casos.
fn abrir_com_incompleto(arquivo: &[Instrucao]) -> Vec<String> {
    let mut problemas = Vec::new();
    let [instala, desinstala] = HOOKS.map(|h| expandir(arquivo, h, &[]));
    let menu = r"Software\Classes\*\shell\${PRODUCTNAME}";
    let escritas: Vec<&str> = instala.iter().filter_map(|t| registro(t, "writereg")).map(|(chave, _)| chave).collect();
    if !escritas.contains(&menu) {
        problemas.push("a instalação não cria o item \"Abrir com\" do clique direito".to_string());
    }
    if !escritas.contains(&format!(r"{menu}\command").as_str()) {
        problemas.push("o \"Abrir com\" fica sem comando e não abre nada".to_string());
    }
    if !desinstala.iter().filter_map(|t| registro(t, "deleteregkey")).any(|(chave, _)| chave == menu) {
        problemas.push("o \"Abrir com\" continua no clique direito depois de desinstalar".to_string());
    }
    for (hook, feito) in HOOKS.iter().zip([&instala, &desinstala]) {
        let aviso = "System::Call shell32::SHChangeNotify(i 0x08000000";
        if !feito.iter().any(|t| t.join(" ").starts_with(aviso)) {
            problemas.push(format!("{hook}: falta o SHChangeNotify, e o Explorer não vê a mudança no registro"));
        }
    }
    problemas
}

/// Todos os problemas de um `hooks.nsh`.
fn conferir_hooks(texto: &str) -> Vec<String> {
    let arquivo: Vec<Instrucao> = texto.replace("\\\n", " ").lines().map(tokens).filter(|t| !t.is_empty()).collect();
    [instrucoes_proibidas, limpeza_incompleta, abrir_com_incompleto].iter().flat_map(|regra| regra(&arquivo)).collect()
}

/// O `Packager.json` sai do `empacotar.ps1`; o cargo-packager aceita a chave das associações nas três grafias.
fn conferir_empacotar(texto: &str) -> Vec<String> {
    let texto = texto.to_ascii_lowercase();
    ["fileassociations", "file_associations", "file-associations"]
        .iter()
        .filter(|chave| texto.contains(*chave))
        .map(|chave| {
            format!(
                "empacotar.ps1 tem `{chave}`: o cargo-packager registraria o app por extensão, e o Windows 11 \
                 trocaria o duplo clique pelo seletor de apps"
            )
        })
        .collect()
}

/// Cópia do texto com `alvo` trocado. Falha se o alvo sumiu, senão a cópia sairia igual ao arquivo real.
fn quebrar(texto: &str, alvo: &str, novo: &str) -> String {
    assert!(texto.contains(alvo), "o caso quebrado não acha `{alvo}` no arquivo");
    texto.replacen(alvo, novo, 1)
}

#[track_caller]
fn pega(problemas: Vec<String>, esperado: &str, caso: &str) {
    let pegou = problemas.iter().any(|p| p.contains(esperado));
    assert!(pegou, "o teste não pegou ({esperado}):\n{caso}\nproblemas achados: {problemas:#?}");
}

#[test]
fn instalador_segue_as_regras() {
    let mut problemas = conferir_hooks(&ler("hooks.nsh"));
    problemas.extend(conferir_empacotar(&ler("empacotar.ps1")));
    assert!(problemas.is_empty(), "\n{}", problemas.join("\n"));
}

#[test]
fn pega_gravacao_fora_do_hkcu() {
    let real = ler("hooks.nsh");
    let inicio = "!macro NSIS_HOOK_POSTINSTALL\n";
    for linha in [
        r#"WriteRegStr HKCR ".txt" "" "${PRODUCTNAME}.File""#,
        r#"WriteRegExpandStr HKLM "Software\X" "" "$INSTDIR""#,
        r#"WriteRegDWORD SHCTX "Software\X" "a" 1"#,
        r#"WriteRegBin HKEY_CLASSES_ROOT "x" "a" 00"#,
        r#"WriteRegMultiStr /REGEDIT5 HKEY_LOCAL_MACHINE "Software\X" "a" 00"#,
        r#"WriteRegNone HKU "x" "a""#,
        r#"${IfThen} $0 == 1 ${|} WriteRegStr HKLM "Software\X" "" "" ${|}"#,
    ] {
        pega(conferir_hooks(&quebrar(&real, inicio, &format!("{inicio}  {linha}\n"))), "só HKCU", linha);
    }
    // Macro que nenhum hook usa também é do arquivo.
    let solta = "!macro SOLTA\n  WriteRegStr HKLM \"Software\\X\" \"\" \"\"\n!macroend\n";
    pega(conferir_hooks(&format!("{real}\n{solta}")), "só HKCU", solta);
}

#[test]
fn pega_o_progid_antigo_recriado() {
    let real = ler("hooks.nsh");
    let inicio = "!macro NSIS_HOOK_POSTINSTALL\n";
    for linha in [
        r#"WriteRegStr HKCU "Software\Classes\${PRODUCTNAME}.File" "" "Arquivo do ${PRODUCTNAME}""#,
        r#"WriteRegStr HKCU "Software\Classes\${PRODUCTNAME}.File\shell\open\command" "" '"$INSTDIR\x.exe" "%1"'"#,
        r#"WriteRegNone HKCU "SOFTWARE\Classes\${ProductName}.file\" "x""#,
    ] {
        pega(conferir_hooks(&quebrar(&real, inicio, &format!("{inicio}  {linha}\n"))), "recria o ProgID", linha);
    }
}

#[test]
fn pega_limpeza_que_nem_sempre_roda() {
    let real = ler("hooks.nsh");
    let limpeza = "!insertmacro ORQ_REMOVE_OLD_REGISTRATION";
    let na_instalacao = format!("  {limpeza}\n  System::Call");
    let na_desinstalacao = format!("!macro NSIS_HOOK_PREUNINSTALL\n  {limpeza}\n");
    let desvios = [
        ("${If} $UpdateMode <> 1", "${EndIf}"),
        ("${IfNot} ${Silent}", "${EndIf}"),
        ("${Unless} ${Silent}", "${EndUnless}"),
        ("StrCmp $UpdateMode 1 +2", ""),
        ("IntCmp $UpdateMode 1 +2", ""),
        ("Goto fim", "fim:"),
        ("!ifdef TESTE", "!endif"),
    ];
    for alvo in [&na_instalacao, &na_desinstalacao] {
        for (antes, depois) in desvios {
            let desviada = alvo.replace(limpeza, &format!("{antes}\n  {limpeza}\n  {depois}"));
            pega(conferir_hooks(&quebrar(&real, alvo, &desviada)), "linha reta", &desviada);
        }
        let numa_linha = alvo.replace(limpeza, &format!("${{IfThen}} $0 == 1 ${{|}} {limpeza} ${{|}}"));
        pega(conferir_hooks(&quebrar(&real, alvo, &numa_linha)), "linha reta", &numa_linha);
    }
    // O desvio dentro das macros que a limpeza abre.
    for alvo in [
        r#"  DeleteRegValue HKCU "Software\Classes\.${EXT}\OpenWithProgids" "${PRODUCTNAME}.File""#,
        r#"  DeleteRegKey HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes""#,
        r#"  DeleteRegKey HKCU "Software\Classes\${PRODUCTNAME}.File""#,
    ] {
        let desviada = format!("  ${{If}} $0 == 1\n{alvo}\n  ${{EndIf}}");
        pega(conferir_hooks(&quebrar(&real, alvo, &desviada)), "linha reta", &desviada);
    }
}

#[test]
fn pega_associacoes_no_empacotamento() {
    let real = ler("empacotar.ps1");
    let alvo = "formats = @('nsis')";
    for chave in ["fileAssociations", "'file_associations'", "\"FILE-ASSOCIATIONS\""] {
        let quebrada = format!("{alvo}\n    {chave} = @(@{{ extensions = @('ps1') }})");
        pega(conferir_empacotar(&quebrar(&real, alvo, &quebrada)), "empacotar.ps1 tem", &quebrada);
    }
}
