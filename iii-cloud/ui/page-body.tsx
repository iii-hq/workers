import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import { useMemo } from 'react'
import { CloudPage } from './src/CloudPage'
import type { Hub } from './src/hub'

export default function Page({ host, hub, ...props }: PageRenderProps & { host: Host; hub: Hub }) {
  // All panes and chat cards listen through the one hub created in setup.
  const cloud = useMemo(() => ({ ...host, cloudHub: hub }), [host, hub])
  return <CloudPage {...props} host={cloud} />
}
