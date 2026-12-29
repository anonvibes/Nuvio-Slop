import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';

// The body placeholder shows before the React bundle mounts. Keep it in dev so a
// slow first paint is diagnosable, but never ship it in a release build.
const startupPlaceholder: Plugin = {
  name: 'nuvio-startup-placeholder',
  transformIndexHtml: {
    order: 'pre',
    handler: (html, ctx) => html.replace('__NUVIO_STARTUP_MESSAGE__', ctx.server ? 'Starting Nuvio…' : ''),
  },
};

export default defineConfig({
  plugins: [react(), startupPlaceholder],
  clearScreen: false,
  server: { strictPort: true },
  test: {
    environment: 'jsdom',
    setupFiles: './src/testSetup.ts',
    // Loading jsdom takes seconds, a fresh page takes milliseconds. This loads it once per worker and still gives
    // every test file its own page and its own copy of the app's modules.
    pool: 'vmThreads',
    // In this mode one long-list test takes 2 seconds on a quiet laptop but 5 to 7 on a busy one. The default limit is 5.
    testTimeout: 15_000,
  },
});
