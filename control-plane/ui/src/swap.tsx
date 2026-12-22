import { type Host, useConfirm } from '@iii-dev/console-ui'
import { useCallback } from 'react'
import { fetchChannels } from './api-company'
import { requestIn, swapWords } from './company'

/**
 * Accepting lets somebody else decide for the person, so it first says who stops receiving and who starts, as it is at that
 * moment. `agrees` takes the id of the request, or of its item in Needs you.
 */
export function useSwap(host: Host) {
  const { confirm, dialog } = useConfirm()
  const agrees = useCallback(
    async (id: string): Promise<boolean> => {
      const found = requestIn(await fetchChannels(host.iii), id)
      // Gone since: the machine says so when it is accepted.
      return !found || confirm({ ...swapWords(found.row, found.request), confirmLabel: 'Accept' })
    },
    [host, confirm],
  )
  return { agrees, dialog }
}
