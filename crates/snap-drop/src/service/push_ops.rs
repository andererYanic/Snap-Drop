//! Wecken über UnifiedPush im Dienst (Format und Prüfungen: `push.rs`).
//!
//! - Schlafendes Gerät: Die App meldet je Kontakt eine eigene Push-Adresse
//!   ([`DropService::set_push_endpoint`]); der Dienst übergibt sie dem Kontakt über
//!   `snap/drop/push/1` und versucht es bei Fehlschlag mit wachsendem Abstand erneut.
//! - Kontakt: speichert die übergebene Adresse nur nach gegenseitiger Prüfung
//!   ([`DropService::handle_push`]) und weckt das Gerät, wenn es beim Senden nicht erreichbar ist
//!   (Probe 3 Sekunden; höchstens alle 20 Sekunden eine Nachricht), danach wartet er bis zu
//!   30 Sekunden auf das Gerät.

use super::*;
use crate::push::{
    self, PushAck, PushDone, PushHello, PushSet, PushUrl, MAX_PUSH_FRAME, PUSH_ALPN, PUSH_PROTO_VERSION,
};

/// + Kontakt-Schlüssel: Push-Adresse, unter der dieser Kontakt geweckt werden kann.
const META_PUSH_PEER: &str = "push.peer.";
/// + Kontakt-Schlüssel: eigene Push-Adresse für diesen Kontakt (JSON, siehe [`MinePush`]).
const META_PUSH_MINE: &str = "push.mine.";
/// So lange wartet der Sender nach dem Wecken auf das Gerät.
const WAKE_WAIT: Duration = Duration::from_secs(30);
/// So lange darf ein weckbarer Kontakt für die Erreichbarkeitsprobe brauchen.
pub(super) const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// Abstände für erneute Übergabeversuche (danach erst beim nächsten Anlass wieder).
const DELIVERY_RETRY_SECS: [u64; 4] = [30, 120, 600, 1800];

/// Eigene Push-Adresse für einen Kontakt und ob er sie schon hat.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
struct MinePush {
    url: Option<String>,
    sent: bool,
}

/// Nur für Tests: statt HTTPS diese Funktion aufrufen (Adresse, Nachricht).
pub type PushHook = Arc<dyn Fn(&str, [u8; push::BODY_LEN]) + Send + Sync>;

impl DropService {
    fn mine_push(&self, key: &str) -> Option<MinePush> {
        let raw = self.db.meta(&format!("{META_PUSH_MINE}{key}")).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    fn put_mine_push(&self, key: &str, m: Option<&MinePush>) -> Result<()> {
        let json = m.map(serde_json::to_string).transpose()?;
        self.db.set_meta(&format!("{META_PUSH_MINE}{key}"), json.as_deref())
    }

    /// Push-Adresse des Kontakts (erneut geprüft).
    fn peer_push(&self, key: &str) -> Option<PushUrl> {
        let raw = self.db.meta(&format!("{META_PUSH_PEER}{key}")).ok().flatten()?;
        PushUrl::parse(&raw).ok()
    }

    /// Wartet eine eigene Push-Adresse noch auf die Übergabe an diesen Kontakt?
    pub(super) fn push_pending_for(&self, key: &str) -> bool {
        self.mine_push(key).is_some_and(|m| !m.sent)
    }

    /// Kann dieser Kontakt geweckt werden?
    pub fn contact_wakeable(&self, key: &str) -> bool {
        self.peer_push(key).is_some()
    }

    /// Eigene Push-Adresse für einen Kontakt setzen (von der App nach der Anmeldung beim
    /// Push-Verteiler) und ihm übergeben; `None` = nicht mehr wecken. Nur für Kontakte, die von
    /// überall senden dürfen – sonst wäre das Wecken nutzlos.
    pub fn set_push_endpoint(&self, key: &str, url: Option<&str>) -> Result<()> {
        let Some(c) = self.contact_by_key(key)? else {
            drop_bail!(NotFound, "Kein solcher Kontakt");
        };
        let url = match url {
            Some(u) => {
                if !c.remote_ok {
                    drop_bail!(PermissionDenied, "„{}“ darf nicht von überall senden", label(&c));
                }
                Some(PushUrl::parse(u)?.as_str().to_string())
            }
            None => None,
        };
        let current = self.mine_push(key);
        if current.as_ref().is_some_and(|m| m.url == url) || (current.is_none() && url.is_none()) {
            return Ok(());
        }
        self.put_mine_push(key, Some(&MinePush { url, sent: false }))?;
        self.spawn_push_delivery();
        Ok(())
    }

    /// Alles zum Wecken eines Kontakts vergessen (beim Entfernen oder Sperren).
    pub(super) fn forget_push(&self, key: &str) {
        let _ = self.db.set_meta(&format!("{META_PUSH_PEER}{key}"), None);
        let _ = self.db.set_meta(&format!("{META_PUSH_MINE}{key}"), None);
        self.push_last.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }

    /// Darf ein Kontakt nicht mehr von überall senden, braucht er auch keine Push-Adresse mehr.
    pub(super) fn revoke_push(&self, key: &str) {
        if self.mine_push(key).is_some_and(|m| m.url.is_some()) {
            let _ = self.set_push_endpoint(key, None);
        }
    }

    /// Übergaben im Hintergrund erledigen (eine Aufgabe zur Zeit, neue Anlässe wecken sie).
    pub(super) fn spawn_push_delivery(&self) {
        self.push_notify.notify_one();
        if self.push_delivering.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.me.clone();
        let notify = self.push_notify.clone();
        tokio::spawn(async move {
            let mut attempt = 0usize;
            loop {
                let Some(svc) = me.upgrade() else { return };
                let open = svc.deliver_pending_pushes().await;
                if open == 0 || attempt >= DELIVERY_RETRY_SECS.len() {
                    svc.push_delivering.store(false, Ordering::Release);
                    // Inzwischen neu gesetzt? Dann weitermachen (sonst bliebe es liegen).
                    if svc.pending_push_count() == 0 || attempt >= DELIVERY_RETRY_SECS.len() {
                        return;
                    }
                    if svc.push_delivering.swap(true, Ordering::AcqRel) {
                        return;
                    }
                }
                drop(svc);
                let delay = Duration::from_secs(DELIVERY_RETRY_SECS[attempt.min(DELIVERY_RETRY_SECS.len() - 1)]);
                attempt += 1;
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = notify.notified() => attempt = 0,
                }
            }
        });
    }

    fn pending_push_count(&self) -> usize {
        self.db
            .contacts()
            .unwrap_or_default()
            .iter()
            .filter(|c| self.mine_push(&c.key).is_some_and(|m| !m.sent))
            .count()
    }

    /// Versucht alle offenen Übergaben; liefert die Zahl der noch offenen.
    async fn deliver_pending_pushes(&self) -> usize {
        let mut open = 0;
        for c in self.db.contacts().unwrap_or_default() {
            let Some(m) = self.mine_push(&c.key) else { continue };
            if m.sent {
                continue;
            }
            match self.deliver_push(&c, m.url.as_deref()).await {
                Ok(()) => {
                    // Nur abhaken, wenn sich die Adresse währenddessen nicht geändert hat.
                    if self.mine_push(&c.key).as_ref() == Some(&m) {
                        let next = m.url.clone().map(|url| MinePush { url: Some(url), sent: true });
                        let _ = self.put_mine_push(&c.key, next.as_ref());
                    } else {
                        open += 1;
                    }
                }
                Err(e) => {
                    tracing::debug!("Drop: Push-Adresse nicht übergeben: {e:#}");
                    open += 1;
                }
            }
        }
        open
    }

    /// Übergibt dem Kontakt die eigene Push-Adresse (`snap/drop/push/1`, gegenseitig geprüft).
    async fn deliver_push(&self, c: &ContactRow, url: Option<&str>) -> Result<()> {
        let Some(target) = contact_target(c) else {
            drop_bail!(NotFound, "Adresse von „{}“ unbekannt", label(c));
        };
        let Ok(secret) = <[u8; 32]>::try_from(c.secret.as_slice()) else {
            drop_bail!(Internal, "Kontakt-Geheimnis fehlt");
        };
        let ep = self.sender_endpoint().await?;
        let conn = tokio::time::timeout(CONNECT_TIMEOUT, ep.connect(target.addr(), PUSH_ALPN))
            .await
            .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Gerät ist nicht erreichbar"))?
            .map_err(|_| ApiError::new(ErrorCode::Unavailable, "Gerät ist nicht erreichbar"))?;
        let r = async {
            let session = identity::session_value(&conn)?;
            let (mut send, mut recv) = tokio::time::timeout(IO_TIMEOUT, conn.open_bi()).await??;
            let hello = PushHello {
                v: PUSH_PROTO_VERSION,
                tag: hex(&identity::contact_tag(&secret, &session)),
                proof: Proof::new(&self.identity.public(), &self.identity.sign_session(&session)),
            };
            write_frame_max(&mut send, &hello, MAX_PUSH_FRAME).await?;
            let ack: PushAck = tokio::time::timeout(IO_TIMEOUT, read_frame_max(&mut recv, MAX_PUSH_FRAME)).await??;
            if hex(ack.proof.verify(&session)?.as_bytes()) != c.key {
                drop_bail!(PermissionDenied, "Gegenüber ist nicht „{}“", label(c));
            }
            write_frame_max(&mut send, &PushSet { url: url.map(String::from) }, MAX_PUSH_FRAME).await?;
            let done: PushDone = tokio::time::timeout(IO_TIMEOUT, read_frame_max(&mut recv, MAX_PUSH_FRAME)).await??;
            let _ = send.finish();
            if !done.ok {
                drop_bail!(InvalidInput, "Push-Adresse wurde abgelehnt");
            }
            Ok(())
        }
        .await;
        conn.close(VarInt::from_u32(0), b"done");
        r
    }

    /// Eingehend auf dem Fern-Endpunkt: Push-Adresse eines Kontakts entgegennehmen. Fremde und
    /// falsche Beweise enden ohne Auskunft; eine Verbindung ohne Strom ist nur eine
    /// Erreichbarkeitsprobe (nach dem Wecken).
    pub(super) async fn handle_push(&self, conn: &Connection) -> Result<()> {
        let Ok(_permit) = self.slots.clone().try_acquire_owned() else {
            conn.close(VarInt::from_u32(1), b"busy");
            return Ok(());
        };
        if !self.remote_enabled() || !self.limiter.lock().unwrap_or_else(|e| e.into_inner()).probe() {
            conn.close(VarInt::from_u32(1), b"busy");
            return Ok(());
        }
        let session = identity::session_value(conn)?;
        let Ok(Ok((mut send, mut recv))) = tokio::time::timeout(IO_TIMEOUT, conn.accept_bi()).await else {
            return Ok(());
        };
        let hello: PushHello = tokio::time::timeout(IO_TIMEOUT, read_frame_max(&mut recv, MAX_PUSH_FRAME)).await??;
        let tag = hello.tag_bytes()?;
        let Some(c) = self.match_contact(&HashSet::from([tag]), &session)? else {
            conn.close(VarInt::from_u32(2), b"denied");
            return Ok(());
        };
        let proven = hello.proof.verify(&session).ok().map(|k| hex(k.as_bytes()));
        if proven.as_deref() != Some(c.key.as_str()) {
            conn.close(VarInt::from_u32(2), b"denied");
            return Ok(());
        }
        let ack = PushAck { proof: Proof::new(&self.identity.public(), &self.identity.sign_session(&session)) };
        write_frame_max(&mut send, &ack, MAX_PUSH_FRAME).await?;
        let set: PushSet = tokio::time::timeout(IO_TIMEOUT, read_frame_max(&mut recv, MAX_PUSH_FRAME)).await??;
        let ok = match set.validate() {
            Ok(url) => {
                self.db.set_meta(&format!("{META_PUSH_PEER}{}", c.key), url.as_ref().map(PushUrl::as_str))?;
                true
            }
            Err(_) => false,
        };
        write_frame_max(&mut send, &PushDone { ok }, MAX_PUSH_FRAME).await?;
        let _ = send.finish();
        Ok(())
    }

    /// Kontakt nicht erreichbar: über seinen Push-Dienst wecken und auf ihn warten. Liefert das
    /// Ziel, sobald er erreichbar ist.
    pub(super) async fn wake_contact(&self, id: u64, c: &ContactRow) -> Option<Target> {
        let url = self.peer_push(&c.key)?;
        let recently = {
            let mut last = self.push_last.lock().unwrap_or_else(|e| e.into_inner());
            let recently = last.get(&c.key).is_some_and(|t| t.elapsed() < push::MIN_INTERVAL);
            if !recently {
                last.insert(c.key.clone(), Instant::now());
            }
            recently
        };
        // Kurz zuvor schon geweckt: nicht noch einmal senden, aber warten.
        if !recently {
            let tag = crate::wake::wake_tag(&crate::wake::wake_key(&c.secret), crate::wake::epoch(Self::now()));
            let hook = self.push_hook.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let sent = match hook {
                Some(h) => {
                    h(url.as_str(), push::body(&tag));
                    Ok(push::Sent::Ok)
                }
                None => push::send(&url, &tag).await,
            };
            match sent {
                Ok(push::Sent::Ok) => {}
                Ok(push::Sent::Gone) => {
                    let _ = self.db.set_meta(&format!("{META_PUSH_PEER}{}", c.key), None);
                    return None;
                }
                Err(e) => {
                    tracing::debug!("Drop: Wecken fehlgeschlagen: {e:#}");
                    return None;
                }
            }
        }
        self.emit(DropEvent::DropWaking { id, peer: label(c) });
        let deadline = Instant::now() + WAKE_WAIT;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            // Adresse jedes Mal neu lesen: Sie kann sich beim Aufwachen ändern.
            let target = self.contact_by_key(&c.key).ok().flatten().as_ref().and_then(contact_target)?;
            let started = Instant::now();
            if self.reachable(&target, left.min(CONNECT_TIMEOUT)).await {
                return Some(target);
            }
            // Schnell gescheiterte Versuche nicht im Kreis drehen.
            if let Some(rest) = Duration::from_secs(1).checked_sub(started.elapsed()) {
                tokio::time::sleep(rest).await;
            }
        }
    }

    /// Erreichbarkeitsprobe: Verbindung über `snap/drop/push/1` aufbauen und gleich schließen.
    pub(super) async fn reachable(&self, target: &Target, timeout: Duration) -> bool {
        let Ok(ep) = self.sender_endpoint().await else { return false };
        match tokio::time::timeout(timeout, ep.connect(target.addr(), PUSH_ALPN)).await {
            Ok(Ok(conn)) => {
                conn.close(VarInt::from_u32(0), b"awake");
                true
            }
            _ => false,
        }
    }

    /// Nur für Tests: Weck-Nachrichten abfangen statt sie zu senden.
    #[doc(hidden)]
    pub fn set_push_hook_for_tests(&self, hook: Option<PushHook>) {
        *self.push_hook.lock().unwrap_or_else(|e| e.into_inner()) = hook;
    }

    /// Nur für Tests: gespeicherte Push-Adresse eines Kontakts.
    #[doc(hidden)]
    pub fn contact_push_for_tests(&self, key: &str) -> Option<String> {
        self.db.meta(&format!("{META_PUSH_PEER}{key}")).ok().flatten()
    }

    /// Nur für Tests: Push-Adresse eines Kontakts direkt setzen (ohne Prüfung).
    #[doc(hidden)]
    pub fn set_contact_push_for_tests(&self, key: &str, url: Option<&str>) {
        let _ = self.db.set_meta(&format!("{META_PUSH_PEER}{key}"), url);
    }

    /// Nur für Tests: eigene Fern-Adresse (startet den Fern-Endpunkt bei Bedarf).
    #[doc(hidden)]
    pub async fn own_remote_for_tests(&self) -> Option<RemoteAddr> {
        self.remote_addr().await
    }

    /// Nur für Tests: Wurde die eigene Adresse dem Kontakt schon übergeben?
    #[doc(hidden)]
    pub fn push_delivered_for_tests(&self, key: &str) -> Option<bool> {
        self.mine_push(key).map(|m| m.sent)
    }
}

/// Ziel aus der gespeicherten Fern-Adresse eines Kontakts.
pub(super) fn contact_target(c: &ContactRow) -> Option<Target> {
    let (endpoint, addrs) =
        c.remote.as_deref().and_then(|j| serde_json::from_str::<RemoteAddr>(j).ok()).and_then(|r| r.validate())?;
    Some(Target { endpoint, addrs })
}

#[derive(Clone, Debug)]
pub(super) struct PushReceiver {
    pub(super) svc: Weak<DropService>,
}

impl ProtocolHandler for PushReceiver {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        if let Some(svc) = self.svc.upgrade() {
            if let Err(e) = svc.handle_push(&conn).await {
                tracing::debug!("Drop: Push-Verbindung beendet: {e:#}");
            }
            let _ = tokio::time::timeout(IO_TIMEOUT, conn.closed()).await;
        }
        Ok(())
    }
}
