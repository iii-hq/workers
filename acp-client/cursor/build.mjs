import { build } from 'esbuild'

// One file that runs from any folder. `@cursor/sdk` is not in it: `src/library.ts` loads it from the folder it is given.
await build({
  entryPoints: ['src/main.ts'],
  outfile: 'dist/adapter.mjs',
  bundle: true,
  platform: 'node',
  format: 'esm',
  target: 'node22.13',
  minify: true,
  banner: {
    js: '// iii: ACP adapter for @cursor/sdk. Bundles @agentclientprotocol/sdk (Apache-2.0, Zed Industries) and zod (MIT, Colin McDonnell).',
  },
})
