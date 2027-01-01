import type { Host } from '@iii-dev/console-ui'
import { registerSchedulesSection } from './src/context-section'
import { createCronObserverActivityRenderer } from './src/observer-activity'
import { CronSchedulesPage } from './src/page'
import { registerCronPalette } from './src/palette'

export default function setup(host: Host) {
  registerCronPalette(host)
  registerSchedulesSection(host)
  host.pages.register({
    id: 'cron',
    title: 'cron',
    render: (props) => <CronSchedulesPage host={host} {...props} />,
  })
  host.observerRenderers?.register(createCronObserverActivityRenderer())
}
