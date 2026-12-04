# Snap Drop

Dateien an Menschen in der Nähe senden – ähnlich wie AirDrop, aber offen, ohne Konto und ohne
Google-Dienste. Snap Drop ist Teil von [Snap](https://github.com/andererYanic/Snap) und gibt es
hier zusätzlich als eigenständige, schlanke App für alle, die nur Dateien tauschen wollen.

- **Kein Konto, kein Server, der dich kennt.** Kontakte entstehen nach einem Tausch und werden
  am Schlüssel erkannt.
- **Finden** im gleichen WLAN, über Bluetooth oder per QR-/Kurzcode; ohne Netz über einen
  kurzzeitigen Hotspot.
- **Ende-zu-Ende verschlüsselt** (QUIC/TLS über [Iroh](https://iroh.computer)); ein Relais, falls
  nötig, sieht nur verschlüsselte Daten.
- **Sichtbarkeit standardmäßig aus**; Prüfcode auf beiden Bildschirmen; jede Datei wird nach dem
  Empfang auf Größe und Prüfsumme kontrolliert. Annehmen ist immer Pflicht.

Entwurf, Protokoll und Risiken: [`docs/DROP.md`](docs/DROP.md).

## Installation

Signierte APKs der eigenständigen App stehen unter
[**Releases**](https://github.com/andererYanic/Snap-Drop/releases/latest) – mit Prüfsummen und
Herkunftsnachweis (`gh attestation verify snap-drop-<version>.apk --repo andererYanic/Snap-Drop`).
Updates ohne Play Store z. B. mit [Obtainium](https://github.com/ImranR98/Obtainium). Die App braucht
keinen Zugriff auf alle Dateien (Berechtigungen: [`docs/DROP.md`](docs/DROP.md)).

Eine neue Version entsteht, sobald auf `main` eine neue Nummer in `VERSION` landet; der Workflow
legt Tag und Release selbst an. Benötigte Secrets (Settings › Secrets and variables › Actions):
`SNAP_RELEASE_KEYSTORE` (Base64), `SNAP_RELEASE_STORE_PASSWORD`, `SNAP_RELEASE_KEY_ALIAS`,
optional `SNAP_RELEASE_KEY_PASSWORD` – nie im Repository.

## Aufbau

| Teil | Inhalt |
|---|---|
| `crates/snap-drop` | Protokoll und Dienst (Rust), von Snap und der Drop-App gemeinsam genutzt |
| `crates/snap-drop-ffi` | Brücke für die eigenständige Android-App (UniFFI) |
| `app/` | eigenständige Android-App „Snap Drop“ (React Native, ohne Zugriff auf alle Dateien) |
| `crates/snap-drop/tests` | echte Verbindungen über 127.0.0.1, Angriffstests, Messungen |
| `fuzz/` | Fuzz-Ziele für alles, was von fremden Geräten kommt |

```bash
cargo test
```

```bash
cargo test --release -p snap-drop --test perf -- --ignored --nocapture
```

Snap bindet diese Repository als Git-Submodul ein; beide sprechen immer dasselbe Protokoll.

## Lizenz

GPL-3.0 – siehe [`LICENSE`](LICENSE).
