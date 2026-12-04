//! Snap Drop: Speicherdatei der eigenständigen App (`drop-store.json`, Dateisystem gilt als feindlich).
//! Invarianten:
//! - nie eine Panik;
//! - was sich laden lässt, übersteht Speichern und erneutes Laden unverändert;
//! - Grenzen beim Ergänzen gelten auch nach dem Laden fremder Daten (Verlauf höchstens 200).
#![no_main]
use libfuzzer_sys::fuzz_target;
use snap_drop::{DropStore, FileStore};

fuzz_target!(|data: &[u8]| {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("drop-store.json");
    std::fs::write(&p, data).unwrap();
    let Ok(s) = FileStore::open(&p) else { return };
    let before = (s.contacts().unwrap(), s.blocked().unwrap(), s.history(10_000).unwrap());
    s.put_setting("fuzz", Some(1)).unwrap();
    let again = FileStore::open(&p).expect("selbst geschriebene Datei lädt");
    assert_eq!((again.contacts().unwrap(), again.blocked().unwrap(), again.history(10_000).unwrap()), before);
    again.add_history("p", "in", &["x".into()]).unwrap();
    assert!(again.history(10_000).unwrap().len() <= 200);
});
