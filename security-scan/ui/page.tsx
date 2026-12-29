import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { ShieldCheck } from '@iii-workers/icons'

export default function setup(host: Host) {
  host.pages.register({
    id: 'security-scan',
    title: 'security scans',
    configurationId: 'security-scan',
    resumable: true,
    render: pageFromModule<typeof import('./page-body')>(host, 'security-scan/page-body.js', {
      title: 'security scans',
      icon: <ShieldCheck />,
      className: 'security-scan-ui-shell',
    }),
  })
}
