//! Kleine Hilfen: Zeit, private Dateien, Rahmen mit Längenpräfix, Relais, Dateiarten.

use anyhow::{bail, Context, Result};
use iroh::{RelayMode, SecretKey};
use serde::{de::DeserializeOwned, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Aktuelle Unix-Zeit in Sekunden.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn current_uid() -> u32 {
    // SAFETY: geteuid ist immer erfolgreich und hat keine Seiteneffekte.
    unsafe { libc::geteuid() }
}

/// Schlüssel aus einer privaten Datei (0600) laden oder neu erzeugen. Fremde Besitzer werden
/// abgelehnt, zu offene Rechte auf 0600 korrigiert.
pub fn load_or_create_secret_key(path: &Path) -> Result<SecretKey> {
    match OpenOptions::new().read(true).open(path) {
        Ok(file) => {
            let meta = file.metadata()?;
            if meta.uid() != current_uid() {
                bail!("Schlüsseldatei {} gehört einem anderen Benutzer", path.display());
            }
            if meta.mode() & 0o077 != 0 {
                tracing::warn!(
                    "Schlüsseldatei {} war für andere lesbar ({:o}) – setze 0600.",
                    path.display(),
                    meta.mode() & 0o777
                );
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            }
            let mut bytes = Vec::with_capacity(32);
            file.take(33).read_to_end(&mut bytes)?;
            let bytes: [u8; 32] = bytes
                .as_slice()
                .try_into()
                .map_err(|_| anyhow::anyhow!("Schlüsseldatei {} ist beschädigt (erwartet 32 Byte)", path.display()))?;
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .with_context(|| format!("Schlüsseldatei {} nicht anlegbar", path.display()))?;
            file.write_all(&key.to_bytes())?;
            file.sync_all()?;
            Ok(key)
        }
        Err(e) => Err(e).with_context(|| format!("Schlüsseldatei {} nicht lesbar", path.display())),
    }
}

/// Private Datei (0600) atomar schreiben: erst eine temporäre Datei daneben, dann umbenennen.
pub fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .with_context(|| format!("{} nicht anlegbar", tmp.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// JSON-Nachricht mit Längenpräfix (u32, Big Endian) schreiben, höchstens `max` Byte.
pub async fn write_frame_max<W, T>(writer: &mut W, value: &T, max: u32) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > max as usize {
        bail!("Nachricht zu groß ({} Byte)", bytes.len());
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// JSON-Nachricht mit Längenpräfix lesen; längere als `max` werden vor dem Lesen abgelehnt.
pub async fn read_frame_max<R, T>(reader: &mut R, max: u32) -> Result<T>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let len = reader.read_u32().await?;
    if len > max {
        bail!("Nachricht zu groß ({len} Byte, maximal {max})");
    }
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

/// Relais-Konfiguration: `None` = Standard (n0). Eigene Relais zuerst, n0 optional als Ausweich.
pub fn relay_mode(urls: &[String], fallback_n0: bool) -> Result<Option<RelayMode>> {
    if urls.is_empty() {
        return Ok(None);
    }
    let own: Vec<iroh::RelayUrl> = urls
        .iter()
        .map(|u| u.parse().map_err(|e| anyhow::anyhow!("Ungültiges Relais {u:?}: {e}")))
        .collect::<Result<_>>()?;
    let map = iroh::RelayMap::from_iter(own);
    if fallback_n0 {
        map.extend(&RelayMode::Default.relay_map());
    }
    Ok(Some(RelayMode::Custom(map)))
}

/// Freier Platz (Bytes) auf dem Laufwerk von `path`.
pub fn free_space(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: statvfs ist ein reines C-Struct; Nullen sind ein gültiger Wert.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: gültiger, NUL-terminierter Pfad; `st` wird vollständig von statvfs beschrieben.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

/// Schlanke Erkennung der Dateiart: Bilder an den ersten Bytes, sonst an der Endung.
pub fn detect(head: &[u8], name: &str) -> (bool, Option<&'static str>) {
    let starts = |sig: &[u8]| head.starts_with(sig);
    let image = if starts(b"\xFF\xD8\xFF") {
        Some("image/jpeg")
    } else if starts(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("image/gif")
    } else if starts(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    };
    if let Some(m) = image {
        return (true, Some(m));
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "heic" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "apk" => "application/vnd.android.package-archive",
        _ => return (false, None),
    };
    (false, Some(mime))
}

/// Vorschaubild mit Speichergrenze (64 MiB) decodieren und verkleinern.
pub fn thumbnail(path: &Path, edge: u32) -> Result<image::RgbImage> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode()?;
    Ok(img.thumbnail(edge, edge).to_rgb8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_file_is_0600_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.json");
        write_private_file(&p, b"eins").unwrap();
        write_private_file(&p, b"zwei").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"zwei");
        assert_eq!(fs::metadata(&p).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn key_roundtrip_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.key");
        let a = load_or_create_secret_key(&p).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        let b = load_or_create_secret_key(&p).unwrap();
        assert_eq!(a.to_bytes(), b.to_bytes());
        assert_eq!(fs::metadata(&p).unwrap().mode() & 0o777, 0o600);
        fs::write(&p, b"kurz").unwrap();
        assert!(load_or_create_secret_key(&p).is_err());
    }

    #[tokio::test]
    async fn frame_limits() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        write_frame_max(&mut a, &vec![1u8; 10], 1000).await.unwrap();
        let v: Vec<u8> = read_frame_max(&mut b, 1000).await.unwrap();
        assert_eq!(v, vec![1u8; 10]);
        assert!(write_frame_max(&mut a, &vec![1u8; 2000], 100).await.is_err());
        a.write_u32(5000).await.unwrap();
        assert!(read_frame_max::<_, Vec<u8>>(&mut b, 100).await.is_err(), "zu lang angekündigt");
    }

    #[test]
    fn detect_basics() {
        assert_eq!(detect(b"\xFF\xD8\xFF\xE0", "x.bin"), (true, Some("image/jpeg")));
        assert_eq!(detect(b"", "Bericht.PDF"), (false, Some("application/pdf")));
        assert_eq!(detect(b"", "ohne"), (false, None));
    }
}
