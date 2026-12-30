import { afterEach, expect, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';

const controls = readFileSync('../composeApp/src/desktopMain/resources/player-ui/controls.js', 'utf8');
const slice = (from, to) => controls.slice(controls.indexOf(from), controls.indexOf(to, controls.indexOf(from)));
afterEach(() => vi.useRealTimers());

function timeLabel(speed = '1x', template = 'Ends {time}') {
  const source = slice('let endClockFormatter =', 'const setText =');
  return new Function('speed', 'template', `
    const state = { playbackSpeedLabel: speed, timeEndsAtTemplate: template };
    let timeLabelMode = 'total', text = '';
    const timeLabel = {};
    const setTextContent = (_, value) => { text = value; };
    const formatTime = ms => String(Math.floor(ms / 1000));
    ${source}
    return (mode, position, duration) => { timeLabelMode = mode; renderTimeLabel(position, duration); return text; };
  `)(speed, template);
}

it('shows when playback ends, allowing for the playback speed', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2030, 0, 1, 20, 0, 0));
  const clock = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
  const render = timeLabel('2x');
  expect(render('total', 0, 3600000)).toBe('0 / 3600');
  expect(render('ends', 0, 3600000)).toBe(`Ends ${clock.format(new Date(2030, 0, 1, 20, 30, 0))}`);
  expect(render('ends', 0, 0)).toBe('0 / 0');
  expect(timeLabel('1x', 'Until {time}')('ends', 0, 3600000)).toBe(`Until ${clock.format(new Date(2030, 0, 1, 21, 0, 0))}`);
});

it('sends the chosen sleep timer and the stop-after-episode toggle', () => {
  const source = slice('const sleepTimerChoices =', 'const renderSpeedOptionList =');
  const list = document.createElement('div');
  const send = vi.fn();
  new Function('sleepOptionList', 'send', `
    const state = { sleepTimerOption: '30' };
    const sleepPanelTitle = null;
    const closePlayerModal = () => {};
    const buildCheckIcon = () => document.createElement('i');
    ${source}
    renderSleepOptionList();
  `)(list, send);
  expect(list.querySelector('.selected').textContent).toBe('30 minutes');
  list.children[1].click();
  list.lastElementChild.click();
  expect(send.mock.calls).toEqual([['sleepTimerOption', 15], ['toggleStopAfterEpisode', 0]]);
});

it('keeps live stats polling only while the Stream info panel is open', () => {
  vi.useFakeTimers();
  const send = vi.fn();
  const panel = new Function('window', 'send', `
    let activeModal = 'streamInfo';
    ${slice('let streamInfoLiveTimer =', 'const renderChaptersModal =')}
    return { start: startStreamInfoLive, close: () => { activeModal = null; } };
  `)(window, send);
  panel.start();
  vi.advanceTimersByTime(2000);
  panel.close();
  vi.advanceTimersByTime(5000);
  expect(send.mock.calls.map(call => call[0])).toEqual(['streamInfoAlive', 'streamInfoAlive', 'streamInfoClosed']);
});

it('keeps the skip button up for 10 seconds when system animations are off', () => {
  vi.useFakeTimers();
  const source = slice('const startSkipPromptAutoHide =', 'const syncSkipPromptPlacement =');
  const render = vi.fn();
  new Function('window', 'renderNativePlaybackPrompts', `
    const prefersReducedMotion = true;
    const skipPromptProgress = { style: {} };
    let skipPromptAutoHideActive = false, skipPromptAutoHidden = false, skipPromptAutoHideTimer = 0;
    ${source}
    startSkipPromptAutoHide();
  `)(window, render);
  vi.advanceTimersByTime(9999);
  expect(render).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect(render).toHaveBeenCalled();
});
