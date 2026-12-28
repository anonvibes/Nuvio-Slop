import { useEffect, useState } from 'react';
import { CalendarDays, Film } from 'lucide-react';
import { useNavigate, useNavigationType } from 'react-router-dom';
import { refreshFeature, useFeatureSnapshot } from '../../bridge';
import { EmptyState } from '../../components/EmptyState';
import { FullscreenButton } from '../../components/FullscreenButton';
import { InlineError } from '../../components/Status';
import { scrollKey, useActiveProfileId, useListScrollRestore } from '../../navigation/scrollStore';
import { useLocale } from '../../i18n/strings';
import './calendar.css';

export type CalendarItem = {
  id: string; type: string; name: string; poster: string | null; videoId: string;
  season: number; episode: number; episodeTitle: string | null; releasedAt: number; aired: boolean; watched: boolean;
};
export type CalendarSnapshot = { today: string; loading: boolean; refreshing: boolean; days: { date: string; items: CalendarItem[] }[] };

export const CALENDAR_PATH = '/calendar';

/** Dates are plain calendar days, so they are read and compared in UTC to avoid shifting. */
function dayLabel(date: string, today: string, locale: string) {
  const offset = Math.round((Date.parse(date) - Date.parse(today)) / 86_400_000);
  const full = new Date(Date.parse(date)).toLocaleDateString(locale, {
    weekday: 'long', day: 'numeric', month: 'long', timeZone: 'UTC',
    ...(date.slice(0, 4) !== today.slice(0, 4) ? { year: 'numeric' as const } : {}),
  });
  const near = offset === 0 ? 'Today' : offset === 1 ? 'Tomorrow' : offset === -1 ? 'Yesterday' : null;
  return near ? `${near} · ${full}` : full;
}

export function CalendarPage() {
  const snapshot = useFeatureSnapshot<CalendarSnapshot>('calendar');
  const [error, setError] = useState('');
  const navigate = useNavigate();
  const navigationType = useNavigationType();
  const profileId = useActiveProfileId();
  const { code } = useLocale();
  useListScrollRestore(scrollKey(profileId, CALENDAR_PATH, ''), navigationType, !!snapshot);
  const load = async () => {
    setError('');
    try { await refreshFeature('calendar'); }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  };
  useEffect(() => { void load(); }, []);

  // A kids profile can filter every title out of a day.
  const days = snapshot?.days.filter(day => day.items.length > 0) ?? [];
  const upcoming = snapshot ? days.filter(day => day.date >= snapshot.today) : [];
  const recent = snapshot ? days.filter(day => day.date < snapshot.today).reverse() : [];

  // An episode that is out opens its streams; one still to come opens the show.
  const open = (item: CalendarItem) => {
    const title = `/details/${encodeURIComponent(item.type)}/${encodeURIComponent(item.id)}`;
    navigate(item.aired ? `${title}/streams/${encodeURIComponent(item.videoId)}` : title);
  };
  const section = (heading: string, list: CalendarSnapshot['days']) => list.length === 0 ? null : <section className="calendar-section">
    <h2>{heading}</h2>
    {list.map(day => <div className="calendar-day" key={day.date}>
      <h3>{dayLabel(day.date, snapshot!.today, code)}</h3>
      {day.items.map(item => {
        const episode = `Season ${item.season}, episode ${item.episode}${item.episodeTitle ? ` · ${item.episodeTitle}` : ''}`;
        return <button type="button" className="calendar-row" key={`${item.id}|${item.videoId}`} aria-label={`${item.name}, ${episode}`} onClick={() => open(item)}>
          <span className="calendar-art">{item.poster ? <img src={item.poster} alt="" loading="lazy" /> : <Film size={20} />}</span>
          <span className="calendar-text"><strong>{item.name}</strong><span>{episode}</span></span>
          {item.watched && <span className="calendar-watched">Watched</span>}
        </button>;
      })}
    </div>)}
  </section>;

  return <div className="page calendar-page">
    <FullscreenButton onError={setError} />
    <div className="page-heading">
      <div>
        <h1>Calendar</h1>
        {snapshot?.refreshing && !snapshot.loading && <p role="status">Checking for new episodes…</p>}
      </div>
    </div>
    {error && <InlineError message={error} onRetry={() => void load()} />}
    {!snapshot || snapshot.loading
      ? !error && <div className="loading-block">Loading your calendar…</div>
      : days.length === 0
        ? <EmptyState title="Nothing coming up" message="Save or start watching a series and its new episodes will show here." icon={<CalendarDays size={22} />} />
        : <>{section('Coming up', upcoming)}{section('Recently aired', recent)}</>}
  </div>;
}
