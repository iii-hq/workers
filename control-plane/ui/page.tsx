import type { Host } from '@iii-dev/console-ui'
import { PoliciesForm } from './src/config-form'
import { registerChat } from './src/chat-slots'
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
    render: (props) => <ActivityPage host={host} configurationId={configurationId} {...props} />,
  })
  const detail = host.pages.register({
    id: DETAIL_PAGE_ID,
    title: 'Activity detail',
    render: (props) => <ActivityPane host={host} {...props} />,
  })
  const chat = registerChat(host)
  const form = host.configForms.register(configurationId, PoliciesForm)
  return () => {
    chat()
    form()
    main()
    detail()
  }
}
