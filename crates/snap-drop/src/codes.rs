//! Erkennung von Bestätigungscodes (OTP/TAN) in eingehenden Mitteilungen.
//!
//! Läuft auf **feindlicher Eingabe** (beliebiger Mitteilungstext vom System), daher bewusst
//! defensiv: nie Panik, harte Längengrenzen, und ein Code wird **nur** zurückgegeben, wenn der
//! Text auch nach einem Code aussieht (ein Stichwort wie „Code“, „OTP“, „TAN“, „Verifizierung“
//! steht in der Nähe einer Zifferngruppe). So werden Telefonnummern, Beträge und Jahreszahlen
//! nicht versehentlich als Code an die eigenen Geräte geschickt.
//!
//! Ziel ist Vorsicht vor Vollständigkeit: im Zweifel **kein** Code (lieber nichts senden als das
//! Falsche). Fuzz-Ziel: `fuzz/fuzz_targets/drop_code.rs`.

/// Längengrenze des betrachteten Textes (längere Mitteilungen werden vorn abgeschnitten).
const MAX_SCAN: usize = 2000;
/// Kürzeste/längste akzeptierte Ziffernfolge eines Codes.
const MIN_DIGITS: usize = 4;
const MAX_DIGITS: usize = 8;
/// So weit (in Bytes des Kleinbuchstaben-Textes) darf ein Stichwort von der Zifferngruppe weg sein.
const KEYWORD_WINDOW: usize = 60;

/// Stichwörter, die auf einen Bestätigungscode hindeuten (mehrsprachig, klein geschrieben).
/// Nur ASCII-Kleinbuchstaben, damit der Vergleich ohne Unicode-Faltung auskommt.
const KEYWORDS: &[&str] = &[
    "code",
    "otp",
    "tan",
    "pin",
    "passcode",
    "einmal",
    "einmalig",
    "einmalpasswort",
    "bestätig",
    "bestatig",
    "verifizier",
    "verification",
    "verify",
    "verifica",
    "sicherheitscode",
    "security code",
    "login code",
    "anmeldecode",
    "anmelde-code",
    "anmeldung",
    "2fa",
    "mfa",
    "authenticat",
    "autorisier",
    "freischalt",
    "bestätigungscode",
    "one-time",
    "one time",
];

/// Sucht in `text` einen Bestätigungscode. Gibt nur die reinen Ziffern zurück (ohne Trenner),
/// oder `None`, wenn nichts Code-artiges mit passendem Stichwort gefunden wurde.
///
/// Regeln:
/// - Es muss mindestens ein Stichwort vorkommen.
/// - Ein Code ist eine Gruppe aus 4–8 Ziffern, in der nur einzelne Leerzeichen oder Bindestriche
///   zwischen Ziffern stehen dürfen (z. B. „123 456“ oder „123-456“), mit Nicht-Ziffer an beiden
///   Rändern. Eine längere Ziffernfolge (z. B. Telefonnummer, IBAN) wird verworfen.
/// - Gewählt wird die Zifferngruppe, die einem Stichwort am nächsten liegt; bei Gleichstand die
///   frühere.
pub fn detect_code(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    // Vorn begrenzen (an einer Zeichengrenze), damit riesige Mitteilungen nicht bremsen.
    let text = if text.len() > MAX_SCAN {
        let mut end = MAX_SCAN;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text
    };

    let lower = text.to_lowercase();
    // Positionen aller Stichwörter sammeln (Anfangs-Byteindex im Kleinbuchstaben-Text).
    let mut keyword_at: Vec<usize> = Vec::new();
    for kw in KEYWORDS {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(kw) {
            let at = from + rel;
            keyword_at.push(at);
            from = at + 1;
            if keyword_at.len() > 256 {
                break;
            }
        }
    }
    if keyword_at.is_empty() {
        return None;
    }

    // Kandidaten (Zifferngruppen) über den Kleinbuchstaben-Text finden – Ziffern sind dort
    // identisch, und die Byte-Positionen passen zu `keyword_at`.
    let bytes = lower.as_bytes();
    let mut best: Option<(usize, String)> = None; // (Abstand zum nächsten Stichwort, Ziffern)
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // Zifferngruppe ab i lesen: Ziffern, dazwischen höchstens ein einzelner Trenner (' '|'-').
        let start = i;
        let mut digits = String::new();
        let mut j = i;
        let mut ok = true;
        loop {
            if j < bytes.len() && bytes[j].is_ascii_digit() {
                digits.push(bytes[j] as char);
                j += 1;
                if digits.len() > MAX_DIGITS {
                    ok = false;
                    // bis zum Ende der Ziffern/Trenner weiterlaufen, dann verwerfen
                }
            } else if j + 1 < bytes.len()
                && (bytes[j] == b' ' || bytes[j] == b'-')
                && bytes[j + 1].is_ascii_digit()
                && !digits.is_empty()
            {
                // einzelner Trenner zwischen zwei Ziffern
                j += 1;
            } else {
                break;
            }
        }
        // Rechter Rand: das Zeichen nach der Gruppe darf keine Ziffer sein (ist es per Schleife nicht).
        // Linker Rand: Zeichen vor `start` darf keine Ziffer sein, sonst mittendrin angefangen.
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_digit();
        if ok && left_ok && (MIN_DIGITS..=MAX_DIGITS).contains(&digits.len()) {
            // Abstand zum nächsten Stichwort bestimmen.
            let dist = keyword_at.iter().map(|&k| k.abs_diff(start)).min().unwrap_or(usize::MAX);
            if dist <= KEYWORD_WINDOW {
                let better = match &best {
                    None => true,
                    Some((d, _)) => dist < *d,
                };
                if better {
                    best = Some((dist, digits));
                }
            }
        }
        i = j.max(start + 1);
    }

    best.map(|(_, d)| d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findet_typische_codes() {
        assert_eq!(detect_code("Dein Code lautet 123456").as_deref(), Some("123456"));
        assert_eq!(detect_code("Your verification code is 8842").as_deref(), Some("8842"));
        assert_eq!(detect_code("TAN: 12 34 56 für die Überweisung").as_deref(), Some("123456"));
        assert_eq!(detect_code("Einmalpasswort 940-221").as_deref(), Some("940221"));
        assert_eq!(detect_code("G-472913 is your Google verification code").as_deref(), Some("472913"));
    }

    #[test]
    fn ohne_stichwort_kein_code() {
        // Telefonnummer, Jahr, Betrag – ohne Stichwort nichts senden.
        assert_eq!(detect_code("Ruf mich an unter 555123 heute"), None);
        assert_eq!(detect_code("Das Paket kommt 2026 an"), None);
        assert_eq!(detect_code("Rechnung über 4200 Euro"), None);
    }

    #[test]
    fn zu_lange_oder_zu_kurze_gruppen_verworfen() {
        // 9+ Ziffern ist kein Code (z. B. Telefon/IBAN), obwohl ein Stichwort dasteht.
        assert_eq!(detect_code("code 1234567890"), None);
        // 3 Ziffern zu kurz.
        assert_eq!(detect_code("code 123"), None);
    }

    #[test]
    fn naehe_zum_stichwort_entscheidet() {
        // 2026 steht ohne Code-Bezug vorn, der echte Code 5567 direkt am Stichwort.
        let t = "Termin 2026 verschoben. Dein code: 5567";
        assert_eq!(detect_code(t).as_deref(), Some("5567"));
    }

    #[test]
    fn leer_und_muell_keine_panik() {
        assert_eq!(detect_code(""), None);
        assert_eq!(detect_code("   "), None);
        let _ = detect_code(&"a9".repeat(5000));
        let _ = detect_code("code \u{0}\u{1}\u{2} 4321");
    }

    #[test]
    fn invariante_nur_ziffern_4_bis_8() {
        for s in ["code 4321", "otp 12-34-56", "pin 9999", "tan 12345678"] {
            if let Some(c) = detect_code(s) {
                assert!((MIN_DIGITS..=MAX_DIGITS).contains(&c.len()));
                assert!(c.bytes().all(|b| b.is_ascii_digit()));
            }
        }
    }
}
