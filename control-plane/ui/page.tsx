import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { RadioTower } from '@iii-workers/icons'
import { ControlPlaneConfigForm } from './src/config-form'

export default async function setup(host: Host) {
  const { id: configurationId } = await host.iii.call<{ id: string }>('control-plane::configuration-id', {})
  const unregisterForm = host.configForms.register(configurationId, (props) => (
    <ControlPlaneConfigForm {...props} host={host} />
  ))
  const Page = pageFromModule<typeof import('./page-body')>(host, 'control-plane/page-body.js', {
    title: 'Control plane',
    icon: <RadioTower />,
    className: 'control-plane',
  })
  const unregister = host.pages.register({
    resumable: true,
    id: 'control-plane',
    title: 'Control plane',
    configurationId,
    render: (props) => <Page configurationId={configurationId} {...props} />,
  })
  const unregisterCommands = host.commands?.register('control-plane', [
    {
      id: 'open',
      title: 'Open control plane',
      keywords: ['control plane', 'needs you', 'runs', 'decisions'],
      run: () => host.panels?.open({ pageId: 'control-plane' }),
    },
  ])
  return () => {
    unregisterCommands?.()
    unregister()
    unregisterForm()
  }
}
