//! Snap Drop: Nachrichten von `snap/drop/push/1`, Push-Adressen und Weck-Nachrichten.
//! Invarianten:
//! - nie eine Panik;
//! - eine angenommene Adresse ist `https`, ohne Port, Zugangsdaten und #-Teil, höchstens 512
//!   Zeichen, hat einen Domainnamen mit Punkt (keine IP-Adresse) und prüft sich erneut gleich;
//! - eine gelesene Weck-Nachricht ist genau 10 Byte und kodiert wieder zu denselben Bytes;
//! - IPv4 und dieselbe Adresse als IPv4-in-IPv6 gelten gleich als öffentlich oder nicht.
#![no_main]
use libfuzzer_sys::fuzz_target;
use snap_drop::push::{self, PushAck, PushDone, PushHello, PushSet, PushUrl, MAX_PUSH_URL};
use std::net::{IpAddr, Ipv4Addr};

fn check_url(u: &PushUrl) {
    let s = u.as_str();
    assert!(s.len() <= MAX_PUSH_URL);
    assert!(s.starts_with("https://"));
    assert!(u.domain().contains('.'));
    assert!(u.domain().parse::<IpAddr>().is_err(), "keine IP-Adresse");
    let parsed = url::Url::parse(s).unwrap();
    assert!(parsed.username().is_empty() && parsed.password().is_none(), "keine Zugangsdaten");
    assert!(parsed.port().is_none() && parsed.fragment().is_none());
    assert_eq!(PushUrl::parse(s).as_ref().map(PushUrl::as_str).ok(), Some(s), "stabil");
}

fuzz_target!(|data: &[u8]| {
    let Some((&sel, rest)) = data.split_first() else { return };
    match sel % 4 {
        0 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                if let Ok(u) = PushUrl::parse(s) {
                    check_url(&u);
                }
            }
        }
        1 => {
            if let Ok(set) = serde_json::from_slice::<PushSet>(rest) {
                if let Ok(Some(u)) = set.validate() {
                    check_url(&u);
                }
            }
            if let Ok(h) = serde_json::from_slice::<PushHello>(rest) {
                if let Ok(t) = h.tag_bytes() {
                    assert_eq!(h.v, push::PUSH_PROTO_VERSION);
                    assert_eq!(data_encoding::HEXLOWER.encode(&t), h.tag.to_ascii_lowercase());
                }
                let _ = h.proof.verify(&[0; 32]);
            }
            let _ = serde_json::from_slice::<PushAck>(rest);
            let _ = serde_json::from_slice::<PushDone>(rest);
        }
        2 => {
            if let Some(t) = push::parse_body(rest) {
                assert_eq!(rest.len(), push::BODY_LEN);
                assert_eq!(&push::body(&t)[..], rest);
            }
        }
        _ => {
            if rest.len() >= 4 {
                let v4 = Ipv4Addr::new(rest[0], rest[1], rest[2], rest[3]);
                assert_eq!(push::is_global(IpAddr::V4(v4)), push::is_global(IpAddr::V6(v4.to_ipv6_mapped())));
            }
            if rest.len() >= 16 {
                let b: [u8; 16] = rest[..16].try_into().unwrap();
                let ip = IpAddr::from(b);
                if push::is_global(ip) {
                    assert!(!ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast());
                }
            }
        }
    }
});
