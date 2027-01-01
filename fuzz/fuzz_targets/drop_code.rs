#![no_main]
use libfuzzer_sys::fuzz_target;
use snap_drop::codes::detect_code;

// Invarianten: nie Panik; ein gefundener Code besteht nur aus 4–8 Ziffern und kommt (ohne Trenner)
// genau so im Eingabetext vor.
fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        if let Some(code) = detect_code(s) {
            assert!((4..=8).contains(&code.len()));
            assert!(code.bytes().all(|b| b.is_ascii_digit()));
            let stripped: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
            assert!(stripped.contains(&code));
        }
    }
});
