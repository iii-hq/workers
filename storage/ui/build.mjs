import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'storage',
  pageModules: {
    'page-body.tsx': [
      'src/configuration/bucket.ts',
      'src/lib/bucket-icons.tsx',
      'src/lib/errors.ts',
      'src/lib/objects.ts',
      'src/widgets.tsx',
    ],
  },
  lint: { strict: true },
})
