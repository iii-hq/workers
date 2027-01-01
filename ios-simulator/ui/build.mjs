import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'
import { scopeDeviceSheet } from '@iii-workers/device-ui/scope'

await buildWorkerUi({
  scope: 'ios-simulator',
  keyframePrefixes: ['ios-ui-'],
  lint: { strict: true },
  plugins: [scopeDeviceSheet('ios-simulator')],
})
