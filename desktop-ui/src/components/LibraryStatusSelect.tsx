import { actions, useSelector } from '../bridge';
import { useLocale } from '../i18n/strings';
import './LibraryStatusSelect.css';
import { libraryStatusLabels } from '../features/library/libraryLabels';

/** Watching and On Hold only make sense for something with episodes. */
const seriesOnly = new Set(['watching', 'hold']);

/** Moves a saved title between the Nuvio library's status lists. Renders nothing for other libraries. */
export function LibraryStatusSelect({ type, id, onError }: { type: string; id: string; onError: (cause: unknown) => void }) {
  const { t } = useLocale();
  const status = useSelector(current => current.library.items.find(item => item.id === id && item.type === type)?.status);
  if (!status) return null;
  const options = Object.entries(libraryStatusLabels).filter(([key]) => type !== 'movie' || !seriesOnly.has(key));
  return <select className="library-status-select" aria-label={t('library_filter_list')} value={status}
    onChange={event => void actions.setLibraryStatus(type, id, event.target.value).catch(onError)}>
    {options.map(([key, label]) => <option key={key} value={key}>{t(label)}</option>)}
  </select>;
}
