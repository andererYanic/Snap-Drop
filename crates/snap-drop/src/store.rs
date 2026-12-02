//! Wo Drop seine Daten ablegt: Kontakte, Sperrliste, Verlauf, Einstellungen.
//!
//! Snap legt sie in seiner Datenbank ab, die eigenständige Drop-App in einem eigenen Speicher.
//! [`MemoryStore`] hält alles nur im Arbeitsspeicher (Tests, Werkzeuge).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

#[derive(Default)]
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
}
