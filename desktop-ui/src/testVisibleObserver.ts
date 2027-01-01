/** Reports every observed element as visible at once, so an entity rail's end loads its next page. */
export class VisibleObserver {
  constructor(private readonly callback: (entries: Array<{ isIntersecting: boolean }>) => void) {}
  observe() { this.callback([{ isIntersecting: true }]); }
  unobserve() {}
  disconnect() {}
}
