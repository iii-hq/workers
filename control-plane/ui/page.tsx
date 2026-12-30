import type { Host } from '@iii-dev/console-ui'
import { PoliciesForm } from './src/config-form'
import { registerChat } from './src/chat-slots'
import { HostFacts } from './src/host-facts'
import { ActivityPage, ActivityPane, DETAIL_PAGE_ID, PAGE_ID } from './src/page'

export default async function setup(host: Host) {
  const { id: configurationId } = await host.iii.call<{ id: string }>(
    'control-plane::configuration-id',
    {},
  )
  const main = host.pages.register({
    id: PAGE_ID,
    title: 'Activity',
    configurationId,
    opensFirst: true,
    render: (props) => <ActivityPage host={host} configurationId={configurationId} {...props} />,
  })
  const detail = host.pages.register({
    id: DETAIL_PAGE_ID,
    title: 'Activity detail',
    render: (props) => <ActivityPane host={host} {...props} />,
  })
  // Mounted for as long as this script is, whatever is on screen: the tab's number and the machine's name.
  const facts = host.pages.needs || host.machine ? host.overlays?.register({ id: 'control-plane-facts', render: () => <HostFacts host={host} pageId={PAGE_ID} /> }) : undefined
  const chat = registerChat(host)
  const form = host.configForms.register(configurationId, (props) => <PoliciesForm host={host} {...props} />)
  return () => {
    facts?.()
    chat()
    form()
    main()
    detail()
  }
}
