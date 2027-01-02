import { createContext, useContext } from 'react'
import type { PageServices } from '../../page'

export const PageServicesContext = createContext<PageServices | null>(null)

export function usePageServices(): PageServices {
  const services = useContext(PageServicesContext)
  if (!services) throw new Error('Missing IDE page services')
  return services
}
