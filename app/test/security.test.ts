// The frontend's part of the webview hardening (docs/design/app.md §4.4): the CSP allows no inline style or script,
// so no markup may carry a `style="…"` attribute (Svelte's `style:` directive sets properties through the CSSOM,
// which the policy allows) and the page has no inline script.

import { describe, expect, it } from 'vitest';

const svelteFiles = import.meta.glob('../src/**/*.svelte', {
  query: '?raw',
  import: 'default',
  eager: true,
}) as Record<string, string>;

const indexHtml = import.meta.glob('../index.html', { query: '?raw', import: 'default', eager: true }) as Record<
  string,
  string
>;

/** The markup of a component: without its `<script>` and `<style>` blocks and its comments. */
function markup(src: string): string {
  return src
    .replace(/<script[\s\S]*?<\/script>/g, '')
    .replace(/<style[\s\S]*?<\/style>/g, '')
    .replace(/<!--[\s\S]*?-->/g, '');
}

/** Every `style=` attribute in markup (a `style:prop` directive is not one). */
export function inlineStyles(src: string): string[] {
  return [...markup(src).matchAll(/<[A-Za-z][^>]*?\sstyle\s*=\s*["'{][^>]*>/g)].map((m) => m[0]);
}

describe('webview hardening', () => {
  it('app_no_inline_style_attributes', () => {
    const files = Object.keys(svelteFiles);
    expect(files.length).toBeGreaterThan(5);
    for (const [file, src] of Object.entries(svelteFiles)) {
      expect(inlineStyles(src), file).toEqual([]);
    }
    // The scan sees each forbidden form, and lets the directive and a class through.
    expect(inlineStyles('<div style="color: red">x</div>')).toHaveLength(1);
    expect(inlineStyles("<p class='a' style='top:0'>x</p>")).toHaveLength(1);
    expect(inlineStyles('<span style={s}>x</span>')).toHaveLength(1);
    expect(inlineStyles('<div style:width={w} class="bar">x</div>')).toEqual([]);
    expect(inlineStyles('<style>.a { color: red }</style><div class="a"></div>')).toEqual([]);
  });

  it('serves no inline script from index.html', () => {
    const html = Object.values(indexHtml)[0] ?? '';
    const scripts = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)];
    expect(scripts.length).toBeGreaterThan(0);
    for (const [, attrs, body] of scripts) {
      expect(attrs).toMatch(/\ssrc=/);
      expect(body?.trim()).toBe('');
    }
    expect(html).not.toMatch(/\sstyle\s*=/);
  });
});
