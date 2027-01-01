import { expect, it } from 'vitest';
import { launchDuration } from './LaunchAnimation';

it('stretches the opening animation to the last load time, within limits', () => {
  expect(launchDuration(NaN)).toBe(1200);
  expect(launchDuration(200)).toBe(1200);
  expect(launchDuration(2500)).toBe(2500);
  expect(launchDuration(60_000)).toBe(3500);
});
