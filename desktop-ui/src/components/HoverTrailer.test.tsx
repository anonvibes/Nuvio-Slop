import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react';
import { HoverTrailer, VOLUME_FADE_IN_MS, releaseTrailerOwner, takeTrailerOwner } from './HoverTrailer';

beforeEach(() => {
  vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue();
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {});
});
afterEach(() => { cleanup(); releaseTrailerOwner('a'); releaseTrailerOwner('b'); vi.restoreAllMocks(); });

const bridge = vi.hoisted(() => ({ call: vi.fn(async (..._: unknown[]): Promise<{ videoUrl: string | null; audioUrl: string | null }> => ({ videoUrl: 'https://example.test/trailer.mp4', audioUrl: null })) }));
vi.mock('../bridge', () => ({ call: (...args: unknown[]) => bridge.call(...args) }));

describe('HoverTrailer ownership and lifecycle', () => {
  it('plays separate audio when sound is enabled and synchronizes seeks and teardown', async () => {
    bridge.call.mockResolvedValueOnce({ videoUrl: 'https://example.test/video.mp4', audioUrl: 'https://example.test/audio.m4a' });
    render(<HoverTrailer ownerId="a" type="movie" id="separate" soundEnabled startSeconds={2} onReady={() => {}} onDone={() => {}} />);
    await act(async () => {});
    const video = document.querySelector('video')!;
    const audio = document.querySelector('audio')!;
    expect(audio.src).toBe('https://example.test/audio.m4a');
    expect(audio.muted).toBe(false);
    expect(vi.mocked(HTMLMediaElement.prototype.play).mock.contexts).toContain(audio);
    video.currentTime = 15;
    fireEvent.timeUpdate(video);
    expect(audio.currentTime).toBe(15);
    const pause = vi.spyOn(audio, 'pause');
    takeTrailerOwner('b');
    expect(pause).toHaveBeenCalled();
  });
  it('resolves through the backend extraction path and mounts video', async () => {
    const onDone = vi.fn();
    render(<HoverTrailer ownerId="a" type="movie" id="m1" soundEnabled={false} startSeconds={2} onReady={() => {}} onDone={onDone} />);
    await act(async () => {});
    expect(bridge.call).toHaveBeenCalledWith('trailers.resolveHover', { type: 'movie', id: 'm1' });
    expect(document.querySelector('video.hover-trailer')?.getAttribute('src')).toBe('https://example.test/trailer.mp4');
    expect(onDone).not.toHaveBeenCalled();
  });

  it('falls back to artwork when extraction yields nothing', async () => {
    bridge.call.mockResolvedValueOnce({ videoUrl: null, audioUrl: null });
    const onDone = vi.fn();
    render(<HoverTrailer ownerId="a" type="movie" id="m2" soundEnabled={false} startSeconds={0} onReady={() => {}} onDone={onDone} />);
    await act(async () => {});
    expect(document.querySelector('video.hover-trailer')).toBeNull();
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('falls back when extraction fails', async () => {
    bridge.call.mockRejectedValueOnce(new Error('offline'));
    const onDone = vi.fn();
    render(<HoverTrailer ownerId="a" type="movie" id="m3" soundEnabled={false} startSeconds={0} onReady={() => {}} onDone={onDone} />);
    await act(async () => {});
    expect(document.querySelector('video.hover-trailer')).toBeNull();
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('lets a new preview take ownership and stops the previous one', async () => {
    const firstDone = vi.fn();
    render(<HoverTrailer ownerId="a" type="movie" id="m1" soundEnabled={false} startSeconds={0} onReady={() => {}} onDone={firstDone} />);
    await act(async () => {});
    expect(document.querySelector('video.hover-trailer')).not.toBeNull();
    takeTrailerOwner('b');
    expect(firstDone).toHaveBeenCalled();
  });

  it('tears down on unmount without starting hidden players', async () => {
    const onDone = vi.fn();
    const view = render(<HoverTrailer ownerId="a" type="movie" id="m1" soundEnabled={false} startSeconds={0} onReady={() => {}} onDone={onDone} />);
    await act(async () => {});
    view.unmount();
    takeTrailerOwner('b');
    // Unmounted instance already released; no late callbacks fire.
    expect(onDone).toHaveBeenCalledTimes(0);
  });

  it('ends back at artwork when playback finishes or errors', async () => {
    const onDone = vi.fn();
    render(<HoverTrailer ownerId="a" type="movie" id="m1" soundEnabled={false} startSeconds={0} onReady={() => {}} onDone={onDone} />);
    await act(async () => {});
    const video = document.querySelector('video.hover-trailer')!;
    fireEvent(video, new Event('ended'));
    expect(onDone).toHaveBeenCalledTimes(1);
  });
});

describe('HoverTrailer connection release', () => {
  it('drops the video and audio sources on unmount so the downloads stop', async () => {
    bridge.call.mockResolvedValueOnce({ videoUrl: 'https://example.test/video.mp4', audioUrl: 'https://example.test/audio.m4a' });
    const view = render(<HoverTrailer ownerId="a" type="movie" id="release" soundEnabled={false} startSeconds={0} onReady={() => {}} onDone={() => {}} />);
    await act(async () => {});
    const video = document.querySelector('video')!;
    const audio = document.querySelector('audio')!;
    const load = vi.mocked(HTMLMediaElement.prototype.load);
    load.mockClear();
    view.unmount();
    expect(video.hasAttribute('src')).toBe(false);
    expect(audio.hasAttribute('src')).toBe(false);
    expect(load.mock.contexts).toEqual(expect.arrayContaining([video, audio]));
  });
});

function state(el: HTMLMediaElement, values: { paused: boolean; readyState: number }) {
  Object.defineProperty(el, 'paused', { value: values.paused, configurable: true });
  Object.defineProperty(el, 'readyState', { value: values.readyState, configurable: true });
}

describe('HoverTrailer volume fade-in', () => {
  it('eases the sound in from silence each time playback starts', async () => {
    let now = 1000;
    vi.spyOn(performance, 'now').mockImplementation(() => now);
    const frames: FrameRequestCallback[] = [];
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => { frames.push(callback); return frames.length; });
    vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => {});
    render(<HoverTrailer ownerId="o2" type="movie" id="tt2" soundEnabled startSeconds={0} onReady={() => {}} onDone={() => {}}
      prefetched={{ videoUrl: 'https://v/b.mp4', audioUrl: 'https://v/b.m4a' }} />);
    const video = await waitFor(() => { const el = document.querySelector('video'); if (!el) throw new Error('no video'); return el; });
    const audio = document.querySelector('audio')!;
    video.volume = 1;
    audio.volume = 1;
    frames.length = 0;
    fireEvent.playing(video);
    expect(video.volume).toBe(0);
    expect(audio.volume).toBe(0);
    now = 1000 + VOLUME_FADE_IN_MS / 2;
    frames.at(-1)!(now);
    expect(audio.volume).toBeGreaterThan(0);
    expect(audio.volume).toBeLessThan(1);
    now = 1000 + VOLUME_FADE_IN_MS;
    frames.at(-1)!(now);
    expect(video.volume).toBe(1);
    expect(audio.volume).toBe(1);
  });
});

describe('HoverTrailer audio sync', () => {
  it('does not start the separate audio while the video is still buffering, then starts it once the video plays', async () => {
    render(<HoverTrailer ownerId="o1" type="movie" id="tt1" soundEnabled startSeconds={0} onReady={() => {}} onDone={() => {}}
      prefetched={{ videoUrl: 'https://v/a.mp4', audioUrl: 'https://v/a.m4a' }} />);
    const video = await waitFor(() => { const el = document.querySelector('video'); if (!el) throw new Error('no video'); return el; });
    const audio = document.querySelector('audio')!;
    // play() was called (paused=false) but no frames yet.
    state(video, { paused: false, readyState: 0 });
    state(audio, { paused: true, readyState: 1 });
    const play = vi.mocked(HTMLMediaElement.prototype.play);
    await waitFor(() => expect(play).toHaveBeenCalled());
    play.mockClear();
    fireEvent.loadedMetadata(audio);
    expect(play).not.toHaveBeenCalled();
    // Frames arrive: the video really plays and the audio joins it.
    state(video, { paused: false, readyState: 4 });
    fireEvent.playing(video);
    await waitFor(() => expect(play).toHaveBeenCalled());
  });
});
