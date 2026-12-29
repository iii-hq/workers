import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'iii-cloud',
  keyframePrefixes: ['iii-cloud-'],
  lint: { strict: true },
  pageModules: {
    'page-body.tsx': ['src/AlertOverlay.tsx', 'src/hub.ts', 'src/model.ts', 'src/openDeploy.ts', 'src/cardParts.tsx'],
  },
})
