<script lang="ts">
  // The frontend's only rendered-HTML boundary (§4.5). Raw HTML stays escaped; links become text and images alt text.
  import MarkdownIt from 'markdown-it';

  let { text }: { text: string } = $props();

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

  const html = $derived(render(text));
</script>

<div class="markdown" data-testid="markdown">{@html html}</div>

<style>
  .markdown :global(p),
  .markdown :global(ul),
  .markdown :global(ol),
  .markdown :global(blockquote),
  .markdown :global(pre),
  .markdown :global(table) {
    margin: 5px 0;
  }
  .markdown :global(h1),
  .markdown :global(h2),
  .markdown :global(h3),
  .markdown :global(h4),
  .markdown :global(h5),
  .markdown :global(h6) {
    margin: 8px 0 4px;
    font-size: 15px;
    color: var(--bright);
  }
  .markdown :global(pre) {
    overflow-x: auto;
    padding: 7px;
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }
  .markdown :global(code) {
    color: var(--code);
  }
  .markdown :global(blockquote) {
    border-left: 3px solid var(--line);
    padding-left: 10px;
    color: var(--dim);
  }
  .markdown :global(table) {
    border-collapse: collapse;
  }
  .markdown :global(th),
  .markdown :global(td) {
    border: 1px solid var(--line);
    padding: 3px 7px;
    text-align: left;
  }
</style>
