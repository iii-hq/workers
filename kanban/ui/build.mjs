import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'
import { tailwindPlugin } from './tailwind.mjs'

// The page's markup uses Tailwind utilities, compiled and scoped by tailwind.mjs (see there); the shared lint's
// tailwind-in-worker rule assumes a worker has no Tailwind build of its own, so it is off for this one.
await buildWorkerUi({
  scope: 'kanban',
  pageModules: {
    'page-body.tsx': [
      'src/board-state.ts',
      'src/overlays.tsx',
      'src/plan-rules.ts',
      'src/shared.tsx',
      'src/subtask-rules.ts',
      'src/team/backups.tsx',
      'src/team/inbox.tsx',
      'src/ui/avatar.tsx',
      'src/ui/glyphs.tsx',
      'src/ui/option-menu.tsx',
      'src/ui/properties.tsx',
      'src/ui/search-picker.tsx',
      'src/ui/tone.ts',
    ],
  },
  plugins: [tailwindPlugin],
  lint: { strict: true, disable: ['tailwind-in-worker'] },
})
