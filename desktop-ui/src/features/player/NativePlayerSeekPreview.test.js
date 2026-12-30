import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';

const script = readFileSync('../composeApp/src/desktopMain/resources/player-ui/seek-preview.js', 'utf8');
beforeEach(() => vi.useFakeTimers());
afterEach(() => { document.body.replaceChildren(); vi.useRealTimers(); });

function preview(overrides = {}) {
  new Function(script)();
  const container = document.body.appendChild(document.createElement('div'));
  const seek = container.appendChild(document.createElement('input'));
  seek.getBoundingClientRect = () => ({ left: 0, width: 1010 });
  const state = { seekPreviewThumbnails: true, durationMs: 1000000, controlsVisible: true, ...overrides };
  const send = vi.fn();
  const api = window.createSeekPreview({ seek, container, send, formatTime: String, getState: () => state });
  const move = x => seek.dispatchEvent(new MouseEvent('pointermove', { clientX: x }));
  const leave = () => seek.dispatchEvent(new MouseEvent('pointerleave'));
  return { api, state, send, move, leave, bubble: container.querySelector('.seek-preview') };
}

it('asks for nothing until the pointer rests, then only for the latest place', () => {
  const { send, move, bubble } = preview();
  vi.advanceTimersByTime(5000);
  move(105);
  vi.advanceTimersByTime(200);
  move(505);
  vi.advanceTimersByTime(249);
  expect(send).not.toHaveBeenCalled();
  expect(bubble.hidden).toBe(true);
  vi.advanceTimersByTime(1);
  expect(send.mock.calls).toEqual([['seekPreviewRequest', 500000]]);
  window.seekPreviewFrame({ bucketMs: 500000, src: 'data:image/jpeg;base64,AA==' });
  expect(bubble.querySelector('img').getAttribute('src')).toBe('data:image/jpeg;base64,AA==');
});

it('asks for nothing when the pointer only passes over, and cancels on leaving', () => {
  const { send, move, leave } = preview();
  move(105);
  leave();
  vi.advanceTimersByTime(1000);
  expect(send).not.toHaveBeenCalled();
  move(205);
  vi.advanceTimersByTime(250);
  leave();
  expect(send.mock.calls).toEqual([['seekPreviewRequest', 200000], ['seekPreviewEnd', 0]]);
});

it('does nothing when switched off, and closes when the controls hide', () => {
  const off = preview({ seekPreviewThumbnails: false });
  off.move(105);
  vi.advanceTimersByTime(1000);
  expect(off.send).not.toHaveBeenCalled();
  document.body.replaceChildren();
  const on = preview();
  on.move(105);
  vi.advanceTimersByTime(250);
  on.state.controlsVisible = false;
  on.api.sync();
  expect(on.bubble.hidden).toBe(true);
});

it('keeps only the newest 60 pictures', () => {
  const { send, move, leave } = preview();
  for (let index = 0; index <= 60; index += 1) window.seekPreviewFrame({ bucketMs: index * 1000, src: 'data:image/jpeg;base64,AA==' });
  move(6); // bucket 1000, still cached
  vi.advanceTimersByTime(250);
  expect(send).not.toHaveBeenCalled();
  leave();
  move(5); // bucket 0, dropped
  vi.advanceTimersByTime(250);
  expect(send).toHaveBeenCalledWith('seekPreviewRequest', 0);
});

it('does not stand in a picture from a far off place', () => {
  const { move, bubble } = preview();
  window.seekPreviewFrame({ bucketMs: 100000, src: 'data:image/jpeg;base64,AA==' });
  move(505);
  vi.advanceTimersByTime(250);
  expect(bubble.querySelector('img').hasAttribute('src')).toBe(false);
});
