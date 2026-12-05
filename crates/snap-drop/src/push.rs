//! Wecken über UnifiedPush: Ein Kontakt, dessen Gerät gerade schläft (App beendet, kein
//! Hintergrunddienst), bekommt über seinen selbst gewählten Push-Dienst (z. B. ntfy) eine
//! 10-Byte-Nachricht. Sein Gerät prüft das Weck-Tag und startet Drop kurz; danach läuft die
//! Übertragung wie immer über die verschlüsselte, gegenseitig geprüfte Drop-Verbindung.
//!
//! - **Adresse übergeben** (`snap/drop/push/1`, nur auf dem Fern-Endpunkt): Das schlafende Gerät
//!   weist sich mit Kontakt-Tag und Signatur aus, das Gegenüber ebenfalls; erst dann wird die
//!   Push-Adresse übergeben. Jeder Kontakt bekommt eine eigene Adresse (eigenes Push-Token), sie
//!   verfällt beim Entfernen des Kontakts.
//! - **Wecken**: `POST` mit 10 Byte: Version, Merkmale (0) und das Weck-Tag aus `wake.rs` (dasselbe
//!   wie bei Bluetooth). Der Push-Dienst sieht nur einen alle 15 Minuten wechselnden Zufallswert.
//! - **Adressen sind feindlich**: nur `https` auf Port 443, nur Domainnamen, keine Zugangsdaten,
//!   höchstens 512 Zeichen. Alle aufgelösten IP-Adressen müssen öffentlich sein, die geprüfte
//!   Adresse wird für die Anfrage festgehalten (kein zweites Auflösen), keine Weiterleitungen,
//!   kein Proxy, kurze Zeitgrenzen, Antwortinhalt wird nie gelesen.
//!
//! Fuzz-Ziel: `fuzz/fuzz_targets/drop_push.rs`.

use crate::drop_bail;
use crate::error::{Code as ErrorCode, DropError as ApiError};
use crate::wire::{hex_array, Proof};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

pub const PUSH_ALPN: &[u8] = b"snap/drop/push/1";
pub const PUSH_PROTO_VERSION: u32 = 1;
/// Größter Rahmen auf `snap/drop/push/1`.
pub const MAX_PUSH_FRAME: u32 = 4096;
pub const MAX_PUSH_URL: usize = 512;
/// Weck-Nachricht: Version, Merkmale, 8 Byte Weck-Tag.
pub const BODY_LEN: usize = 10;
pub const BODY_VERSION: u8 = 1;
/// Höchstens eine Weck-Nachricht je Kontakt in diesem Abstand.
pub const MIN_INTERVAL: Duration = Duration::from_secs(20);
/// Nach so langer Zeit ist eine Weck-Nachricht wertlos (`TTL`-Kopfzeile, Sekunden).
const TTL_SECS: u32 = 60;
const DNS_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

// --- Nachrichten von `snap/drop/push/1` ---

/// Erste Nachricht (schlafendes Gerät → Kontakt): Kontakt-Tag dieser Verbindung und Beweis des
/// eigenen Drop-Schlüssels.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PushHello {
    pub v: u32,
    /// Kontakt-Tag (16 Hex-Zeichen).
    pub tag: String,
    pub proof: Proof,
}

impl PushHello {
    pub fn tag_bytes(&self) -> Result<[u8; 8]> {
        if self.v != PUSH_PROTO_VERSION {
            drop_bail!(VersionMismatch, "Push-Version {} wird nicht unterstützt", self.v);
        }
        hex_array::<8>(&self.tag)
    }
}

/// Antwort des Kontakts: sein eigener Beweis (gegenseitige Prüfung, bevor die Adresse fließt).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PushAck {
    pub proof: Proof,
}

/// Push-Adresse setzen (`None` = nicht mehr wecken).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PushSet {
    pub url: Option<String>,
}

impl PushSet {
    /// Prüft die Adresse (nur die Form; die IP-Prüfung folgt beim Senden).
    pub fn validate(&self) -> Result<Option<PushUrl>> {
        self.url.as_deref().map(PushUrl::parse).transpose()
    }
}

/// Bestätigung.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PushDone {
    pub ok: bool,
}

// --- Adressen ---

/// Eine geprüfte Push-Adresse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushUrl {
    url: url::Url,
    domain: String,
}

impl PushUrl {
    pub fn parse(s: &str) -> Result<Self> {
        if s.is_empty() || s.len() > MAX_PUSH_URL {
            drop_bail!(InvalidInput, "Push-Adresse ist leer oder zu lang");
        }
        if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
            drop_bail!(InvalidInput, "Push-Adresse enthält ungültige Zeichen");
        }
        let url = url::Url::parse(s).map_err(|_| ApiError::new(ErrorCode::InvalidInput, "Ungültige Push-Adresse"))?;
        if url.scheme() != "https" {
            drop_bail!(InvalidInput, "Push-Adresse muss mit https:// beginnen");
        }
        if !url.username().is_empty() || url.password().is_some() {
            drop_bail!(InvalidInput, "Push-Adresse darf keine Zugangsdaten enthalten");
        }
        // `url` lässt den Standardport weg: jeder andere Port ist nicht erlaubt.
        if url.port().is_some() {
            drop_bail!(InvalidInput, "Push-Adresse: nur Port 443");
        }
        if url.fragment().is_some() {
            drop_bail!(InvalidInput, "Push-Adresse darf keinen #-Teil haben");
        }
        let domain = match url.host() {
            Some(url::Host::Domain(d)) => d.trim_end_matches('.').to_ascii_lowercase(),
            _ => drop_bail!(InvalidInput, "Push-Adresse braucht einen Domainnamen (keine IP-Adresse)"),
        };
        if !domain.contains('.')
            || domain == "localhost"
            || [".localhost", ".local", ".internal", ".home.arpa", ".lan", ".onion"].iter().any(|s| domain.ends_with(s))
        {
            drop_bail!(InvalidInput, "Push-Adresse muss ein öffentlicher Domainname sein");
        }
        // Nach der Normalisierung (Prozent-Kodierung, Punycode) erneut begrenzen.
        if url.as_str().len() > MAX_PUSH_URL {
            drop_bail!(InvalidInput, "Push-Adresse ist zu lang");
        }
        Ok(Self { url, domain })
    }

    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }
}

/// Öffentlich erreichbare Adresse? (Eigene Prüfung, `IpAddr::is_global` ist noch nicht stabil.)
pub fn is_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_global_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_global_v4(v4);
            }
            let s = v6.segments();
            // Nur globale Unicast-Adressen (2000::/3) …
            if s[0] & 0xe000 != 0x2000 {
                return false;
            }
            // … ohne Dokumentation (2001:db8::/32), IETF-Protokolle inkl. Teredo (2001::/23),
            // 6to4 (2002::/16, enthält beliebige IPv4-Adressen) und NAT64 (64:ff9b::/96 liegt
            // ohnehin außerhalb von 2000::/3).
            !(s[0] == 0x2001 && s[1] == 0x0db8) && !(s[0] == 0x2001 && s[1] < 0x0200) && s[0] != 0x2002
        }
    }
}

fn is_global_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 (Carrier-NAT)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15 (Messnetze)
        || o[0] >= 240) // 240/4 (reserviert)
}

/// Alle Adressen öffentlich → eine davon; sonst Fehler (auch, wenn nur eine nicht passt:
/// gemischte Antworten sind verdächtig).
pub fn pick_global(addrs: &[SocketAddr]) -> Result<SocketAddr> {
    if addrs.is_empty() {
        drop_bail!(Unavailable, "Push-Dienst nicht auflösbar");
    }
    if addrs.iter().any(|a| !is_global(a.ip())) {
        drop_bail!(PermissionDenied, "Push-Dienst zeigt auf eine nicht öffentliche Adresse");
    }
    Ok(addrs[0])
}

// --- Weck-Nachricht ---

pub fn body(tag: &[u8; 8]) -> [u8; BODY_LEN] {
    let mut b = [0u8; BODY_LEN];
    b[0] = BODY_VERSION;
    b[2..].copy_from_slice(tag);
    b
}

/// Liest eine Weck-Nachricht (Gegenstück für Tests und die Android-Seite, `DropPush.kt`).
pub fn parse_body(b: &[u8]) -> Option<[u8; 8]> {
    if b.len() != BODY_LEN || b[0] != BODY_VERSION || b[1] != 0 {
        return None;
    }
    let mut t = [0u8; 8];
    t.copy_from_slice(&b[2..]);
    Some(t)
}

/// HTTP-Client nur für diese eine Anfrage: feste Adresse, eingebaute Mozilla-Wurzeln (keine
/// Systemeinstellungen, kein Proxy), keine Weiterleitungen, kurze Zeitgrenzen.
#[doc(hidden)]
pub fn client_for(domain: &str, addr: SocketAddr) -> Result<reqwest::Client> {
    let tls = iroh::tls::CaTlsConfig::embedded()
        .client_config(iroh::tls::default_provider())
        .map_err(|e| anyhow::anyhow!("TLS: {e}"))?;
    reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .resolve(domain, addr)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .pool_max_idle_per_host(0)
        .user_agent("snap-drop")
        .build()
        .map_err(|e| anyhow::anyhow!("HTTP-Client: {e}"))
}

/// Ergebnis einer Weck-Nachricht.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Ok,
    /// Adresse gibt es nicht mehr (404/410): vergessen.
    Gone,
}

/// Schickt die Weck-Nachricht (TLS mit den eingebauten Mozilla-Wurzeln, ohne Systemeinstellungen).
pub async fn send(url: &PushUrl, tag: &[u8; 8]) -> Result<Sent> {
    let addrs: Vec<SocketAddr> = tokio::time::timeout(DNS_TIMEOUT, tokio::net::lookup_host((url.domain(), 443)))
        .await
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Push-Dienst nicht auflösbar"))?
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Push-Dienst nicht auflösbar"))?
        .take(16)
        .collect();
    let addr = pick_global(&addrs)?;
    let client = client_for(url.domain(), addr)?;
    let resp = client
        .post(url.as_str())
        .header("TTL", TTL_SECS.to_string())
        .header("Urgency", "high")
        .header("Content-Type", "application/octet-stream")
        .body(body(tag).to_vec())
        .send()
        .await
        .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Push-Dienst nicht erreichbar"))?;
    let status = resp.status().as_u16();
    drop(resp); // Inhalt nie lesen
    match status {
        200..=299 => Ok(Sent::Ok),
        404 | 410 => Ok(Sent::Gone),
        _ => drop_bail!(Unavailable, "Push-Dienst antwortet mit {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adressen_werden_streng_geprueft() {
        for ok in [
            "https://ntfy.sh/upAbC123?up=1",
            "https://push.example.org/index.php/apps/uppush/push/x",
            "https://NTFY.SH./a",
        ] {
            assert!(PushUrl::parse(ok).is_ok(), "{ok}");
        }
        assert_eq!(PushUrl::parse("https://NTFY.SH./a").unwrap().domain(), "ntfy.sh");
        for bad in [
            "",
            "http://ntfy.sh/x",
            "https://ntfy.sh:8443/x",
            "https://ntfy.sh:443x/x",
            "https://user:pw@ntfy.sh/x",
            "https://user@ntfy.sh/x",
            "https://127.0.0.1/x",
            "https://0x7f.1/x",
            "https://2130706433/x",
            "https://[::1]/x",
            "https://localhost/x",
            "https://foo.localhost/x",
            "https://printer.local/x",
            "https://router.lan/x",
            "https://intranet/x",
            "https://ntfy.sh/x#frag",
            "https://ntfy.sh/a b",
            "https://ntfy.sh/a\nb",
            "ftp://ntfy.sh/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(PushUrl::parse(bad).is_err(), "{bad:?}");
        }
        let long = format!("https://ntfy.sh/{}", "a".repeat(MAX_PUSH_URL));
        assert!(PushUrl::parse(&long).is_err());
    }

    #[test]
    fn nur_oeffentliche_ip_adressen() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "0.1.2.3",
            "255.255.255.255",
            "224.0.0.1",
            "240.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "192.0.0.8",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "ff02::1",
            "2001:db8::1",
            "2001::1",
            "2002:c0a8:101::1",
            "64:ff9b::7f00:1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!is_global(bad.parse().unwrap()), "{bad}");
        }
        for ok in ["1.1.1.1", "159.69.1.2", "2a01:4f8::1", "2606:4700::1111", "::ffff:1.1.1.1"] {
            assert!(is_global(ok.parse().unwrap()), "{ok}");
        }
        let g: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let l: SocketAddr = "10.0.0.1:443".parse().unwrap();
        assert_eq!(pick_global(&[g]).unwrap(), g);
        assert!(pick_global(&[g, l]).is_err(), "gemischte Antwort");
        assert!(pick_global(&[]).is_err());
    }

    #[test]
    fn weck_nachricht_hin_und_zurueck() {
        let t = [1, 2, 3, 4, 5, 6, 7, 8];
        let b = body(&t);
        assert_eq!(b.len(), BODY_LEN);
        assert_eq!(b[..2], [1, 0]);
        assert_eq!(parse_body(&b), Some(t));
        assert_eq!(parse_body(&b[..9]), None);
        let mut v = b;
        v[0] = 2;
        assert_eq!(parse_body(&v), None);
        let mut f = b;
        f[1] = 1;
        assert_eq!(parse_body(&f), None);
    }

    #[test]
    fn rahmen_lehnen_unbekannte_felder_ab() {
        assert!(serde_json::from_str::<PushSet>(r#"{"url":null,"x":1}"#).is_err());
        assert!(serde_json::from_str::<PushDone>(r#"{"ok":true,"more":1}"#).is_err());
        let h = PushHello { v: 2, tag: "00".repeat(8), proof: Proof { key: String::new(), sig: String::new() } };
        assert!(h.tag_bytes().is_err(), "falsche Version");
        let h = PushHello { v: 1, tag: "zz".repeat(8), ..h };
        assert!(h.tag_bytes().is_err(), "kein Hex");
    }
}
