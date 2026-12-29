import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'memory',
  pageModules: { 'page-body.tsx': ['src/page/memory-lists.ts', 'zod'] },
  lint: { strict: true },
})
