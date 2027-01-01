import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, useLocation, useNavigationType } from 'react-router-dom';
import { Poster } from './Poster';

const bridge = vi.hoisted(() => ({ listKeys: undefined as string[] | undefined }));
const movie = { id: 'tmdb:1', type: 'movie', name: 'Movie', poster: 'poster.jpg', background: null, logo: null, description: '', releaseInfo: '2026', rating: null, genres: [] };
vi.mock('../bridge', () => ({
  useSelector: (select: (state: any) => unknown) => select({ library: { items: [{ ...movie, listKeys: bridge.listKeys }] } }),
  useFeatureSnapshot: (topic: string) => topic === 'appearance' ? { posters: { pattern: '', activeScreens: [] }, cardStyle: { widthDp: 126, heightDp: 189, cornerRadiusDp: 12, showLibraryBadge: true, hoverPreviewEnabled: true, hoverPreviewOpenDelayMillis: 100 } } : undefined,
  call: vi.fn(), refreshFeature: vi.fn(), actions: {},
}));

beforeEach(() => { bridge.listKeys = undefined; vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} })); });
afterEach(() => { cleanup(); vi.useRealTimers(); vi.unstubAllGlobals(); delete document.documentElement.dataset.input; });
function Where() { return <output>{useNavigationType()} {useLocation().pathname}</output>; }
const show = (path = '/') => render(<MemoryRouter initialEntries={[path]}><Poster item={movie} /><Where /></MemoryRouter>);

it('does not mark a title that was dropped on Simkl', () => {
  bridge.listKeys = ['simkl:status:dropped'];
  show();
  expect(screen.queryByRole('img', { name: 'In library' })).toBeNull();
});
it('does not add a second history entry for the title already on screen', () => {
  show('/details/movie/tmdb%3A1');
  fireEvent.click(screen.getByRole('button', { name: 'Open Movie' }));
  expect(screen.getByRole('status')).toHaveTextContent('POP');
});
it('opens no hover preview while a controller is in use', () => {
  vi.useFakeTimers();
  document.documentElement.dataset.input = 'gamepad';
  show();
  fireEvent.mouseEnter(screen.getByRole('button', { name: 'Open Movie' }));
  act(() => { vi.advanceTimersByTime(500); });
  expect(document.querySelector('.poster-preview')).toBeNull();
});
