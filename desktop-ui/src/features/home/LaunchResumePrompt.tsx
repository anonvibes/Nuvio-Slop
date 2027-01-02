import { type PointerEvent as ReactPointerEvent, useEffect, useRef, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Play, X } from 'lucide-react';
import { call, useSelector } from '../../bridge';
import { playbackRoute } from '../streams/playbackRoute';
import './launchResume.css';

export type LaunchResumeItem = {
  parentMetaId: string; parentMetaType: string; videoId: string;
  title: string; subtitle: string; poster?: string | null; imageUrl?: string | null;
  background?: string | null; logo?: string | null;
  seasonNumber?: number | null; episodeNumber?: number | null;
  episodeTitle?: string | null; episodeThumbnail?: string | null;
  resumePositionMs: number; resumeProgressFraction?: number | null; progressFraction: number;
};

// As on Android: the card goes away by itself, or when dragged down.
export const AUTO_DISMISS_MS = 15_000;
const SWIPE_DISMISS_PX = 80;

export function LaunchResumePrompt() {
  const profile = useSelector(state => state.session.activeProfile);
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const [drag, setDrag] = useState(0);
  const dragFrom = useRef<number | null>(null);
  const pending = useRef<{ profile: number | null; promise: Promise<LaunchResumeItem | null> } | null>(null);
  const [error, setError] = useState('');
  const [result, setResult] = useState<{ profile: number | null; item: LaunchResumeItem | null } | null>(null);
  useEffect(() => {
    if (profile === null) return;
    let active = true;
    // Reuse the consuming request across StrictMode's effect restart.
    if (!pending.current || pending.current.profile !== profile) {
      pending.current = { profile, promise: call<LaunchResumeItem | null>('home.resumePrompt.consume') };
    }
    void pending.current.promise.then(item => {
      if (active) setResult({ profile, item });
    }).catch(() => { if (active) setResult(null); });
    return () => { active = false; };
  }, [profile]);
  const item = result?.profile === profile ? result.item : null;
  const playing = pathname.includes('/streams/') || pathname === '/playback';
  useEffect(() => {
    if (!item) return;
    // Starting something else, or not answering, puts the card away.
    if (playing) { setResult(null); return; }
    const timer = window.setTimeout(() => setResult(null), AUTO_DISMISS_MS);
    const onKey = (event: KeyboardEvent) => { if (event.key === 'Escape' && !event.defaultPrevented) setResult(null); };
    document.addEventListener('keydown', onKey);
    return () => { window.clearTimeout(timer); document.removeEventListener('keydown', onKey); };
  }, [item, playing]);
  if (!item || playing) return null;
  const dismiss = () => setResult(null);
  const dragStart = (event: ReactPointerEvent<HTMLDivElement>) => {
    if ((event.target as HTMLElement).closest('button')) return;
    dragFrom.current = event.clientY;
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };
  const dragMove = (event: ReactPointerEvent) => {
    if (dragFrom.current !== null) setDrag(Math.max(0, event.clientY - dragFrom.current));
  };
  const dragEnd = () => {
    if (dragFrom.current === null) return;
    dragFrom.current = null;
    if (drag > SWIPE_DISMISS_PX) dismiss();
    setDrag(0);
  };
  const resume = () => {
    if (item.parentMetaType.toLowerCase() === 'cloud') {
      void call('cloud.play', { itemKey: item.parentMetaId, videoId: item.videoId }).then(dismiss, cause => setError(cause instanceof Error ? cause.message : String(cause)));
      return;
    }
    dismiss();
    navigate(playbackRoute(item, 'resume'));
  };
  return <div className="launch-resume" role="dialog" aria-label="Continue watching?">
    <div className="launch-resume-card" style={drag ? { transform: `translateY(${drag}px)` } : undefined}
      onPointerDown={dragStart} onPointerMove={dragMove} onPointerUp={dragEnd} onPointerCancel={dragEnd}>
      <div className="launch-resume-row">
        <div className="launch-resume-poster">{(item.poster || item.imageUrl) && <img src={item.poster || item.imageUrl || undefined} alt="" draggable={false} />}</div>
        <div className="launch-resume-text">
          <small>Continue where you left off</small>
          <h2>{item.title}</h2>
          {item.subtitle && <p>{item.subtitle}</p>}
          {error && <p role="alert">{error}</p>}
        </div>
        <button className="launch-resume-play" aria-label="Resume" autoFocus onClick={resume}><Play size={20} fill="currentColor" aria-hidden /></button>
        <button className="launch-resume-close" aria-label="Dismiss" onClick={dismiss}><X size={16} aria-hidden /></button>
      </div>
      <progress aria-label="Playback progress" max={1} value={item.progressFraction} />
    </div>
  </div>;
}
