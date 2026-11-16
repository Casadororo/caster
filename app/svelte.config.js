// Svelte compiler options for the app and for svelte-check (docs/design/app.md §3.1).
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

export default {
  preprocess: vitePreprocess(),
  compilerOptions: {
    // Runes everywhere: no legacy reactivity.
    runes: true,
  },
};
