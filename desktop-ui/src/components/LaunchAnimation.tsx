import { useEffect, useRef, useState } from 'react';
import type { AnimationItem } from 'lottie-web';
import './launchAnimation.css';

const NATURAL_MS = 1200;
const LONGEST_MS = 3500;
const GIVE_UP_MS = 6000;
const LOAD_TIME_KEY = 'nuvio.launchLoadMs';
export const LAUNCH_ICON_KEY = 'nuvio.launchIcon';
// Bundled as code, not fetched: the app's content policy allows no requests for local files.
// From NuvioMedia/NuvioMobile (GPL-3.0), one per app icon.
const splashes = import.meta.glob<{ default: unknown }>('../assets/splash/*.json');

/** How long to play for, from how long the last launch took to reach the profile screen. */
export function launchDuration(lastLoadMs: number) {
  return Number.isFinite(lastLoadMs) ? Math.min(LONGEST_MS, Math.max(NATURAL_MS, lastLoadMs)) : NATURAL_MS;
}

/**
 * Nuvio's opening animation, over the app while it loads. It is stretched to the last launch's load
 * time, finishes at normal speed once loading is done, and holds its last frame if loading runs long.
 */
export function LaunchAnimation({ ready }: { ready: boolean }) {
  const [gone, setGone] = useState(() => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? true);
  const [finished, setFinished] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const player = useRef<AnimationItem | null>(null);
  const started = useRef(performance.now());
  const readyRef = useRef(ready);
  readyRef.current = ready;

  useEffect(() => {
    if (gone) return;
    let active = true;
    const icon = localStorage.getItem(LAUNCH_ICON_KEY);
    const load = splashes[`../assets/splash/splash_${icon}.json`] ?? splashes['../assets/splash/splash.json'];
    void Promise.all([import('lottie-web/build/player/lottie_light'), load()]).then(([{ default: lottie }, { default: animationData }]) => {
      if (!active || !stage.current) return;
      const animation = lottie.loadAnimation({ container: stage.current, renderer: 'svg', loop: false, autoplay: true, animationData });
      player.current = animation;
      if (!readyRef.current) animation.setSpeed(NATURAL_MS / launchDuration(Number(localStorage.getItem(LOAD_TIME_KEY) ?? NaN)));
      animation.addEventListener('complete', () => setFinished(true));
      animation.addEventListener('data_failed', () => setGone(true));
    }).catch(() => { if (active) setGone(true); });
    // A start that is stuck must show the screen underneath, not a frozen logo.
    const giveUp = window.setTimeout(() => setGone(true), GIVE_UP_MS);
    return () => { active = false; window.clearTimeout(giveUp); player.current?.destroy(); player.current = null; };
  }, [gone]);

  useEffect(() => {
    if (!ready) return;
    localStorage.setItem(LOAD_TIME_KEY, String(Math.round(performance.now() - started.current)));
    player.current?.setSpeed(1);
  }, [ready]);

  const leaving = ready && finished;
  useEffect(() => {
    if (!leaving) return;
    const timer = window.setTimeout(() => setGone(true), 220);
    return () => window.clearTimeout(timer);
  }, [leaving]);

  if (gone) return null;
  return <div className={`launch-animation${leaving ? ' leaving' : ''}`} aria-hidden="true"><div ref={stage} /></div>;
}
