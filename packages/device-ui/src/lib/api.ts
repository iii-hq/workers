import type { ExtensionIii } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import type { Bytes } from '../remote/api'

/**
 * Typed wrappers over the functions every device worker has. Wire source:
 * `ios-simulator/src/functions.rs`; `android/src/functions.rs` has the same
 * shapes, and a test there that they stay the same.
 */

/** The workers that drive devices, in the order their devices are listed. */
export const WORKERS = ['ios-simulator', 'android'] as const
export type WorkerId = (typeof WORKERS)[number]

/** Observable functions of a worker; each call is one event. */
export const ON_DEVICE_CHANGED = 'on-device-changed'
export const ON_MEDIA_CHANGED = 'on-media-changed'
export const ON_FRAME_EVENT = 'on-frame-event'
export const ON_ACTIVITY = 'on-activity'
export const OPEN = 'open'
export const DEFAULT_TENANT = 'default'

export const fnId = (worker: WorkerId, name: string) => `${worker}::${name}`

/** What a worker's devices can do. A control that would only fail isn't shown. */
export interface Abilities {
  /** Create, erase and delete a device. */
  manage: boolean
  record: boolean
  /** Two fingers: pinch and two-finger drags. */
  pinch: boolean
  /** Android's Back and Recents. */
  navigation: boolean
}

export const ABILITIES: Record<WorkerId, Abilities> = {
  'ios-simulator': { manage: true, record: true, pinch: true, navigation: false },
  android: { manage: false, record: true, pinch: true, navigation: true },
}

/** A device's place among all workers' devices. */
export const deviceKey = (worker: WorkerId, tenant: string, udid: string) => `${worker}/${tenant}/${udid}`

/** The parts of a [`deviceKey`]; a udid never holds a slash. */
export function parseDeviceKey(key: string): { worker: WorkerId; tenant: string; udid: string } {
  const [worker, tenant, udid] = key.split('/')
  return { worker: worker as WorkerId, tenant, udid }
}

export interface Device {
  worker: WorkerId
  udid: string
  name: string
  state: string
  runtime: string
  device_type: string
  available: boolean
  streaming: boolean
  recording: boolean
  /** Absent while nobody has control. */
  control?: Control
  /** The chat whose agent uses it; other chats' agents wait. */
  used_by?: { chat: { id: string; name?: string }; last_ms: number }
}

/** What a worker's devices take on the disk. */
export interface Storage {
  devices: { udid: string; name: string; bytes: number; media_bytes: number; ours: boolean }[]
  media_bytes: number
  /** 0 without a limit. */
  media_limit_bytes: number
  free_bytes?: number
  /** Pictures of devices that are gone. */
  left_over: { count: number; bytes: number }
}

/** How a refusal for lack of memory or disk begins (`device-control`'s `NO_ROOM`). */
const NO_ROOM = 'not enough room:'

/** What a start lacks, in words, or null when it failed for another reason. */
export function missingRoom(message: string): string | null {
  const at = message.indexOf(NO_ROOM)
  return at < 0 ? null : message.slice(at + NO_ROOM.length).trim()
}

export interface DeviceType {
  identifier: string
  name: string
  product_family: string
}

export interface Runtime {
  identifier: string
  name: string
  version: string
  device_types: DeviceType[]
}

export interface Media {
  name: string
  udid: string
  kind: 'screenshot' | 'recording'
  mime: string
  bytes: number
  created_ms: number
}

export interface FrameEvent {
  udid: string
  data: string
  width: number
  height: number
  device_width: number
  device_height: number
  seq: number
}

/** A person has control of a simulator: everybody else is refused. */
export interface Control {
  since_ms: number
  until_ms: number
  /** It is this window's. */
  yours: boolean
}

const HOLDER_KEY = 'device-ui:holder'

/**
 * The word this window takes control with. It outlives a reload, so a person
 * keeps their own control; a duplicated tab, which copies the storage, gets a
 * new one. Without storage the old control ends by itself within a minute.
 * Made when first needed.
 */
let word: string | undefined
const holder = () => {
  word ??= newHolder()
  return word
}

function newHolder(): string {
  const made = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('')
  try {
    const kept = sessionStorage.getItem(HOLDER_KEY)
    const [page] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[]
    if (kept && page?.type === 'reload') return kept
    sessionStorage.setItem(HOLDER_KEY, made)
  } catch {
    // Storage is off.
  }
  return made
}

type Payload = Record<string, unknown>

/** The worker isn't installed, or is too old to have the function. */
export function isMissingFunction(err: unknown): boolean {
  const { code, message } = (err ?? {}) as { code?: unknown; message?: unknown }
  return code === 'function_not_found' || String(message ?? err).includes('function_not_found')
}

export class DeviceApi {
  readonly can: Abilities

  constructor(
    private readonly iii: ExtensionIii,
    readonly worker: WorkerId,
    readonly tenant: string,
  ) {
    this.can = ABILITIES[worker]
  }

  async call<T>(fn: string, payload: Payload = {}, timeoutMs?: number): Promise<T> {
    const res = await this.iii.call<unknown>(
      fnId(this.worker, fn),
      { ...payload, tenant: this.tenant, holder: holder() },
      timeoutMs ? { timeoutMs } : undefined,
    )
    return unwrapEnvelope(res) as T
  }

  tenants = () => this.call<{ tenants: string[] }>('tenants::list').then((r) => r.tenants)
  devices = () =>
    this.call<{ devices: Omit<Device, 'worker'>[] }>('devices::list').then((r) =>
      r.devices.map((device): Device => ({ ...device, worker: this.worker })),
    )
  runtimes = () => this.call<{ runtimes: Runtime[] }>('runtimes').then((r) => r.runtimes)
  create = (name: string, device_type: string, runtime?: string) =>
    this.call<{ device: Device }>('devices::create', { name, device_type, runtime }, 60_000)
  /** The page shows the phone itself: no live preview for this boot. */
  boot = (udid: string, anyway = false) =>
    this.call<{ device: Omit<Device, 'worker'> }>('devices::boot', { udid, preview: false, anyway }, 180_000)
  shutdown = (udid: string) => this.call('devices::shutdown', { udid }, 120_000)
  erase = (udid: string) => this.call('devices::erase', { udid }, 180_000)
  remove = (udid: string) => this.call('devices::delete', { udid }, 120_000)
  screenshot = (udid: string) =>
    this.call<{ details: { media: Media } }>('screenshot', { udid, include_image: false }, 30_000)
  recordStart = (udid: string) => this.call<{ name: string }>('recording::start', { udid }, 30_000)
  recordStop = (udid: string) => this.call<{ media?: Media }>('recording::stop', { udid }, 60_000)
  /** Reads every file's entry of every device: only when somebody asks. */
  storage = () => this.call<Storage>('storage', {}, 120_000)
  media = (udid?: string) => this.call<{ media: Media[] }>('media::list', { udid }).then((r) => r.media)
  deleteMedia = (name: string) => this.call('media::delete', { name })
  /** The pictures of all devices that are gone. */
  deleteLeftOver = () => this.call('media::delete-left-over', {}, 120_000)
  /** Take or renew control, from nobody else with `ifFree`, or give it back (0 seconds). */
  control = (udid: string, seconds: number, ifFree = false) =>
    this.call<{ control?: Control }>('control', { udid, seconds, if_free: ifFree }).then((r) => r.control)
  video = (udid: string) => this.call<{ picture: Bytes }>('video', { udid })
  rotate = (udid: string) => this.call<{ ok: true }>('rotate', { udid })
  /** `preview`: the small one that comes up by itself, which keeps no device running. */
  watch = (udid: string, preview = false) =>
    this.call<{ device_width: number; device_height: number; lease_ms: number }>('watch', { udid, preview }, 60_000)
  frame = (udid: string) =>
    this.call<{
      frame?: string
      width: number
      height: number
      device_width: number
      device_height: number
      seq: number
    }>('frame', { udid })
  touch = (udid: string, t: TouchPoint) => this.call('touch', { udid, ...t })
  button = (udid: string, button: string, phase: 'press' | 'down' | 'up' = 'press') =>
    this.call('button', { udid, button, phase })
  type = (udid: string, text: string) => this.call('type', { udid, text })
  key = (udid: string, keys: string[]) => this.call('key', { udid, keys })

  /** A whole media file, read in 8 MiB slices, as a blob URL. */
  async mediaUrl(item: Media): Promise<string> {
    const parts: BlobPart[] = []
    let offset = 0
    for (;;) {
      const slice = await this.call<{ data: string; eof: boolean }>('media::read', { name: item.name, offset }, 60_000)
      const bytes = Uint8Array.from(atob(slice.data), (c) => c.charCodeAt(0))
      parts.push(bytes)
      offset += bytes.length
      if (slice.eof || bytes.length === 0) break
    }
    return URL.createObjectURL(new Blob(parts, { type: item.mime }))
  }
}

export interface TouchPoint {
  phase: 'down' | 'move' | 'up'
  x: number
  y: number
  x2?: number
  y2?: number
  /** On video, both fingers use pixels of this picture. */
  picture?: { width: number; height: number }
}

/** An `on-frame-event` event, or null for anything else. */
export function frameEvent(raw: unknown): FrameEvent | null {
  if (!raw || typeof raw !== 'object') return null
  const f = raw as Partial<FrameEvent>
  if (typeof f.udid !== 'string' || typeof f.data !== 'string' || typeof f.seq !== 'number') return null
  return f as FrameEvent
}

export function isBooted(d: Pick<Device, 'state'>) {
  return d.state === 'Booted'
}

/** `com.apple.CoreSimulator.SimRuntime.iOS-26-5` → `iOS 26.5`; `android-35` → `Android, API 35`. */
export function runtimeLabel(runtime: string) {
  if (!runtime) return ''
  if (runtime.startsWith('android-')) return `Android, API ${runtime.slice('android-'.length)}`
  const tail = runtime.split('.').pop() ?? runtime
  const [os, ...version] = tail.split('-')
  return version.length ? `${os} ${version.join('.')}` : tail
}
