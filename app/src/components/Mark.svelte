<script lang="ts">
  // The app's mark, the shapes of crates/caster-app/icons/icon.svg drawn inline (the content security policy allows
  // no data: image, and an inline SVG needs no asset). app/test/launcher.test.ts checks that the shapes match the icon.
  let { size = 72 }: { size?: number } = $props();
</script>

<svg
  class="mark"
  data-testid="app-mark"
  xmlns="http://www.w3.org/2000/svg"
  width={size}
  height={size}
  viewBox="0 0 1024 1024"
  aria-hidden="true"
  focusable="false"
>
  <rect x="32" y="32" width="960" height="960" rx="208" fill="#1f2a37" />
  <path d="M 700 330 A 250 250 0 1 0 700 694" fill="none" stroke="#e8edf3" stroke-width="112" stroke-linecap="round" />
  <circle cx="742" cy="512" r="64" fill="#f2a83b" />
</svg>
