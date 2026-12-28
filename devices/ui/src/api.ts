import type { ExtensionIii } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'

export const ON_CHANGED = 'devices::on-changed'

export interface Chat {
  id: string
  name?: string
}

export interface Device {
  id: string
  source: string
  platform: string
  model: string
  version: string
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

export interface Source {
  id: string
  name: string
  kind: 'simlock'
  max_devices: number
  /** Why it can't be used as it is in the settings. */
  problem?: string
}

export interface Listed {
  sources: Source[]
  devices: Device[]
  coming: Coming[]
}

export interface Model {
  source: string
  platform: string
  model: string
  version: string
}

export interface Models {
  models: Model[]
  problems: { source: string; why: string }[]
}

export interface Shot {
  content: { type: string; mime?: string; data?: string }[]
}

/** The bytes of a stream a function returned, as the browser SDK hands them over. */
export type Bytes = AsyncIterable<Uint8Array> & { cancel?: () => unknown }

export type Phase = 'down' | 'move' | 'up'

export class DevicesApi {
  constructor(private readonly iii: ExtensionIii) {}

  private async call<T>(name: string, payload: Record<string, unknown> = {}, timeoutMs = 30_000): Promise<T> {
    return unwrapEnvelope(await this.iii.call<unknown>(`devices::${name}`, payload, { timeoutMs })) as T
  }

  list = () => this.call<Listed>('list')
  models = () => this.call<Models>('models', {}, 60_000)
  /** Doesn't wait for the device: the list shows how far it is. */
  open = (source: string, model: string) =>
    this.call<{ device?: Device; coming?: Coming }>('open', { source, model, wait: 0 }, 60_000)
  /** Give one back, stop waiting for one, or put away why it didn't come. */
  close = (one: Device | Coming) =>
    this.call('close-any', { device: one.id, model: one.model, opened_by: openedBy(one) })
  /** As it is: the console's helper takes `content` for an envelope around `details`. */
  screenshot = (device: string) =>
    this.iii.call<Shot>('devices::screenshot', { device }, { timeoutMs: 70_000 }).then((shot) => shot.content)
  touch = (device: string, phase: Phase, x: number, y: number) => this.call('touch', { device, phase, x, y })
  button = (device: string, button: string) => this.call('button', { device, button })
  type = (device: string, text: string) => this.call('type', { device, text }, 70_000)
  key = (device: string, keys: string[]) => this.call('key', { device, keys })
  watch = (device: string) => this.call<{ picture: Bytes }>('watch', { device }).then((r) => r.picture)
  test = (source: string) =>
    this.call<{ ok: boolean; models: number; why?: string }>('sources::test', { source }, 60_000)
}

/** Who opened it, as the worker says it (`opened_by` in src/held.rs). */
export function openedBy({ chat }: { chat?: Chat }): string {
  return chat ? (chat.name ?? 'another chat') : 'a person'
}

/** `iOS 27.0`, `Android 16`. */
export function system(platform: string, version: string): string {
  return `${platform === 'ios' ? 'iOS' : 'Android'} ${version}`.trim()
}

/** How far a device is that was asked for, in words. */
export function progress(coming: Coming): string {
  if (coming.stage === 'failed') return coming.why ?? 'It did not come'
  if (coming.stage === 'queued') return coming.place ? `Waiting, place ${coming.place}` : 'Waiting for a free one'
  return coming.stage === 'preparing' ? 'Starting' : 'Asking the pool'
}
