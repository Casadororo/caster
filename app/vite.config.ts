// Vite builds the frontend into dist/, which the Rust build embeds (docs/design/app.md §5.3); vitest runs the
// frontend tests in jsdom (§6.3). The tests read the Rust insta snapshots from crates/caster-app/tests/snapshots/,
// so in test mode only the dev server may read the repository above app/.
//
// Mode `fixture` (`npm run build:fixture`, §6.5) builds the screenshot page instead: fixture/index.html over the
// fixture IPC, with the dump `caster-app --dump-ipc` wrote (CASTER_FIXTURE_IPC, an absolute path) and everything
// inlined into one HTML file (CASTER_FIXTURE_OUT), which headless Edge opens over file:// with no server.
import { defineConfig, loadEnv, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { svelteTesting } from '@testing-library/svelte/vite';

/** Inlines the entry script and the stylesheets into the HTML page, and drops their files. */
function inlineIntoHtml(): Plugin {
  return {
    name: 'caster-inline-fixture',
    enforce: 'post',
    generateBundle(_options, bundle) {
      const items = Object.values(bundle) as unknown as Array<{
        type: string;
        fileName: string;
        code?: string;
        source?: string | Uint8Array;
      }>;
      const page = items.find((b) => b.type === 'asset' && b.fileName.endsWith('.html'));
      if (!page) return;
      let html = String(page.source);
      for (const item of items) {
        const name = item.fileName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        if (item.type === 'chunk') {
          const tag = new RegExp(`<script[^>]*src="[^"]*${name}"[^>]*></script>`);
          const code = (item.code ?? '').replace(/<\/script/g, '<\\/script');
          html = html.replace(tag, () => `<script type="module">${code}</script>`);
          delete bundle[item.fileName];
        } else if (item.fileName.endsWith('.css')) {
          const tag = new RegExp(`<link[^>]*href="[^"]*${name}"[^>]*>`);
          html = html.replace(tag, () => `<style>${String(item.source)}</style>`);
          delete bundle[item.fileName];
        }
      }
      page.source = html;
    },
  };
}

export default defineConfig(({ mode }) => {
  if (mode === 'fixture') {
    const env = loadEnv(mode, '.', 'CASTER_FIXTURE_');
    return {
      root: 'fixture',
      base: './',
      plugins: [svelte(), inlineIntoHtml()],
      clearScreen: false,
      resolve: {
        // A relative alias is used as written, from fixture/main.ts: the repository's build/app/.
        alias: { 'caster-fixture-dump': env.CASTER_FIXTURE_IPC || '../../build/app/fixture-ipc.json' },
      },
      build: {
        outDir: env.CASTER_FIXTURE_OUT || '../../build/app/fixture',
        emptyOutDir: true,
        target: 'es2022',
        assetsInlineLimit: 100_000_000,
        cssCodeSplit: false,
        modulePreload: { polyfill: false },
        sourcemap: false,
      },
    };
  }
  return {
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
  };
});
