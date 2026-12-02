//! Fehler mit Code für Oberflächen (z. B. „ungültige Eingabe“ statt „interner Fehler“).
//!
//! Der Code übersteht `.context()`-Ketten; Snap bildet ihn auf seine API-Fehlercodes ab.

use std::fmt;

/// Grobe Fehlerart, die eine Oberfläche dem Menschen anzeigen kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// Eingabe ungültig (Name, Datei, Code, Grenze überschritten …).
    InvalidInput,
    /// Gesuchtes Element (Angebot, Kontakt) gibt es nicht (mehr).
    NotFound,
    /// Gerade nicht möglich (nicht sichtbar, kein Netz, keine Verbindung).
    Unavailable,
    /// Abgelehnt (Grenze erreicht, kein freier Name).
    Rejected,
    /// Keine Berechtigung (z. B. Gegenüber empfängt nur von Kontakten).
    PermissionDenied,
    /// Gegenüber spricht eine andere Protokollversion.
    VersionMismatch,
    /// Unerwarteter interner Fehler.
    Internal,
}

/// Fehler mit [`Code`] und für Menschen lesbarer Meldung.
#[derive(Debug, Clone)]
pub struct DropError {
    pub code: Code,
    pub message: String,
}

impl DropError {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl fmt::Display for DropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DropError {}

/// Code eines Fehlers (sucht auch durch `.context()`-Ketten); `None` = interner Fehler.
pub fn code_of(e: &anyhow::Error) -> Option<Code> {
    e.chain().find_map(|c| c.downcast_ref::<DropError>()).map(|d| d.code)
}

/// Bricht mit einem [`DropError`] ab: `drop_bail!(InvalidInput, "… {x}")`.
#[macro_export]
macro_rules! drop_bail {
    ($code:ident, $($arg:tt)*) => {
        return Err($crate::error::DropError::new($crate::error::Code::$code, format!($($arg)*)).into())
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    fn fails() -> anyhow::Result<()> {
        drop_bail!(NotFound, "weg: {}", 42)
    }

    #[test]
    fn code_survives_context() {
        let e = fails().context("äußere Ebene").unwrap_err();
        assert_eq!(code_of(&e), Some(Code::NotFound));
        assert_eq!(code_of(&anyhow::anyhow!("x")), None);
    }
}
