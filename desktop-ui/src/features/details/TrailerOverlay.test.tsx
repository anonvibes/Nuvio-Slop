import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { TrailerOverlay } from './TrailerOverlay';

const bridge = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock('../../bridge', () => ({ call: bridge.call }));

const url = 'https://www.youtube.com/watch?v=abc';

describe('TrailerOverlay', () => {
  beforeEach(() => {
    bridge.call.mockReset();
    vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined);
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {});
  });

  afterEach(cleanup);

  it('plays the resolved trailer inside the app', async () => {
    bridge.call.mockResolvedValue({ videoUrl: 'https://media.example/video', audioUrl: null });
    const unplayable = vi.fn();
    render(<TrailerOverlay url={url} title="Teaser" onClose={() => {}} onUnplayable={unplayable} />);
    await waitFor(() => expect(document.querySelector('video')?.getAttribute('src')).toBe('https://media.example/video'));
    expect(bridge.call).toHaveBeenCalledWith('trailers.resolve', { url });
    expect(unplayable).not.toHaveBeenCalled();
  });

  it('hands over to YouTube when the trailer cannot be resolved', async () => {
    bridge.call.mockResolvedValue({ videoUrl: null, audioUrl: null });
    const unplayable = vi.fn();
    render(<TrailerOverlay url={url} title="Teaser" onClose={() => {}} onUnplayable={unplayable} />);
    await waitFor(() => expect(unplayable).toHaveBeenCalled());
  });

  it('closes from its button', () => {
    bridge.call.mockReturnValue(new Promise(() => {}));
    const close = vi.fn();
    render(<TrailerOverlay url={url} title="Teaser" onClose={close} onUnplayable={() => {}} />);
    fireEvent.click(screen.getByRole('button', { name: 'Close trailer' }));
    expect(close).toHaveBeenCalled();
  });
});
