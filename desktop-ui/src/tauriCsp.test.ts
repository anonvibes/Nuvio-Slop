import { expect, it } from 'vitest';
import config from '../src-tauri/tauri.conf.json';

// Home media servers and the backend's own Plex picture address are plain http.
it('lets pictures load over http', () => {
  for (const policy of [config.app.security.csp, config.app.security.devCsp]) {
    const images = policy.split(';').find(rule => rule.trim().startsWith('img-src'))!;
    expect(images.trim().split(' ')).toContain('http:');
  }
});
