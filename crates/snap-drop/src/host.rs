//! Was Drop von der umgebenden App braucht: freier Platz, Dateiarten, Vorschaubilder und das
//! Packen bzw. Entpacken von Ordnern.
//!
//! Snap nutzt dafür seine eigenen, gehärteten Module (Medien, Archive). Für alles außer Ordnern
//! gibt es hier schlanke Standards.

use anyhow::Result;
use std::path::{Path, PathBuf};

/// Ordner werden als ZIP mit dieser Art gesendet und beim Empfänger entpackt.
pub use crate::wire::FOLDER_MIME;

pub trait DropHost: Send + Sync + 'static {
    /// Freier Platz (Bytes) auf dem Laufwerk von `dir`.
    fn free_space(&self, dir: &Path) -> Result<u64> {
        crate::util::free_space(dir)
    }

    /// Art einer Datei aus den ersten Bytes und dem Namen: (ist ein Bild, MIME-Typ).
    fn detect(&self, head: &[u8], name: &str) -> (bool, Option<&'static str>) {
        crate::util::detect(head, name)
    }

    /// Kleines Vorschaubild (höchstens `edge` × `edge`) eines eigenen Bildes, mit Speichergrenze.
    fn thumbnail(&self, path: &Path, edge: u32) -> Option<image::RgbImage> {
        crate::util::thumbnail(path, edge).ok()
    }

    /// Inhalt eines Ordners (`children`, ohne den Ordner selbst) als `<name>.zip` in `work`
    /// packen; gibt den Pfad des ZIPs zurück.
    fn pack_folder(&self, children: &[PathBuf], work: &Path, name: &str) -> Result<PathBuf>;

    /// Empfangenes Ordner-ZIP gehärtet entpacken (Grenzen für Größe, Anzahl, Pfade) in einen
    /// Ordner daneben; gibt den Ordner zurück. Das ZIP löscht der Aufrufer.
    fn unpack_folder(&self, zip: &Path) -> Result<PathBuf>;
}
