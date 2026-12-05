//! Mikro-Benchmarks für Snap Drop. Ausführen mit:
//!   cargo test --release -p snap-drop --test perf -- --ignored --nocapture
//! Die Werte stehen im Effizienz-Review (Snap: docs/PERFORMANCE.md).

use snap_drop::identity::DropIdentity;
use snap_drop::service::DropEnv;
use snap_drop::wire::DeviceKind;
use snap_drop::DropEvent as Event;
use snap_drop::{ContactRow, DropHost, DropOptions, DropService, DropStore, MemoryStore, Mode};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn report(name: &str, n: usize, d: Duration) {
    println!(
        "{name:<44} {n:>7} ops  {:>9.2} ms  {:>9.1} µs/op",
        d.as_secs_f64() * 1e3,
        d.as_secs_f64() * 1e6 / n as f64
    );
}

struct NoFolders;

impl DropHost for NoFolders {
    fn pack_folder(&self, _: &[PathBuf], _: &Path, _: &str) -> anyhow::Result<PathBuf> {
        anyhow::bail!("nicht im Benchmark")
    }
    fn unpack_folder(&self, _: &Path) -> anyhow::Result<PathBuf> {
        anyhow::bail!("nicht im Benchmark")
    }
}

struct Subscription(tokio::sync::broadcast::Receiver<Event>);

impl Subscription {
    async fn next(&mut self) -> Option<Event> {
        loop {
            match self.0.recv().await {
                Ok(e) => return Some(e),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }
}

fn env(store: Arc<MemoryStore>) -> (DropEnv, tokio::sync::broadcast::Sender<Event>) {
    let (tx, _) = tokio::sync::broadcast::channel(1024);
    let sink = tx.clone();
    let env = DropEnv {
        store,
        events: Arc::new(move |e| {
            let _ = sink.send(e);
        }),
        host: Arc::new(NoFolders),
    };
    (env, tx)
}

#[test]
#[ignore]
fn drop_wake() {
    use snap_drop::wake;
    // Weck-Tags: Android prüft je Treffer 3 Epochen je Kontakt (hier die Rust-Seite als Maß)
    let keys: Vec<[u8; 32]> = (0..500u32).map(|i| wake::wake_key(&i.to_le_bytes())).collect();
    let t = Instant::now();
    let mut hits = 0;
    for k in &keys {
        for e in 0..3 {
            if wake::wake_tag(k, 1_000_000 + e)[0] == 0 {
                hits += 1;
            }
        }
    }
    report(&format!("Weck-Tags prüfen (500 Kontakte × 3, {hits} Nullbytes)"), 1500, t.elapsed());
    // Schlüssel-Datei für 500 Kontakte schreiben (bei jeder Kontaktänderung)
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let db = Arc::new(MemoryStore::new());
    for i in 0..500u32 {
        db.upsert_contact(&ContactRow {
            key: format!("{i:064x}"),
            name: format!("Kontakt {i}"),
            alias: None,
            secret: i.to_le_bytes().repeat(8),
            added_at: 0,
            last_seen: 0,
            remote: None,
            remote_ok: true,
        })
        .unwrap();
    }
    let opts = DropOptions {
        dir: dir.path().join("a/in"),
        identity_path: dir.path().join("a/drop.key"),
        name: "A".into(),
        kind: DeviceKind::Phone,
        use_relay: false,
        relay_urls: vec![],
        relay_fallback_n0: false,
        loopback_only: true,
        mdns: false,
        reserve_bytes: 0,
        can_join_hotspot: false,
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _g = rt.enter();
    let svc = DropService::with_identity(opts, env(db).0, DropIdentity::ephemeral());
    let t = Instant::now();
    for _ in 0..10 {
        svc.set_wake_export(true).unwrap();
    }
    report("Weck-Schlüssel-Datei (500 Kontakte)", 10, t.elapsed());
}

/// Snap Drop: Oberflächen-Abfragen, Prüfen großer Angebote, Kontakt-Abgleich mit 512 Kontakten,
/// Durchsatz über 127.0.0.1 (inkl. BLAKE3 beim Sender und Empfänger).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn drop_transfer() {
    use snap_drop::wire::{self, OfferFile};

    let tmp = tempfile::tempdir().unwrap();
    let mk = |name: &str| {
        let db = Arc::new(MemoryStore::new());
        let opts = DropOptions {
            dir: tmp.path().join(name),
            identity_path: tmp.path().join(format!("{name}.key")),
            name: name.into(),
            kind: DeviceKind::Laptop,
            use_relay: false,
            relay_urls: vec![],
            relay_fallback_n0: false,
            loopback_only: true,
            mdns: false,
            reserve_bytes: 0,
            can_join_hotspot: false,
        };
        let (env, tx) = env(db.clone());
        (DropService::with_identity(opts, env, DropIdentity::ephemeral()), (db, tx))
    };
    let (a, _) = mk("a");
    let (b, bdb) = mk("b");

    // 512 Kontakte beim Empfänger (Höchstzahl): jede Probe gleicht alle ab.
    for i in 0..512u32 {
        bdb.0
            .upsert_contact(&ContactRow {
                key: format!("{i:064x}"),
                name: format!("Kontakt {i}"),
                alias: None,
                secret: blake3::hash(&i.to_be_bytes()).as_bytes().to_vec(),
                added_at: 0,
                last_seen: 0,
                remote: None,
                remote_ok: true,
            })
            .unwrap();
    }
    b.set_visibility(Mode::Everyone).await.unwrap();

    let t = Instant::now();
    for _ in 0..1000 {
        std::hint::black_box(b.status().unwrap());
        std::hint::black_box(b.nearby());
        std::hint::black_box(b.pending_offers());
    }
    report("Drop: status + nearby + offers (Oberfläche)", 1000, t.elapsed());

    let files: Vec<OfferFile> = (0..1000)
        .map(|i| OfferFile {
            name: format!("../ordner/foto {i}.jpg"),
            size: 1 << 20,
            hash: "ab".repeat(32),
            mime: "image/jpeg".into(),
        })
        .collect();
    let t = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(wire::validate_files(&files).unwrap());
    }
    report("Drop: Angebot mit 1000 Dateien prüfen", 100, t.elapsed());

    let code = b.status().unwrap().code.unwrap();
    let t = Instant::now();
    let n = 20;
    for _ in 0..n {
        a.add_code(&code).await.unwrap();
    }
    report("Drop: Probe (Verbindung + Abgleich 512 Kontakte)", n, t.elapsed());

    let size: usize = 256 << 20;
    let src = tmp.path().join("gross.bin");
    std::fs::write(&src, vec![7u8; size]).unwrap();
    let peer = a.add_code(&code).await.unwrap();
    let mut ev = Subscription(bdb.1.subscribe());
    let accept = tokio::spawn({
        let b = b.clone();
        async move {
            loop {
                if let Some(Event::DropOffer { id, .. }) = ev.next().await {
                    b.respond(id, true, false).unwrap();
                    return;
                }
            }
        }
    });
    let t = Instant::now();
    let r = a.send(&peer.id, vec![src]).await.unwrap();
    let d = t.elapsed();
    accept.await.unwrap();
    assert!(r.ok, "{:?}", r.error);
    println!(
        "{:<55} {:>8.1} MB/s  ({} MiB in {:.2} s, inkl. Hashen und Annehmen)",
        "Drop: Übertragung 127.0.0.1",
        size as f64 / 1e6 / d.as_secs_f64(),
        size >> 20,
        d.as_secs_f64()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn drop_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let mk = |name: &str| {
        let db = Arc::new(MemoryStore::new());
        let opts = DropOptions {
            dir: tmp.path().join(name),
            identity_path: tmp.path().join(name).join("drop.key"),
            name: name.into(),
            kind: DeviceKind::Laptop,
            use_relay: false,
            relay_urls: vec![],
            relay_fallback_n0: false,
            loopback_only: true,
            mdns: false,
            reserve_bytes: 0,
            can_join_hotspot: false,
        };
        let (env, tx) = env(db.clone());
        (DropService::with_identity(opts, env, DropIdentity::ephemeral()), (db, tx))
    };
    let (a, _) = mk("a");
    let (b, bdb) = mk("b");
    // Automatisch annehmen und als Kontakt speichern
    let mut ev = Subscription(bdb.1.subscribe());
    let bb = b.clone();
    tokio::spawn(async move {
        while let Some(e) = ev.next().await {
            match e {
                Event::DropOffer { id, .. } => bb.respond(id, true, false).unwrap(),
                Event::DropFinished { id, incoming: true, can_save_contact: true, .. } => {
                    bb.save_contact(id).unwrap();
                }
                _ => {}
            }
        }
    });
    b.set_visibility(Mode::Everyone).await.unwrap();
    let src = tmp.path().join("klein.txt");
    std::fs::write(&src, b"hallo").unwrap();
    let peer = a.add_code(&b.status().unwrap().code.unwrap()).await.unwrap();
    let t = Instant::now();
    let r = a.send(&peer.id, vec![src.clone()]).await.unwrap();
    report("Drop: erster Tausch inkl. Fern-Endpunkt-Start", 1, t.elapsed());
    a.save_contact(r.id).unwrap();
    while b.contacts().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    b.set_visibility(Mode::Off).await.unwrap();
    let key = data_encoding::HEXLOWER.encode(b.drop_key().as_bytes());
    // Höchstens 6 Angebote je Minute (Drosselung beim Empfänger) – der erste Tausch zählt mit.
    let n = 5;
    let t = Instant::now();
    for _ in 0..n {
        let r = a.send_to_contact(&key, vec![src.clone()], None, None).await.unwrap();
        assert!(r.ok, "{:?}", r.error);
    }
    report("Drop: von überall an Kontakt (Loopback, inkl. Annahme)", n, t.elapsed());
}

/// Schlanker Hintergrundbetrieb: Wechsel ins Ruhen und zurück (Sitzung beenden bzw. starten).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn drop_ruhen() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(MemoryStore::new());
    let opts = DropOptions {
        dir: tmp.path().join("a"),
        identity_path: tmp.path().join("a").join("drop.key"),
        name: "a".into(),
        kind: DeviceKind::Phone,
        use_relay: false,
        relay_urls: vec![],
        relay_fallback_n0: false,
        loopback_only: true,
        mdns: false,
        reserve_bytes: 0,
        can_join_hotspot: false,
    };
    let (env, _tx) = env(db.clone());
    let svc = DropService::with_identity(opts, env, DropIdentity::ephemeral());
    // Ein Kontakt genügt, damit Ruhen möglich ist (Fern-Endpunkt startet beim ersten Ruhen)
    db.upsert_contact(&ContactRow {
        key: "11".repeat(32),
        name: "Kontakt".into(),
        alias: None,
        secret: vec![7u8; 32],
        added_at: 0,
        last_seen: 0,
        remote: None,
        remote_ok: true,
    })
    .unwrap();
    let t = Instant::now();
    assert!(svc.background_idle(900).await.unwrap().resting);
    report("Drop: erstes Ruhen (inkl. Start Fern-Endpunkt)", 1, t.elapsed());
    let n = 20;
    let (mut wake, mut rest) = (Duration::ZERO, Duration::ZERO);
    for _ in 0..n {
        let t = Instant::now();
        assert!(!svc.background(240, false).await.unwrap().resting);
        wake += t.elapsed();
        let t = Instant::now();
        assert!(svc.background_idle(900).await.unwrap().resting);
        rest += t.elapsed();
    }
    report("Drop: Wecken aus dem Ruhen (Sitzung starten)", n, wake);
    report("Drop: zurück ins Ruhen (Sitzung beenden)", n, rest);
    let t = Instant::now();
    for _ in 0..1000 {
        assert!(svc.background_idle(900).await.unwrap().resting);
    }
    report("Drop: Ruhen verlängern (Dienst alle 10 min)", 1000, t.elapsed());
    svc.shutdown().await;
}

/// Wecken über UnifiedPush: Adressprüfung, HTTP-Client, Übergabe der Adresse (Loopback) und die
/// Zeit, bis ein schlafender Kontakt als „nicht erreichbar“ gilt und geweckt wird.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn drop_push() {
    use snap_drop::push::{self, PushUrl};
    let n = 10_000;
    let t = Instant::now();
    for i in 0..n {
        let u = format!("https://ntfy.sh/up{i:08}abcdefghijklmnopqrstuvwx?up=1");
        assert!(PushUrl::parse(&u).is_ok());
    }
    report("Push: Adresse prüfen", n, t.elapsed());
    let n = 20;
    let t = Instant::now();
    for _ in 0..n {
        push::client_for("ntfy.sh", "1.1.1.1:443".parse().unwrap()).unwrap();
    }
    report("Push: HTTP-Client bauen (TLS-Wurzeln)", n, t.elapsed());

    let tmp = tempfile::tempdir().unwrap();
    let mk = |name: &str| {
        let db = Arc::new(MemoryStore::new());
        let opts = DropOptions {
            dir: tmp.path().join(name),
            identity_path: tmp.path().join(name).join("drop.key"),
            name: name.into(),
            kind: DeviceKind::Phone,
            use_relay: false,
            relay_urls: vec![],
            relay_fallback_n0: false,
            loopback_only: true,
            mdns: false,
            reserve_bytes: 0,
            can_join_hotspot: false,
        };
        let (env, tx) = env(db.clone());
        (DropService::with_identity(opts, env, DropIdentity::ephemeral()), tx)
    };
    let (a, _) = mk("a");
    let (b, btx) = mk("b");
    let mut ev = Subscription(btx.subscribe());
    let bb = b.clone();
    tokio::spawn(async move {
        while let Some(e) = ev.next().await {
            match e {
                Event::DropOffer { id, .. } => bb.respond(id, true, false).unwrap(),
                Event::DropFinished { id, incoming: true, can_save_contact: true, .. } => {
                    bb.save_contact(id).unwrap();
                }
                _ => {}
            }
        }
    });
    b.set_visibility(Mode::Everyone).await.unwrap();
    let src = tmp.path().join("klein.txt");
    std::fs::write(&src, b"hallo").unwrap();
    let peer = a.add_code(&b.status().unwrap().code.unwrap()).await.unwrap();
    let r = a.send(&peer.id, vec![src.clone()]).await.unwrap();
    a.save_contact(r.id).unwrap();
    while b.contacts().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    b.set_visibility(Mode::Off).await.unwrap();
    let ka = data_encoding::HEXLOWER.encode(a.drop_key().as_bytes());
    let kb = data_encoding::HEXLOWER.encode(b.drop_key().as_bytes());

    let n = 5;
    let t = Instant::now();
    for i in 0..n {
        let url = format!("https://ntfy.sh/upBen{i}?up=1");
        b.set_push_endpoint(&ka, Some(&url)).unwrap();
        while a.contact_push_for_tests(&kb).as_deref() != Some(url.as_str()) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    report("Push: Adresse übergeben (Loopback, gegenseitig geprüft)", n, t.elapsed());

    // Schlafender Kontakt: wie lange, bis gesendet wird (Erkennen „nicht erreichbar“)?
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    a.set_push_hook_for_tests(Some(Arc::new(move |_: &str, _: [u8; push::BODY_LEN]| {
        let _ = tx.send(Instant::now());
    })));
    b.set_remote(false).await.unwrap();
    let t = Instant::now();
    let aa = a.clone();
    let kb2 = kb.clone();
    let sender = tokio::spawn(async move { aa.send_to_contact(&kb2, vec![], Some("x".into()), None).await });
    let woke = rx.recv().await.unwrap();
    report("Push: nicht erreichbar erkannt → Weck-Nachricht", 1, woke - t);
    sender.abort();
}
