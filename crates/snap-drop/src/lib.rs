//! Snap Drop: Dateien an Personen in der Nähe senden (Entwurf und Risiken: `docs/DROP.md`).
//!
//! Getrennt vom Koppeln in Snap: Drop gibt nie Rechte auf Freigaben, es überträgt nur
//! ausdrücklich angebotene und angenommene Dateien.
//!
//! Die umgebende App (Snap oder die eigenständige Drop-App) stellt bereit:
//! - [`store::DropStore`]: Kontakte, Sperrliste, Verlauf, Einstellungen,
//! - [`events::EventSink`]: Ereignisse für die Oberfläche,
//! - [`host::DropHost`]: freier Platz, Dateiarten, Vorschaubilder, Ordner packen/entpacken.

pub mod api;
pub mod codes;
pub mod discovery;
pub mod error;
pub mod events;
pub mod host;
pub mod identity;
pub mod push;
pub mod service;
pub mod store;
pub mod util;
pub mod wake;
pub mod wire;

pub use error::{code_of, Code, DropError};
pub use events::{DropEvent, EventSink};
pub use host::DropHost;
pub use service::{
    BlockedSender, ContactInfo, DropOptions, DropService, DropStatus, HistoryItem, HotspotOffer, IncomingOffer, Mode,
    NearbyPeer, OfferedFile, SendResult, WakeKey,
};
pub use store::{ContactRow, DropStore, FileStore, MemoryStore};
