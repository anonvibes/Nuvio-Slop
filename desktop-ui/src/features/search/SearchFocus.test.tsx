import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { SearchPage } from './SearchPage';
import { TabActivity } from '../../navigation/tabActivity';
import { MemoryRouter } from 'react-router-dom';

vi.mock('../../bridge', () => ({
  useSelector: (select: (state: unknown) => unknown) => select({ search: { query: '', shelves: [], loading: false }, discover: null, addons: [], searchHistory: null, session: { activeProfile: 1 } }),
  useFeatureSnapshot: () => undefined,
  refreshFeature: () => Promise.resolve(), call: () => Promise.resolve(), actions: { searchClear: () => Promise.resolve() },
}));
vi.mock('./RandomPick', () => ({ RandomPick: () => null }));
afterEach(() => { cleanup(); delete document.documentElement.dataset.input; });

const page = (active: boolean) => <MemoryRouter><TabActivity value={active}><SearchPage /></TabActivity></MemoryRouter>;
const field = () => screen.getByRole('searchbox', { name: 'Search movies and shows' });

it('puts the cursor in the field when the Search tab opens', () => {
  const view = render(page(false));
  expect(field()).not.toHaveFocus();
  view.rerender(page(true));
  expect(field()).toHaveFocus();
});
it('leaves the field alone for a controller', () => {
  document.documentElement.dataset.input = 'gamepad';
  render(page(true));
  expect(field()).not.toHaveFocus();
});
