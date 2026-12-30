import { describe, expect, it, vi } from 'vitest';
import { liveSourceRect, rectOf } from './sourceLift';

describe('source lift geometry', () => {
  it('captures element bounds and rejects empty ones', () => {
    const node = document.createElement('div');
    vi.spyOn(node, 'getBoundingClientRect').mockReturnValue({ left: 10, top: 20, width: 100, height: 150 } as DOMRect);
    expect(rectOf(node)).toEqual({ x: 10, y: 20, width: 100, height: 150 });
    expect(rectOf(null)).toBeNull();
    vi.spyOn(node, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 0, height: 0 } as DOMRect);
    expect(rectOf(node)).toBeNull();
    vi.restoreAllMocks();
  });

  it('resolves the live card or falls back when it vanished', () => {
    document.body.innerHTML = '<div data-source-key="movie:a"></div>';
    const node = document.querySelector<HTMLElement>('[data-source-key="movie:a"]')!;
    vi.spyOn(node, 'getBoundingClientRect').mockReturnValue({ left: 5, top: 5, width: 50, height: 75 } as DOMRect);
    expect(liveSourceRect('movie:a')).toEqual({ x: 5, y: 5, width: 50, height: 75 });
    expect(liveSourceRect('movie:gone')).toBeNull();
    expect(liveSourceRect('')).toBeNull();
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });
});
