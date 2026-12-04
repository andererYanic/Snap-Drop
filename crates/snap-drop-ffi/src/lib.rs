//! Snap Drop für die eigenständige Android-App (UniFFI).
//!
//! Die App spricht dieselben JSON-Befehle wie in Snap (`snap_drop::api`), z. B. `"DropStatus"` oder
//! `{"DropSend": {…}}`; Antworten und Fehler haben dieselbe Form wie Snaps App-Schnittstelle
//! (`{"Error": {"code": "InvalidInput", "message": "…"}}`). Ereignisse kommen als JSON wie in Snap.
//!
//! Daten: Drop-Schlüssel, Speicher (Kontakte, Verlauf) und Weck-Schlüssel liegen im privaten
//! Datenordner der App (0600).
#![deny(clippy::undocumented_unsafe_blocks)]

use snap_drop::api::{DropRequest, DropResponse};
use snap_drop::service::DropEnv;
use snap_drop::wire::DeviceKind;
use snap_drop::{DropEvent, DropHost, DropOptions, DropService, FileStore};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

uniffi::setup_scaffolding!();

/// Größte Anfrage aus der App (Dateilisten mit vielen Pfaden passen gut hinein).
const MAX_REQUEST: usize = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum DropFfiError {
    #[error("{0}")]
    Start(String),
    #[error("{0}")]
    InvalidRequest(String),
    #[error("Snap Drop wurde bereits beendet.")]
    Stopped,
}

#[uniffi::export(with_foreign)]
pub trait DropEventListener: Send + Sync {
    fn on_event(&self, json: String);
}

#[derive(uniffi::Record)]
pub struct DropCoreOptions {
    /// Privater Datenordner der App (absolut).
    pub data_dir: String,
    /// Ablage für Empfangenes (absolut), z. B. `Download/Snap Drop`.
    pub inbox_dir: String,
    /// Gerätename als Vorschlag für den Anzeigenamen.
    pub device_name: String,
}

/// Ereignis-Empfänger der App (ersetzbar, ohne den Dienst neu zu starten).
type Listener = Arc<Mutex<Option<Arc<dyn DropEventListener>>>>;

#[derive(uniffi::Object)]
pub struct DropCore {
    runtime: tokio::runtime::Runtime,
    service: tokio::sync::RwLock<Option<Arc<DropService>>>,
    listener: Listener,
    /// Hält den Speicher am Leben, solange die App den Dienst hält (das Aufräumen nutzt ihn schwach).
    _store: Arc<FileStore>,
}

fn absolute(p: &str, what: &str) -> Result<PathBuf, DropFfiError> {
    let path = PathBuf::from(p);
    if !path.is_absolute() {
        return Err(DropFfiError::Start(format!("{what} muss ein absoluter Pfad sein.")));
    }
    Ok(path)
}

/// Dateiwerkzeuge der Drop-App. Ordner werden noch nicht gepackt; empfangene Ordner-ZIPs bleiben
/// als ZIP liegen (die Bibliothek lässt sie bei einem Fehler unverändert).
struct AppHost;

impl DropHost for AppHost {
    fn pack_folder(&self, _: &[PathBuf], _: &Path, _: &str) -> anyhow::Result<PathBuf> {
        snap_drop::drop_bail!(InvalidInput, "Ordner senden kann die Drop-App noch nicht – bitte Dateien auswählen")
    }
    fn unpack_folder(&self, _: &Path) -> anyhow::Result<PathBuf> {
        snap_drop::drop_bail!(Unavailable, "Ordner entpacken kann die Drop-App noch nicht")
    }
}

/// Fehler in derselben JSON-Form wie Snaps App-Schnittstelle.
fn error_json(e: &anyhow::Error) -> String {
    let code = match snap_drop::code_of(e) {
        Some(snap_drop::Code::InvalidInput) => "InvalidInput",
        Some(snap_drop::Code::NotFound) => "NotFound",
        Some(snap_drop::Code::Unavailable) => "Unavailable",
        Some(snap_drop::Code::Rejected) => "Rejected",
        Some(snap_drop::Code::PermissionDenied) => "PermissionDenied",
        Some(snap_drop::Code::VersionMismatch) => "VersionMismatch",
        Some(snap_drop::Code::Internal) | None => "Internal",
    };
    serde_json::json!({ "Error": { "code": code, "message": format!("{e:#}") } }).to_string()
}

fn event_json(e: &DropEvent) -> Option<String> {
    serde_json::to_string(e).ok()
}

/// Abgelaufene empfangene Dateien löschen (nur normale Dateien, nie über Symlinks).
fn expire_due(store: &FileStore) {
    let Ok(paths) = store.take_expired(snap_drop::util::now_unix(), 500) else { return };
    for p in paths {
        let path = Path::new(&p);
        if std::fs::symlink_metadata(path).map(|m| m.is_file()).unwrap_or(false) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DropCore {
    /// Startet den Drop-Dienst (blockiert kurz). Sichtbarkeit ist anfangs aus bzw. wie gespeichert.
    #[uniffi::constructor]
    pub fn start(opts: DropCoreOptions) -> Result<Arc<Self>, DropFfiError> {
        let data = absolute(&opts.data_dir, "data_dir")?;
        let inbox = absolute(&opts.inbox_dir, "inbox_dir")?;
        std::fs::create_dir_all(&data).map_err(|e| DropFfiError::Start(e.to_string()))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("snap-drop")
            .build()
            .map_err(|e| DropFfiError::Start(e.to_string()))?;
        let store = Arc::new(
            FileStore::open(&data.join("drop-store.json")).map_err(|e| DropFfiError::Start(format!("{e:#}")))?,
        );
        let listener: Listener = Arc::new(Mutex::new(None));
        let sink = listener.clone();
        let env = DropEnv {
            store: store.clone(),
            events: Arc::new(move |e: DropEvent| {
                let l = sink.lock().unwrap_or_else(|p| p.into_inner()).clone();
                if let (Some(l), Some(json)) = (l, event_json(&e)) {
                    l.on_event(json);
                }
            }),
            host: Arc::new(AppHost),
        };
        let opts = DropOptions {
            dir: inbox,
            identity_path: data.join("drop.key"),
            name: opts.device_name,
            kind: DeviceKind::Phone,
            use_relay: true,
            relay_urls: vec![],
            relay_fallback_n0: true,
            loopback_only: false,
            mdns: true,
            // Eigene, kleine Reserve: ein Foto soll auch auf einem fast vollen Telefon ankommen.
            reserve_bytes: 512 * 1024 * 1024,
            can_join_hotspot: true,
        };
        let service = runtime.block_on(async {
            let svc = DropService::new(opts, env).map_err(|e| DropFfiError::Start(format!("{e:#}")))?;
            if let Err(e) = svc.restore().await {
                // Nicht fatal: Drop läuft, nur die gespeicherte Sichtbarkeit fehlt.
                eprintln!("Snap Drop: Sichtbarkeit nicht wiederhergestellt: {e:#}");
            }
            Ok::<_, DropFfiError>(svc)
        })?;
        // Abgelaufene Dateien alle 5 Minuten aufräumen
        let weak = Arc::downgrade(&store);
        runtime.spawn(async move {
            while let Some(store) = weak.upgrade() {
                let _ = tokio::task::spawn_blocking(move || expire_due(&store)).await;
                tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            }
        });
        Ok(Arc::new(Self { runtime, service: tokio::sync::RwLock::new(Some(service)), listener, _store: store }))
    }

    /// Ein Befehl (JSON wie `snap_drop::api::DropRequest`), Antwort als JSON (auch Fehler).
    pub async fn request(&self, json: String) -> Result<String, DropFfiError> {
        if json.len() > MAX_REQUEST {
            return Err(DropFfiError::InvalidRequest("Anfrage zu groß.".into()));
        }
        let req: DropRequest = serde_json::from_str(&json).map_err(|e| DropFfiError::InvalidRequest(e.to_string()))?;
        let svc = self.service.read().await.clone().ok_or(DropFfiError::Stopped)?;
        // Auf der eigenen Laufzeit ausführen, egal welcher Thread aufruft.
        let res = self
            .runtime
            .spawn(async move { snap_drop::api::handle(&svc, req).await })
            .await
            .map_err(|e| DropFfiError::InvalidRequest(e.to_string()))?;
        Ok(match res {
            Ok(r) => {
                serde_json::to_string::<DropResponse>(&r).map_err(|e| DropFfiError::InvalidRequest(e.to_string()))?
            }
            Err(e) => error_json(&e),
        })
    }

    /// Leitet alle Ereignisse an `listener` weiter (ersetzt einen früheren Empfänger).
    pub fn subscribe(&self, listener: Arc<dyn DropEventListener>) {
        *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(listener);
    }

    /// Beendet den Dienst (Sichtbarkeit aus, Verbindungen zu).
    pub fn stop(&self) {
        self.runtime.block_on(async {
            if let Some(s) = self.service.write().await.take() {
                s.shutdown().await;
            }
        });
        *self.listener.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Collect(Mutex<Vec<String>>);
    impl DropEventListener for Collect {
        fn on_event(&self, json: String) {
            self.0.lock().unwrap().push(json);
        }
    }

    fn core(dir: &Path) -> Arc<DropCore> {
        DropCore::start(DropCoreOptions {
            data_dir: dir.join("data").to_string_lossy().into(),
            inbox_dir: dir.join("in").to_string_lossy().into(),
            device_name: "Testhandy".into(),
        })
        .unwrap()
    }

    #[test]
    fn befehle_fehler_und_ereignisse() {
        let dir = tempfile::tempdir().unwrap();
        let c = core(dir.path());
        let events = Arc::new(Collect(Mutex::new(Vec::new())));
        c.subscribe(events.clone());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let st = rt.block_on(c.request(r#""DropStatus""#.into())).unwrap();
        assert!(st.starts_with(r#"{"DropStatus":"#), "{st}");
        // Fehler kommen als JSON wie bei Snap
        let err = rt.block_on(c.request(r#"{"DropRemoveContact":{"key":"ab"}}"#.into())).unwrap();
        assert!(err.contains(r#""code":"NotFound""#), "{err}");
        // Unbekannte und zu große Befehle werden abgelehnt
        assert!(rt.block_on(c.request(r#""Unbekannt""#.into())).is_err());
        assert!(rt.block_on(c.request("x".repeat(MAX_REQUEST + 1))).is_err());
        // Sichtbarkeit ändern → Ereignis in Snaps Form
        let vis = rt.block_on(c.request(r#"{"DropSetVisibility":{"mode":"contacts"}}"#.into())).unwrap();
        assert!(vis.contains(r#""mode":"contacts""#), "{vis}");
        assert!(events.0.lock().unwrap().iter().any(|e| e.contains(r#""type":"DropVisibilityChanged""#)));
        c.stop();
        assert!(matches!(rt.block_on(c.request(r#""DropStatus""#.into())), Err(DropFfiError::Stopped)));
        // Nach dem Neustart: gleicher Drop-Schlüssel, gespeicherte Sichtbarkeit
        let c2 = core(dir.path());
        let st2 = rt.block_on(c2.request(r#""DropStatus""#.into())).unwrap();
        let fp = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap()["DropStatus"]["fingerprint"].clone();
        assert_eq!(fp(&st), fp(&st2));
        c2.stop();
    }

    #[test]
    fn nur_absolute_pfade() {
        let r = DropCore::start(DropCoreOptions {
            data_dir: "relativ".into(),
            inbox_dir: "/tmp/x".into(),
            device_name: "x".into(),
        });
        assert!(matches!(r, Err(DropFfiError::Start(_))));
    }
}
