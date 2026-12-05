//! Ereignisse des Drop-Dienstes für Oberflächen (Mitteilungen, Fortschritt, Popup).
//!
//! Die JSON-Form ist Teil der Schnittstelle zu den Apps: Snap reicht diese Ereignisse unverändert
//! als eigene Ereignisse weiter (gleiche Namen und Felder).

use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DropEvent {
    /// Ein Angebot wartet auf Annehmen oder Ablehnen.
    DropOffer {
        id: u64,
        /// Bereinigter, vom Absender gewählter Name.
        name: String,
        /// Name des gespeicherten Kontakts, falls der Absender einer ist (am Schlüssel erkannt).
        contact: Option<String>,
        /// Prüfcode, auf beiden Bildschirmen gleich.
        code: String,
        files: u32,
        total: u64,
        /// Grobe Arten (z. B. `image`, `video`, `pdf`), ohne Doppelungen.
        kinds: Vec<String>,
        preview: bool,
        /// Vorschlag des Senders: nach so vielen Sekunden in den Papierkorb.
        #[serde(default)]
        expire: Option<u32>,
        /// Die ersten (höchstens drei) Dateinamen – bereinigt wie beim Speichern (keine
        /// Steuer- oder Richtungszeichen). Für Mitteilung und Popup; nur entsperrt anzeigen.
        #[serde(default)]
        names: Vec<String>,
        /// Geteilter Link (nur http/https, geprüft), damit Popup und App ihn direkt öffnen
        /// können; nur entsperrt anzeigen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
    },
    /// Ein Angebot ist ohne Antwort weggefallen (`cancelled`, `timeout`).
    DropOfferClosed { id: u64, reason: String },
    /// Prüfcode einer ausgehenden Sendung, sobald die Verbindung steht – vor dem Annehmen. Der
    /// Empfänger sieht denselben Code; weicht er ab, sitzt jemand dazwischen.
    DropSending { id: u64, code: String },
    /// Kontakt war nicht erreichbar und wird über seinen Push-Dienst geweckt (bis zu 30 Sekunden).
    DropWaking { id: u64, peer: String },
    /// Fortschritt einer Übertragung (höchstens 4× pro Sekunde).
    DropProgress { id: u64, incoming: bool, done_bytes: u64, total_bytes: u64 },
    /// Übertragung beendet.
    DropFinished {
        id: u64,
        incoming: bool,
        ok: bool,
        peer: String,
        /// Gespeicherte Dateien (nur beim Empfang).
        files: Vec<String>,
        error: Option<String>,
        /// Gegenüber kann jetzt als Kontakt gespeichert werden.
        can_save_contact: bool,
        /// Empfangener Text (bereinigt), falls geteilt.
        #[serde(default)]
        text: Option<String>,
        /// Text ist genau ein Link (nur http/https).
        #[serde(default)]
        link: Option<String>,
    },
    /// Sichtbarkeit hat sich geändert (`off`, `contacts`, `everyone`).
    DropVisibilityChanged { mode: String, until: Option<i64> },
    /// Die Liste der Geräte in der Nähe hat sich geändert.
    DropNearbyChanged,
}

/// Empfänger der Ereignisse (darf nicht blockieren).
pub type EventSink = Arc<dyn Fn(DropEvent) + Send + Sync>;
