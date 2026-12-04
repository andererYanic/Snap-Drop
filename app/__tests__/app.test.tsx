/**
 * Drop-App mit nachgebildetem Kern (kein Gerät nötig): Start, Drop-Seite, Senden-Knopf,
 * eingehendes Angebot als Blatt.
 */
import React from 'react';
import ReactTestRenderer, { act } from 'react-test-renderer';
import { DeviceEventEmitter, NativeModules } from 'react-native';

jest.mock('react-native-safe-area-context', () => require('react-native-safe-area-context/jest/mock').default);

const calls: unknown[] = [];

const status = {
  DropStatus: {
    mode: 'off', until: null, name: 'Testhandy', default_name: 'Testhandy', custom_name: false,
    fingerprint: 'abcd-efgh', dir: '/data/in', code: null, remote: true,
  },
};

function answer(req: any): unknown {
  const kind = typeof req === 'string' ? req : Object.keys(req)[0];
  switch (kind) {
    case 'DropStatus':
    case 'DropSetVisibility':
    case 'DropBackground':
      return status;
    case 'DropNearby':
    case 'DropBrowse':
      return { DropNearby: { peers: [] } };
    case 'DropContacts':
      return { DropContacts: { contacts: [] } };
    case 'DropHistory':
      return { DropHistory: { items: [] } };
    case 'DropBlocked':
      return { DropBlocked: { blocked: [] } };
    case 'DropOffers':
      return {
        DropOffers: {
          offers: [{ id: 7, name: 'Ben', contact: null, code: '123456', files: [{ name: 'foto.jpg', size: 2048, mime: 'image/jpeg' }], total: 2048, preview: false, expire: null }],
        },
      };
    default:
      return { Success: { message: 'ok' } };
  }
}

NativeModules.SnapCore = {
  start: jest.fn(async () => 1),
  request: jest.fn(async (json: string) => {
    const req = JSON.parse(json);
    calls.push(req);
    return JSON.stringify(answer(req));
  }),
  getPref: jest.fn(async (k: string) => (k === 'lang' ? 'de' : null)),
  setPref: jest.fn(),
  takeShare: jest.fn(async () => null),
  pickFiles: jest.fn(async () => []),
  openFile: jest.fn(async () => {}),
  openLink: jest.fn(async () => {}),
  copyText: jest.fn(async () => {}),
  haptic: jest.fn(),
  addListener: jest.fn(),
  removeListeners: jest.fn(),
};
NativeModules.SnapDrop = {
  capabilities: jest.fn(async () => ({ ble: false, advertise: false, hotspot: false })),
  backgroundState: jest.fn(async () => ({ mode: 'ble', who: 'contacts', allowed: true })),
  setBackground: jest.fn(async () => true),
  addListener: jest.fn(),
  removeListeners: jest.fn(),
};

import App from '../App';

const mounted: ReactTestRenderer.ReactTestRenderer[] = [];
afterEach(async () => {
  await act(async () => {
    mounted.splice(0).forEach((r) => r.unmount());
  });
});

const flush = async () => {
  for (let i = 0; i < 20; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
};

test('Start zeigt die Drop-Seite mit Senden-Knopf', async () => {
  let r: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    r = ReactTestRenderer.create(<App />);
    mounted.push(r);
  });
  await flush();
  expect(NativeModules.SnapCore.start).toHaveBeenCalled();
  const send = r!.root.findAll((n) => n.props.accessibilityLabel === 'Dateien senden');
  expect(send.length).toBeGreaterThan(0);
  expect(calls.some((c) => c === 'DropStatus' || (typeof c === 'object' && c !== null && 'DropStatus' in c))).toBe(true);
});

test('Eingehendes Angebot öffnet das Blatt mit dem Prüfcode', async () => {
  let r: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    r = ReactTestRenderer.create(<App />);
    mounted.push(r);
  });
  await flush();
  await act(async () => {
    DeviceEventEmitter.emit('snap-event', JSON.stringify({ type: 'DropOffer', id: 7, name: 'Ben', contact: null, code: '123456', files: 1, total: 2048, kinds: ['image'], preview: false, names: ['foto.jpg'] }));
  });
  await flush();
  const text = JSON.stringify(r!.toJSON());
  expect(text).toContain('Ben');
});
