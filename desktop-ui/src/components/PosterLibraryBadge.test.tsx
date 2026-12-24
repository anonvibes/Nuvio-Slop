import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { Poster } from './Poster';

const bridge = vi.hoisted(() => ({ marked: false }));
const movie = { id: 'movie', type: 'movie', name: 'Saved Movie', poster: 'poster.jpg', background: null, logo: null, description: '', releaseInfo: '2026', rating: null, genres: [] };
vi.mock('../bridge', () => ({
  useSelector: (select: (state: any) => unknown) => select({ library: { items: [movie] } }),
  useFeatureSnapshot: (topic: string) => topic === 'appearance' ? { posters: { pattern: '', activeScreens: [] }, cardStyle: { widthDp: 126, heightDp: 189, cornerRadiusDp: 12, showLibraryBadge: bridge.marked } } : undefined,
  call: vi.fn(), refreshFeature: vi.fn(), actions: {},
}));

beforeEach(() => { bridge.marked = false; });
afterEach(cleanup);
const show = (path: string) => render(<MemoryRouter initialEntries={[path]}><Poster item={movie} /></MemoryRouter>);

it('shows no library mark unless the setting is on', () => {
  show('/');
  expect(screen.queryByRole('img', { name: 'In library' })).toBeNull();
});
it('marks saved titles outside the library', () => {
  bridge.marked = true;
  show('/');
  expect(screen.getByRole('img', { name: 'In library' })).toBeInTheDocument();
});
it('does not mark posters inside the library', () => {
  bridge.marked = true;
  show('/library');
  expect(screen.queryByRole('img', { name: 'In library' })).toBeNull();
});
