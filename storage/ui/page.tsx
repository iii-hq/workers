import type { Host } from '@iii-dev/console-ui'
import { StorageConfigForm } from './src/configuration'
import { StoragePage } from './src/page'
import { registerStoragePalette } from './src/palette'

export default function setup(host: Host) {
  registerStoragePalette(host)
  host.pages.register({
    id: 'storage-manager',
    resumable: true,
    title: 'storage',
    configurationId: 'storage',
    render: (props) => <StoragePage host={host} {...props} />,
  })
  host.configForms.register('storage', (props) => <StorageConfigForm {...props} host={host} />, { layout: 'full' })
}
