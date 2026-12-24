import { useSyncExternalStore } from 'react';

/** Browser zoom steps. Stored per device by percentage; 100 leaves the window as it was. */
export const UI_ZOOM_STEPS = [50, 67, 75, 90, 100, 110, 125, 150, 175, 200];
const STORAGE_KEY = 'nuvio.interfaceSize';
const listeners = new Set<() => void>();

const snap = (percent: number) => UI_ZOOM_STEPS.reduce((best, step) => Math.abs(step - percent) < Math.abs(best - percent) ? step : best);
function read() {
  const stored = Number(window.localStorage.getItem(STORAGE_KEY));
  return stored > 0 ? snap(stored) : 100;
}

// Kept in order, so quick key presses end on the last size asked for.
let pending: Promise<unknown> = Promise.resolve();

// The webview zooms itself, so layout, hit testing and popups stay consistent. The native player
// surfaces are sized from the window in device pixels and are not affected.
function apply(percent: number) {
  if (!('__TAURI_INTERNALS__' in window)) return;
  pending = pending
    .then(() => import('@tauri-apps/api/webview'))
    .then(({ getCurrentWebview }) => getCurrentWebview().setZoom(percent / 100))
    .catch(() => {});
}

export function setUiZoom(percent: number) {
  const next = snap(percent);
  window.localStorage.setItem(STORAGE_KEY, String(next));
  apply(next);
  listeners.forEach((listener) => listener());
}

export function useUiZoom() {
  return useSyncExternalStore((listener) => { listeners.add(listener); return () => listeners.delete(listener); }, read);
}

function onKeyDown(event: KeyboardEvent) {
  // AltGr arrives as Ctrl+Alt on Windows, so Alt combinations are left alone.
  if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
  const index = UI_ZOOM_STEPS.indexOf(read());
  let next: number;
  if (event.key === '+' || event.key === '=') next = UI_ZOOM_STEPS[Math.min(index + 1, UI_ZOOM_STEPS.length - 1)];
  else if (event.key === '-' || event.key === '_') next = UI_ZOOM_STEPS[Math.max(index - 1, 0)];
  else if (event.key === '0') next = 100;
  else return;
  event.preventDefault();
  setUiZoom(next);
}

/** Applies the saved size and installs Ctrl +, Ctrl - and Ctrl 0. Returns the uninstaller. */
export function initializeUiZoom() {
  if (read() !== 100) apply(read());
  window.addEventListener('keydown', onKeyDown, true);
  return () => window.removeEventListener('keydown', onKeyDown, true);
}
