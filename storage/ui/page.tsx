import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Database } from '@iii-workers/icons'
import { StorageConfigForm } from './src/configuration'
import { registerStoragePalette } from './src/palette'

export default function setup(host: Host) {
  registerStoragePalette(host)
  host.pages.register({
    id: 'storage-manager',
    resumable: true,
    title: 'storage',
    configurationId: 'storage',
    render: pageFromModule<typeof import('./page-body')>(host, 'storage/page-body.js', {
      title: 'Storage',
      description: 'Buckets, folders, and objects',
      icon: <Database />,
      className: 'storage-ui-shell',
    }),
  })
  host.configForms.register('storage', (props) => <StorageConfigForm {...props} host={host} />, { layout: 'full' })
}
