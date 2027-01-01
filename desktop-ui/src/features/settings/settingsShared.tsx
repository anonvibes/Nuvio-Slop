import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { ArrowLeft, Check, ChevronRight, LoaderCircle } from 'lucide-react';
import { Link } from 'react-router-dom';
import { call, refreshFeature, useFeatureSnapshot } from '../../bridge';
import { Dialog } from '../../components/Dialog';
import { PageHeader } from '../../components/ui';
import './choiceDialog.css';

export function SettingsSubPage({ title, back = '/settings', backLabel = 'Settings', children }: { title: string; back?: string; backLabel?: string; children: ReactNode }) {
  return <div className="page settings-page"><Link to={back} className="back-button settings-page-back" aria-label={backLabel}><ArrowLeft size={15} /></Link><PageHeader title={title} />{children}</div>;
}

export function LoadingPage({ title, back, backLabel }: { title: string; back?: string; backLabel?: string }) {
  return <SettingsSubPage title={title} back={back} backLabel={backLabel}><div className="loading-block"><LoaderCircle size={17} className="spin" /> Loading settings…</div></SettingsSubPage>;
}

export function useSettingsDomain<T>(topic: 'playbackSettings' | 'metadataSettings' | 'tmdb' | 'mdblist' | 'debrid', refreshOnVisit = false) {
  const snapshot = useFeatureSnapshot<T>(topic);
  const [loading, setLoading] = useState(!snapshot);
  const [error, setError] = useState('');
  const refresh = useCallback(async () => {
    setLoading(true);
    try { await refreshFeature<T>(topic); setError(''); }
    catch (cause) { setError(cause instanceof Error ? cause.message : 'Could not load these settings.'); }
    finally { setLoading(false); }
  }, [topic]);
  useEffect(() => { if (refreshOnVisit) void refresh(); }, [refreshOnVisit, refresh]);
  useEffect(() => { if (!refreshOnVisit && !snapshot) void refresh(); }, [refreshOnVisit, snapshot, refresh]);
  const run = useCallback(async (method: string, params: Record<string, unknown> = {}) => {
    setError('');
    try { await call(method, params); await refreshFeature<T>(topic); }
    catch (cause) { const message = cause instanceof Error ? cause.message : 'Could not save this setting.'; setError(message); throw cause; }
  }, [topic]);
  return { snapshot, loading, error, refresh, run };
}

/** The radio pop-up behind a settings choice; picking an option also closes it. */
export function ChoiceDialog<T extends string | number | null>({ title, options, selected, onSelect, onClose, children }: { title: string; options: Array<{ value: T; label: string; description?: string }>; selected: T | undefined; onSelect: (value: T) => void; onClose: () => void; children?: ReactNode }) {
  return <Dialog label={title} onClose={onClose} className="settings-choice-dialog"><h2>{title}</h2>{children}<div className="settings-dialog-options">{options.map((option, index) => <button type="button" role="radio" aria-checked={option.value === selected} className={`settings-dialog-option${option.value === selected ? ' selected' : ''}`} key={option.value ?? `none-${index}`} onClick={() => { onSelect(option.value); onClose(); }}>{option.description ? <span className="settings-dialog-option-copy"><span>{option.label}</span><small>{option.description}</small></span> : <span>{option.label}</span>}{option.value === selected && <Check size={20} aria-hidden="true" />}</button>)}</div><div className="dialog-actions"><button type="button" className="button secondary" onClick={onClose}>Done</button></div></Dialog>;
}

export function Select({ title, value, values, labels, onChange, description }: { title: string; value: string; values: string[]; labels: string[]; onChange: (value: string) => void; description?: string }) {
  const [open, setOpen] = useState(false);
  const selectedLabel = labels[values.indexOf(value)] ?? value;
  return <>
    <button type="button" className="settings-choice-row" onClick={() => setOpen(true)}><span><strong>{title}</strong>{description && <small>{description}</small>}<span>{selectedLabel}</span></span><ChevronRight size={17} /></button>
    {open && <ChoiceDialog title={title} options={values.map((item, index) => ({ value: item, label: labels[index] ?? item }))} selected={value} onSelect={onChange} onClose={() => setOpen(false)} />}
  </>;
}
