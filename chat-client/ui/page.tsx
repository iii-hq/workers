/**
 * Entry of the chat-client worker's page: esbuild bundles it (react and @iii-dev/console-ui stay external) into
 * dist/page.js, served beside ../styles.css as assets of the worker (src/ui.rs).
 */

import type { Host } from '@iii-dev/console-ui'
import { ChatPage } from './src/ChatPage'
import { ChatModel } from './src/model'
import { createNotices, PAGE_ID } from './src/notices'
import { SettingsForm } from './src/settings'

export default function setup(host: Host) {
  const model = new ChatModel(host.iii)
  host.pages.register({
    id: PAGE_ID,
    title: 'Team chat',
    configurationId: 'chat-client',
    render: (props) => <ChatPage host={host} model={model} {...props} />,
  })
  host.configForms.register('chat-client', SettingsForm)
  host.overlays?.register({ id: 'chat-client-notices', render: createNotices(host, model) })
  const open = (context: { conversation?: string }) => host.panels?.open({ pageId: PAGE_ID, context })
  host.commands?.register(PAGE_ID, [
    {
      id: 'open',
      title: 'Open team chat',
      detail: 'Channels and direct messages of your team',
      keywords: ['message', 'slack', 'channel', 'dm'],
      run: () => open({}),
    },
  ])
  host.palette?.registerSource({
    id: 'chat-client-conversations',
    title: 'Team chat',
    kind: 'item',
    bare: true,
    minQuery: 2,
    async search(query) {
      const text = query.toLowerCase().replace(/^[#@]/, '')
      return (model.state.conversations ?? [])
        .filter((c) => !c.archived && c.title.toLowerCase().includes(text))
        .slice(0, 6)
        .map((c) => ({
          id: c.id,
          title: c.kind === 'direct' ? c.title : `#${c.title}`,
          detail: c.kind === 'direct' ? 'Direct message' : c.topic || 'Channel',
          run: () => open({ conversation: c.id }),
        }))
    },
  })
}
