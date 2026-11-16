// Vite builds the frontend into dist/, which the Rust build embeds (docs/design/app.md §5.3); vitest runs the
// frontend tests in jsdom (§6.3). The tests read the Rust insta snapshots from crates/caster-app/tests/snapshots/,
// so in test mode only the dev server may read the repository above app/.
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { svelteTesting } from '@testing-library/svelte/vite';

export default defineConfig(({ mode }) => ({
  plugins: [svelte(), svelteTesting()],
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    fs: mode === 'test' ? { allow: ['..'] } : undefined,
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    // No inline assets: everything is a file served from the app's own origin (CSP `'self'`).
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    sourcemap: false,
  },
  test: {
    environment: 'jsdom',
    include: ['test/**/*.test.ts'],
  },
}));
