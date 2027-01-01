import { StatusDot } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { type Listed, type Model, type Platform, progress, type Source, system } from './api'

/** One line of the list, wherever the device is. */
export interface Row {
  key: string
  platform: Platform
  /** A real one, of a pool. */
  phone?: boolean
  label: string
  description: string
  dot?: ReactNode
}

const OPEN = 'open:'
const MODEL = 'model:'

/** What the page keeps as chosen: `open:<device>` also while that one is on its way. */
export const openKey = (id: string) => `${OPEN}${id}`
export const modelKey = (model: Pick<Model, 'source' | 'platform' | 'model' | 'id'>) =>
  `${MODEL}${JSON.stringify([model.source, model.platform, model.id ?? model.model])}`

/** `null` for a device of this machine, whose key a worker's name begins. */
export function readRemoteKey(kept: string | null): { kind: 'open'; id: string } | { kind: 'model' } | null {
  if (kept?.startsWith(OPEN)) return { kind: 'open', id: kept.slice(OPEN.length) }
  return kept?.startsWith(MODEL) ? { kind: 'model' } : null
}

/** `Allowed since 14:02`, with the day when it was another. */
export function since(ms: number | undefined): string | undefined {
  if (ms === undefined) return undefined
  const at = new Date(ms)
  const time = at.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  const today = at.toDateString() === new Date().toDateString()
  return `Allowed since ${today ? time : `${at.toLocaleDateString()} ${time}`}`
}

const platformOf = (name: string): Platform => (name === 'android' ? 'android' : 'ios')

/** The devices of other computers: open here, on their way, and what can be opened. */
export function remoteRows({ sources, devices, coming }: Listed, models: readonly Model[]) {
  const nameOf = (id: string) => sources.find((source) => source.id === id)?.name || id
  const line = (...parts: (string | undefined)[]) => parts.filter(Boolean).join(' · ')
  // One of a source's own devices is listed once: above, while it is open here.
  const isOpen = (m: Model) => m.id !== undefined && devices.some((d) => d.source === m.source && d.there === m.id)
  // A line is short: what matters most comes first, the whole sentence with the device.
  const state = (model: Model, source?: Source) => {
    // Its group says that it is a real phone.
    if (model.phone) return model.unavailable ? 'Not allowed yet' : since(model.allowed_since_ms)
    if (model.unavailable) return 'Can’t be used yet'
    if (source?.kind === 'expo') return 'Costs money'
    return model.running ? 'Running there' : undefined
  }
  return {
    running: devices.map(
      (d): Row => ({
        key: openKey(d.id),
        platform: platformOf(d.platform),
        label: d.model,
        description: line(
          nameOf(d.source),
          system(d.platform, d.version),
          d.reconnecting
            ? 'Reconnecting'
            : d.closing === 'given_back'
              ? line('Real phone', since(d.allowed_since_ms))
              : d.chat?.name,
        ),
        dot: <StatusDot tone={d.reconnecting ? 'warn' : 'ok'} pulse={d.reconnecting} aria-hidden />,
      }),
    ),
    coming: coming.map(
      (c): Row => ({
        key: openKey(c.id),
        platform: platformOf(c.platform),
        label: c.model,
        description: line(nameOf(c.source), progress(c)),
        dot: <StatusDot tone={c.stage === 'failed' ? 'alert' : 'warn'} pulse={c.stage !== 'failed'} aria-hidden />,
      }),
    ),
    idle: models
      .filter((m) => !isOpen(m))
      .map(
        (m): Row => ({
          key: modelKey(m),
          platform: platformOf(m.platform),
          phone: m.phone,
          label: m.model,
          description: line(
            nameOf(m.source),
            state(
              m,
              sources.find((source) => source.id === m.source),
            ),
            system(m.platform, m.version),
          ),
          dot: m.running && !m.unavailable ? <StatusDot tone="ghost" aria-hidden /> : undefined,
        }),
      ),
  }
}

/** As T3 lists them: iOS simulators, then Android emulators, wherever they are. A pool's real phones after them. */
export function byPlatform(rows: readonly Row[]): [string, Row[]][] {
  return [
    ['iOS simulators', rows.filter((row) => !row.phone && row.platform === 'ios')],
    ['Android emulators', rows.filter((row) => !row.phone && row.platform === 'android')],
    ['Real phones', rows.filter((row) => row.phone)],
  ]
}
