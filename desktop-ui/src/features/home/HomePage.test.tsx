import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { HomePage } from './HomePage';
import { HomeVisibility } from './homeVisibility';
import { memo } from 'react';
import { images, ProbeImage } from '../../testImages';

const bridge = vi.hoisted(() => ({
  state: { session: { activeProfile: 1 }, home: { shelves: [] as any[], hero: [] as any[], loading: false } },
  extras: undefined as unknown,
  refresh: vi.fn(),
  collectionsRender: vi.fn(),
}));
vi.mock('../../bridge', () => ({
  useSelector: (select: (state: unknown) => unknown) => select(bridge.state),
  useFeatureSnapshot: (topic: string) => topic === 'homeExtras' ? bridge.extras : undefined,
  refreshFeature: (...args: unknown[]) => bridge.refresh(...args),
  actions: {}, call: vi.fn(),
}));
vi.mock('../collections/CollectionsPages', () => ({ HomeCollections: () => { bridge.collectionsRender(); return null; } }));

const item = {
  parentMetaId: 'movie-1', parentMetaType: 'movie', videoId: 'movie-1',
  title: 'Saved movie', subtitle: '', resumePositionMs: 10_000, durationMs: 100_000,
  progressFraction: .1,
};
function snapshot(items: typeof item[], loading = false) {
  return { loading, continueWatching: items, upcoming: [], preferences: { isVisible: true, style: 'LANDSCAPE', sortMode: 'LAST_WATCHED' } };
}
let resolveSnapshot: (value: unknown) => void;
let rejectSnapshot: (reason: Error) => void;
const originalImage = globalThis.Image;
beforeEach(() => {
  bridge.extras = undefined;
  bridge.state.home = { shelves: [], hero: [], loading: false };
  bridge.state.session.activeProfile = 1;
  const pending = new Promise((resolve, reject) => { resolveSnapshot = resolve; rejectSnapshot = reject; });
  bridge.refresh.mockImplementation((_: string, method: string) => {
    if (method === 'home.extras.snapshot') return pending;
    // Next Up can still be fetching when local progress becomes displayable.
    if (method === 'home.extras.refresh') return new Promise(() => {});
    return Promise.resolve();
  });
});
afterEach(() => { cleanup(); vi.clearAllMocks(); vi.useRealTimers(); globalThis.Image = originalImage; });

describe('Continue Watching snapshot loading', () => {
  it('hides retained Home without rendering its content again', () => {
    const RetainedHome = memo(HomePage);
    const page = (visible: boolean) => <MemoryRouter><HomeVisibility value={visible}><RetainedHome /></HomeVisibility></MemoryRouter>;
    const view = render(page(true));
    bridge.collectionsRender.mockClear();
    view.rerender(page(false));
    expect(screen.queryByRole('button', { name: 'Enter fullscreen' })).toBeNull();
    view.rerender(page(true));
    expect(screen.getByRole('button', { name: 'Enter fullscreen' })).toBeVisible();
    expect(bridge.collectionsRender).not.toHaveBeenCalled();
  });
  it('keeps the fullscreen control outside scrolling Home content and hides it on other routes', () => {
    const page = (visible: boolean) => <MemoryRouter><HomeVisibility value={visible}><HomePage /></HomeVisibility></MemoryRouter>;
    const view = render(page(true));
    const control = screen.getByRole('button', { name: 'Enter fullscreen' });
    expect(control.parentElement).toBe(document.body);
    expect(view.container.querySelector('.fullscreen-toggle')).toBeNull();
    view.rerender(page(false));
    expect(screen.queryByRole('button', { name: 'Enter fullscreen' })).not.toBeInTheDocument();
    view.rerender(page(true));
    expect(screen.getByRole('button', { name: 'Enter fullscreen' })).toBeVisible();
  });

  it('restores the saved Home scroll without recording another screen or restarting requests', () => {
    bridge.state.session.activeProfile = 7915;
    const page = (visible: boolean) => <MemoryRouter><main className="main-area"><HomeVisibility value={visible}><div style={{ display: visible ? 'contents' : 'none' }}><HomePage /></div></HomeVisibility></main></MemoryRouter>;
    const view = render(page(true));
    const main = view.container.querySelector<HTMLElement>('.main-area')!;
    main.scrollTop = 740;
    fireEvent.scroll(main);
    view.rerender(page(false));
    main.scrollTop = 25;
    fireEvent.scroll(main);
    view.rerender(page(true));
    expect(main.scrollTop).toBe(740);
    expect(bridge.refresh.mock.calls.filter(([,method]) => method === 'home.extras.snapshot')).toHaveLength(1);
    bridge.state.session.activeProfile = 7916;
    view.rerender(page(true));
    expect(main.scrollTop).toBe(0);
  });
  it('does not substitute unselected shelf titles for an empty Kotlin hero', () => {
    bridge.state.home.shelves = [{ key: 'unselected', items: [{ id: 'movie', type: 'movie', name: 'Unselected title', genres: [] }] }];
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(screen.queryByRole('region', { name: 'Featured titles' })).toBeNull();
  });

  it('keeps a hero shimmer while a profile switch streams shelves before the featured hero', () => {
    bridge.state.home = { loading: true, shelves: [{ key: 'kids', title: 'KidsScreen Family - Movies', items: [{ id: 'movie', type: 'movie', name: 'Movie', genres: [] }] }], hero: [] };
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(document.querySelector('.home-loading-hero')).not.toBeNull();
  });

  it('drops the hero shimmer once loading settles without a featured hero', () => {
    bridge.state.home = { loading: false, shelves: [{ key: 'kids', title: 'KidsScreen Family - Movies', items: [{ id: 'movie', type: 'movie', name: 'Movie', genres: [] }] }], hero: [] };
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(document.querySelector('.home-loading-hero')).toBeNull();
  });

  it('initializes featured layout on first mount before any tab switch or resize', () => {
    const view = render(<MemoryRouter><HomePage /></MemoryRouter>);
    const home = view.container.querySelector<HTMLElement>('.home-page')!;
    expect(parseFloat(home.style.getPropertyValue('--home-hero-height'))).toBeGreaterThan(0);
    expect(home.style.getPropertyValue('--home-hero-inset')).not.toBe('');
    bridge.state.home.hero = [{ id: 'startup', type: 'movie', name: 'Startup feature', genres: [] }];
    view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Startup feature');
    expect(parseFloat(home.style.getPropertyValue('--home-hero-height'))).toBeGreaterThan(0);
  });
  it('uses the selected Kotlin hero even when it belongs to a hidden catalog', () => {
    bridge.state.home.hero = [{ id: 'movie', type: 'movie', name: 'Selected title', genres: [] }];
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Selected title');
  });
  it('shows shared shimmer cards, then displays local progress without waiting for remote readiness or Next Up', async () => {
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(screen.getByText('Continue Watching').closest('section')).toHaveAttribute('aria-busy', 'true');
    expect(document.querySelectorAll('.home-cw-skeleton .poster-loading-art.poster-loading-shimmer')).toHaveLength(5);

    await act(async () => {
      bridge.extras = snapshot([item], true);
      resolveSnapshot(bridge.extras);
    });
    expect(screen.getByRole('button', { name: 'Resume Saved movie' })).toBeInTheDocument();
    expect(document.querySelector('.home-cw-skeleton')).toBeNull();
  });

  it('collapses after an empty local snapshot even if remote synchronization has not completed', async () => {
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => {
      bridge.extras = snapshot([], true);
      resolveSnapshot(bridge.extras);
    });
    expect(screen.queryByText('Continue Watching')).toBeNull();
  });

  it('does not leave perpetual placeholders if the snapshot request fails', async () => {
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => { rejectSnapshot(new Error('Bridge unavailable')); });
    expect(document.querySelector('.home-cw-skeleton')).toBeNull();
  });

  describe('hero pager', () => {
    const heroes = [
      { id: 'one', type: 'movie', name: 'First feature', background: null, logo: null, genres: [], description: '' },
      { id: 'two', type: 'movie', name: 'Second feature', background: null, logo: null, genres: [], description: '' },
    ];
    it('shows the first catalog preview immediately and keeps its title stable as loading settles', () => {
      bridge.state.session.activeProfile = 9201;
      bridge.state.home = { shelves: [], loading: true, hero: [heroes[1]] };
      const view = render(<MemoryRouter><HomePage /></MemoryRouter>);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
      expect(document.querySelector('.home-loading-hero')).toBeNull();
      bridge.state.home = { shelves: [], loading: true, hero: [...heroes].reverse() };
      view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
      expect(document.querySelector('.home-loading-hero')).toBeNull();
      bridge.state.home = { shelves: [], loading: false, hero: heroes };
      view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
      bridge.state.home = { shelves: [], loading: true, hero: [...heroes].reverse() };
      view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
    });

    it('enriches the pinned hero while catalogs load and clears it on profile changes', () => {
      bridge.state.session.activeProfile = 9240;
      bridge.state.home = { shelves: [], loading: true, hero: [heroes[0]] };
      const view = render(<MemoryRouter><HomePage /></MemoryRouter>);
      bridge.state.home = { shelves: [], loading: true, hero: [{ ...heroes[0], runtime: '120 min', rating: '8.2', externalRatings: [{ source: 'tmdb', value: 85 }] }] };
      view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
      const featured = screen.getByRole('region', { name: 'Featured titles' });
      expect(featured).toHaveTextContent('First feature');
      expect(featured).toHaveTextContent('120 min');
      expect(featured).toHaveTextContent('8.2');
      expect(featured.querySelector('img[alt="IMDb"]')).toHaveAttribute('src', '/images/ratings/imdb.png');
      expect(featured).toHaveTextContent('tmdb 85');
      bridge.state.session.activeProfile = 9241;
      bridge.state.home = { shelves: [], loading: true, hero: [] };
      view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
      expect(screen.queryByText('120 min')).toBeNull();
    });

    const pointer = (node: HTMLElement, type: 'pointerdown' | 'pointermove' | 'pointerup', clientX: number) =>
      fireEvent(node, new MouseEvent(type, { bubbles: true, clientX, button: 0 }));

    it('starts each automatic interval after its background loads and decodes', async () => {
      vi.useFakeTimers();
      images.length = 0;
      vi.stubGlobal('Image', ProbeImage);
      const probes = images as ProbeImage[];
      bridge.state.session.activeProfile = 9201;
      bridge.state.home.hero = heroes.map(hero => ({ ...hero, background: `https://example.invalid/${hero.id}.jpg` }));
      render(<MemoryRouter><HomePage /></MemoryRouter>);
      const currentTitle = () => screen.getByRole('region', { name: 'Featured titles' });
      await act(async () => vi.advanceTimersByTime(20_000));
      expect(currentTitle()).toHaveTextContent('First feature');
      const firstImage = probes.find(image => image.onload && image.src.endsWith('/one.jpg'))!;
      act(() => firstImage.onload!());
      await act(async () => vi.advanceTimersByTime(10_000));
      expect(currentTitle()).toHaveTextContent('First feature');
      await act(async () => firstImage.resolve());
      await act(async () => vi.advanceTimersByTime(7_999));
      expect(currentTitle()).toHaveTextContent('First feature');
      await act(async () => vi.advanceTimersByTime(1));
      expect(currentTitle()).toHaveTextContent('Second feature');
      await act(async () => vi.advanceTimersByTime(20_000));
      expect(currentTitle()).toHaveTextContent('Second feature');
      const secondImage = probes.find(image => image.onload && image.src.endsWith('/two.jpg'))!;
      act(() => secondImage.onload!());
      await act(async () => secondImage.resolve());
      await act(async () => vi.advanceTimersByTime(8_000));
      expect(currentTitle()).toHaveTextContent('First feature');
    });

    it('gives a replacement title a fresh interval even when the hero count stays the same', async () => {
      vi.useFakeTimers();
      bridge.state.session.activeProfile = 9202;
      bridge.state.home.hero = heroes;
      const view = render(<MemoryRouter><HomePage /></MemoryRouter>);
      await act(async () => vi.advanceTimersByTime(7_000));
      bridge.state.home.hero = [{ ...heroes[0], id: 'replacement', name: 'Replacement feature' }, heroes[1]];
      view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
      await act(async () => vi.advanceTimersByTime(1_000));
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Replacement feature');
      await act(async () => vi.advanceTimersByTime(7_000));
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
    });

    it('advances on a long drag and snaps back on a short one', () => {
      bridge.state.session.activeProfile = 9101;
      bridge.state.home.hero = heroes;
      render(<MemoryRouter><HomePage /></MemoryRouter>);
      const hero = screen.getByRole('region', { name: 'Featured titles' });
      expect(hero).toHaveTextContent('First feature');
      pointer(hero, 'pointerdown', 300);
      pointer(hero, 'pointermove', 100);
      pointer(hero, 'pointerup', 100);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
      const settled = screen.getByRole('region', { name: 'Featured titles' });
      pointer(settled, 'pointerdown', 300);
      pointer(settled, 'pointermove', 290);
      pointer(settled, 'pointerup', 290);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
    });

    it('does not open details when a drag settles into a page change', () => {
      bridge.state.session.activeProfile = 9102;
      bridge.state.home.hero = heroes;
      const Address = () => <output data-testid="address">{useLocation().pathname}</output>;
      render(<MemoryRouter><HomePage /><Address /></MemoryRouter>);
      const hero = screen.getByRole('region', { name: 'Featured titles' });
      pointer(hero, 'pointerdown', 300);
      pointer(hero, 'pointermove', 100);
      pointer(hero, 'pointerup', 100);
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
      // The drag replaces the hero copy, so click the button that is there now.
      fireEvent.click(screen.getByRole('button', { name: 'View Details' }));
      expect(screen.getByTestId('address').textContent).toBe('/');
    });

    it('selects a featured title from the indicator dots', () => {
      bridge.state.session.activeProfile = 9103;
      bridge.state.home.hero = heroes;
      render(<MemoryRouter><HomePage /></MemoryRouter>);
      fireEvent.click(screen.getByRole('button', { name: 'Show featured title 2' }));
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('Second feature');
      fireEvent.click(screen.getByRole('button', { name: 'Show featured title 1' }));
      expect(screen.getByRole('region', { name: 'Featured titles' })).toHaveTextContent('First feature');
    });
  });

  it('closes the continue watching actions dialog when an option is chosen', async () => {
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => {
      bridge.extras = snapshot([item]);
      resolveSnapshot(bridge.extras);
    });
    fireEvent.contextMenu(screen.getByRole('button', { name: 'Resume Saved movie' }));
    expect(await screen.findByRole('button', { name: 'Go to details' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Go to details' }));
    expect(screen.queryByRole('button', { name: 'Go to details' })).toBeNull();
  });

  it('passes on a resume point that is only known as a percentage', async () => {
    const Address = () => <output aria-label="address">{useLocation().search}</output>;
    render(<MemoryRouter><HomePage /><Address /></MemoryRouter>);
    await act(async () => {
      bridge.extras = snapshot([{ ...item, resumePositionMs: 0, durationMs: 0, progressFraction: .42 }]);
      resolveSnapshot(bridge.extras);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Resume Saved movie' }));
    expect(screen.getByLabelText('address').textContent).toContain('resumeProgress=0.42');
  });

  it('offers mark as watched only when Kotlin allows it and calls the bridge', async () => {
    const { call } = await import('../../bridge');
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => {
      bridge.extras = snapshot([{ ...item, canMarkWatched: true } as typeof item, { ...item, parentMetaId: 'movie-2', videoId: 'movie-2', title: 'Locked movie', canMarkWatched: false } as typeof item]);
      resolveSnapshot(bridge.extras);
    });
    const allowed = screen.getByRole('button', { name: 'Resume Saved movie' });
    const locked = screen.getByRole('button', { name: 'Resume Locked movie' });
    fireEvent.contextMenu(locked);
    expect(await screen.findByRole('button', { name: 'Go to details' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Mark as watched' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Go to details' }));
    fireEvent.contextMenu(allowed);
    fireEvent.click(await screen.findByRole('button', { name: 'Mark as watched' }));
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('home.continueWatching.markWatched', expect.objectContaining({ parentMetaId: 'movie-1', parentMetaType: 'movie', videoId: 'movie-1' })));
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('keeps a half-watched episode unless a later-watched one produced the Up Next card', async () => {
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    const started = (id: string) => ({ ...item, parentMetaId: id, videoId: id, title: `Started ${id}`, lastUpdatedEpochMs: 100 });
    const next = (id: string, seed: number) => ({ ...item, parentMetaId: id, videoId: `${id}-next`, title: `Next ${id}`, isNextUp: true, lastUpdatedEpochMs: 500, nextUpSeedUpdatedEpochMs: seed });
    await act(async () => {
      bridge.extras = { ...snapshot([started('a'), started('b')]), upcoming: [next('a', 50), next('b', 200)] };
      resolveSnapshot(bridge.extras);
    });
    expect(screen.getByRole('button', { name: 'Resume Started a' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Resume Next a' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Resume Next b' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Resume Started b' })).toBeNull();
  });

  it('plays a saved cloud file instead of opening add-on streams', async () => {
    const { call } = await import('../../bridge');
    vi.mocked(call).mockResolvedValue({});
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => {
      bridge.extras = snapshot([{ ...item, parentMetaType: 'cloud' }]);
      resolveSnapshot(bridge.extras);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Resume Saved movie' }));
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('cloud.play', { itemKey: 'movie-1', videoId: 'movie-1', startFromBeginning: false }));
  });

  it('hides the previous profile progress behind placeholders until the new snapshot settles', async () => {
    const view = render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => {
      bridge.extras = snapshot([item]);
      resolveSnapshot(bridge.extras);
    });
    const nextSnapshot = new Promise(resolve => { resolveSnapshot = resolve; });
    bridge.refresh.mockImplementation(() => nextSnapshot);
    bridge.state.session.activeProfile = 2;
    view.rerender(<MemoryRouter><HomePage /></MemoryRouter>);
    expect(screen.queryByRole('button', { name: 'Resume Saved movie' })).toBeNull();
    expect(document.querySelectorAll('.home-cw-skeleton')).toHaveLength(5);
    await act(async () => {
      bridge.extras = snapshot([]);
      resolveSnapshot(bridge.extras);
    });
    expect(screen.queryByText('Continue Watching')).toBeNull();
  });
});

describe('Continue Watching spoiler blur', () => {
  it('leaves a thumbnail that is only the show artwork unblurred', async () => {
    const next = (id: string, episodeThumbnail: string) => ({ ...item, parentMetaId: id, parentMetaType: 'series', videoId: id, title: id, isNextUp: true, episodeThumbnail, background: 'backdrop.jpg', poster: 'poster.jpg' });
    bridge.extras = { ...snapshot([next('backdrop-show', 'backdrop.jpg'), next('still-show', 'still.jpg')]), preferences: { isVisible: true, style: 'LANDSCAPE', sortMode: 'LAST_WATCHED', blurNextUp: true, useEpisodeThumbnails: true } };
    render(<MemoryRouter><HomePage /></MemoryRouter>);
    await act(async () => resolveSnapshot(bridge.extras));
    const card = (name: string) => screen.getByRole('button', { name: `Resume ${name}` }).closest('article')!;
    expect(card('still-show')).toHaveClass('blur-artwork');
    expect(card('backdrop-show')).not.toHaveClass('blur-artwork');
  });
});
