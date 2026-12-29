import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({ scope: 'control-plane', pageModules: { 'page-body.tsx': [] }, lint: { strict: true } })
