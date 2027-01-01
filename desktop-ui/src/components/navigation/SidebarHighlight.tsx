import { useLayoutEffect, useRef, useState } from 'react';

/** The sidebar's highlight: glides to the link under the mouse, and back to the open one. */
export function SidebarHighlight({ route }: { route: string }) {
  const highlight = useRef<HTMLSpanElement>(null);
  const [hovered, setHovered] = useState<Element | null>(null);
  useLayoutEffect(() => {
    const nav = highlight.current?.parentElement;
    if (!nav) return;
    const over = (event: Event) => { const link = (event.target as Element).closest('.nav-link'); if (link) setHovered(link); };
    const leave = () => setHovered(null);
    nav.addEventListener('pointerover', over); nav.addEventListener('pointerleave', leave);
    return () => { nav.removeEventListener('pointerover', over); nav.removeEventListener('pointerleave', leave); };
  }, []);
  useLayoutEffect(() => { setHovered(null); }, [route]);
  useLayoutEffect(() => {
    const element = highlight.current, nav = element?.parentElement;
    if (!element || !nav) return;
    const place = () => {
      const link = hovered ?? nav.querySelector('.nav-link.active');
      element.style.opacity = link ? '1' : '0';
      if (!link) return;
      const box = link.getBoundingClientRect(), base = nav.getBoundingClientRect();
      element.style.transform = `translate(${box.left - base.left}px, ${box.top - base.top}px)`;
      element.style.width = `${box.width}px`;
      element.style.height = `${box.height}px`;
    };
    place();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(place);
    observer.observe(nav);
    return () => observer.disconnect();
  }, [hovered, route]);
  return <span ref={highlight} className="side-nav-highlight" aria-hidden="true" />;
}
