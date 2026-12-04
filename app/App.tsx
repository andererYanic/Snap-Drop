// Snap Drop (eigenständige App): eine Seite mit Sichtbarkeit, Geräten in der Nähe, Kontakten und
// Verlauf (DropPage), dazu Senden aus dem Teilen-Menü oder der Dateiauswahl, Angebote und der
// Offline-Weg. Dieselben Bausteine wie in Snap (src/Drop.tsx), siehe docs/DROP.md.
import { useCallback, useEffect, useRef, useState } from 'react';
import { Pressable, StatusBar, StyleSheet, useColorScheme, View } from 'react-native';
import { GestureHandlerRootView } from 'react-native-gesture-handler';
import Animated from 'react-native-reanimated';
import { SafeAreaProvider, SafeAreaView } from 'react-native-safe-area-context';
import * as core from './src/core';
import * as drop from './src/drop';
import { DropPage, DropSendSheet, HotspotSheet, OfferSheet, ReceiveBar } from './src/Drop';
import { initLanguage, t } from './src/i18n';
import { Icon } from './src/Icon';
import { m, toastIn, toastOut } from './src/motion';
import { Text } from './src/text';
import { snapTheme, type Theme } from './src/theme';
import { themed } from './src/ui';

export default function App() {
  const dark = useColorScheme() === 'dark';
  const theme = snapTheme(dark);
  const s = styles(theme);
  const [ready, setReady] = useState<'start' | 'ok' | string>('start');
  const [toast, setToast] = useState<{ text: string; action?: { label: string; run: () => void } } | null>(null);
  const [share, setShare] = useState<{ paths: string[]; text: string | null } | null>(null);
  const [incoming, setIncoming] = useState<drop.IncomingOffer | null>(null);
  const [hotspot, setHotspot] = useState<{ data: string; offer: drop.HotspotOffer } | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const show = useCallback((text: string, action?: { label: string; run: () => void }) => {
    if (timer.current) clearTimeout(timer.current);
    setToast({ text, action });
    timer.current = setTimeout(() => setToast(null), action ? 6000 : 3500);
  }, []);
  const notify = useCallback((text: string) => show(text), [show]);

  useEffect(() => {
    (async () => {
      await initLanguage().catch(() => {});
      await core.start();
      setReady('ok');
    })().catch((e) => setReady(String(e?.message ?? e)));
  }, []);

  useEffect(() => {
    if (ready !== 'ok') return;
    drop.listen();
    drop.onHotspotRequest((data, offer) => setHotspot({ data, offer }));
    const pickShare = () =>
      core.takeShare().then((sh) => {
        if (sh && (sh.files.length > 0 || sh.text)) setShare({ paths: sh.files, text: sh.text });
      }).catch(() => {});
    pickShare();
    const offShare = core.onShare(pickShare);
    drop.syncRadio().catch(() => {});
    drop.initBackground().catch(() => {});
    const saveContact = (id: number) =>
      drop.saveContact(id)
        .then((c) => notify(t('{name} ist jetzt ein Kontakt.', { name: c.name })))
        .catch((e) => notify(String(e?.message ?? e)));
    const off = core.onEvent((ev) => {
      if ((ev.type === 'DropProgress' || ev.type === 'DropFinished') && ev.incoming) {
        setIncoming((cur) => (cur?.id === ev.id ? null : cur));
      }
      if (ev.type === 'DropOffer') {
        drop.offers().then((list) => setIncoming((cur) => cur ?? list.find((o) => o.id === ev.id) ?? null)).catch(() => {});
      } else if (ev.type === 'DropOfferClosed') {
        setIncoming((cur) => {
          if (cur?.id === ev.id) {
            notify(t('Das Angebot wurde zurückgezogen.'));
            return null;
          }
          return cur;
        });
      } else if (ev.type === 'DropFinished') {
        const files: string[] = ev.files ?? [];
        const count = files.length === 1 ? t('1 Datei') : t('{n} Dateien', { n: files.length });
        if (ev.incoming) drop.leaveHotspot();
        if (ev.incoming && ev.ok && ev.text) {
          core.copyText(ev.text).catch(() => {});
          if (ev.link) {
            const link: string = ev.link;
            show(t('Link von {name} – in die Zwischenablage kopiert.', { name: ev.peer }), {
              label: t('Öffnen'),
              run: () => core.openLink(link).catch((e) => notify(String(e?.message ?? e))),
            });
          } else {
            notify(t('Text von {name} in die Zwischenablage kopiert.', { name: ev.peer }));
          }
        } else if (ev.incoming && !ev.ok) {
          notify(t('Empfang fehlgeschlagen: {error}', { error: ev.error ?? '' }));
        } else if (ev.incoming) {
          const msg = t('{files} von {name} gespeichert.', { files: count, name: ev.peer });
          if (ev.can_save_contact) show(msg, { label: t('Als Kontakt speichern'), run: () => saveContact(ev.id) });
          else if (files.length === 1) show(msg, { label: t('Öffnen'), run: () => core.openFile(files[0]).catch((e) => notify(String(e?.message ?? e))) });
          else notify(msg);
        } else if (ev.ok) {
          if (ev.can_save_contact) show(t('An {name} gesendet.', { name: ev.peer }), { label: t('Als Kontakt speichern'), run: () => saveContact(ev.id) });
          else notify(t('An {name} gesendet.', { name: ev.peer }));
        }
      } else if (ev.type === 'DropVisibilityChanged') {
        drop.syncRadio(ev.mode).catch(() => {});
      }
    });
    return () => {
      off();
      offShare();
      drop.onHotspotRequest(null);
    };
  }, [ready, notify, show]);

  const answerHotspot = async (accept: boolean) => {
    const h = hotspot;
    setHotspot(null);
    if (!h || !accept) return;
    try {
      notify(t('Verbinde direkt mit {name} …', { name: h.offer.name }));
      await drop.acceptHotspot(h.data, h.offer);
      setTimeout(() => drop.leaveHotspot(), 180_000);
    } catch (e: any) {
      drop.leaveHotspot();
      notify(String(e?.message ?? e));
    }
  };

  const pick = () =>
    core.pickFiles().then((paths) => {
      if (paths.length > 0) setShare({ paths, text: null });
    }).catch((e) => notify(String(e?.message ?? e)));

  return (
    <GestureHandlerRootView style={s.root}>
      <SafeAreaProvider>
        <SafeAreaView style={s.root}>
          <StatusBar barStyle={dark ? 'light-content' : 'dark-content'} />
          {ready === 'ok' ? (
            <View style={s.root}>
              <DropPage theme={theme} notify={notify} />
              <Pressable onPress={pick} style={s.fab} accessibilityRole="button" accessibilityLabel={t('Dateien senden')}>
                <Icon name="share" color={theme.onAccent as string} />
                <Text style={s.fabText}>{t('Senden')}</Text>
              </Pressable>
              <ReceiveBar theme={theme} />
              {share && <DropSendSheet paths={share.paths} text={share.text} theme={theme} notify={notify} onClose={() => setShare(null)} />}
              {incoming && <OfferSheet offer={incoming} theme={theme} onDone={() => setIncoming(null)} />}
              {hotspot && <HotspotSheet offer={hotspot.offer} theme={theme} onAnswer={answerHotspot} />}
            </View>
          ) : ready === 'start' ? (
            <View style={s.center} />
          ) : (
            <View style={s.center}>
              <Text style={s.error}>{ready}</Text>
            </View>
          )}
          {toast && (
            <Animated.View entering={m(toastIn)} exiting={m(toastOut)} style={s.toast}>
              <Text style={s.toastText}>{toast.text}</Text>
              {toast.action && (
                <Pressable onPress={() => { toast.action?.run(); setToast(null); }} accessibilityRole="button">
                  <Text style={s.toastAction}>{toast.action.label}</Text>
                </Pressable>
              )}
            </Animated.View>
          )}
        </SafeAreaView>
      </SafeAreaProvider>
    </GestureHandlerRootView>
  );
}

const styles = themed((th: Theme) =>
  StyleSheet.create({
    root: { flex: 1, backgroundColor: th.bg },
    center: { flex: 1, justifyContent: 'center', alignItems: 'center', padding: 24 },
    error: { color: th.danger, fontSize: 15, lineHeight: 22 },
    fab: {
      position: 'absolute', right: 20, bottom: 28, minHeight: 56, paddingHorizontal: 22, borderRadius: 28,
      backgroundColor: th.accent, flexDirection: 'row', alignItems: 'center', gap: 10, elevation: 4,
    },
    fabText: { color: th.onAccent, fontSize: 16, fontWeight: '700' },
    toast: {
      position: 'absolute', left: 16, right: 16, bottom: 96, borderRadius: 16, padding: 14,
      backgroundColor: th.text, flexDirection: 'row', alignItems: 'center', gap: 12,
    },
    toastText: { flex: 1, color: th.bg, fontSize: 14, lineHeight: 20 },
    toastAction: { color: th.accentSoft, fontSize: 14, fontWeight: '700' },
  }),
);
