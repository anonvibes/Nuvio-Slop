import { useLayoutEffect, type CSSProperties } from 'react';

/** Portals inherit from the document root, so publish the same palette there. */
export function useThemeRoot(variables: CSSProperties) {
  const serialized = JSON.stringify(variables);
  useLayoutEffect(() => {
    const root = document.documentElement;
    const values = JSON.parse(serialized) as Record<string, string>;
    for (const [key, value] of Object.entries(values)) root.style.setProperty(key, value);
  }, [serialized]);
}
