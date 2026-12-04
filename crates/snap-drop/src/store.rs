//! Wo Drop seine Daten ablegt: Kontakte, Sperrliste, Verlauf, Einstellungen.
//!
//! Snap legt sie in seiner Datenbank ab, die eigenständige Drop-App in einem eigenen Speicher.
//! [`MemoryStore`] hält alles nur im Arbeitsspeicher (Tests, Werkzeuge).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Gespeicherter Kontakt (gegenseitig, am Drop-Schlüssel erkannt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRow {
    /// Drop-Schlüssel (hex).
    pub key: String,
    /// Name, den sich das Gerät selbst gibt (wird bei jedem Tausch aktualisiert).
    pub name: String,
    /// Eigener, nur lokal sichtbarer Name (hat Vorrang in der Anzeige).
    pub alias: Option<String>,
    /// Kontakt-Geheimnis (32 Byte) aus dem ersten Tausch.
    pub secret: Vec<u8>,
    pub added_at: i64,
    pub last_seen: i64,
    /// Fern-Adresse (JSON `RemoteAddr`), falls bekannt.
    pub remote: Option<String>,
    /// Darf dieser Kontakt von überall senden?
    pub remote_ok: bool,
}

/// Verlaufseintrag: (id, Zeitpunkt, Gegenüber, Art, Dateien).
pub type HistoryRow = (i64, i64, String, String, Vec<String>);

/// Gesperrter Absender: (Schlüssel, Name, gesperrt seit).
pub type BlockedRow = (String, String, i64);

/// Speicher für Drop. Alle Methoden sind kurz und dürfen blockieren (lokaler Speicher).
pub trait DropStore: Send + Sync + 'static {
    /// Ganzzahlige Einstellung (`None` = nicht gesetzt).
    fn setting(&self, key: &str) -> Result<Option<i64>>;
    /// Einstellung setzen oder mit `None` entfernen.
    fn put_setting(&self, key: &str, value: Option<i64>) -> Result<()>;
    /// Text-Einstellung (z. B. eigener Name).
    fn meta(&self, key: &str) -> Result<Option<String>>;
    fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()>;

    fn contacts(&self) -> Result<Vec<ContactRow>>;
    /// Anlegen oder ersetzen (am Schlüssel).
    fn upsert_contact(&self, c: &ContactRow) -> Result<()>;
    /// `false`, wenn es den Kontakt nicht gibt.
    fn set_contact_remote_ok(&self, key: &str, ok: bool) -> Result<bool>;
    /// `false`, wenn es den Kontakt nicht gibt.
    fn set_contact_alias(&self, key: &str, alias: Option<&str>) -> Result<bool>;
    fn remove_contact(&self, key: &str) -> Result<bool>;

    fn blocked(&self) -> Result<Vec<BlockedRow>>;
    fn is_blocked(&self, key: &str) -> Result<bool>;
    /// Sperrt einen Absender und entfernt ihn aus den Kontakten.
    fn block(&self, key: &str, name: &str, now: i64) -> Result<()>;
    fn unblock(&self, key: &str) -> Result<bool>;

    /// Verlauf ergänzen (höchstens 200 Einträge behalten, je Eintrag höchstens 1000 Dateien).
    fn add_history(&self, peer: &str, kind: &str, files: &[String]) -> Result<()>;
    /// Neueste zuerst.
    fn history(&self, limit: usize) -> Result<Vec<HistoryRow>>;
    fn clear_history(&self) -> Result<()>;

    /// Empfangene Dateien zum Ablauf vormerken (aufräumen erledigt die App).
    fn add_expiry(&self, paths: &[String], expires_at: i64) -> Result<()>;
}

/// Speicher nur im Arbeitsspeicher.
#[derive(Default)]
pub struct MemoryStore {
    inner: Mutex<Mem>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Mem {
    settings: HashMap<String, i64>,
    meta: HashMap<String, String>,
    contacts: Vec<ContactRow>,
    blocked: Vec<BlockedRow>,
    history: Vec<HistoryRow>,
    next_history: i64,
    expiry: Vec<(String, i64)>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fällige Abläufe herausnehmen (höchstens `limit`).
    pub fn take_expired(&self, now: i64, limit: usize) -> anyhow::Result<Vec<String>> {
        let mut m = self.lock();
        let (due, keep): (Vec<_>, Vec<_>) = m.expiry.drain(..).partition(|(_, t)| *t <= now);
        m.expiry = keep;
        let mut due: Vec<String> = due.into_iter().map(|(p, _)| p).collect();
        let rest = due.split_off(due.len().min(limit));
        m.expiry.extend(rest.into_iter().map(|p| (p, now)));
        Ok(due)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Mem> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl DropStore for MemoryStore {
    fn setting(&self, key: &str) -> Result<Option<i64>> {
        Ok(self.lock().settings.get(key).copied())
    }

    fn put_setting(&self, key: &str, value: Option<i64>) -> Result<()> {
        let mut m = self.lock();
        match value {
            Some(v) => m.settings.insert(key.into(), v),
            None => m.settings.remove(key),
        };
        Ok(())
    }

    fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.lock().meta.get(key).cloned())
    }

    fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        let mut m = self.lock();
        match value {
            Some(v) => m.meta.insert(key.into(), v.into()),
            None => m.meta.remove(key),
        };
        Ok(())
    }

    fn contacts(&self) -> Result<Vec<ContactRow>> {
        let mut c = self.lock().contacts.clone();
        c.sort_by(|a, b| a.added_at.cmp(&b.added_at).then_with(|| a.key.cmp(&b.key)));
        Ok(c)
    }

    fn upsert_contact(&self, c: &ContactRow) -> Result<()> {
        let mut m = self.lock();
        m.contacts.retain(|x| x.key != c.key);
        m.contacts.push(c.clone());
        Ok(())
    }

    fn set_contact_remote_ok(&self, key: &str, ok: bool) -> Result<bool> {
        let mut m = self.lock();
        Ok(m.contacts.iter_mut().find(|c| c.key == key).map(|c| c.remote_ok = ok).is_some())
    }

    fn set_contact_alias(&self, key: &str, alias: Option<&str>) -> Result<bool> {
        let mut m = self.lock();
        Ok(m.contacts.iter_mut().find(|c| c.key == key).map(|c| c.alias = alias.map(Into::into)).is_some())
    }

    fn remove_contact(&self, key: &str) -> Result<bool> {
        let mut m = self.lock();
        let before = m.contacts.len();
        m.contacts.retain(|c| c.key != key);
        Ok(m.contacts.len() != before)
    }

    fn blocked(&self) -> Result<Vec<BlockedRow>> {
        let mut b = self.lock().blocked.clone();
        b.sort_by_key(|x| std::cmp::Reverse(x.2));
        Ok(b)
    }

    fn is_blocked(&self, key: &str) -> Result<bool> {
        Ok(self.lock().blocked.iter().any(|b| b.0 == key))
    }

    fn block(&self, key: &str, name: &str, now: i64) -> Result<()> {
        let mut m = self.lock();
        m.blocked.retain(|b| b.0 != key);
        m.blocked.push((key.into(), name.into(), now));
        m.contacts.retain(|c| c.key != key);
        Ok(())
    }

    fn unblock(&self, key: &str) -> Result<bool> {
        let mut m = self.lock();
        let before = m.blocked.len();
        m.blocked.retain(|b| b.0 != key);
        Ok(m.blocked.len() != before)
    }

    fn add_history(&self, peer: &str, kind: &str, files: &[String]) -> Result<()> {
        let mut m = self.lock();
        m.next_history += 1;
        let id = m.next_history;
        let at = crate::util::now_unix();
        m.history.push((id, at, peer.into(), kind.into(), files.iter().take(1000).cloned().collect()));
        let excess = m.history.len().saturating_sub(200);
        m.history.drain(..excess);
        Ok(())
    }

    fn history(&self, limit: usize) -> Result<Vec<HistoryRow>> {
        Ok(self.lock().history.iter().rev().take(limit).cloned().collect())
    }

    fn clear_history(&self) -> Result<()> {
        self.lock().history.clear();
        Ok(())
    }

    fn add_expiry(&self, paths: &[String], expires_at: i64) -> Result<()> {
        self.lock().expiry.extend(paths.iter().map(|p| (p.clone(), expires_at)));
        Ok(())
    }
}

/// Dauerhafter Speicher für die eigenständige Drop-App: eine private JSON-Datei (0600), bei jeder
/// Änderung atomar neu geschrieben (klein: höchstens 512 Kontakte, 200 Verlaufseinträge).
/// Enthält die Kontakt-Geheimnisse – nie in Backups oder für andere lesbar ablegen.
pub struct FileStore {
    path: PathBuf,
    mem: MemoryStore,
}

/// Größte Speicherdatei, die gelesen wird (Schutz vor beschädigten oder untergeschobenen Dateien).
const MAX_STORE_FILE: u64 = 16 * 1024 * 1024;

impl FileStore {
    /// Öffnet `path` (fehlt die Datei, beginnt der Speicher leer).
    pub fn open(path: &Path) -> Result<Self> {
        let mem = match std::fs::metadata(path) {
            Ok(m) if m.len() > MAX_STORE_FILE => anyhow::bail!("Speicherdatei {} ist zu groß", path.display()),
            Ok(_) => {
                let bytes = std::fs::read(path).with_context(|| format!("{} nicht lesbar", path.display()))?;
                let mem: Mem = serde_json::from_slice(&bytes)
                    .with_context(|| format!("Speicherdatei {} ist beschädigt", path.display()))?;
                mem
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Mem::default(),
            Err(e) => return Err(e).with_context(|| format!("{} nicht lesbar", path.display())),
        };
        Ok(Self { path: path.to_path_buf(), mem: MemoryStore { inner: Mutex::new(mem) } })
    }

    /// Fällige Abläufe herausnehmen (siehe [`MemoryStore::take_expired`]).
    pub fn take_expired(&self, now: i64, limit: usize) -> Result<Vec<String>> {
        let due = self.mem.take_expired(now, limit)?;
        if !due.is_empty() {
            self.save()?;
        }
        Ok(due)
    }

    fn save(&self) -> Result<()> {
        let json = serde_json::to_vec(&*self.mem.lock())?;
        crate::util::write_private_file(&self.path, &json)
    }

    fn changed<T>(&self, r: Result<T>) -> Result<T> {
        let v = r?;
        self.save()?;
        Ok(v)
    }
}

impl DropStore for FileStore {
    fn setting(&self, key: &str) -> Result<Option<i64>> {
        self.mem.setting(key)
    }
    fn put_setting(&self, key: &str, value: Option<i64>) -> Result<()> {
        self.changed(self.mem.put_setting(key, value))
    }
    fn meta(&self, key: &str) -> Result<Option<String>> {
        self.mem.meta(key)
    }
    fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        self.changed(self.mem.set_meta(key, value))
    }
    fn contacts(&self) -> Result<Vec<ContactRow>> {
        self.mem.contacts()
    }
    fn upsert_contact(&self, c: &ContactRow) -> Result<()> {
        self.changed(self.mem.upsert_contact(c))
    }
    fn set_contact_remote_ok(&self, key: &str, ok: bool) -> Result<bool> {
        self.changed(self.mem.set_contact_remote_ok(key, ok))
    }
    fn set_contact_alias(&self, key: &str, alias: Option<&str>) -> Result<bool> {
        self.changed(self.mem.set_contact_alias(key, alias))
    }
    fn remove_contact(&self, key: &str) -> Result<bool> {
        self.changed(self.mem.remove_contact(key))
    }
    fn blocked(&self) -> Result<Vec<BlockedRow>> {
        self.mem.blocked()
    }
    fn is_blocked(&self, key: &str) -> Result<bool> {
        self.mem.is_blocked(key)
    }
    fn block(&self, key: &str, name: &str, now: i64) -> Result<()> {
        self.changed(self.mem.block(key, name, now))
    }
    fn unblock(&self, key: &str) -> Result<bool> {
        self.changed(self.mem.unblock(key))
    }
    fn add_history(&self, peer: &str, kind: &str, files: &[String]) -> Result<()> {
        self.changed(self.mem.add_history(peer, kind, files))
    }
    fn history(&self, limit: usize) -> Result<Vec<HistoryRow>> {
        self.mem.history(limit)
    }
    fn clear_history(&self) -> Result<()> {
        self.changed(self.mem.clear_history())
    }
    fn add_expiry(&self, paths: &[String], expires_at: i64) -> Result<()> {
        self.changed(self.mem.add_expiry(paths, expires_at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(key: &str) -> ContactRow {
        ContactRow {
            key: key.into(),
            name: "Ben".into(),
            alias: None,
            secret: vec![7; 32],
            added_at: 1,
            last_seen: 1,
            remote: None,
            remote_ok: true,
        }
    }

    #[test]
    fn block_removes_contact_and_history_is_capped() {
        let s = MemoryStore::new();
        s.upsert_contact(&contact("a")).unwrap();
        s.upsert_contact(&contact("a")).unwrap();
        assert_eq!(s.contacts().unwrap().len(), 1);
        assert!(s.set_contact_alias("a", Some("Benni")).unwrap());
        assert!(!s.set_contact_alias("x", None).unwrap());
        s.block("a", "Ben", 5).unwrap();
        assert!(s.contacts().unwrap().is_empty());
        assert!(s.is_blocked("a").unwrap());
        assert!(s.unblock("a").unwrap());
        for i in 0..250 {
            s.add_history("p", "in", &[format!("f{i}")]).unwrap();
        }
        let h = s.history(500).unwrap();
        assert_eq!(h.len(), 200);
        assert_eq!(h[0].4, vec!["f249".to_string()], "neueste zuerst");
    }

    #[test]
    fn file_store_bleibt_erhalten_und_ist_privat() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("drop-store.json");
        {
            let s = FileStore::open(&p).unwrap();
            s.upsert_contact(&contact("a")).unwrap();
            s.put_setting("x", Some(3)).unwrap();
            s.set_meta("name", Some("Anna")).unwrap();
            s.add_expiry(&["/f".into()], 10).unwrap();
        }
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        let s = FileStore::open(&p).unwrap();
        assert_eq!(s.contacts().unwrap()[0].secret, vec![7; 32]);
        assert_eq!(s.setting("x").unwrap(), Some(3));
        assert_eq!(s.meta("name").unwrap().as_deref(), Some("Anna"));
        assert_eq!(s.take_expired(20, 10).unwrap(), vec!["/f".to_string()]);
        assert!(FileStore::open(&p).unwrap().take_expired(20, 10).unwrap().is_empty(), "gespeichert");
        // Beschädigte Datei: klarer Fehler statt stiller Leere
        std::fs::write(&p, b"{kaputt").unwrap();
        assert!(FileStore::open(&p).is_err());
    }
}
