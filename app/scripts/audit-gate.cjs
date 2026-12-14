#!/usr/bin/env node
// Audit-Gate für die Mobile-App.
//
// Ersetzt den nackten Aufruf `npm audit --omit=dev --audit-level=moderate`, damit
// ein einzelnes, bewusst akzeptiertes Advisory toleriert werden kann, OHNE den
// Schwellwert global zu senken. Jedes andere Advisory ab "moderate" lässt den
// Gate weiterhin fehlschlagen – der Schutz bleibt für alles andere streng.
//
// Keine neue Abhängigkeit: ruft nur `npm audit --json` auf und wertet es aus.
//
// Akzeptierte Advisories (mit Begründung), regelmäßig zu überprüfen:
//
//   GHSA-4x64-245j-54h4 | css-what | CSS-Injection über rohe Selektor-Delimiter
//   GHSA-2xp8-p559-r942 | css-what | Stack-Overflow bei tief verschachtelten Selektoren
//   GHSA-9j36-46c5-8qff | css-what | Stack-Exhaustion beim Serialisieren tiefer ASTs
//
// Kette: react-native-svg → css-select@5 → css-what@6 (verwundbar <= 8.0.0).
// Gepatcht erst in css-what 8.1.0, das css-select 7 voraussetzt (zwei Major-
// Sprünge). react-native-svg bindet fest css-select ^5 mit eigenem, für die
// css-select-5-Schnittstelle geschriebenen Adapter; ein Override auf css-select 7
// kann die SVG-<style>-Verarbeitung zur Laufzeit brechen. Auch das neueste
// react-native-svg (15.16.2) nutzt weiter css-select 5 – kein Upstream-Fix.
// Ausnutzbarkeit hier gering: css-select/css-what parsen nur die mitgelieferten
// eigenen SVGs der App, keinen angreiferkontrollierten Input.
// Freigabe des Nutzers vom 2026-12-12. Entfernen, sobald react-native-svg
// upstream auf css-select 7 / css-what >= 8.1.0 wechselt.
const ALLOWLIST = new Map([
  ["GHSA-4x64-245j-54h4", "css-what: CSS-Injection (nur eigene SVGs) – Freigabe 2026-12-12"],
  ["GHSA-2xp8-p559-r942", "css-what: Stack-Overflow (nur eigene SVGs) – Freigabe 2026-12-12"],
  ["GHSA-9j36-46c5-8qff", "css-what: Stack-Exhaustion (nur eigene SVGs) – Freigabe 2026-12-12"],
]);

// Schwellwert wie beim bisherigen `--audit-level=moderate`.
const RANG = { info: 0, low: 1, moderate: 2, high: 3, critical: 4 };
const SCHWELLE = RANG.moderate;

const { execFileSync } = require("node:child_process");

function auditJson() {
  // npm audit endet bei Funden mit Exit-Code != 0; stdout trotzdem lesen.
  try {
    return execFileSync("npm", ["audit", "--json", "--omit=dev"], {
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    });
  } catch (e) {
    if (e.stdout) return e.stdout.toString();
    throw e;
  }
}

function ghsaAus(url) {
  const m = typeof url === "string" && url.match(/GHSA-[0-9a-z-]+/i);
  return m ? m[0] : null;
}

function main() {
  const roh = auditJson();
  let daten;
  try {
    daten = JSON.parse(roh);
  } catch (e) {
    console.error("Audit-Gate: konnte npm-audit-Ausgabe nicht als JSON lesen.");
    console.error(roh.slice(0, 2000));
    process.exit(2);
  }

  const vulns = daten.vulnerabilities || {};
  const offen = new Map(); // GHSA/Quelle -> {sev, title, url, pkgs:Set}
  const toleriert = new Map();

  for (const [pkg, info] of Object.entries(vulns)) {
    for (const via of info.via || []) {
      if (typeof via !== "object") continue; // String-Verweise sind nur transitiv
      var sevRang = RANG[via.severity];
      if ((sevRang === undefined ? 0 : sevRang) < SCHWELLE) continue;
      var quelle = via.source === undefined || via.source === null ? "unbekannt" : via.source;
      const id = ghsaAus(via.url) || `source:${quelle}`;
      const ziel = ALLOWLIST.has(id) ? toleriert : offen;
      if (!ziel.has(id)) {
        ziel.set(id, {
          sev: via.severity,
          title: via.title || "",
          url: via.url || "",
          pkgs: new Set(),
        });
      }
      ziel.get(id).pkgs.add(pkg);
    }
  }

  if (toleriert.size) {
    console.log("Audit-Gate: tolerierte Advisories (dokumentiert freigegeben):");
    for (const [id, e] of toleriert) {
      console.log(`  - ${id} [${e.sev}] ${e.title} (${[...e.pkgs].join(", ")})`);
      console.log(`      Grund: ${ALLOWLIST.get(id)}`);
    }
  }

  if (offen.size) {
    console.error(`\nAudit-Gate: ${offen.size} nicht freigegebene(s) Advisory ab "moderate" gefunden:`);
    for (const [id, e] of offen) {
      console.error(`  - ${id} [${e.sev}] ${e.title}`);
      if (e.url) console.error(`      ${e.url}`);
      console.error(`      betroffen: ${[...e.pkgs].join(", ")}`);
    }
    console.error("\nEntweder die Abhängigkeit anheben/überschreiben oder – nach Freigabe – in ALLOWLIST aufnehmen.");
    process.exit(1);
  }

  console.log("Audit-Gate: keine nicht freigegebenen Advisories ab \"moderate\". OK.");
}

main();
