import { useMemo } from 'react';
import MarkdownIt from 'markdown-it';

function escape(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

function render(source: string): string {
  const md = new MarkdownIt({ html: false, linkify: false });
  const links: string[] = [];
  md.renderer.rules.link_open = (tokens, index) => {
    const href = tokens[index]?.attrGet('href') ?? '';
    links.push(md.validateLink(href) ? href : '');
    return '';
  };
  md.renderer.rules.link_close = () => {
    const href = links.pop() ?? '';
    return href === '' ? '' : ` (${escape(href)})`;
  };
  md.renderer.rules.image = (tokens, index) => escape(tokens[index]?.content ?? '');
  return md.render(source);
}

export function Markdown({ text }: { text: string }) {
  const html = useMemo(() => render(text), [text]);
  return <div className="markdown" data-testid="markdown" dangerouslySetInnerHTML={{ __html: html }}/>;
}
