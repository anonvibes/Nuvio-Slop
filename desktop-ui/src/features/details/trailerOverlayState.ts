import { useSyncExternalStore } from 'react';

// While a picked trailer is open, the banner trailer behind the page must not play or take over.
let open = 0;
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

/** Marks the trailer window as open until the returned function is called. */
export function holdBannerTrailer(): () => void {
  open += 1;
  listeners.forEach((listener) => listener());
  return () => { open -= 1; listeners.forEach((listener) => listener()); };
}

export function useTrailerOverlayOpen(): boolean {
  return useSyncExternalStore(subscribe, () => open > 0);
}
