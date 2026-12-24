import { useRef, useState } from 'react';
import { Shuffle } from 'lucide-react';
import { useNavigate } from 'react-router-dom';
import { call } from '../../bridge';
import type { Media } from '../../generated/contract';
import { Dialog } from '../../components/Dialog';
import { InlineError } from '../../components/Status';
import './randomPick.css';

const TYPES = [['', 'Anything'], ['movie', 'Movies'], ['series', 'Series']] as const;

export function RandomPick() {
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const [type, setType] = useState('');
  const [item, setItem] = useState<Media | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const shown = useRef<string[]>([]);
  const request = useRef(0);

  const pick = async (wanted: string) => {
    const current = ++request.current;
    setLoading(true);
    setError('');
    try {
      const params = { ...(wanted ? { type: wanted } : null), exclude: shown.current };
      const result = await call<{ item?: Media | null }>('random.pick', params);
      if (current !== request.current) return;
      const next = result.item ?? null;
      if (next) shown.current = [...shown.current.slice(-99), `${next.type}:${next.id}`];
      // Nothing new left: forget what was shown so the next press starts over.
      else shown.current = [];
      setItem(next);
    } catch (cause) {
      if (current === request.current) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (current === request.current) setLoading(false);
    }
  };
  const close = () => { request.current += 1; setLoading(false); setOpen(false); };

  return <>
    <button type="button" className="button secondary random-pick-button" onClick={() => { setOpen(true); void pick(type); }}><Shuffle size={16} /> Random title</button>
    {open && <Dialog label="Random title" onClose={close} className="random-pick-dialog">
      <h2>Random title</h2>
      <div className="random-pick-types" role="group" aria-label="Kind of title">{TYPES.map(([value, label]) => <button type="button" key={label} className={`button secondary${type === value ? ' selected' : ''}`} aria-pressed={type === value} onClick={() => { setType(value); void pick(value); }}>{label}</button>)}</div>
      {error && <InlineError message={error} onRetry={() => { void pick(type); }} />}
      {loading ? <p role="status">Picking a title…</p>
        : item ? <div className="random-pick-result">
          {item.poster && <img src={item.poster} alt="" />}
          <div><h3>{item.name}</h3><p className="muted">{[item.releaseInfo, item.type, item.rating, item.genres.slice(0, 3).join(', ')].filter(Boolean).join(' · ')}</p>{item.description && <p>{item.description}</p>}</div>
        </div>
        : !error && <p>No title found. Install add-ons with catalogs, or try again.</p>}
      <div className="dialog-actions">
        <button type="button" className="button secondary" onClick={close}>Close</button>
        <button type="button" className="button secondary" disabled={loading} onClick={() => { void pick(type); }}>Shuffle again</button>
        <button type="button" className="button primary" disabled={loading || !item} onClick={() => { if (item) { close(); navigate(`/details/${encodeURIComponent(item.type)}/${encodeURIComponent(item.id)}`); } }}>View details</button>
      </div>
    </Dialog>}
  </>;
}
