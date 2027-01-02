//! Registro das sessões de projeto e o Core separado dos shells sem projeto.
use crate::agents::cli::Exes;
use crate::agents::session::Places;
use crate::config::{self, Choice, Options};
use crate::core::capacity::{Global, Resources};
use crate::core::{ler_config, update_config, Core, Emit, TermOut};
use crate::proc;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

const UNKNOWN: &str = "Este projeto não está aberto. Abra a pasta novamente.";

#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    pub id: String,
    pub project: String,
    pub subfolder: bool,
    pub existing: bool,
}

/// Saída dos terminais de todos os projetos: `(projeto, id, seq, bytes)`; projeto `None` é o terminal sem projeto.
pub type TermSink = Arc<dyn Fn(Option<&str>, &str, u64, &[u8]) + Send + Sync>;

pub type ProjectSnapshot = crate::core::CoreSnapshot;

struct Entry {
    opened: Opened,
    core: Core,
}

#[derive(Default)]
struct Registry {
    next: u64,
    entries: Vec<Entry>,
}

/// O projeto já aberto na mesma pasta que `project`, já canonizada, marcado como `existing`. Sem a forma canônica (a
/// pasta não existe), nenhum é a mesma.
fn already_open(registry: &Registry, project: Option<&Path>) -> Option<Opened> {
    let project = project?;
    registry.entries.iter()
        .find(|entry| proc::mesma_pasta_canonica(project, Path::new(&entry.opened.project)))
        .map(|entry| Opened { existing: true, ..entry.opened.clone() })
}

/// Estado compartilhado pelo app: configuração e capacidade globais, estado de execução por projeto.
pub struct Projects {
    registry: Mutex<Registry>,
    exes: Exes,
    places: Places,
    cfg_path: PathBuf,
    emit: Emit,
    term_sink: Option<TermSink>,
    capacity: Arc<Global>,
    config_lock: Arc<Mutex<()>>,
    no_project: Core,
}

impl Projects {
    pub fn new(exes: Exes, places: Places, cfg_path: PathBuf, emit: Emit) -> Projects {
        Self::with_resources(exes, places, cfg_path, emit, Resources::real())
    }

    pub fn with_resources(exes: Exes, places: Places, cfg_path: PathBuf, emit: Emit, resources: Resources) -> Projects {
        let capacity = Global::new(resources);
        let config_lock = Arc::new(Mutex::new(()));
        let no_project = Core::with_capacity(
            exes.clone(), places.clone(), cfg_path.clone(), scoped_emit(emit.clone(), None), capacity.clone(),
            "no-project".into(), config_lock.clone(),
        );
        Projects {
            registry: Mutex::new(Registry::default()),
            exes,
            places,
            cfg_path,
            emit,
            term_sink: None,
            capacity,
            config_lock,
            no_project,
        }
    }

    /// Liga a saída dos terminais (sem isto ela só fica nos buffers). Vale para os projetos abertos depois e para o sem projeto.
    pub fn with_term_sink(mut self, sink: TermSink) -> Projects {
        self.no_project.term_out = scoped_term(&sink, None);
        self.term_sink = Some(sink);
        self
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn open_project(&self, folder: &Path) -> Result<Opened, String> {
        let resolved = Core::resolve_project(folder)?;
        // Canonizada uma vez, fora do lock do registro, para as duas conferências.
        let canonica = Path::new(&resolved.project).canonicalize().ok();
        if let Some(existing) = already_open(&self.registry(), canonica.as_deref()) {
            return Ok(existing);
        }
        let id = {
            let mut registry = self.registry();
            registry.next += 1;
            format!("project-{}", registry.next)
        };
        let mut core = Core::with_capacity(
            self.exes.clone(), self.places.clone(), self.cfg_path.clone(), scoped_emit(self.emit.clone(), Some(&id)),
            self.capacity.clone(), id.clone(), self.config_lock.clone(),
        );
        if let Some(sink) = &self.term_sink {
            core.term_out = scoped_term(sink, Some(&id));
        }
        core.gravar_projeto(&resolved)?;
        let mut registry = self.registry();
        if let Some(existing) = already_open(&registry, canonica.as_deref()) {
            core.shutdown();
            return Ok(existing);
        }
        let result = Opened { id, project: resolved.project, subfolder: resolved.subfolder, existing: false };
        registry.entries.push(Entry { opened: result.clone(), core });
        Ok(result)
    }

    pub fn close_project(&self, id: &str) -> Result<(), String> {
        let core = {
            let mut registry = self.registry();
            let Some(index) = registry.entries.iter().position(|entry| entry.opened.id == id) else {
                return Err(UNKNOWN.into());
            };
            registry.entries.remove(index).core
        };
        core.shutdown();
        Ok(())
    }

    pub fn core(&self, id: &str) -> Result<Core, String> {
        self.registry().entries.iter()
            .find(|entry| entry.opened.id == id).map(|entry| entry.core.clone()).ok_or_else(|| UNKNOWN.into())
    }

    pub fn shell_core(&self, project: Option<&str>) -> Result<Core, String> {
        match project {
            Some(id) => self.core(id),
            None => Ok(self.no_project.clone()),
        }
    }

    /// Os executáveis dos CLIs, que a etapa da abertura troca pelos caminhos absolutos.
    pub fn exes(&self) -> &Exes {
        &self.exes
    }

    pub fn snapshot(&self, id: &str) -> Result<ProjectSnapshot, String> {
        self.core(id)?.snapshot()
    }

    pub fn options(&self) -> Result<Options, String> {
        let (lock, cfg) = ler_config(&self.config_lock, &self.cfg_path)?;
        drop(lock);
        Ok(config::options(&cfg, &self.exes.codex()))
    }

    /// Vale só para o projeto `id`; a configuração global guarda a última escolha para preencher o formulário.
    pub fn gravar_escolha_dos_agentes(&self, id: &str, choice: Choice) -> Result<(), String> {
        config::check_choice("agente", &choice)?;
        let core = self.core(id)?;
        update_config(&self.config_lock, &self.cfg_path, |cfg| cfg.agente = choice.clone())?;
        core.escolher_agentes(choice)
    }

    pub fn has_running(&self) -> bool {
        // Copiados antes: percorrer direto seguraria o lock do registro enquanto se espera o de cada Core.
        let cores: Vec<Core> = self.registry().entries.iter()
            .map(|entry| entry.core.clone()).collect();
        cores.into_iter().any(|core| core.has_running().unwrap_or(true))
    }

    pub fn shutdown(&self) {
        let cores: Vec<Core> = self.registry().entries.drain(..)
            .map(|entry| entry.core).collect();
        // Juntos: cada um pode esperar uns 2 s pela pasta da sessão dele.
        std::thread::scope(|s| {
            for core in &cores {
                s.spawn(|| core.shutdown());
            }
        });
        self.no_project.shutdown();
    }

    #[cfg(test)]
    pub fn test_emit(&self, id: &str) -> Result<(), String> {
        self.core(id)?.test_emit();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn test_set_state(&self, id: &str, coordenador: bool, running: usize, queued: usize) {
        self.core(id).unwrap().test_set_state(coordenador, running, queued);
    }

    #[cfg(test)]
    pub(crate) fn test_poison(&self, id: &str) {
        self.core(id).unwrap().test_poison_lock();
    }
}

fn scoped_emit(emit: Emit, project: Option<&str>) -> Emit {
    let project = project.map(str::to_string);
    Arc::new(move |event, mut payload| {
        if let Value::Object(object) = &mut payload {
            object.insert("project".into(), project.clone().map_or(Value::Null, Value::String));
        }
        emit(event, payload);
    })
}

fn scoped_term(sink: &TermSink, project: Option<&str>) -> TermOut {
    let (sink, project) = (sink.clone(), project.map(str::to_string));
    Arc::new(move |id, seq, bytes| sink(project.as_deref(), id, seq, bytes))
}

impl Drop for Projects {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::capacity::Memory;
    use crate::testutil::{git, identity, write, Tmp};
    use std::sync::mpsc;

    fn fixture(tag: &str) -> (Projects, Tmp, PathBuf, mpsc::Receiver<(String, Value)>) {
        let root = Tmp::new("orq-projects", tag);
        let a = root.0.join("a");
        let b = root.0.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        git(&a, &["init", "-q", "-b", "main"]);
        git(&b, &["init", "-q", "-b", "main"]);
        identity(&a);
        identity(&b);
        write(&a, "a.txt", "a");
        write(&b, "b.txt", "b");
        let (tx, rx) = mpsc::channel();
        let emit: Emit = Arc::new(move |event, payload| drop(tx.send((event.to_string(), payload))));
        let fake = "fake".to_string();
        let exes = Exes::new(fake.clone(), fake.clone(), fake);
        let places = Places { temp: root.0.join("temp"), codex_rules: root.0.join("rules"), copias: root.0.join("copias") };
        let resources = Resources {
            cpus: Some(4),
            memory: Arc::new(|| Some(Memory { total: 64 << 30, available: 64 << 30, commit: u64::MAX })),
        };
        let projects = Projects::with_resources(exes, places, root.0.join("config.json"), emit, resources);
        (projects, root, a, rx)
    }

    /// O caminho que a etapa da abertura resolve depois de o `Projects` existir chega a ele, aos projetos abertos e ao
    /// sem projeto, que é de onde saem os spawns e o `codex debug models` de `options`.
    #[test]
    fn caminho_resolvido_depois_chega_aos_projetos() {
        let (projects, _root, a_path, _) = fixture("caminho-resolvido");
        let a = projects.open_project(&a_path).unwrap();
        projects.exes.clone().set(crate::clis::Caminhos { claude: r"C:\c\claude.exe".into(), codex: r"C:\c\codex.exe".into() });
        let core = projects.core(&a.id).unwrap();
        for exes in [projects.exes.clone(), core.lock().unwrap().exes.clone(), projects.no_project.lock().unwrap().exes.clone()] {
            assert_eq!((exes.claude().as_str(), exes.codex().as_str()), (r"C:\c\claude.exe", r"C:\c\codex.exe"));
        }
        projects.shutdown();
    }

    #[test]
    fn abre_dois_projetos_e_a_mesma_pasta_retorna_o_id_existente() {
        let (projects, root, a_path, _) = fixture("duas-aberturas");
        let b_path = root.0.join("b");
        let a = projects.open_project(&a_path).unwrap();
        let b = projects.open_project(&b_path).unwrap();
        let again = projects.open_project(&a_path.join("." )).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(again.id, a.id);
        assert!(again.existing);
        assert!(projects.core(&a.id).is_ok() && projects.core(&b.id).is_ok());
        assert!(projects.snapshot(&a.id).unwrap().agentes_rodando == 0);
        assert!(projects.snapshot(&b.id).unwrap().agentes_rodando == 0);
        projects.shutdown();
    }

    #[test]
    fn snapshot_eventos_e_falha_ficam_no_projeto_certo() {
        let (projects, root, a_path, rx) = fixture("isolamento");
        let a = projects.open_project(&a_path).unwrap();
        let b = projects.open_project(&root.0.join("b")).unwrap();
        projects.test_set_state(&a.id, true, 2, 3);
        assert_eq!(
            projects.snapshot(&a.id).unwrap(),
            ProjectSnapshot { coordenador_aberto: true, agentes_rodando: 2, agentes_na_fila: 3 }
        );
        assert_eq!(projects.snapshot(&b.id).unwrap(), ProjectSnapshot::default());
        projects.test_emit(&a.id).unwrap();
        let (event, payload) = rx.recv().unwrap();
        assert_eq!(event, "test-event");
        assert_eq!(payload["project"], a.id);
        projects.test_poison(&a.id);
        assert_eq!(projects.snapshot(&a.id).unwrap_err(), crate::core::INTERNAL_ERROR);
        assert_eq!(projects.core(&a.id).unwrap().repo().unwrap_err(), crate::core::INTERNAL_ERROR);
        assert!(projects.snapshot(&b.id).is_ok());
        projects.shutdown();
    }

    #[test]
    fn fechar_um_projeto_nao_afeta_o_outro_nem_os_shells_sem_projeto() {
        let (projects, root, a_path, _) = fixture("fechar-um");
        let a = projects.open_project(&a_path).unwrap();
        let b = projects.open_project(&root.0.join("b")).unwrap();
        projects.test_set_state(&a.id, true, 0, 0);
        projects.close_project(&a.id).unwrap();
        assert!(projects.core(&a.id).is_err());
        assert!(projects.core(&b.id).unwrap().repo().is_ok());
        assert!(projects.shell_core(None).unwrap().repo().is_err());
        projects.close_project(&b.id).unwrap();
        assert!(projects.shell_core(None).unwrap().repo().is_err());
    }

    #[test]
    fn escolha_do_agente_invalida_nao_grava_e_valida_persiste() {
        let (projects, root, a_path, _) = fixture("escolha-agente");
        let config_path = root.0.join("config.json");
        let a = projects.open_project(&a_path).unwrap();

        assert!(projects.gravar_escolha_dos_agentes(&a.id, Choice::new("codex", "", "enorme")).is_err());
        assert!(!config_path.exists());

        projects.gravar_escolha_dos_agentes(&a.id, Choice::new("codex", "gpt-5.5", "high")).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
        assert_eq!(saved["agente"]["tool"], "codex");
        assert_eq!(saved["agente"]["model"], "gpt-5.5");
        assert_eq!(saved["agente"]["effort"], "high");
        projects.shutdown();
    }

    #[test]
    fn escolha_do_agente_fica_no_projeto() {
        let (projects, root, a_path, _) = fixture("escolha-isolada");
        let a = projects.open_project(&a_path).unwrap();
        let b = projects.open_project(&root.0.join("b")).unwrap();
        projects.gravar_escolha_dos_agentes(&b.id, Choice::new("claude", "", "")).unwrap();

        projects.gravar_escolha_dos_agentes(&a.id, Choice::new("codex", "", "high")).unwrap();
        assert_eq!(projects.core(&a.id).unwrap().test_choice(), Some(Choice::new("codex", "", "high")));
        assert_eq!(projects.core(&b.id).unwrap().test_choice(), Some(Choice::new("claude", "", "")));

        let c_path = root.0.join("c");
        std::fs::create_dir_all(&c_path).unwrap();
        let c = projects.open_project(&c_path).unwrap();
        assert_eq!(projects.core(&c.id).unwrap().test_choice(), None);
        assert!(projects.gravar_escolha_dos_agentes("project-99", Choice::new("codex", "", "")).is_err());
        projects.shutdown();
    }

}
