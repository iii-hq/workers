import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useMemo, useSyncExternalStore } from 'react'
import {
  createSecurityActionsStore,
  securityActionKey,
} from './security-actions.js'
import {
  type ActionKind,
  type ActionRequestResult,
  readFindingAction,
  requestFindingAction,
  type SecurityAction,
} from './security-scan-data'

export interface FindingActionState {
  submitting: boolean
  request: ActionRequestResult | null
  action: SecurityAction | null
  error: string | null
}

const EMPTY_ACTION_STATE: FindingActionState = {
  submitting: false,
  request: null,
  action: null,
  error: null,
}

export interface SecurityActionsLive {
  fresh: boolean
  stateFor(
    runId: string,
    findingIndex: number,
    action: ActionKind,
  ): FindingActionState
  request(
    runId: string,
    findingIndex: number,
    action: ActionKind,
  ): Promise<void>
}

export function useSecurityActions(host: Host, fresh: boolean): SecurityActionsLive {
  const instanceId = useId().replace(/[^a-zA-Z0-9]/g, '')
  const store = useMemo(
    () =>
      createSecurityActionsStore({
        host,
        instanceId,
        requestAction: requestFindingAction,
        readAction: readFindingAction,
        errorText: errorMessage,
      }),
    [host, instanceId],
  )

  useEffect(() => store.start(), [store])

  const snapshot = useSyncExternalStore(
    store.subscribe,
    store.getSnapshot,
    store.getSnapshot,
  )

  return useMemo(
    () => ({
      fresh,
      stateFor(runId, findingIndex, action) {
        return (
          snapshot[securityActionKey(runId, findingIndex, action)] ??
          EMPTY_ACTION_STATE
        )
      },
      request: store.request,
    }),
    [fresh, snapshot, store],
  )
}
