import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { AudioSyncSettings, type AudioSyncPreferences } from './AudioSyncSettings';

afterEach(cleanup);

const model = { supported: true, sizeMb: 74, downloaded: false, downloading: false, percent: 0, failed: false };
const off: AudioSyncPreferences = { enabled: false, samplingMode: 'LOW', model };

it('needs auto sync, and shows the other controls only once switched on', () => {
  const onChange = vi.fn();
  const { rerender } = render(<AudioSyncSettings preferences={off} autoSyncEnabled={false} onChange={onChange} onModel={vi.fn()} />);
  expect(screen.getByLabelText('Sync subtitles to the audio')).toBeDisabled();
  expect(screen.queryByLabelText('Audio sampling')).toBeNull();
  rerender(<AudioSyncSettings preferences={off} autoSyncEnabled onChange={onChange} onModel={vi.fn()} />);
  expect(screen.queryByLabelText('Download speech model')).toBeNull();
  fireEvent.click(screen.getByLabelText('Sync subtitles to the audio'));
  expect(onChange).toHaveBeenLastCalledWith('audioSyncEnabled', true);
  rerender(<AudioSyncSettings preferences={{ ...off, enabled: true }} autoSyncEnabled onChange={onChange} onModel={vi.fn()} />);
  fireEvent.click(screen.getByLabelText('Audio sampling'));
  expect(onChange).toHaveBeenLastCalledWith('audioSyncSamplingMode', 'HIGH');
});

it('downloads, cancels and deletes the speech model', () => {
  const onModel = vi.fn();
  const view = (changes: Partial<typeof model>, enabled = true) =>
    <AudioSyncSettings preferences={{ ...off, enabled, model: { ...model, ...changes } }} autoSyncEnabled onChange={vi.fn()} onModel={onModel} />;
  const { rerender } = render(view({ failed: true }));
  expect(screen.getByRole('status')).toHaveTextContent('The download failed');
  fireEvent.click(screen.getByLabelText('Download speech model'));
  expect(onModel).toHaveBeenLastCalledWith('download');
  rerender(view({ downloading: true, percent: 42 }));
  expect(screen.getByRole('status')).toHaveTextContent('Downloading… 42%');
  fireEvent.click(screen.getByLabelText('Cancel speech model'));
  expect(onModel).toHaveBeenLastCalledWith('cancel');
  // Still removable after the switch is turned off again.
  rerender(view({ downloaded: true }, false));
  fireEvent.click(screen.getByLabelText('Delete speech model'));
  expect(onModel).toHaveBeenLastCalledWith('delete');
});
