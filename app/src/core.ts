// Zugriff auf den eingebetteten Drop-Kern (Kotlin-Modul `SnapCore` → Rust `snap-drop-ffi`).
// Gleiche Befehle und Antworten wie in Snap (`{"DropStatus": {...}}` → `{...}`), damit die
// Drop-Oberfläche in beiden Apps gleich bleibt.
import { NativeEventEmitter, NativeModules } from 'react-native';

/** Das native Modul (beim Aufruf gelesen, nicht beim Import). */
const native = () => NativeModules.SnapCore;

export class CoreError extends Error {
  constructor(public code: string, message: string) {
    super(message);
  }
}

export async function start(): Promise<number> {
  return native().start();
}

/** Sendet einen Befehl; `{"DropStatus": {...}}` → `{...}`, Fehler werfen `CoreError`. */
export async function request<T = any>(req: unknown): Promise<T> {
  const raw: string = await native().request(JSON.stringify(req));
  const res = JSON.parse(raw);
  if (typeof res === 'string') {
    return res as T;
  }
  const [kind, body] = Object.entries(res)[0] as [string, any];
  if (kind === 'Error') {
    throw new CoreError(body.code, body.message);
  }
  return body as T;
}

export function onEvent(cb: (ev: { type: string; [k: string]: any }) => void) {
  const emitter = new NativeEventEmitter(native());
  const sub = emitter.addListener('snap-event', (arg: unknown) => {
    try {
      cb(JSON.parse(String(arg)));
    } catch {
      // ungültiges Ereignis ignorieren
    }
  });
  return () => sub.remove();
}

/** Aus dem „Teilen“-Menü anderer Apps empfangene Dateien bzw. Text (einmalig abholen). */
export const takeShare = (): Promise<{ files: string[]; text: string | null } | null> =>
  native().takeShare?.() ?? Promise.resolve(null);
/** Neu Geteiltes, während die App läuft. */
export function onShare(cb: () => void) {
  const sub = new NativeEventEmitter(native()).addListener('snap-share', () => cb());
  return () => sub.remove();
}
/** System-Dateiauswahl: gewählte Dateien werden in den privaten Cache kopiert (Pfade). */
export const pickFiles = (): Promise<string[]> => native().pickFiles?.() ?? Promise.resolve([]);

export const openLink = (url: string): Promise<void> => native().openLink(url);
/** Empfangene Datei mit einer passenden App öffnen (über Androids Mediensystem). */
export const openFile = (path: string): Promise<void> => native().openFile(path);
export const haptic = (kind: 'select' | 'tick' | 'confirm' = 'select'): void => native().haptic?.(kind);
export const getPref = (k: string): Promise<string | null> => native().getPref(k);
export const setPref = (k: string, v: string): void => native().setPref(k, v);

const numFmt = new Map<string, Intl.NumberFormat>();
const dateFmt = new Map<string, Intl.DateTimeFormat>();
function fmt<T>(m: Map<string, T>, key: string, make: () => T): T {
  let f = m.get(key);
  if (!f) {
    f = make();
    m.set(key, f);
  }
  return f;
}

/** Datum kurz (z. B. 7.11.2026), mit zwischengespeichertem Format. */
export function shortDate(unixSecs: number, loc: string, utc = false): string {
  const f = fmt(dateFmt, `${loc}|${utc}`, () => new Intl.DateTimeFormat(loc, utc ? { timeZone: 'UTC' } : undefined));
  return f.format(new Date(unixSecs * 1000));
}

/**
 * Kurzes, menschliches Datum für Listen: heute „14:30“, gestern `yesterday`, in den letzten
 * sechs Tagen der Wochentag („Mo.“), im selben Jahr „3. Nov.“, sonst „3.11.2024“.
 */
export function relativeDate(unixSecs: number, loc: string, yesterday: string, nowSecs = Date.now() / 1000): string {
  const d = new Date(unixSecs * 1000);
  const now = new Date(nowSecs * 1000);
  const day = (x: Date) => Math.floor((x.getTime() - x.getTimezoneOffset() * 60000) / 86400000);
  const diff = day(now) - day(d);
  if (diff === 0) {
    return fmt(dateFmt, `${loc}|hm`, () => new Intl.DateTimeFormat(loc, { hour: '2-digit', minute: '2-digit' })).format(d);
  }
  if (diff === 1) {
    return yesterday;
  }
  if (diff > 1 && diff < 7) {
    return fmt(dateFmt, `${loc}|wd`, () => new Intl.DateTimeFormat(loc, { weekday: 'short' })).format(d);
  }
  if (d.getFullYear() === now.getFullYear() && diff >= 0) {
    return fmt(dateFmt, `${loc}|dm`, () => new Intl.DateTimeFormat(loc, { day: 'numeric', month: 'short' })).format(d);
  }
  return fmt(dateFmt, `${loc}|dmy`, () => new Intl.DateTimeFormat(loc, { day: 'numeric', month: 'numeric', year: 'numeric' })).format(d);
}

export function humanSize(n: number, loc: string): string {
  if (n < 1024) {
    return `${n} B`;
  }
  const u = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024;
    i++;
  }
  const digits = v < 10 ? 1 : 0;
  const f = fmt(numFmt, `${loc}|${digits}`, () => new Intl.NumberFormat(loc, { maximumFractionDigits: digits }));
  return `${f.format(v)} ${u[i]}`;
}

/** Text in die Zwischenablage (empfangener Text oder Link). */
export const copyText = (text: string): Promise<void> => native().copyText(text);
