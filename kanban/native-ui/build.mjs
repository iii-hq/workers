// node build.mjs [--watch] → dist/native.js, embedded by src/native_ui.rs
// (build.rs runs this when the sources are newer than the bundle).
import { buildNativeUi } from '@iii-dev/native-ui/build'

const result = await buildNativeUi({
  entry: 'src/app.tsx',
  outfile: 'dist/native.js',
  ns: 'kanban',
  // Names and texts only the build and the tests read, and what this app doesn't draw.
  dropTestTags: true,
  shortChildren: true,
  dropUnusedTypes: true,
  shareStrings: true,
  // The usual 256 KiB is short for the four views, the milestones and the six widgets of the approved boards, with what
  // was written twice taken out: 311,269 bytes (304 KiB) on 2026-12-27. The team's board, the inbox and the page of the
  // team made it 336,661 (329 KiB) on 2026-12-29. The apps take 1 MiB.
  failBytes: 360_448,
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`dist/native.js: ${result.bytes} bytes, sha256 ${result.sha256}`)
