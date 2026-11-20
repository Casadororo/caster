import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { Markdown } from '../src/components/Markdown';

const svelteFiles = import.meta.glob('../src/**/*.svelte', { query: '?raw', import: 'default', eager: true });
const sourceFiles = import.meta.glob(['../src/**/*.{ts,tsx}', '../fixture/**/*.{ts,tsx}'], { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
const indexHtml = import.meta.glob('../index.html', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
const inlineStyle = /\sstyle\s*=\s*(?:\{|["'])/;

describe('webview hardening', () => {
  it('app_no_inline_style_attributes', () => {
    expect(Object.keys(sourceFiles).length).toBeGreaterThan(20);
    expect(Object.keys(sourceFiles).some((file) => file.endsWith('.ts'))).toBe(true);
    expect(Object.keys(sourceFiles).some((file) => file.includes('/fixture/'))).toBe(true);
    expect('<div style="color:red">').toMatch(inlineStyle);
    expect('<div style={{ color: "red" }}>').toMatch(inlineStyle);
    expect('<div data-style="color:red">').not.toMatch(inlineStyle);
    for (const [file, src] of Object.entries(sourceFiles)) expect(src, file).not.toMatch(inlineStyle);
    for (const [file, html] of Object.entries(indexHtml)) expect(html, file).not.toMatch(inlineStyle);
  });

  it('contains no Svelte source and serves no inline script from index.html', () => {
    expect(Object.keys(svelteFiles)).toEqual([]);
    const html = Object.values(indexHtml)[0] ?? '';
    const scripts = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)];
    expect(scripts.length).toBeGreaterThan(0);
    for (const [, attrs, body] of scripts) { expect(attrs).toMatch(/\ssrc=/); expect(body?.trim()).toBe(''); }
  });
});

describe('untrusted Markdown', () => {
  it('app_markdown_renders_no_html', () => {
    const source = ['<script>window.pwned = true</script>', '<img src="https://example.test/x.png" onerror="alert(1)" alt="remote">', '<style>body { display: none }</style>', '<iframe src="https://example.test"></iframe>', '[safe](https://example.test/docs)', '[bad](javascript:alert(1))', '**bold** and `code`'].join('\n\n');
    const { container, unmount } = render(<Markdown text={source}/>);
    const root = container.querySelector('.markdown')!;
    const allowed = new Set(['P', 'BR', 'PRE', 'CODE', 'EM', 'STRONG', 'UL', 'OL', 'LI', 'BLOCKQUOTE', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'TABLE', 'THEAD', 'TBODY', 'TR', 'TH', 'TD', 'HR', 'DEL', 'S']);
    for (const el of root.querySelectorAll('*')) { expect(allowed.has(el.tagName), `unexpected <${el.tagName.toLowerCase()}>`).toBe(true); for (const attr of el.attributes) expect(attr.name, el.outerHTML).toBe('class'); }
    expect(root.querySelectorAll('script, style, iframe, img, a')).toHaveLength(0);
    expect(root.textContent).toContain('safe (https://example.test/docs)');
    expect(root.textContent).toContain('bold');
    expect((window as unknown as { pwned?: boolean }).pwned).toBeUndefined();
    unmount();
  });
});
