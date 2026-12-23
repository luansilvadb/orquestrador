//! Mutex que segue em uso depois de um pânico.
use std::sync::{Mutex, MutexGuard};

/// Trava o mutex mesmo envenenado: um pânico noutra thread não deixa sem uso o que ele guarda.
pub fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
