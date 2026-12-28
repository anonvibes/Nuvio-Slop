import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { CalendarPage, type CalendarItem, type CalendarSnapshot } from './CalendarPage';

const bridge = vi.hoisted(() => ({ calendar: undefined as unknown, refresh: vi.fn() }));
vi.mock('../../bridge', () => ({
  useFeatureSnapshot: (topic: string) => topic === 'calendar' ? bridge.calendar : undefined,
  refreshFeature: (...args: unknown[]) => bridge.refresh(...args),
  useSelector: (select: (state: unknown) => unknown) => select({ session: { activeProfile: 1 } }),
}));
vi.mock('../../components/FullscreenButton', () => ({ FullscreenButton: () => null }));

const item = (name: string, aired: boolean, extra: Partial<CalendarItem> = {}): CalendarItem => ({
  id: `tt-${name}`, type: 'series', name, poster: null, videoId: `tt-${name}:2:3`, season: 2, episode: 3,
  episodeTitle: 'Pilot', releasedAt: 0, aired, watched: false, ...extra,
});
const snapshot = (days: CalendarSnapshot['days'], extra: Partial<CalendarSnapshot> = {}): CalendarSnapshot =>
  ({ today: '2026-06-10', loading: false, refreshing: false, days, ...extra });
function Path() { return <p data-testid="path">{useLocation().pathname}</p>; }
const renderPage = () => render(<MemoryRouter initialEntries={['/calendar']}><CalendarPage /><Path /></MemoryRouter>);

beforeEach(() => { bridge.refresh.mockReset().mockResolvedValue({}); bridge.calendar = undefined; });
afterEach(cleanup);

it('asks for the calendar and shows that it is loading', () => {
  renderPage();
  expect(bridge.refresh).toHaveBeenCalledWith('calendar');
  expect(screen.getByText('Loading your calendar…')).toBeInTheDocument();
});

it('lists upcoming days first and recent days newest first', () => {
  bridge.calendar = snapshot([
    { date: '2026-06-05', items: [item('Older', true)] },
    { date: '2026-06-09', items: [item('Yesterday show', true, { watched: true })] },
    { date: '2026-06-10', items: [item('Today show', false)] },
    { date: '2026-06-20', items: [item('Later', false)] },
  ]);
  renderPage();
  expect(screen.getAllByRole('button').map(button => button.querySelector('strong')?.textContent))
    .toEqual(['Today show', 'Later', 'Yesterday show', 'Older']);
  expect(screen.getByRole('heading', { name: /^Today ·/ })).toBeInTheDocument();
  expect(screen.getByRole('heading', { name: /^Yesterday ·/ })).toBeInTheDocument();
  expect(screen.getByText('Watched')).toBeInTheDocument();
});

it('opens the episode streams once aired, and the show before that', () => {
  bridge.calendar = snapshot([
    { date: '2026-06-09', items: [item('Out', true)] },
    { date: '2026-06-12', items: [item('Soon', false)] },
  ]);
  renderPage();
  fireEvent.click(screen.getByRole('button', { name: /^Soon,/ }));
  expect(screen.getByTestId('path')).toHaveTextContent(/^\/details\/series\/tt-Soon$/);
  fireEvent.click(screen.getByRole('button', { name: /^Out,/ }));
  expect(screen.getByTestId('path')).toHaveTextContent('/details/series/tt-Out/streams/tt-Out%3A2%3A3');
});

it('says so in plain words when nothing is coming up, skipping emptied days', () => {
  bridge.calendar = snapshot([{ date: '2026-06-12', items: [] }]);
  renderPage();
  expect(screen.getByText('Nothing coming up')).toBeInTheDocument();
});
