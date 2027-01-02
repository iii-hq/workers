import type { ExtensionIii } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'

/**
 * Typed wrappers over the `devices` worker: devices of other computers. Wire
 * source: `devices/src/wire.rs`.
 */

export const ON_REMOTE_CHANGED = 'devices::on-changed'

export type SourceKind = 'simlock' | 'ssh' | 'expo'
export type Platform = 'ios' | 'android'

export interface Chat {
  id: string
  name?: string
}

/** What closing a device does to it. */
export type Closing = 'deleted' | 'shut_down' | 'left_running' | 'given_back'

export interface RemoteDevice {
  id: string
  source: string
  /** What its source calls it, where it has devices of its own. */
  there?: string
  platform: string
  model: string
  version: string
  /** How its live picture comes; absent on older workers. */
  picture?: 'frames' | 'webrtc'
  closing?: Closing
  /** Its machine is looked for. */
  reconnecting?: boolean
  /** When it ends by itself, in ms since 1970. */
  ends_ms?: number
  /** A real phone: since when somebody at the worker's computer allows it. */
  allowed_since_ms?: number
  /** The chat it was opened for; none when a person opened it. */
  chat?: Chat
}

export interface Coming {
  id: string
  source: string
  platform: string
  model: string
  stage: 'asking' | 'queued' | 'preparing' | 'failed'
  place?: number
  why?: string
  chat?: Chat
}

/** Whether a source has devices of one platform. */
export interface Offer {
  platform: Platform
  /** What it lacks for them. */
  missing?: string
}

export interface Source {
  id: string
  name: string
  kind: SourceKind
  max_devices: number
  /** Minutes a device stays open at most, where there is such a limit. */
  max_minutes?: number
  /** US cents each minute costs, where it costs money. */
  cents_per_minute?: number
  /** Why it can't be used as it is in the settings. */
  problem?: string
  /** Something of ours is there, and it can't be reached now. */
  reconnecting?: boolean
  /** One of its devices was closed, and nobody knows yet whether it ended. */
  may_still_cost?: boolean
  /** Nobody can tell what was started there today: nothing starts until a person starts the count again. */
  count_lost?: boolean
  /** Minutes all sources that cost money may take together in 24 hours, whatever the settings say. */
  minutes_a_day?: number
}

export interface Listed {
  sources: Source[]
  devices: RemoteDevice[]
  coming: Coming[]
}

export interface Model {
  source: string
  platform: string
  model: string
  version: string
  /** Which one it is, where the source has devices of its own. */
  id?: string
  running?: boolean
  /** A real one: only a person opens it. */
  phone?: boolean
  /** Since when somebody at the worker's computer allows it, in ms since 1970. */
  allowed_since_ms?: number
  /** Until they say no, not only while it is used and plugged in. */
  stays_allowed?: boolean
  /** Why it can't be opened. */
  unavailable?: string
  /** A real phone that isn't allowed: what somebody types at the worker's computer to allow it. */
  allow_with?: string
}

export interface Models {
  models: Model[]
  problems: { source: string; why: string }[]
}

export interface Shot {
  content: { type: string; mime?: string; data?: string }[]
}

/** How a WebRTC connection is made: from the device's own server. */
export interface RtcSettings {
  ice_servers: { urls: string[]; username?: string; credential?: string }[]
  ice_transport_policy: 'all' | 'relay'
}

/** The bytes of a stream a function returned, as the browser SDK hands them over. */
export type Bytes = AsyncIterable<Uint8Array> & { cancel?: () => unknown }

export type Phase = 'down' | 'move' | 'up'

export class RemoteApi {
  constructor(private readonly iii: ExtensionIii) {}

  private async call<T>(name: string, payload: Record<string, unknown> = {}, timeoutMs = 30_000): Promise<T> {
    return unwrapEnvelope(await this.iii.call<unknown>(`devices::${name}`, payload, { timeoutMs })) as T
  }

  list = () => this.call<Listed>('list')
  /** Asks every source, or one: a machine that is only reached now takes a while. */
  models = (source?: string) => this.call<Models>('models', source ? { source } : {}, 120_000)
  /** Doesn't wait for the device: the list shows how far it is. `pay`: a person said yes to what it costs. */
  open = (model: Model, pay = false) =>
    this.call<{ device?: RemoteDevice; coming?: Coming }>(
      'open',
      { source: model.source, model: model.id ?? model.model, wait: 0, ...(pay ? { pay } : {}) },
      60_000,
    )
  /** Close one, stop waiting for one, or put away why it didn't come. */
  close = (one: RemoteDevice | Coming) =>
    this.call(
      'close-any',
      {
        device: one.id,
        model: one.model,
        opened_by: openedBy(one),
        ...('closing' in one && one.closing ? { closing: one.closing } : {}),
      },
      60_000,
    )
  /** For a person who looked at expo.dev: count again what a day costs. */
  countAgain = (source: string) => this.call('expo::count-again', { source })
  /** As it is: the console's helper takes `content` for an envelope around `details`. */
  screenshot = (device: string) =>
    this.iii.call<Shot>('devices::screenshot', { device }, { timeoutMs: 70_000 }).then((shot) => shot.content)
  touch = (device: string, phase: Phase, x: number, y: number) => this.call('touch', { device, phase, x, y })
  button = (device: string, button: string) => this.call('button', { device, button })
  type = (device: string, text: string) => this.call('type', { device, text }, 70_000)
  key = (device: string, keys: string[]) => this.call('key', { device, keys })
  watch = (device: string) => this.call<{ picture: Bytes }>('watch', { device }).then((r) => r.picture)
  rtcSettings = (device: string) => this.call<RtcSettings>('webrtc::settings', { device })
  rtcOffer = (device: string, session: string, sdp: string) =>
    this.call<{ sdp: string }>('webrtc::offer', { device, session, sdp }, 60_000).then((r) => r.sdp)
  rtcClose = (device: string, session: string) => this.call('webrtc::close', { device, session })
  test = (source: string) =>
    this.call<{ ok: boolean; models: number; why?: string }>('sources::test', { source }, 120_000)
}

/** Who opened it, as the worker says it (`opened_by` in devices/src/held.rs). */
export function openedBy({ chat }: { chat?: Chat }): string {
  return chat ? (chat.name ?? 'another chat') : 'a person'
}

/** `iOS 27.0`, `Android 16`. A version that names its system already stays as it is; Expo picks its own. */
export function system(platform: string, version: string): string {
  const name = platform === 'ios' ? 'iOS' : 'Android'
  if (version.toLowerCase() === 'cloud') return name
  return version.startsWith(name) ? version : `${name} ${version}`.trim()
}

/** How far a device is that was asked for, in words. */
export function progress(coming: Coming): string {
  if (coming.stage === 'failed') return coming.why ?? 'It did not come'
  if (coming.stage === 'queued') return coming.place ? `Waiting, place ${coming.place}` : 'Waiting for a free one'
  return coming.stage === 'preparing' ? 'Starting' : 'Asking for it'
}

/** What closing this device does, for the person who is about to. */
export function whatClosingDoes(closing: Closing | undefined): string {
  if (closing === 'shut_down') return 'It is shut down. Nothing on it is deleted.'
  if (closing === 'left_running') return 'It goes on running there, as it did before.'
  if (closing === 'given_back')
    return 'It goes back to its pool. What you did or signed in to on it may still be there for the next one.'
  return 'It is deleted with all that is on it.'
}
