import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { fireEvent } from '@testing-library/react';
import { initializeUiZoom } from './uiZoom';

const setZoom = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));
vi.mock('@tauri-apps/api/webview', () => ({ getCurrentWebview: () => ({ setZoom }) }));

beforeEach(() => { window.localStorage.clear(); setZoom.mockClear(); Object.assign(window, { __TAURI_INTERNALS__: {} }); });
afterEach(() => { delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__; });

// Good test: caught quick Ctrl +/- presses applying zoom sizes out of order (Dec 2026).
it('leaves the window alone by default and steps with Ctrl +, Ctrl - and Ctrl 0', async () => {
  const uninstall = initializeUiZoom();
  expect(setZoom).not.toHaveBeenCalled();
  fireEvent.keyDown(window, { key: '=', ctrlKey: true });
  await vi.waitFor(() => expect(setZoom).toHaveBeenLastCalledWith(1.1));
  fireEvent.keyDown(window, { key: '-', ctrlKey: true });
  fireEvent.keyDown(window, { key: '-', ctrlKey: true });
  await vi.waitFor(() => expect(setZoom).toHaveBeenLastCalledWith(0.9));
  fireEvent.keyDown(window, { key: '0', ctrlKey: true });
  await vi.waitFor(() => expect(setZoom).toHaveBeenLastCalledWith(1));
  fireEvent.keyDown(window, { key: '+', ctrlKey: true, altKey: true });
  expect(window.localStorage.getItem('nuvio.interfaceSize')).toBe('100');
  uninstall();
});

it('applies the saved size at start', async () => {
  window.localStorage.setItem('nuvio.interfaceSize', '150');
  const uninstall = initializeUiZoom();
  await vi.waitFor(() => expect(setZoom).toHaveBeenCalledWith(1.5));
  uninstall();
});
