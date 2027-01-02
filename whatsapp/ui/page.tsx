import type { Host } from '@iii-dev/console-ui'
import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { MessageCircle } from '@iii-workers/icons'
import { WhatsAppConfigForm } from './src/configuration'

export default async function setup(host: Host) {
  // Resolve through this addressed worker, including a project namespace. Never choose another entry.
  const configurationId = await resolveConfigurationId(host.iii, 'whatsapp')
  const Page = pageFromModule<typeof import('./page-body')>(host, 'whatsapp/page-body.js', {
    title: 'WhatsApp',
    icon: <MessageCircle size={16} />,
    className: 'wa-ui-shell',
    headerClassName: 'wa-ui-navigation',
  })
  host.configForms.register('whatsapp', (props) => <WhatsAppConfigForm host={host} {...props} />)
  host.pages.register({
    id: 'whatsapp-manager',
    title: 'WhatsApp',
    configurationId,
    resumable: true,
    render: (props) => <Page configurationId={configurationId} {...props} />,
  })
  host.commands?.register('whatsapp-manager', [
    {
      id: 'open',
      title: 'Open WhatsApp',
      keywords: ['pair', 'session', 'message', 'group'],
      run: () => host.panels?.open({ pageId: 'whatsapp-manager' }),
    },
  ])
}
