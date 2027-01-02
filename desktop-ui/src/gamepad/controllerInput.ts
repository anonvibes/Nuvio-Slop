/** Whether the gamepad is listened to (Advanced settings). On unless the user turned it off. */
import { useSyncExternalStore } from 'react';
import { call } from '../bridge';

let enabled = true;
const listeners = new Set<() => void>();

export function controllerInputEnabled() {
  return enabled;
}

export function setControllerInputEnabled(value: boolean) {
  enabled = value;
  listeners.forEach(listener => listener());
}

export function useControllerInputEnabled() {
  return useSyncExternalStore(listener => { listeners.add(listener); return () => { listeners.delete(listener); }; }, controllerInputEnabled);
}

export async function loadControllerInputPreference() {
  try {
    const snapshot = await call<{ controllerInputEnabled?: boolean }>('advanced.snapshot');
    if (typeof snapshot?.controllerInputEnabled === 'boolean') setControllerInputEnabled(snapshot.controllerInputEnabled);
  } catch { /* keep the last choice */ }
}
