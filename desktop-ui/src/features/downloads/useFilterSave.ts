import { useEffect, useState } from 'react';
import { call, refreshFeature } from '../../bridge';

/** Loads a filter settings page's snapshot and saves its changes, tracking busy and error state. */
export function useFilterSave(topic: string) {
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => { void refreshFeature(topic).catch(e => setError(e instanceof Error ? e.message : String(e))); }, [topic]);
  const save = async (method: string, params = {}) => {
    setBusy(true); setError('');
    try { await call(method, params); await refreshFeature(topic); }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setBusy(false); }
  };
  return { error, busy, save };
}
