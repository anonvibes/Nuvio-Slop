import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { PlaybackSettingsPage } from './ExtendedSettings';

const bridge = vi.hoisted(() => ({ call: vi.fn().mockResolvedValue({}), settings: {} as Record<string, unknown> }));
vi.mock('../../bridge', () => ({
  call: (...args: unknown[]) => bridge.call(...args),
  refreshFeature: vi.fn().mockResolvedValue({}),
  useFeatureSnapshot: (topic: string) => topic === 'playbackSettings' ? bridge.settings : undefined,
  useSelector: (select: (state: any) => unknown) => select({ addons: [] }),
}));
vi.mock('./SkipSegmentSettings', () => ({ SkipSegmentSettings: () => null }));
vi.mock('./SubtitleAutoSyncSettings', () => ({ SubtitleAutoSyncSettings: () => null }));
afterEach(cleanup);

it('turns the external player on and lets another program be chosen', async () => {
  bridge.settings = {
    externalPlayerSupported: true, externalPlayerEnabled: false, externalPlayerId: 'vlc', externalPlayers: [{ id: 'vlc', name: 'VLC', supportsPlaybackOptions: true }],
    availableLanguages: [], subtitleStyle: { textColor: '#FFFFFFFF', backgroundColor: '#00000000', outlineColor: '#FF000000', outlineEnabled: false, fontSizeSp: 18, bottomOffset: 20 },
    streamAutoPlayMode: 'MANUAL', streamAutoPlaySelectedAddons: [], streamAutoPlaySelectedPlugins: [], decoderPriority: 1, nextEpisodeThresholdMode: 'PERCENTAGE',
  };
  render(<MemoryRouter><PlaybackSettingsPage /></MemoryRouter>);
  expect(screen.getByRole('checkbox', { name: 'Use an external player' })).not.toBeChecked();
  fireEvent.click(screen.getByRole('checkbox', { name: 'Use an external player' }));
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('playbackSettings.set', { key: 'externalPlayerEnabled', value: true }));
  fireEvent.click(screen.getByRole('button', { name: /Choose another program/ }));
  await waitFor(() => expect(bridge.call).toHaveBeenCalledWith('playbackSettings.chooseExternalPlayer', {}));
});
