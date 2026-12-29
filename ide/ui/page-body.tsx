import type { ComponentProps } from 'react'
import type { PageServices } from './page'
import { ShellExplorerPage } from './src/page'
import { PageServicesContext } from './src/page/page-services'

type Props = ComponentProps<typeof ShellExplorerPage> & { services: PageServices }

export default function PageBody({ services, ...props }: Props) {
  return (
    <PageServicesContext.Provider value={services}>
      <ShellExplorerPage {...props} />
    </PageServicesContext.Provider>
  )
}
