import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { ProfileChooser } from './ProfileChooser';

const bridge = vi.hoisted(() => ({ session: {} as any }));
vi.mock('../../bridge', () => ({ useSelector: (select: any) => select({ session: bridge.session }), actions: {}, useFeatureSnapshot: () => undefined, getSnapshot: () => ({ session: bridge.session }), whenSignedIn: async () => {} }));
vi.mock('./profileStore', () => ({ useProfiles: () => ({ snapshot: undefined, refresh: async () => {} }) }));
vi.mock('./PinDialogs', () => ({ ProfileUnlockDialog: () => null }));
afterEach(cleanup);

function chooser(status: string) {
  bridge.session = { status, activeProfile: null, profiles: [] };
  render(<MemoryRouter><ProfileChooser /></MemoryRouter>);
}

it('lets a new account with no profiles add the first one', () => {
  chooser('signedIn');
  expect(screen.getByRole('link', { name: 'Add Profile' })).toHaveAttribute('href', '/profiles/new');
});
it('does not offer Add Profile before sign-in has finished', () => {
  chooser('loading');
  expect(screen.queryByRole('link', { name: 'Add Profile' })).not.toBeInTheDocument();
});
