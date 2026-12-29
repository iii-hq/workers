import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'whatsapp',
  pageModules: {
    'page-body.tsx': [
      'src/configuration.tsx',
      'src/credential.tsx',
      'src/model.ts',
      'src/use-timed-refresh.ts',
    ],
  },
  lint: { strict: true },
})
