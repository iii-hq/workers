import type { Host } from '@iii-dev/console-ui'
import { UsagePage } from './src/page'

export default function setup(host: Host) {
  host.pages.register({
    id: 'usage',
    title: 'Usage',
    render: (props) => <UsagePage host={host} {...props} />,
  })
  host.commands?.register('usage', [
    {
      id: 'open',
      title: 'Open usage',
      detail: 'Cost, tokens and calls per day',
      keywords: ['cost', 'tokens', 'spend', 'statistics'],
      run: () => host.panels?.open({ pageId: 'usage' }),
    },
  ])
}
