import { useEffect, useRef, useState } from 'react';
import { LoaderCircle, X } from 'lucide-react';
import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { call } from '../../bridge';
import { Dialog } from '../../components/Dialog';
import { HoverTrailer, type TrailerSource } from '../../components/HoverTrailer';
import { holdBannerTrailer } from './trailerOverlayState';
import './trailer-overlay.css';

/**
 * A trailer picked from the list, played inside the app. Click the picture to pause.
 * If it cannot be resolved or played, `onUnplayable` lets the caller open it on YouTube instead.
 */
export function TrailerOverlay({ url, title, onClose, onUnplayable }: {
  url: string;
  title: string;
  onClose: () => void;
  onUnplayable: () => void;
}) {
  const [source, setSource] = useState<TrailerSource | null>(null);
  const [paused, setPaused] = useState(false);
  const [started, setStarted] = useState(false);
  const ready = useRef(false);
  const unplayableRef = useRef(onUnplayable);
  unplayableRef.current = onUnplayable;

  useEffect(() => holdBannerTrailer(), []);
  // The screen goes full screen with the trailer and returns to how it was on close.
  useEffect(() => {
    if (!isTauri()) return;
    const appWindow = getCurrentWindow();
    const entered = appWindow.isFullscreen()
      .then(async (already) => { if (!already) await appWindow.setFullscreen(true); return !already; })
      .catch(() => false);
    return () => { void entered.then((changed) => { if (changed) return appWindow.setFullscreen(false); }).catch(() => {}); };
  }, []);
  // A minimised window pauses the video; stay paused so one click resumes it.
  useEffect(() => {
    const hidden = () => { if (document.visibilityState === 'hidden') setPaused(true); };
    document.addEventListener('visibilitychange', hidden);
    return () => document.removeEventListener('visibilitychange', hidden);
  }, []);

  useEffect(() => {
    let active = true;
    void call<TrailerSource>('trailers.resolve', { url })
      .then((result) => {
        if (!active) return;
        if (result?.videoUrl) setSource({ videoUrl: result.videoUrl, audioUrl: result.audioUrl ?? null });
        else unplayableRef.current();
      })
      .catch(() => { if (active) unplayableRef.current(); });
    return () => { active = false; };
  }, [url]);

  return <Dialog label={title} className="trailer-overlay" onClose={onClose} dragToDismiss={false}>
    <button type="button" className="trailer-overlay-close" aria-label="Close trailer" onClick={onClose}><X size={22} /></button>
    <div className="trailer-overlay-stage" onClick={() => setPaused((current) => !current)}>
      {!started && <LoaderCircle className="spin trailer-overlay-spinner" size={28} aria-label="Loading trailer" />}
      {source && <HoverTrailer
        ownerId={`trailer-overlay:${url}`}
        type=""
        id=""
        prefetched={source}
        soundEnabled
        startSeconds={0}
        paused={paused}
        holdWhenHidden
        onReady={() => { if (!ready.current) { ready.current = true; setStarted(true); } }}
        // Before the first frame this means the webview could not play it; afterwards it has simply ended.
        onDone={() => { if (ready.current) onClose(); else unplayableRef.current(); }}
      />}
    </div>
  </Dialog>;
}
