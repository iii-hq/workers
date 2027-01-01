import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'
import { scopeDeviceSheet } from '@iii-workers/device-ui/scope'

await buildWorkerUi({
  scope: 'devices',
  keyframePrefixes: ['ios-ui-', 'devices-ui-'],
  lint: { strict: true },
  plugins: [scopeDeviceSheet('devices')],
})
