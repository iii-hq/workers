import { formatRelative } from '@iii-dev/console-ui/format'
import type { ExtensionIii } from '@iii-dev/console-ui'
import { z } from 'zod'

/**
 * Control plane for the `browser` worker's own injected UI: typed wrappers
 * over its session surface (start / list / stop / navigate / screenshot / act
 * / console / network / pick) plus parsers and formatting helpers for the
 * page, the chat function-call views, and the pick-to-clipboard flow.
 *
 * Every call goes through the tab's `host.iii` client (an `ExtensionIii`),
 * passed in by the page — there is no module-level singleton in injected UI.
 * Wire source: workers/browser/src/functions/*.rs (verbatim ids + payloads).
 */

export const BROWSER_SESSIONS_START_FUNCTION_ID = 'browser::sessions::start'
export const BROWSER_SESSIONS_LIST_FUNCTION_ID = 'browser::sessions::list'
export const BROWSER_SESSIONS_STOP_FUNCTION_ID = 'browser::sessions::stop'
export const BROWSER_NAVIGATE_FUNCTION_ID = 'browser::navigate'
export const BROWSER_HISTORY_FUNCTION_ID = 'browser::history'
export const BROWSER_DOCTOR_FUNCTION_ID = 'browser::doctor'
export const BROWSER_SCREENSHOT_FUNCTION_ID = 'browser::screenshot'
export const BROWSER_ACT_FUNCTION_ID = 'browser::act'
export const BROWSER_CONSOLE_READ_FUNCTION_ID = 'browser::console::read'
export const BROWSER_NETWORK_READ_FUNCTION_ID = 'browser::network::read'
export const BROWSER_PICK_START_FUNCTION_ID = 'browser::pick::start'
export const BROWSER_PICK_RESOLVE_FUNCTION_ID = 'browser::pick::resolve'
export const BROWSER_PICK_STOP_FUNCTION_ID = 'browser::pick::stop'
export const BROWSER_PICK_HINT_FUNCTION_ID = 'browser::pick::hint'
export const BROWSER_SCREENCAST_START_FUNCTION_ID = 'browser::screencast::start'
export const BROWSER_SCREENCAST_STOP_FUNCTION_ID = 'browser::screencast::stop'
export const BROWSER_FRAME_FUNCTION_ID = 'browser::frame'

/* The worker's event functions: each returns the event it is called with,
 * and the page observes them. Every one but the frame function takes no args;
 * observers pick a tab with a filter on `input.session_id`. */
export const BROWSER_ON_SESSION_STARTED_FUNCTION_ID = 'browser::on-session-started'
export const BROWSER_ON_SESSION_STOPPED_FUNCTION_ID = 'browser::on-session-stopped'
export const BROWSER_ON_SESSION_UPDATED_FUNCTION_ID = 'browser::on-session-updated'
export const BROWSER_ON_NAVIGATED_FUNCTION_ID = 'browser::on-navigated'
export const BROWSER_ON_CONSOLE_EVENT_FUNCTION_ID = 'browser::on-console-event'
export const BROWSER_ON_NETWORK_EVENT_FUNCTION_ID = 'browser::on-network-event'
export const BROWSER_ON_PICKED_FUNCTION_ID = 'browser::on-picked'
/** Live viewport frames of a watched tab: observed with `{ session_id }`
 * args, which reach that tab's viewers only; `browser::frame` seeds the first
 * paint. */
export const BROWSER_ON_FRAME_EVENT_FUNCTION_ID = 'browser::on-frame-event'

export const BROWSER_ON_HANDOFF_REQUESTED_FUNCTION_ID = 'browser::on-handoff-requested'
export const BROWSER_ON_HANDOFF_RESOLVED_FUNCTION_ID = 'browser::on-handoff-resolved'

/** The tab lifecycle functions the tab strip re-reads on: opened, closed,
 * slept/woke, navigated. */
export const BROWSER_LIFECYCLE_FUNCTION_IDS = [
  BROWSER_ON_SESSION_STARTED_FUNCTION_ID,
  BROWSER_ON_SESSION_STOPPED_FUNCTION_ID,
  BROWSER_ON_SESSION_UPDATED_FUNCTION_ID,
  BROWSER_ON_NAVIGATED_FUNCTION_ID,
] as const

/** Every `browser::*` bus function belongs to this family. */
export function isBrowserFunction(functionId: string): boolean {
  return functionId.startsWith('browser::')
}

/** A step the tab waits for a person to do (`browser::handoff`). */
export const handoffSchema = z.object({
  handoff_id: z.string(),
  instructions: z.string(),
  confirm_label: z.string(),
  timestamp: z.number(),
})
export type BrowserHandoff = z.infer<typeof handoffSchema>

/** The browser profile a tab is in. Without a name, the profile is gone. */
export const tabProfileSchema = z.object({ id: z.string(), name: z.string().optional() })

export const sessionInfoSchema = z.object({
  session_id: z.string(),
  url: z.string(),
  title: z.string().optional(),
  /** The page's icon as a `data:` URL. Older workers may send its address. */
  favicon: z.string().optional(),
  headless: z.boolean(),
  created_ms: z.number(),
  last_used_ms: z.number(),
  console_entries: z.number(),
  read_only: z.boolean().optional(),
  /** Private tab: nothing saved, closes instead of sleeping. */
  incognito: z.boolean().optional(),
  /** Absent for a tab in the default profile, and from older workers. */
  profile: tabProfileSchema.optional().catch(undefined),
  /** Why it sleeps when nobody left it alone: `make_room` or `crashed`. */
  asleep_because: z.string().optional().catch(undefined),
  /** False while the tab sleeps (page closed, tab kept); selecting it wakes it. */
  active: z.boolean().optional(),
  ttl_ms: z.number().optional(),
  /** What the tab waits for a person to do, oldest first. */
  handoffs: z.array(handoffSchema).optional(),
})
export type BrowserSessionInfo = z.infer<typeof sessionInfoSchema>

const doctorIssueSchema = z.object({
  what: z.string(),
  enable_how: z.string(),
})
const doctorSchema = z.object({
  ok: z.boolean().optional(),
  engine: z.string().optional(),
  chromium_path: z.string().nullable().optional(),
  chromium_version: z.string().nullable().optional(),
  headless_default: z.boolean().optional(),
  max_sessions: z.number().optional(),
  active_sessions: z.number().optional(),
  allowed_schemes: z.array(z.string()).optional(),
  attach_enabled: z.boolean().optional(),
  recording_available: z.boolean().optional(),
  issues: z.array(doctorIssueSchema).optional(),
})
export type BrowserDoctorInfo = z.infer<typeof doctorSchema>
export type BrowserDoctorIssue = z.infer<typeof doctorIssueSchema>

const historySchema = z.object({
  ok: z.boolean(),
  url: z.string(),
  moved: z.boolean(),
})
export type BrowserHistoryResult = z.infer<typeof historySchema>

const sessionListSchema = z.object({
  sessions: z.array(z.unknown()).optional(),
})

export const sessionStartSchema = z.object({
  session_id: z.string(),
  url: z.string(),
  headless: z.boolean(),
  incognito: z.boolean().optional(),
  /** Chromium's error text when the tab opened on its error page. */
  error: z.string().optional(),
})
export type BrowserSessionStart = z.infer<typeof sessionStartSchema>

const consoleEntrySchema = z.object({
  seq: z.number(),
  timestamp: z.number(),
  level: z.string(),
  text: z.string(),
  source: z.string().optional(),
})
export type BrowserConsoleEntry = z.infer<typeof consoleEntrySchema>

export const consoleReadSchema = z.object({
  entries: z.array(consoleEntrySchema),
  last_seq: z.number(),
  dropped: z.number(),
})
export type BrowserConsoleRead = z.infer<typeof consoleReadSchema>

const networkEntrySchema = z.object({
  seq: z.number(),
  timestamp: z.number(),
  method: z.string(),
  url: z.string(),
  status: z.number().nullable().optional(),
  mime_type: z.string().nullable().optional(),
  failed: z.boolean(),
  error: z.string().nullable().optional(),
})
export type BrowserNetworkEntry = z.infer<typeof networkEntrySchema>

export const networkReadSchema = z.object({
  entries: z.array(networkEntrySchema),
  last_seq: z.number(),
  dropped: z.number(),
})
export type BrowserNetworkRead = z.infer<typeof networkReadSchema>

const contentBlockSchema = z.object({
  type: z.string(),
  mime: z.string().optional(),
  data: z.string().optional(),
  text: z.string().optional(),
})

const screenshotDetailsSchema = z.object({
  session_id: z.string(),
  url: z.string(),
  width: z.number(),
  height: z.number(),
})

const screenshotSchema = z.object({
  content: z.array(contentBlockSchema),
  // Through the harness, `details` is the whole worker return, so the real
  // details sit one level deeper at `details.details`; a direct bus call has
  // them at the top. Accept either.
  details: z
    .union([
      screenshotDetailsSchema,
      z.object({ details: screenshotDetailsSchema }),
    ])
    .optional(),
})

export interface BrowserScreenshot {
  /** `data:` URL for the captured JPEG; null when no image block arrived. */
  dataUrl: string | null
  sessionId: string
  url: string
  /** Page viewport size the capture maps to (click coordinates space). */
  width: number
  height: number
}

/**
 * Parse a `browser::screenshot` result into a renderable shape. The image
 * block lives at `content` in both the direct bus result and the harness
 * transcript output; the metadata (`details`) may be nested one level under
 * the harness result envelope, so both shapes are accepted.
 */
export function parseScreenshotOutput(
  payload: unknown,
): BrowserScreenshot | null {
  const parsed = screenshotSchema.safeParse(payload)
  if (!parsed.success) return null
  const image = parsed.data.content.find(
    (block) => block.type === 'image' && block.data,
  )
  const d = parsed.data.details
  const meta = d && 'details' in d ? d.details : d
  return {
    dataUrl: image?.data
      ? `data:${image.mime ?? 'image/jpeg'};base64,${image.data}`
      : null,
    sessionId: meta?.session_id ?? '',
    url: meta?.url ?? '',
    width: meta?.width ?? 0,
    height: meta?.height ?? 0,
  }
}

const boundsSchema = z.object({
  x: z.number(),
  y: z.number(),
  width: z.number(),
  height: z.number(),
})
export type BrowserBounds = z.infer<typeof boundsSchema>

const pickHintSchema = z.object({
  hit: z.boolean(),
  tag: z.string().optional(),
  id: z.string().optional(),
  classes: z.string().optional(),
  bounds: boundsSchema.optional(),
})
export type BrowserPickHint = z.infer<typeof pickHintSchema>

/**
 * `tag#id.class` label in the DevTools grammar, shared by the hover hint
 * chip and the dom outline rows. `classes` is the space-separated class
 * list as the worker reports it.
 */
export function elementLabel(
  tag: string | undefined,
  id: string | undefined | null,
  classes: string | undefined | null,
): string {
  const idPart = id ? `#${id}` : ''
  const classPart = (classes ?? '')
    .trim()
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 3)
    .map((cls) => `.${cls}`)
    .join('')
  return `${tag ?? 'element'}${idPart}${classPart}`
}

const pickedElementSchema = z.object({
  ref: z.string(),
  tag: z.string(),
  attributes: z.record(z.string(), z.string()),
  outer_html: z.string(),
  text: z.string(),
  bounds: boundsSchema,
  url: z.string(),
  console_recent: z.array(z.string()),
})
export type BrowserPickedElement = z.infer<typeof pickedElementSchema>

const pickedEventSchema = z.object({
  session_id: z.string(),
  element: pickedElementSchema,
  timestamp: z.number(),
})
export type BrowserPickedEvent = z.infer<typeof pickedEventSchema>

export function parsePickedEvent(payload: unknown): BrowserPickedEvent | null {
  const parsed = pickedEventSchema.safeParse(payload)
  return parsed.success ? parsed.data : null
}

const consoleEventSchema = z.object({
  session_id: z.string(),
  entry: consoleEntrySchema,
})
export type BrowserConsoleEvent = z.infer<typeof consoleEventSchema>

export function parseConsoleEvent(
  payload: unknown,
): BrowserConsoleEvent | null {
  const parsed = consoleEventSchema.safeParse(payload)
  return parsed.success ? parsed.data : null
}

const networkEventSchema = z.object({
  session_id: z.string(),
  entry: networkEntrySchema,
})
export type BrowserNetworkEvent = z.infer<typeof networkEventSchema>

export function parseNetworkEvent(
  payload: unknown,
): BrowserNetworkEvent | null {
  const parsed = networkEventSchema.safeParse(payload)
  return parsed.success ? parsed.data : null
}

const frameEventSchema = z.object({
  session_id: z.string(),
  frame: z.string(),
  width: z.number(),
  height: z.number(),
  frame_seq: z.number(),
  timestamp: z.number(),
})
export type BrowserFrameEvent = z.infer<typeof frameEventSchema>

export function parseFrameEvent(payload: unknown): BrowserFrameEvent | null {
  const parsed = frameEventSchema.safeParse(payload)
  return parsed.success ? parsed.data : null
}

/**
 * Unwrap a transcript output into the worker's plain result. Through the
 * harness, results arrive as `{content:[{type:'text', text:<stringified
 * result>}, ...], details}`; the text block is authoritative, `details` is
 * the fallback cross-check. Direct bus results pass through untouched.
 */
export function decodeBrowserResult(output: unknown): unknown {
  if (!output || typeof output !== 'object' || Array.isArray(output)) {
    return output
  }
  const obj = output as Record<string, unknown>
  if (!Array.isArray(obj.content)) return output
  for (const block of obj.content) {
    if (!block || typeof block !== 'object') continue
    const b = block as Record<string, unknown>
    if (b.type !== 'text' || typeof b.text !== 'string') continue
    try {
      return JSON.parse(b.text) as unknown
    } catch {
      break
    }
  }
  if (obj.details != null) return obj.details
  return output
}

/**
 * Session id carried by a `browser::*` function call, wherever the worker
 * put it: the result (`sessions::start`), the harness result envelope
 * around it, or the request payload (everything else).
 */
export function browserSessionIdFromCall(
  input: unknown,
  output: unknown,
): string | null {
  const fromObject = (value: unknown): string | null => {
    if (!value || typeof value !== 'object' || Array.isArray(value)) return null
    const obj = value as Record<string, unknown>
    if (typeof obj.session_id === 'string' && obj.session_id.length > 0) {
      return obj.session_id
    }
    return fromObject(obj.details)
  }
  return (
    fromObject(decodeBrowserResult(output)) ??
    fromObject(output) ??
    fromObject(input)
  )
}

export { errorMessage } from '@iii-dev/console-ui/format'

/** `3m ago` / `just now` for a unix-seconds or millisecond timestamp. */
export function formatAgo(input: number): string {
  const rel = formatRelative(input)
  return rel === '' ? '—' : rel === 'just now' ? rel : `${rel} ago`
}

/** 24-hour clock for a console/network entry timestamp. Shared by the live
 * panels and the chat function-call views. */
export function formatTime(timestamp: number): string {
  return new Date(timestamp).toLocaleTimeString(undefined, { hour12: false })
}

/** Badge variant for a console entry level (`consoleLevelTone` mapped to the
 * Badge component's variant names). */
export function levelBadgeVariant(level: string): 'default' | 'warn' | 'alert' {
  const tone = consoleLevelTone(level)
  return tone === 'ink' ? 'default' : tone
}

export function consoleLevelTone(level: string): 'ink' | 'warn' | 'alert' {
  switch (level) {
    case 'error':
    case 'exception':
      return 'alert'
    case 'warning':
      return 'warn'
    default:
      return 'ink'
  }
}

const PICKED_TEXT_LIMIT = 80

/**
 * Selector-ish summary from the picked element's attributes, restricted to
 * id/class/name/type (never the raw outer_html).
 */
export function pickedSelector(element: BrowserPickedElement): string {
  const base = elementLabel(
    element.tag,
    element.attributes.id,
    element.attributes.class,
  )
  const extras = (['name', 'type'] as const)
    .filter((attr) => element.attributes[attr])
    .map((attr) => `[${attr}="${element.attributes[attr]}"]`)
    .join('')
  return `${base}${extras}`
}

/**
 * What a dropped pin points at: `selector "text" (ref e12)`. The ref is the
 * handle `browser::act` / `browser::styles::read` take, so an agent reading
 * the note can reach the element directly. Never includes outer_html.
 */
export function pinLabel(evt: BrowserPickedEvent): string {
  const el = evt.element
  // The document roots carry the whole page's text (and its styles); the
  // selector alone says enough about them.
  const text = ROOT_TAGS.has(el.tag)
    ? ''
    : el.text.replace(/\s+/g, ' ').trim().slice(0, PICKED_TEXT_LIMIT)
  const summary = text.length > 0 ? ` "${text}"` : ''
  return `${pickedSelector(el)}${summary} (ref ${el.ref})`
}

const ROOT_TAGS = new Set(['html', 'body', 'head'])

export async function listBrowserSessions(
  iii: ExtensionIii,
): Promise<BrowserSessionInfo[]> {
  const res = await iii.call<unknown>(BROWSER_SESSIONS_LIST_FUNCTION_ID, {})
  const parsed = sessionListSchema.safeParse(res)
  if (!parsed.success) return []
  return (parsed.data.sessions ?? [])
    .map((raw) => {
      const session = sessionInfoSchema.safeParse(raw)
      return session.success ? session.data : null
    })
    .filter((s): s is BrowserSessionInfo => s !== null)
}

export async function startBrowserSession(
  iii: ExtensionIii,
  options: { url?: string; incognito?: boolean; profile?: string; preview?: boolean } = {},
): Promise<BrowserSessionStart | null> {
  const res = await iii.call<unknown>(BROWSER_SESSIONS_START_FUNCTION_ID, {
    ...(options.url ? { url: options.url } : {}),
    ...(options.incognito ? { incognito: true } : {}),
    ...(options.profile ? { profile: options.profile } : {}),
    // A tab a surface opens on purpose (the page's new-tab button, "Open
    // in browser") is shown by that surface: no console pops a preview.
    ...(options.preview === false ? { preview: false } : {}),
  })
  const parsed = sessionStartSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export async function stopBrowserSession(
  iii: ExtensionIii,
  sessionId: string,
): Promise<void> {
  await iii.call(BROWSER_SESSIONS_STOP_FUNCTION_ID, {
    session_id: sessionId,
  })
}

const navigateSchema = z.object({
  ok: z.boolean(),
  url: z.string(),
  error: z.string().optional(),
  /** The url was a file: it downloaded and the tab stayed on its page. */
  download: z
    .object({ guid: z.string(), file_name: z.string() })
    .optional(),
})
export type BrowserNavigateResult = z.infer<typeof navigateSchema>

/** Navigate the tab. Resolves even when the site failed to load — like a
 * browser, the tab then shows Chromium's error page and `error` says why —
 * and as soon as a url that is a file starts downloading (`download`). */
export async function navigateBrowser(
  iii: ExtensionIii,
  sessionId: string,
  url: string,
): Promise<BrowserNavigateResult | null> {
  const res = await iii.call<unknown>(BROWSER_NAVIGATE_FUNCTION_ID, {
    session_id: sessionId,
    url,
  })
  const parsed = navigateSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export async function controlBrowserHistory(
  iii: ExtensionIii,
  sessionId: string,
  action: 'back' | 'forward' | 'reload',
): Promise<BrowserHistoryResult | null> {
  const res = await iii.call<unknown>(BROWSER_HISTORY_FUNCTION_ID, {
    session_id: sessionId,
    action,
  })
  const parsed = historySchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export async function readBrowserDoctor(
  iii: ExtensionIii,
): Promise<BrowserDoctorInfo | null> {
  const res = await iii.call<unknown>(BROWSER_DOCTOR_FUNCTION_ID, {})
  const parsed = doctorSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export async function takeBrowserScreenshot(
  iii: ExtensionIii,
  sessionId: string,
): Promise<BrowserScreenshot | null> {
  const res = await iii.call<unknown>(BROWSER_SCREENSHOT_FUNCTION_ID, {
    session_id: sessionId,
  })
  return parseScreenshotOutput(res)
}

export interface BrowserClickOptions {
  button?: 'left' | 'right' | 'middle'
  clickCount?: number
}

export async function clickBrowserAt(
  iii: ExtensionIii,
  sessionId: string,
  x: number,
  y: number,
  options: BrowserClickOptions = {},
): Promise<void> {
  await iii.call(BROWSER_ACT_FUNCTION_ID, {
    session_id: sessionId,
    action: 'click',
    x,
    y,
    ...(options.button ? { button: options.button } : {}),
    ...(options.clickCount ? { click_count: options.clickCount } : {}),
  })
}

export async function scrollBrowserAt(
  iii: ExtensionIii,
  sessionId: string,
  x: number,
  y: number,
  deltaY: number,
): Promise<void> {
  await iii.call(BROWSER_ACT_FUNCTION_ID, {
    session_id: sessionId,
    action: 'scroll',
    x,
    y,
    delta_y: deltaY,
  })
}

export async function typeBrowserText(
  iii: ExtensionIii,
  sessionId: string,
  text: string,
): Promise<void> {
  await iii.call(BROWSER_ACT_FUNCTION_ID, {
    session_id: sessionId,
    action: 'type',
    text,
  })
}

export async function pressBrowserKey(
  iii: ExtensionIii,
  sessionId: string,
  key: string,
): Promise<void> {
  await iii.call(BROWSER_ACT_FUNCTION_ID, {
    session_id: sessionId,
    action: 'press',
    key,
  })
}

export async function hintBrowserPick(
  iii: ExtensionIii,
  sessionId: string,
  x: number,
  y: number,
): Promise<BrowserPickHint | null> {
  const res = await iii.call<unknown>(BROWSER_PICK_HINT_FUNCTION_ID, {
    session_id: sessionId,
    x,
    y,
  })
  const parsed = pickHintSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

const frameSchema = z.object({
  frame: z.string().optional(),
  width: z.number(),
  height: z.number(),
  frame_seq: z.number(),
  timestamp: z.number(),
  active: z.boolean(),
})
export type BrowserFrame = z.infer<typeof frameSchema>

/**
 * A pane that names itself: the worker holds it as a viewer while its lease
 * is renewed (a closed window drops out on its own) and streams frames up to
 * `scale` device pixels per CSS pixel, capped by the `frame_density` setting.
 */
export interface ScreencastViewer {
  id: string
  /** Frame pixels per CSS pixel: the screen's devicePixelRatio. */
  scale: number
  leaseMs: number
}

export async function startBrowserScreencast(
  iii: ExtensionIii,
  sessionId: string,
  /** A corner thumbnail: streams, but never blocks a pane's auto-fit. */
  preview = false,
  /** A named, leased viewer (a pane); omitted, an anonymous one. A repeat
   * start with the same id only renews the lease. */
  viewer?: ScreencastViewer,
): Promise<void> {
  await iii.call(BROWSER_SCREENCAST_START_FUNCTION_ID, {
    session_id: sessionId,
    ...(preview ? { preview: true } : {}),
    ...(viewer
      ? { viewer_id: viewer.id, scale: viewer.scale, lease_ms: viewer.leaseMs }
      : {}),
  })
}

export async function stopBrowserScreencast(
  iii: ExtensionIii,
  sessionId: string,
  /** A corner thumbnail: streams, but never blocks a pane's auto-fit. */
  preview = false,
  /** The named viewer to release; omitted, one anonymous viewer. */
  viewerId?: string,
): Promise<void> {
  await iii.call(BROWSER_SCREENCAST_STOP_FUNCTION_ID, {
    session_id: sessionId,
    ...(preview ? { preview: true } : {}),
    ...(viewerId ? { viewer_id: viewerId } : {}),
  })
}

/**
 * Newest pushed screencast frame; a memory read on the worker, cheap to
 * poll fast. `frame` is absent while `sinceFrame` is still the newest seq.
 */
export async function readBrowserFrame(
  iii: ExtensionIii,
  sessionId: string,
  sinceFrame?: number,
): Promise<BrowserFrame | null> {
  const res = await iii.call<unknown>(BROWSER_FRAME_FUNCTION_ID, {
    session_id: sessionId,
    ...(sinceFrame != null ? { since_frame: sinceFrame } : {}),
  })
  const parsed = frameSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export interface BrowserConsoleReadOptions {
  pattern?: string
  level?: string
  sinceSeq?: number
  limit?: number
}

export async function readBrowserConsole(
  iii: ExtensionIii,
  sessionId: string,
  options: BrowserConsoleReadOptions = {},
): Promise<BrowserConsoleRead | null> {
  const res = await iii.call<unknown>(BROWSER_CONSOLE_READ_FUNCTION_ID, {
    session_id: sessionId,
    ...(options.pattern ? { pattern: options.pattern } : {}),
    ...(options.level ? { level: options.level } : {}),
    ...(options.sinceSeq != null ? { since_seq: options.sinceSeq } : {}),
    ...(options.limit != null ? { limit: options.limit } : {}),
  })
  const parsed = consoleReadSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export interface BrowserNetworkReadOptions {
  pattern?: string
  failedOnly?: boolean
  sinceSeq?: number
  limit?: number
}

export async function readBrowserNetwork(
  iii: ExtensionIii,
  sessionId: string,
  options: BrowserNetworkReadOptions = {},
): Promise<BrowserNetworkRead | null> {
  const res = await iii.call<unknown>(BROWSER_NETWORK_READ_FUNCTION_ID, {
    session_id: sessionId,
    ...(options.pattern ? { pattern: options.pattern } : {}),
    ...(options.failedOnly ? { failed_only: true } : {}),
    ...(options.sinceSeq != null ? { since_seq: options.sinceSeq } : {}),
    ...(options.limit != null ? { limit: options.limit } : {}),
  })
  const parsed = networkReadSchema.safeParse(res)
  return parsed.success ? parsed.data : null
}

export async function startBrowserPick(
  iii: ExtensionIii,
  sessionId: string,
): Promise<void> {
  await iii.call(BROWSER_PICK_START_FUNCTION_ID, {
    session_id: sessionId,
  })
}

/** Resolve the element at a clicked point; the worker emits browser::on-picked.
 * Deterministic (same getNodeForLocation hit-test as the hover hint), unlike
 * a synthesized click through DevTools inspect mode. */
export async function resolveBrowserPick(
  iii: ExtensionIii,
  sessionId: string,
  x: number,
  y: number,
): Promise<void> {
  await iii.call(BROWSER_PICK_RESOLVE_FUNCTION_ID, {
    session_id: sessionId,
    x,
    y,
  })
}

export async function stopBrowserPick(
  iii: ExtensionIii,
  sessionId: string,
): Promise<void> {
  await iii.call(BROWSER_PICK_STOP_FUNCTION_ID, {
    session_id: sessionId,
  })
}

export const BROWSER_FIND_IN_PAGE_FUNCTION_ID = 'browser::find-in-page'
export const BROWSER_ZOOM_FUNCTION_ID = 'browser::zoom'
export const BROWSER_PDF_FUNCTION_ID = 'browser::pdf'

const findSchema = z.object({
  ok: z.boolean(),
  count: z.number(),
  index: z.number(),
  query: z.string(),
})
export type BrowserFindResult = z.infer<typeof findSchema>
export type BrowserFindAction = 'search' | 'next' | 'previous' | 'close'

export async function findInBrowserPage(
  iii: ExtensionIii,
  sessionId: string,
  query: string,
  action: BrowserFindAction = 'search',
  caseSensitive = false,
): Promise<BrowserFindResult> {
  const res = await iii.call<unknown>(BROWSER_FIND_IN_PAGE_FUNCTION_ID, {
    session_id: sessionId,
    query,
    action,
    case_sensitive: caseSensitive,
  })
  const parsed = findSchema.safeParse(res)
  if (!parsed.success) throw new Error('find returned an unexpected shape')
  return parsed.data
}

export const ZOOM_LEVELS = [
  50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200,
] as const
export type BrowserZoomAction = 'in' | 'out' | 'reset' | 'set' | 'read'

const zoomSchema = z.object({ ok: z.boolean(), level: z.number() })

export async function zoomBrowserPage(
  iii: ExtensionIii,
  sessionId: string,
  action: BrowserZoomAction,
  level?: number,
): Promise<number> {
  const res = await iii.call<unknown>(BROWSER_ZOOM_FUNCTION_ID, {
    session_id: sessionId,
    action,
    ...(level !== undefined ? { level } : {}),
  })
  const parsed = zoomSchema.safeParse(res)
  if (!parsed.success) throw new Error('zoom returned an unexpected shape')
  return parsed.data.level
}

const pdfSchema = z.object({
  ok: z.boolean(),
  data: z.string(),
  size_bytes: z.number(),
  file_name: z.string(),
  url: z.string(),
})
export type BrowserPdf = z.infer<typeof pdfSchema>

export async function printBrowserPageToPdf(
  iii: ExtensionIii,
  sessionId: string,
): Promise<BrowserPdf> {
  const res = await iii.call<unknown>(BROWSER_PDF_FUNCTION_ID, {
    session_id: sessionId,
  })
  const parsed = pdfSchema.safeParse(res)
  if (!parsed.success) throw new Error('pdf returned an unexpected shape')
  return parsed.data
}

/** A `File` from base64 bytes, for attachments and downloads. */
export function fileFromBase64(
  base64: string,
  name: string,
  type: string,
): File {
  const binary = atob(base64)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i)
  return new File([bytes], name, { type })
}

/** Hands a file to the browser's own download flow. */
export function downloadFile(file: File): void {
  const url = URL.createObjectURL(file)
  const link = document.createElement('a')
  link.href = url
  link.download = file.name
  link.click()
  window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}

/** `screenshot-<host>-<stamp>.jpg`, safe for a file system. */
export function screenshotFileName(url: string, at = new Date()): string {
  const host = url
    .replace(/^https?:\/\//, '')
    .split(/[/?#]/)[0]
    .replace(/[^a-z0-9.-]+/gi, '-')
    .slice(0, 48)
  const stamp = at.toISOString().replace(/[:.]/g, '-')
  return `screenshot-${host || 'page'}-${stamp}.jpg`
}

export const BROWSER_HISTORY_LIST_FUNCTION_ID = 'browser::history::list'
export const BROWSER_CLEAR_DATA_FUNCTION_ID = 'browser::clear-data'
export const BROWSER_CLEAR_BROWSER_DATA_FUNCTION_ID = 'browser::clear-browser-data'
export const BROWSER_DOWNLOADS_LIST_FUNCTION_ID = 'browser::downloads::list'
export const BROWSER_DOWNLOAD_FUNCTION_ID = 'browser::download'
export const BROWSER_DOWNLOAD_REMOVE_FUNCTION_ID = 'browser::download::remove'
export const BROWSER_ON_DOWNLOAD_CHANGED_FUNCTION_ID = 'browser::on-download-changed'

const historyVisitSchema = z.object({
  url: z.string(),
  title: z.string(),
  timestamp: z.number(),
})
export type BrowserHistoryVisit = z.infer<typeof historyVisitSchema>
const historyListSchema = z.object({ visits: z.array(historyVisitSchema) })

export async function listBrowserHistory(
  iii: ExtensionIii,
  sessionId: string,
  query?: string,
): Promise<BrowserHistoryVisit[]> {
  const res = await iii.call<unknown>(BROWSER_HISTORY_LIST_FUNCTION_ID, {
    session_id: sessionId,
    ...(query ? { query } : {}),
  })
  return historyListSchema.safeParse(res).success
    ? historyListSchema.parse(res).visits
    : []
}

const clearDataSchema = z.object({
  ok: z.boolean(),
  cleared: z.array(z.string()),
})

export async function clearBrowserData(
  iii: ExtensionIii,
  sessionId: string,
): Promise<string[]> {
  const res = await iii.call<unknown>(BROWSER_CLEAR_DATA_FUNCTION_ID, {
    session_id: sessionId,
  })
  return clearDataSchema.safeParse(res).success
    ? clearDataSchema.parse(res).cleared
    : []
}

const clearBrowserDataSchema = z.object({
  ok: z.boolean(),
  closed_pages: z.number(),
  profile_dir: z.string(),
})

/** Wipe a whole profile, the default one unless another is named: every site's
 * cookies, logins, storage, cache and downloads. Its tabs stay and reopen
 * signed out. */
export async function clearAllBrowserData(
  iii: ExtensionIii,
  profile?: string,
): Promise<{ closedPages: number; profileDir: string }> {
  const res = await iii.call<unknown>(
    BROWSER_CLEAR_BROWSER_DATA_FUNCTION_ID,
    profile ? { profile } : {},
  )
  const parsed = clearBrowserDataSchema.safeParse(res)
  if (!parsed.success) throw new Error('clear browser data returned an unexpected shape')
  return { closedPages: parsed.data.closed_pages, profileDir: parsed.data.profile_dir }
}

const downloadRecordSchema = z.object({
  guid: z.string(),
  file_name: z.string(),
  url: z.string(),
  state: z.enum(['in_progress', 'completed', 'canceled']),
  received_bytes: z.number(),
  total_bytes: z.number(),
  started_ms: z.number(),
})
export type BrowserDownload = z.infer<typeof downloadRecordSchema>
const downloadsListSchema = z.object({
  downloads: z.array(downloadRecordSchema),
})

export async function listBrowserDownloads(
  iii: ExtensionIii,
  sessionId: string,
): Promise<BrowserDownload[]> {
  const res = await iii.call<unknown>(BROWSER_DOWNLOADS_LIST_FUNCTION_ID, {
    session_id: sessionId,
  })
  return downloadsListSchema.safeParse(res).success
    ? downloadsListSchema.parse(res).downloads
    : []
}

const downloadSchema = z.object({
  ok: z.boolean(),
  data: z.string(),
  file_name: z.string(),
  size_bytes: z.number(),
})

export async function readBrowserDownload(
  iii: ExtensionIii,
  sessionId: string,
  guid: string,
): Promise<{ file: File } | null> {
  const res = await iii.call<unknown>(BROWSER_DOWNLOAD_FUNCTION_ID, {
    session_id: sessionId,
    guid,
  })
  const parsed = downloadSchema.safeParse(res)
  if (!parsed.success) return null
  try {
    return {
      file: fileFromBase64(
        parsed.data.data,
        parsed.data.file_name,
        'application/octet-stream',
      ),
    }
  } catch {
    return null
  }
}

export async function removeBrowserDownload(
  iii: ExtensionIii,
  sessionId: string,
  guid: string,
): Promise<void> {
  await iii.call(BROWSER_DOWNLOAD_REMOVE_FUNCTION_ID, {
    session_id: sessionId,
    guid,
  })
}

export const BROWSER_RESIZE_FUNCTION_ID = 'browser::resize'

const resizeSchema = z.object({
  ok: z.boolean(),
  width: z.number(),
  height: z.number(),
})

/** Set the session's live viewport to `width` x `height` CSS pixels. */
export async function resizeBrowser(
  iii: ExtensionIii,
  sessionId: string,
  width: number,
  height: number,
  options: { deviceScaleFactor?: number; mobile?: boolean; fit?: boolean } = {},
): Promise<{ width: number; height: number } | null> {
  const res = await iii.call<unknown>(BROWSER_RESIZE_FUNCTION_ID, {
    session_id: sessionId,
    width: Math.round(width),
    height: Math.round(height),
    ...(options.deviceScaleFactor
      ? { device_scale_factor: options.deviceScaleFactor }
      : {}),
    ...(options.mobile ? { mobile: options.mobile } : {}),
    ...(options.fit ? { fit: true } : {}),
  })
  const parsed = resizeSchema.safeParse(res)
  return parsed.success
    ? { width: parsed.data.width, height: parsed.data.height }
    : null
}

export const BROWSER_COOKIES_LIST_FUNCTION_ID = 'browser::cookies::list'
export const BROWSER_COOKIES_SET_FUNCTION_ID = 'browser::cookies::set'
export const BROWSER_COOKIES_CLEAR_FUNCTION_ID = 'browser::cookies::clear'

const cookieSpecSchema = z.object({
  name: z.string(),
  value: z.string(),
  domain: z.string().optional(),
  /** `domain`'s alone, or its subdomains' too; without this a leading dot in
   * `domain` says it. */
  host_only: z.boolean().optional(),
  path: z.string().optional(),
  expires: z.number().optional(),
  secure: z.boolean().optional(),
  http_only: z.boolean().optional(),
  same_site: z.string().optional(),
})
export type BrowserCookie = z.infer<typeof cookieSpecSchema>
const cookiesListSchema = z.object({ cookies: z.array(cookieSpecSchema) })

export async function listBrowserCookies(
  iii: ExtensionIii,
  sessionId: string,
): Promise<BrowserCookie[]> {
  const res = await iii.call<unknown>(BROWSER_COOKIES_LIST_FUNCTION_ID, {
    session_id: sessionId,
  })
  return cookiesListSchema.safeParse(res).success
    ? cookiesListSchema.parse(res).cookies
    : []
}

export async function setBrowserCookies(
  iii: ExtensionIii,
  sessionId: string,
  cookies: BrowserCookie[],
): Promise<{ count: number; refused: number[] }> {
  const res = await iii.call<unknown>(BROWSER_COOKIES_SET_FUNCTION_ID, {
    session_id: sessionId,
    cookies,
  })
  // A worker from before `refused` sets all of them or fails.
  const parsed = z
    .object({ count: z.number(), refused: z.array(z.number()).default([]) })
    .safeParse(res)
  return parsed.success ? parsed.data : { count: 0, refused: [] }
}

export async function clearBrowserCookies(
  iii: ExtensionIii,
  sessionId: string,
): Promise<void> {
  await iii.call(BROWSER_COOKIES_CLEAR_FUNCTION_ID, {
    session_id: sessionId,
  })
}

/**
 * Parse a cookie file into cookie specs. Accepts a JSON array (the shape
 * browser export extensions produce, camelCase or snake_case) or the
 * Netscape `cookies.txt` tab-separated format. Unknown lines are skipped.
 */
function isCookie(c: BrowserCookie | null): c is BrowserCookie {
  return c !== null
}

export function parseCookieFile(text: string): BrowserCookie[] {
  const trimmed = text.trim()
  if (trimmed.startsWith('[') || trimmed.startsWith('{')) {
    try {
      const parsed = JSON.parse(trimmed)
      const list = Array.isArray(parsed) ? parsed : (parsed.cookies ?? [])
      return (list as unknown[])
        .map((raw) =>
          raw && typeof raw === 'object' && !Array.isArray(raw)
            ? cookieFromJson(raw as Record<string, unknown>)
            : null,
        )
        .filter(isCookie)
    } catch {
      return []
    }
  }
  // Not trimmed: the line of a cookie without a value ends in a tab.
  return text
    .split(/\r?\n/)
    .filter(
      (line) =>
        line.trim() !== '' &&
        // #HttpOnly_ marks an HttpOnly cookie, not a comment.
        (!line.startsWith('#') || line.startsWith('#HttpOnly_')),
    )
    .map(cookieFromNetscape)
    .filter(isCookie)
}

function cookieFromJson(raw: Record<string, unknown>): BrowserCookie | null {
  const name = str(raw.name)
  if (name === undefined) return null
  const expiryRaw = raw.expires ?? raw.expirationDate ?? raw.expiry
  const sameSite = str(raw.sameSite ?? raw.same_site)
  const cookie: BrowserCookie = { name, value: str(raw.value) ?? '' }
  const domain = str(raw.domain)
  if (domain) {
    // Without a word on it, the leading dot tells, as in a browser's own list.
    const flag = raw.hostOnly ?? raw.host_only
    scopeTo(cookie, domain, flag == null ? !domain.startsWith('.') : flag !== false)
  }
  const path = str(raw.path)
  if (path) cookie.path = path
  // CDP dumps use expires: -1 for a session cookie; only a real future
  // stamp travels.
  if (typeof expiryRaw === 'number' && expiryRaw > 0) cookie.expires = inSeconds(expiryRaw)
  const secure = bool(raw.secure)
  if (secure !== undefined) cookie.secure = secure
  const httpOnly = bool(raw.httpOnly ?? raw.http_only)
  if (httpOnly !== undefined) cookie.http_only = httpOnly
  if (sameSite) cookie.same_site = normalizeSameSite(sameSite)
  return cookie
}

/** For `domain` alone, or for its subdomains too. A worker from before
 * `host_only` goes by the dot, so that says the same. */
function scopeTo(cookie: BrowserCookie, domain: string, alone: boolean): void {
  const host = domain.replace(/^\.+/, '')
  cookie.domain = alone ? host : `.${host}`
  cookie.host_only = alone
}

/** Some exporters write milliseconds: as seconds that is after the year 5000. */
function inSeconds(expires: number): number {
  return expires > 1e11 ? expires / 1000 : expires
}

function cookieFromNetscape(line: string): BrowserCookie | null {
  const parts = line.split('\t')
  if (parts.length < 7) return null
  const [host, subdomains, path, secure, expires, name, content] = parts
  const domain = host.trim()
  const value = content?.trim()
  if (!name) return null
  const cookie: BrowserCookie = { name, value: value ?? '' }
  if (domain)
    scopeTo(cookie, domain.replace(/^#HttpOnly_/, ''), subdomains?.trim().toUpperCase() !== 'TRUE')
  if (path) cookie.path = path
  cookie.secure = secure?.toUpperCase() === 'TRUE'
  cookie.http_only = domain.startsWith('#HttpOnly_')
  const expiresNum = Number(expires)
  if (Number.isFinite(expiresNum) && expiresNum > 0) cookie.expires = inSeconds(expiresNum)
  return cookie
}

function normalizeSameSite(value: string): string | undefined {
  const v = value.toLowerCase()
  if (v === 'strict') return 'Strict'
  if (v === 'lax') return 'Lax'
  if (v === 'none' || v === 'no_restriction') return 'None'
  return undefined
}

function str(v: unknown): string | undefined {
  return typeof v === 'string' ? v : undefined
}
function bool(v: unknown): boolean | undefined {
  return typeof v === 'boolean' ? v : undefined
}

export const BROWSER_HANDOFF_CONFIRM_FUNCTION_ID = 'browser::handoff::confirm'

/** False when nothing waited for this answer any more. */
export async function confirmBrowserHandoff(
  iii: ExtensionIii,
  sessionId: string,
  handoffId: string,
): Promise<boolean> {
  const res = await iii.call<{ ok?: unknown } | null>(BROWSER_HANDOFF_CONFIRM_FUNCTION_ID, {
    session_id: sessionId,
    handoff_id: handoffId,
  })
  return res?.ok === true
}
