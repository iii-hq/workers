import type { Host } from '@iii-dev/console-ui'
import { EvalPage } from './src/EvalPage'

const PAGE_ID = 'eval'

export default function setup(host: Host) {
  host.pages.register({
    id: PAGE_ID,
    title: 'eval',
    render: (props) => <EvalPage host={host} {...props} />,
  })

  host.commands?.register(PAGE_ID, [
    {
      id: 'open',
      title: 'Open eval',
      detail: 'Harness opportunities, fixes and proofs',
      keywords: ['eval', 'harness', 'opportunities', 'fixes', 'e2e'],
      run: () => host.panels?.open({ pageId: PAGE_ID, context: {} }),
    },
  ])
}
