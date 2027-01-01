import type { Host } from '@iii-dev/console-ui'
import { WrappedPage } from './src/WrappedPage'

export default function setup(host: Host) {
  host.pages.register({
    id: 'wrapped',
    title: 'Wrapped',
    render: (props) => <WrappedPage host={host} {...props} />,
  })
  host.commands?.register('wrapped', [
    {
      id: 'open',
      title: 'Open Wrapped',
      detail: 'A look back at your year',
      keywords: ['wrapped', 'year', 'look back', 'review', 'statistics', 'usage'],
      run: () => host.panels?.open({ pageId: 'wrapped' }),
    },
  ])
}
