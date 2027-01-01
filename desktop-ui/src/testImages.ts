import { vi } from 'vitest';

/** Every stand-in image created since the list was last emptied. */
export const images: FakeImage[] = [];

/** Stands in for `Image`; decodes at once. */
export class FakeImage {
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  src = '';
  decoding = '';
  complete = false;
  naturalWidth = 0;
  decode = vi.fn(async () => {});
  constructor() { images.push(this); }
}

/** Stays undecoded until the test calls `resolve()`. */
export class ProbeImage extends FakeImage {
  resolve!: () => void;
  reject!: () => void;
  decode = vi.fn(() => new Promise<void>((resolve, reject) => {
    this.resolve = resolve;
    this.reject = () => reject(new Error('Decode failed'));
  }));
}
