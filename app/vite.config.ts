import { defineConfig, loadEnv, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';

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
      plugins: [react(), inlineIntoHtml()],
      clearScreen: false,
      resolve: {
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
    plugins: [react()],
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
      assetsInlineLimit: 0,
      modulePreload: { polyfill: false },
      sourcemap: false,
    },
    test: {
      environment: 'jsdom',
      include: ['test/**/*.test.ts', 'test/**/*.test.tsx'],
      exclude: ['test/svelte/**'],
    },
  };
});
