import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({ scope: 'devices', keyframePrefixes: ['devices-ui-'], lint: { strict: true } })
