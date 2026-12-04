# Arbeitsregeln für dieses Repository

Snap Drop ist Teil von Snap (`andererYanic/Snap`, dort als Git-Submodul unter `drop/`). Es gelten
dieselben Regeln wie dort; die wichtigsten:

- Sprache: Deutsch (Code-Kommentare, Commits, Doku, Antworten).
- Entscheidungen stehen in `docs/ROADMAP.md` von Snap; Drop-spezifische Entwürfe in `docs/DROP.md`.
- **Sicherheit:** Vor der Umsetzung sicherheitsrelevanter Änderungen (Protokoll, Wecken, Push,
  Kryptografie) Design und Risiken vorlegen und nachfragen. Jede Netzwerkschnittstelle bekommt
  Angriffstests (fremde, manipulierte Gegenstellen). Alle Eingaben von außen sind feindlich.
- **Performance:** Neue Systeme bekommen ein Effizienz-Review mit Messung (Release-Build).
- Neue Parser für Eingaben von außen bekommen ein Fuzz-Ziel in `fuzz/` (Invarianten prüfen).
  Neue Abhängigkeiten: `cargo deny check` und `cargo audit` grün.
- Arbeit auf Feature-Branches, Pull Requests nach `main`; vor dem Commit `cargo fmt`,
  `cargo test` und `cargo clippy --all-targets -- -D warnings`.
- **Mergen:** Eigene Pull Requests selbst nach `main` mergen, sobald die CI vollständig grün ist
  (Merge-Commit). Danach in Snap den Submodul-Stand anheben.
- **Kompatibilität:** Snap und die Drop-App müssen sich immer verstehen. Protokolländerungen nur
  versioniert und abwärtskompatibel oder mit klarer Versionsprüfung.
- **Releases:** Nach jedem gemergten Paket mit sichtbaren Änderungen an der App Patch + 1 in
  `VERSION` (im Pull Request); der Release-Workflow baut und signiert die APK.
- Keine Google-Dienste, kein Tracking. Nie Binärdateien ins Repository.
