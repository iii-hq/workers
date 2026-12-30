/**
 * What the Console itself shows of this machine, the page open or not: how
 * much needs the person, on Activity's tab, and which computer this is, in
 * the header. It draws nothing; an older Console, without the two, reads nothing.
 */

import type { Host } from '@iii-dev/console-ui'
import { useCallback, useEffect } from 'react'
import { fetchFederation } from './api'
import { fetchSummary } from './api-company'
import { othersChip } from './first'
import { useRead } from './live'
import type { Federation, OtherMachines } from './types'

type Described = Parameters<NonNullable<Host['machine']>['describe']>[0]

/** The machine as the header says it. Its other machines are a number: their names stay in iii cloud. */
export function machineOf(federation: Pick<Federation, 'machine_name' | 'link'>, others: OtherMachines | null | undefined): Described {
  const chip = othersChip(others)
  const url = federation.link?.url
  return {
    name: federation.machine_name,
    others: chip && {
      label: `${others?.machines} other ${others?.machines === 1 ? 'machine' : 'machines'}`,
      detail: `${chip.offline ? `${chip.sub}. ` : ''}Open in iii cloud`,
      needs: chip.waiting,
      href: url ? `${url}/account/machines` : null,
    },
  }
}

const FEDERATION = ['control-plane::on-federation-changed']
const ATTENTION = ['control-plane::on-attention-required']

export function HostFacts({ host, pageId }: { host: Host; pageId: string }) {
  const { data: waiting } = useRead(
    host,
    'tab-needs',
    useCallback(() => host.iii.call<{ open_count: number }>('control-plane::attention::list', { state: 'open', limit: 1 }).then((r) => r.open_count), [host]),
    ATTENTION,
  )
  const { data: machine } = useRead(
    host,
    'tab-machine',
    useCallback(
      () =>
        Promise.all([fetchFederation(host.iii), fetchSummary(host.iii, 'today').catch(() => null)]).then(([federation, summary]) =>
          machineOf(federation, summary?.other_machines),
        ),
      [host],
    ),
    FEDERATION,
  )
  useEffect(() => host.pages.needs?.(pageId, waiting), [host, pageId, waiting])
  useEffect(() => host.machine?.describe(machine), [host, machine])
  return null
}
