import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { LibraryPage } from './LibraryPage';

const bridge = vi.hoisted(() => ({
  extras: {} as Record<string, unknown>,
  items: [] as unknown[],
  watched: undefined as Record<string, unknown> | undefined,
  call: vi.fn(),
  refresh: vi.fn(),
}));

vi.mock('../../bridge', () => ({
  useSelector: (select: (state: unknown) => unknown) => select({ library: { items: bridge.items, loading: false, error: null }, session: { activeProfile: 7 } }),
  useFeatureSnapshot: (topic: string) => topic === 'watched' ? bridge.watched : topic === 'libraryExtras' ? bridge.extras : undefined,
  call: (...args: unknown[]) => bridge.call(...args),
  refreshFeature: (...args: unknown[]) => bridge.refresh(...args),
  actions: { addToLibrary: vi.fn(), removeFromLibrary: vi.fn() },
}));
vi.mock('../../components/ProgressiveMount', () => ({ useProgressiveCount: (count: number) => count }));

const media = (id: string, type: string, name: string) => ({ id, type, name, poster: null, background: null, logo: null, description: '', releaseInfo: '2026', rating: null, genres: [] });
const extras = (overrides: Record<string, unknown> = {}) => ({ layout: 'vertical', sort: 'added_desc', source: 'local', sortOptions: ['added_desc', 'title_asc'], orderedKeys: [], items: [], sections: [], ...overrides });
const renderPage = () => render(<MemoryRouter initialEntries={['/library']}><LibraryPage /></MemoryRouter>);
const watched = (overrides: Record<string, unknown> = {}) => ({
  loading: false,
  sort: 'recently_watched',
  sortOptions: ['recently_watched', 'oldest_watched', 'title_asc'],
  movies: { key: 'watched:movie', total: 1, items: [media('tt1', 'movie', 'Spider-Man')] },
  series: { key: 'watched:series', total: 1, items: [media('tt9', 'series', 'Henry Danger')] },
  ...overrides,
});
// The Saved tab is horizontal here, so its layout toggle would show if it leaked into Watched.
const openWatchedTab = () => {
  bridge.extras = extras({ layout: 'horizontal', sortOptions: [] });
  renderPage();
  fireEvent.click(screen.getByRole('tab', { name: 'Watched' }));
};

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  bridge.call.mockReset().mockResolvedValue({});
  bridge.refresh.mockReset().mockResolvedValue({});
  bridge.items = [];
  bridge.extras = extras();
  bridge.watched = watched();
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

it('restores the layout toggle and persists the target layout', async () => {
  bridge.extras = extras({ layout: 'horizontal' });
  renderPage();
  fireEvent.click(screen.getByRole('button', { name: 'Show vertical grid' }));
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('library.setLayout', { layout: 'vertical' }));
});

it('shows the Kotlin sort chip with the selected label and reports the choice', async () => {
  bridge.items = [media('one', 'movie', 'One')];
  bridge.extras = extras({ sortOptions: ['default', 'added_desc', 'title_asc'], orderedKeys: ['movie|one'], items: [{ id: 'one', type: 'movie', category: 'movie', savedAt: 1, listKeys: [] }] });
  renderPage();
  const chip = screen.getByRole('button', { name: 'Sort Library' });
  expect(chip).toHaveTextContent('Recently Added');
  fireEvent.click(chip);
  expect(screen.getByRole('option', { name: 'Tracker Order' })).toBeInTheDocument();
  fireEvent.click(screen.getByRole('option', { name: 'Title A–Z' }));
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('library.setSort', { sort: 'title_asc' }));
});

it('shows the tracker list chip for remote sources in grid mode only', () => {
  bridge.items = [media('one', 'movie', 'One')];
  bridge.extras = extras({ source: 'simkl', sections: [{ type: 'movies', title: 'Movies', items: ['movie|one'] }], items: [{ id: 'one', type: 'movie', category: 'movie', savedAt: 1, listKeys: [] }], orderedKeys: ['movie|one'] });
  renderPage();
  expect(screen.getByRole('button', { name: 'Select List' })).toHaveTextContent('Movies');
});

it('hides the tracker list chip for the local source', () => {
  bridge.items = [media('one', 'movie', 'One')];
  bridge.extras = extras({ source: 'local', sections: [{ type: 'movies', title: 'Movies', items: ['movie|one'] }], items: [{ id: 'one', type: 'movie', category: 'movie', savedAt: 1, listKeys: [] }], orderedKeys: ['movie|one'] });
  renderPage();
  expect(screen.queryByRole('button', { name: 'Select List' })).toBeNull();
});

it('filters the grid by type through the Kotlin type chip', () => {
  bridge.items = [media('one', 'movie', 'One'), media('two', 'series', 'Two')];
  bridge.extras = extras({
    source: 'local',
    orderedKeys: ['movie|one', 'series|two'],
    items: [
      { id: 'one', type: 'movie', category: 'movie', savedAt: 1, listKeys: [] },
      { id: 'two', type: 'series', category: 'series', savedAt: 2, listKeys: [] },
    ],
  });
  renderPage();
  expect(screen.getByRole('button', { name: 'Open One' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Open Two' })).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Select Type' }));
  fireEvent.click(screen.getByRole('option', { name: 'Movies' }));
  expect(screen.getByRole('button', { name: 'Open One' })).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Open Two' })).toBeNull();
});

it('puts the Watched tab between Saved and Cloud', () => {
  renderPage();
  expect(screen.getAllByRole('tab').map(tab => tab.textContent)).toEqual(['Saved', 'Watched', 'Cloud']);
});

it('shows a Movies row and a Series row of watched posters, each ticked', async () => {
  openWatchedTab();
  await waitFor(() => expect(bridge.refresh).toHaveBeenCalledWith('watched'));
  expect(screen.getByRole('heading', { name: 'Movies' })).toBeInTheDocument();
  expect(screen.getByRole('heading', { name: 'Series' })).toBeInTheDocument();
  for (const name of ['Open Spider-Man', 'Open Henry Danger']) {
    expect(within(screen.getByRole('button', { name })).getByLabelText('Watched')).toBeInTheDocument();
  }
  // The Saved tab's layout toggle belongs to Saved only.
  expect(screen.queryByRole('button', { name: 'Show vertical grid' })).toBeNull();
});

it('sorts through the Kotlin watched sort chip', async () => {
  openWatchedTab();
  const chip = screen.getByRole('button', { name: 'Sort Library' });
  expect(chip).toHaveTextContent('Recently Watched');
  fireEvent.click(chip);
  expect(screen.getByRole('option', { name: 'Oldest Watched' })).toBeInTheDocument();
  fireEvent.click(screen.getByRole('option', { name: 'Title A–Z' }));
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('watched.setSort', { sort: 'title_asc' }));
});

it('opens a row in full screen with its localized title', async () => {
  openWatchedTab();
  fireEvent.click(screen.getByRole('button', { name: 'View all Series' }));
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('catalog.open', { key: 'watched:series', source: 'watched', title: 'Series', subtitle: 'Watched' }));
});

it('asks for artwork only for poster-less cards that come into view', async () => {
  const observed: Element[] = [];
  let notify: ((entries: { isIntersecting: boolean; target: Element }[]) => void) | undefined;
  vi.stubGlobal('IntersectionObserver', class {
    constructor(callback: (entries: { isIntersecting: boolean; target: Element }[]) => void) { notify = callback; }
    observe(node: Element) { observed.push(node); }
    disconnect() {}
  });
  bridge.watched = watched({
    movies: { key: 'watched:movie', total: 2, items: [media('tt1', 'movie', 'No Poster'), { ...media('tt2', 'movie', 'Has Poster'), poster: 'https://img/p.jpg' }] },
    series: { key: 'watched:series', total: 0, items: [] },
  });
  openWatchedTab();
  // Only the poster-less card is watched for visibility.
  expect(observed).toHaveLength(1);
  expect(observed[0]).toHaveAccessibleName('Open No Poster');
  notify?.([{ isIntersecting: true, target: observed[0] }]);
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('watched.artwork', { items: [{ type: 'movie', id: 'tt1' }] }));
});

it('loads the next titles of a row as it nears its end, once per batch', async () => {
  bridge.watched = watched({
    movies: { key: 'watched:movie', total: 40, hasMore: true, items: Array.from({ length: 18 }, (_, index) => media(`tt${index}`, 'movie', `Movie ${index}`)) },
  });
  openWatchedTab();
  // jsdom has no layout, so the rail always reads as "near the end".
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('watched.loadMore', { row: 'movie' }));
  expect(bridge.call.mock.calls.filter(([method]) => method === 'watched.loadMore')).toHaveLength(1);
});

it('stops loading once a row shows every title', () => {
  bridge.watched = watched({
    movies: { key: 'watched:movie', total: 2, hasMore: false, items: [media('tt1', 'movie', 'One'), media('tt2', 'movie', 'Two')] },
  });
  openWatchedTab();
  expect(bridge.call.mock.calls.some(([method]) => method === 'watched.loadMore')).toBe(false);
});

it('shows the empty state when nothing has been watched', () => {
  bridge.watched = watched({ movies: { key: 'watched:movie', total: 0, items: [] }, series: { key: 'watched:series', total: 0, items: [] } });
  openWatchedTab();
  expect(screen.getByText('Nothing watched yet')).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Sort Library' })).toBeNull();
});
