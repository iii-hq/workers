import type { Host } from '@iii-dev/console-ui'
import { ActivityPage } from './src/page'

export default async function setup(host: Host) {
  const { id: configurationId } = await host.iii.call<{ id: string }>(
    'control-plane::configuration-id',
    {},
  )
  return host.pages.register({
    id: 'control-plane',
    title: 'Activity',
    configurationId,
    render: (props) => <ActivityPage host={host} {...props} />,
  })
}
