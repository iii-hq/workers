import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'browser',
  pageModules: {
    'page-body.tsx': [
      'src/lib/browser.ts',
      'src/lib/cn.ts',
      'src/lib/events.ts',
      'src/page/annotations-store.ts',
      'src/page/useLiveFrames.ts',
      'zod',
    ],
  },
  keyframePrefixes: ['br-ui-'],
  lint: { strict: true },
})
