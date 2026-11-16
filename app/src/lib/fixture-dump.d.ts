// The fixture build's data (docs/design/app.md §6.5): the JSON `caster-app --dump-ipc` wrote, aliased by
// vite.config.ts in `fixture` mode.
declare module 'caster-fixture-dump' {
  const dump: import('./ipc').Dump;
  export default dump;
}
