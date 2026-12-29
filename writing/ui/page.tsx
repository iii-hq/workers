import type { ConfigFormProps, Host } from '@iii-dev/console-ui'
import { WritingForm } from './src/form'
import { registerPalette } from './src/window/palette'
import { WriteWindow } from './src/window/WriteWindow'

export default function setup(host: Host) {
  host.configForms.register('writing', (props: ConfigFormProps) => <WritingForm {...props} iii={host.iii} />)
  // The window opens from the command palette, so without both there is none.
  if (host.overlays && host.palette) {
    host.overlays.register({ id: 'writing-window', render: (props) => <WriteWindow host={host} {...props} /> })
    registerPalette(host)
  }
}
