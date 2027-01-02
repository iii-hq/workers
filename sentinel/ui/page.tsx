import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Activity } from '@iii-workers/icons'
import { SentinelConfigForm } from './src/settings/SentinelConfigForm'
import { diagnosisRecordRenderer } from './src/renderers/diagnosis-record'
import { CONFIGURATION_ID, PAGE_ID } from './src/shared'

export default function setup(host: Host) {
  host.pages.register({
    id: PAGE_ID,
    title: 'Sentinel',
    configurationId: CONFIGURATION_ID,
    resumable: true,
    render: pageFromModule<typeof import('./page-body')>(host, 'sentinel/page-body.js', {
      title: 'Sentinel',
      icon: <Activity size={16} />,
    }),
  })
  host.configForms.register(CONFIGURATION_ID, (props) => (
    <SentinelConfigForm host={host} {...props} />
  ))
  // A diagnosis arrives in the transcript as a function call like any other.
  // Rendered, it reads as the finding it is instead of a JSON blob.
  host.functionCalls.register(diagnosisRecordRenderer(host))
}
