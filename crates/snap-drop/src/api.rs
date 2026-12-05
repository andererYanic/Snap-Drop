//! Drop-Befehle für Oberflächen (JSON). Snap reicht sie über seine App-Schnittstelle unverändert
//! weiter, die eigenständige Drop-App über ihre eigene Brücke – beide Apps sprechen dieselben
//! Befehle mit derselben JSON-Form (z. B. `"DropStatus"` oder `{"DropSend": {…}}`).
//!
//! Alle Befehle sind nur lokal gedacht (eigene App), nie für gekoppelte oder fremde Geräte.

use crate::drop_bail;
use crate::error::{Code as ErrorCode, DropError as ApiError};
use crate::wire::ConnectInfo;
use crate::DropService;
use anyhow::Result;
use data_encoding::BASE64;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Größte Base64-Eingabe aus Bluetooth (Verbindungsdaten oder Kurzanfrage).
const MAX_B64: usize = 2048;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum DropRequest {
    /// Snap Drop: Stand (Sichtbarkeit, Name, Fingerabdruck, Code).
    DropStatus,
    DropSetVisibility {
        mode: crate::Mode,
    },
    /// Suche nach Geräten in der Nähe (mDNS) starten oder stoppen.
    DropBrowse {
        on: bool,
    },
    DropNearby,
    /// Gerät per Code (QR/Abtippen) hinzufügen und abfragen.
    DropAddCode {
        code: String,
    },
    /// Verbindungsdaten aus Bluetooth (Base64) übernehmen.
    DropAddPeer {
        info: String,
    },
    /// Eigene Verbindungsdaten für Bluetooth (Base64), solange sichtbar.
    DropConnectInfo,
    /// Sitzung neu starten (nach einem Netzwechsel, z. B. Hotspot-Beitritt); neue Verbindungsdaten.
    DropRefresh,
    /// Dateien senden (antwortet nach dem Ende der Übertragung).
    DropSend {
        peer: String,
        #[serde(default)]
        paths: Vec<PathBuf>,
        /// Geteilter Text oder Link (statt oder zusätzlich zu Dateien).
        #[serde(default)]
        text: Option<String>,
        /// Vorschlag: beim Empfänger nach so vielen Sekunden in den Papierkorb (3600, 86400, 604800).
        #[serde(default)]
        expire: Option<u32>,
    },
    DropOffers,
    DropRespond {
        id: u64,
        accept: bool,
        #[serde(default)]
        block: bool,
    },
    /// Vorschaubild eines Angebots (PNG, Base64).
    DropPreview {
        id: u64,
    },
    DropContacts,
    DropSaveContact {
        id: u64,
    },
    DropRemoveContact {
        key: String,
    },
    /// Kontakt lokal umbenennen (`None` = Name des Geräts).
    DropRenameContact {
        key: String,
        alias: Option<String>,
    },
    /// Eigenen Anzeigenamen setzen (`None` = Gerätename).
    DropSetName {
        name: Option<String>,
    },
    DropBlocked,
    DropUnblock {
        key: String,
    },
    /// Laufende Übertragung oder offenes Angebot abbrechen.
    DropCancel {
        id: u64,
    },
    /// Zuletzt empfangene Sendungen.
    DropHistory,
    /// Verlauf löschen (die Dateien bleiben).
    DropHistoryClear,
    /// Von überall empfangen (nur Kontakte) ein- oder ausschalten.
    DropSetRemote {
        enabled: bool,
    },
    /// Darf ein Kontakt von überall senden?
    DropContactRemote {
        key: String,
        ok: bool,
    },
    /// An einen gespeicherten Kontakt senden, egal wo er ist.
    DropSendContact {
        contact: String,
        #[serde(default)]
        paths: Vec<PathBuf>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        expire: Option<u32>,
    },
    /// Eigene Push-Adresse (UnifiedPush) für einen Kontakt melden; der Dienst übergibt sie ihm
    /// gegenseitig geprüft und erneut, bis es klappt. `None` = nicht mehr wecken. Nur für
    /// Kontakte, die von überall senden dürfen.
    DropPushEndpoint {
        contact: String,
        url: Option<String>,
    },
    /// Weck-Schlüssel der Kontakte in eine private Datei (0600) im Datenordner schreiben und bei
    /// jeder Kontaktänderung aktuell halten (`enable`) bzw. löschen. Nur für das Wecken im
    /// Hintergrund auf Android – die Schlüssel gehen nie über die API.
    DropWakeExport {
        enable: bool,
    },
    /// Im Hintergrund kurz empfangsbereit sein (`secs` = 0 beendet das). Ändert die gespeicherte
    /// Sichtbarkeit nicht. Mit `everyone` wird ein noch laufendes „Alle“-Fenster fortgesetzt.
    DropBackground {
        secs: u32,
        #[serde(default)]
        everyone: bool,
        /// Schlank (nur mit `everyone = false`): Die Sitzung für die Nähe ruht, Kontakte erreichen
        /// das Gerät über „von überall“ (siehe `DropService::background_idle`). Ältere Apps senden
        /// das Feld nicht und bekommen das bisherige Verhalten.
        #[serde(default)]
        lean: bool,
    },
    /// Offline-Weg: Kurzanfrage (Base64) aus Bluetooth prüfen.
    DropHotspotParse {
        data: String,
    },
    /// Offline-Weg: Kurzanfrage angenommen.
    DropHotspotAccept {
        data: String,
    },
    /// Offline-Weg (Sender): Kurzanfrage für einen eben geöffneten Hotspot bauen.
    DropHotspotRequest {
        ssid: String,
        passphrase: String,
        paths: Vec<PathBuf>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum DropResponse {
    DropStatus(crate::DropStatus),
    DropNearby {
        peers: Vec<crate::NearbyPeer>,
    },
    DropPeer(crate::NearbyPeer),
    /// Base64; `None`, solange unsichtbar.
    DropConnectInfo {
        info: Option<String>,
    },
    DropSent(crate::SendResult),
    DropOffers {
        offers: Vec<crate::IncomingOffer>,
    },
    DropPreview {
        png: Option<String>,
    },
    DropContacts {
        contacts: Vec<crate::ContactInfo>,
    },
    DropContact(crate::ContactInfo),
    DropHistory {
        items: Vec<crate::HistoryItem>,
    },

    DropBlocked {
        blocked: Vec<crate::BlockedSender>,
    },
    DropHotspot(crate::HotspotOffer),
    /// Base64-Kurzanfrage für Bluetooth.
    DropHotspotRequest {
        data: String,
    },
    Success {
        message: String,
    },
}

impl DropRequest {
    /// Kurzname für Protokolle und Rechteprüfung.
    pub fn label(&self) -> &'static str {
        match self {
            Self::DropStatus => "drop.status",
            Self::DropSetVisibility { .. } => "drop.visibility",
            Self::DropBrowse { .. } => "drop.browse",
            Self::DropNearby => "drop.nearby",
            Self::DropAddCode { .. } => "drop.add_code",
            Self::DropAddPeer { .. } => "drop.add_peer",
            Self::DropConnectInfo => "drop.connect_info",
            Self::DropRefresh => "drop.refresh",
            Self::DropSend { .. } => "drop.send",
            Self::DropOffers => "drop.offers",
            Self::DropRespond { .. } => "drop.respond",
            Self::DropPreview { .. } => "drop.preview",
            Self::DropContacts => "drop.contacts",
            Self::DropWakeExport { .. } => "drop.wake_export",
            Self::DropPushEndpoint { .. } => "drop.push_endpoint",
            Self::DropSetRemote { .. } => "drop.remote",
            Self::DropCancel { .. } => "drop.cancel",
            Self::DropHistory => "drop.history",
            Self::DropHistoryClear => "drop.history.clear",
            Self::DropContactRemote { .. } => "drop.contact_remote",
            Self::DropSendContact { .. } => "drop.send_contact",
            Self::DropBackground { .. } => "drop.background",
            Self::DropSaveContact { .. } => "drop.contact.save",
            Self::DropRemoveContact { .. } => "drop.contact.remove",
            Self::DropRenameContact { .. } => "drop.contact.rename",
            Self::DropSetName { .. } => "drop.name",
            Self::DropBlocked => "drop.blocked",
            Self::DropUnblock { .. } => "drop.unblock",
            Self::DropHotspotParse { .. } => "drop.hotspot.parse",
            Self::DropHotspotAccept { .. } => "drop.hotspot.accept",
            Self::DropHotspotRequest { .. } => "drop.hotspot.request",
        }
    }
}

fn b64(data: &str) -> Result<Vec<u8>> {
    if data.len() > MAX_B64 {
        return Err(ApiError::new(ErrorCode::InvalidInput, "Daten sind zu lang").into());
    }
    BASE64
        .decode(data.trim().as_bytes())
        .map_err(|_| ApiError::new(ErrorCode::InvalidInput, "Daten sind kein Base64").into())
}

/// Führt einen Drop-Befehl aus.
pub async fn handle(d: &DropService, req: DropRequest) -> Result<DropResponse> {
    Ok(match req {
        DropRequest::DropStatus => DropResponse::DropStatus(d.status()?),
        DropRequest::DropSetVisibility { mode } => DropResponse::DropStatus(d.set_visibility(mode).await?),
        DropRequest::DropBrowse { on } => {
            if on {
                d.browse_start()?;
            } else {
                d.browse_stop();
            }
            DropResponse::DropNearby { peers: d.nearby() }
        }
        DropRequest::DropNearby => DropResponse::DropNearby { peers: d.nearby() },
        DropRequest::DropAddCode { code } => DropResponse::DropPeer(d.add_code(&code).await?),
        DropRequest::DropAddPeer { info } => {
            let info = ConnectInfo::decode(&b64(&info)?)?;
            d.add_peer(&info, "bluetooth");
            DropResponse::Success { message: "Gerät wird abgefragt".into() }
        }
        DropRequest::DropConnectInfo => {
            DropResponse::DropConnectInfo { info: d.connect_info().await.map(|i| BASE64.encode(&i.encode())) }
        }
        DropRequest::DropRefresh => {
            DropResponse::DropConnectInfo { info: d.refresh_session().await?.map(|i| BASE64.encode(&i.encode())) }
        }
        DropRequest::DropSend { peer, paths, text, expire } => {
            DropResponse::DropSent(d.send_with_text(&peer, paths, text, expire).await?)
        }
        DropRequest::DropOffers => DropResponse::DropOffers { offers: d.pending_offers() },
        DropRequest::DropRespond { id, accept, block } => {
            d.respond(id, accept, block)?;
            DropResponse::Success { message: if accept { "Angenommen".into() } else { "Abgelehnt".into() } }
        }
        DropRequest::DropPreview { id } => {
            DropResponse::DropPreview { png: d.offer_preview(id).map(|p| BASE64.encode(&p)) }
        }
        DropRequest::DropContacts => DropResponse::DropContacts { contacts: d.contacts()? },
        DropRequest::DropCancel { id } => {
            d.cancel(id)?;
            DropResponse::Success { message: "Abgebrochen".into() }
        }
        DropRequest::DropHistory => DropResponse::DropHistory { items: d.history(50)? },
        DropRequest::DropHistoryClear => {
            d.clear_history()?;
            DropResponse::Success { message: "Verlauf gelöscht".into() }
        }
        DropRequest::DropSetRemote { enabled } => DropResponse::DropStatus(d.set_remote(enabled).await?),
        DropRequest::DropContactRemote { key, ok } => DropResponse::DropContact(d.set_contact_remote(&key, ok)?),
        DropRequest::DropSendContact { contact, paths, text, expire } => {
            DropResponse::DropSent(d.send_to_contact(&contact, paths, text, expire).await?)
        }
        DropRequest::DropWakeExport { enable } => {
            d.set_wake_export(enable)?;
            DropResponse::Success { message: if enable { "Wecken eingerichtet".into() } else { "Wecken aus".into() } }
        }
        DropRequest::DropBackground { secs, everyone, lean } => DropResponse::DropStatus(if lean && !everyone {
            d.background_idle(secs).await?
        } else {
            d.background(secs, everyone).await?
        }),
        DropRequest::DropPushEndpoint { contact, url } => {
            d.set_push_endpoint(&contact, url.as_deref())?;
            DropResponse::Success { message: "Push-Adresse gespeichert".into() }
        }
        DropRequest::DropSaveContact { id } => DropResponse::DropContact(d.save_contact(id)?),
        DropRequest::DropRemoveContact { key } => {
            if !d.remove_contact(&key)? {
                drop_bail!(NotFound, "Kein solcher Kontakt");
            }
            DropResponse::Success { message: "Kontakt entfernt".into() }
        }
        DropRequest::DropRenameContact { key, alias } => {
            DropResponse::DropContact(d.rename_contact(&key, alias.as_deref())?)
        }
        DropRequest::DropSetName { name } => DropResponse::DropStatus(d.set_name(name.as_deref())?),
        DropRequest::DropBlocked => DropResponse::DropBlocked { blocked: d.blocked()? },
        DropRequest::DropUnblock { key } => {
            d.unblock(&key)?;
            DropResponse::Success { message: "Sperre aufgehoben".into() }
        }
        DropRequest::DropHotspotParse { data } => DropResponse::DropHotspot(d.parse_hotspot(&b64(&data)?)?),
        DropRequest::DropHotspotAccept { data } => {
            d.pre_accept(&b64(&data)?)?;
            DropResponse::Success { message: "Angenommen".into() }
        }
        DropRequest::DropHotspotRequest { ssid, passphrase, paths } => DropResponse::DropHotspotRequest {
            data: BASE64.encode(&d.hotspot_request(&ssid, &passphrase, &paths).await?),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Die JSON-Form ist die Schnittstelle zu den Apps und muss stabil bleiben.
    #[test]
    fn json_form_bleibt_gleich() {
        assert_eq!(serde_json::to_string(&DropRequest::DropStatus).unwrap(), r#""DropStatus""#);
        let send: DropRequest = serde_json::from_str(r#"{"DropSend":{"peer":"ab","paths":["/x"]}}"#).unwrap();
        assert!(
            matches!(send, DropRequest::DropSend { ref peer, ref text, expire: None, .. } if peer == "ab" && text.is_none())
        );
        let bg: DropRequest = serde_json::from_str(r#"{"DropBackground":{"secs":60}}"#).unwrap();
        assert!(matches!(bg, DropRequest::DropBackground { secs: 60, everyone: false, lean: false }));
        let lean: DropRequest = serde_json::from_str(r#"{"DropBackground":{"secs":60,"lean":true}}"#).unwrap();
        assert!(matches!(lean, DropRequest::DropBackground { secs: 60, everyone: false, lean: true }));
        assert_eq!(bg.label(), "drop.background");
        let ok = serde_json::to_string(&DropResponse::Success { message: "x".into() }).unwrap();
        assert_eq!(ok, r#"{"Success":{"message":"x"}}"#);
    }

    /// So bindet Snap die Befehle ein: als letzte, unmarkierte Variante seiner eigenen Befehle.
    #[test]
    fn einbettung_ohne_eigenen_namen() {
        #[derive(Serialize, Deserialize, Debug)]
        enum Outer {
            Ping,
            Other {
                n: u32,
            },
            #[serde(untagged)]
            Drop(DropRequest),
        }
        let o: Outer = serde_json::from_str(r#""DropConnectInfo""#).unwrap();
        assert!(matches!(o, Outer::Drop(DropRequest::DropConnectInfo)));
        let o: Outer = serde_json::from_str(r#"{"DropRespond":{"id":3,"accept":true}}"#).unwrap();
        assert!(matches!(o, Outer::Drop(DropRequest::DropRespond { id: 3, accept: true, block: false })));
        assert!(matches!(serde_json::from_str::<Outer>(r#""Ping""#).unwrap(), Outer::Ping));
        assert!(serde_json::from_str::<Outer>(r#""Unbekannt""#).is_err());
        let back = serde_json::to_string(&Outer::Drop(DropRequest::DropOffers)).unwrap();
        assert_eq!(back, r#""DropOffers""#);
        let _ = Outer::Other { n: 1 };
    }

    #[test]
    fn base64_grenzen() {
        assert!(b64(&"A".repeat(MAX_B64 + 1)).is_err());
        assert!(b64("kein base64!").is_err());
        assert_eq!(b64("aGk=").unwrap(), b"hi");
    }
}
