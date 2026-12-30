export type SourceRect = { x: number; y: number; width: number; height: number };

export function rectOf(element: HTMLElement | null): SourceRect | null {
  if (!element) return null;
  const rect = element.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  return { x: rect.left, y: rect.top, width: rect.width, height: rect.height };
}

/** Live bounds of the source card; null when it scrolled away, unmounted, or changed. */
export function liveSourceRect(sourceKey: string): SourceRect | null {
  if (!sourceKey) return null;
  const node = document.querySelector<HTMLElement>(`[data-source-key="${CSS.escape(sourceKey)}"]`);
  return rectOf(node);
}
