import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { MemoryRouter } from 'react-router-dom';
import { CollectionFolderPage, HomeCollections } from './CollectionsPages';

const bridge = vi.hoisted(() => ({ showOnHero: false, viewMode: 'TABBED_GRID' }));
const movie = {
  id: 'movie', type: 'movie', name: 'Example movie', poster: null, background: null,
  logo: null, description: null, releaseInfo: null, rating: '8.3', genres: [],
};
const shelf = { key: 'movies', title: 'Movies', subtitle: '', items: [movie], hasMore: false };

vi.mock('../../bridge', () => ({
  call: vi.fn(async () => ({})),
  refreshFeature: vi.fn(async () => ({})),
  useSelector: (select: (state: unknown) => unknown) => select({ session: {}, library: { items: [] } }),
  useFeatureSnapshot: (topic: string) => {
    if (topic === 'mdblist') return { showOnHero: bridge.showOnHero };
    if (topic === 'folderDetail') return {
      folder: { title: 'Folder' }, viewMode: bridge.viewMode, selectedTabIndex: 0,
      tabs: [{ items: [movie], label: 'Movies', catalogId: 'movies' }],
    };
  },
}));
vi.mock('../../components/ProgressiveMount', () => ({ useProgressiveCount: (count: number) => count }));
vi.mock('../home/HomeRow', () => ({ HomeRow: ({ children }: { children: React.ReactNode }) => children }));

afterEach(cleanup);

it.each(['Home rows', 'TABBED_GRID', 'ROWS'])('follows the ratings toggle in %s', viewMode => {
  bridge.viewMode = viewMode;
  bridge.showOnHero = false;
  const page = () => <MemoryRouter>{viewMode === 'Home rows' ? <HomeCollections shelves={[shelf]} /> : <CollectionFolderPage />}</MemoryRouter>;
  const view = render(page());
  expect(screen.getByRole('button', { name: 'Open Example movie' })).toBeVisible();
  expect(screen.queryByText('8.3')).toBeNull();

  bridge.showOnHero = true;
  view.rerender(page());
  expect(screen.getByText('8.3')).toBeVisible();
});
