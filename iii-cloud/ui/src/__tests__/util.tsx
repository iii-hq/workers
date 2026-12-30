// Shared by every page suite. The console-ui and hooks mocks come from mocks.setup.ts (vitest setupFiles).
// Each suite calls `usePage()` once.
import type { JsonValue, PageRenderProps } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, vi } from 'vitest'
import { clearAsked } from '../asked'
import { CloudPage } from '../CloudPage'
import { type Board, boards } from '../fixtures'
import { agent } from '../fixtures/base'
import { clearHubStore } from '../hub'
import { onScreen } from '../onScreen'
import type { AgentRun, Status } from '../types'
import { ui } from './hooks-mock'
import { fakeHost, push } from './host'

export { ui }
export const onClose = vi.fn()
/** What the press of a fix allows, word for word: the person approved the one of production. */
export const PRESS = {
  production:
    'Your agent edits a copy of your code, runs it on this machine, pushes it to a branch of its own and opens the pull request, without asking. Your CI runs on that push. Nothing goes live.',
  other:
    'Your agent edits a copy of your code, runs it on this machine and pushes it to a branch of its own, without asking. Your CI runs on that push. Nothing goes live.',
}
/** The press of "Publish with your agent": `it` is what goes. */
export const PRESS_PUBLISH = (it: string) =>
  `Your agent runs ${it} here in a copy of your code, changes the copy only if something breaks, pushes it to a branch of its own and opens the pull request, without asking. Your CI runs on that push. You deploy it.`
/** The same press while "Do it for me" works on the environment: the request goes to its agent. */
export const TO_AUTO = {
  production: (env: string) =>
    `This goes to the agent already working on ${env}. It pushes what it changes to a branch of its own without asking. Nothing goes live.`,
  other: (env: string) =>
    `This goes to the agent already working on ${env}. It pushes what it changes to a branch of its own without asking, and deploys when the check passes.`,
}
/** The same status with "Do it for me" at work on this environment. */
export const withAuto = (s: Status, envId: string, state: AgentRun['state'] = 'working'): Status => ({
  ...s,
  auto_fix: false,
  agent: { ...agent(state), kind: 'auto', environment_id: envId, question: null, problem_ids: [] },
  handoff_brief: null,
})
/** The same status with the message of "Do it for me" left in its chat, not sent. */
export const withUnsentAuto = (s: Status, envId: string): Status => {
  const auto = withAuto(s, envId, 'starting')
  return { ...auto, agent: { ...(auto.agent as AgentRun), draft: true, session_id: null } }
}
/** The same status with this environment production or not, and every other one the other way. */
export const withProduction = (s: Status, envId: string, production: boolean): Status => {
  const p = s.project as NonNullable<Status['project']>
  const flag = <E extends { id: string }>(e: E) => ({ ...e, production: e.id === envId ? production : !production })
  return {
    ...s,
    project: { ...p, environments: p.environments.map(flag), environment: p.environment && flag(p.environment) },
  }
}
/** The mounted page's container and root, fresh for every test (live bindings: read them inside tests). */
export let el: HTMLDivElement
export let root: Root

export function usePage() {
  beforeEach(() => {
    clearAsked()
    clearHubStore()
    sessionStorage.clear()
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
    ui.narrow = false
    ui.panes = {}
    el = document.createElement('div')
    document.body.append(el)
    root = createRoot(el)
  })
  afterEach(() => {
    act(() => root.unmount())
    el.remove()
  })
}

export const lastCall = (calls: { id: string }[]) =>
  calls.filter((c) => c.id !== 'iii-cloud::status').at(-1) as { id: string; payload?: Record<string, unknown> }
export const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))))
/** The person has the agent's window open (it opens by itself only on the Check, in a column of its own). */
export const windowOpen = (...handoffs: string[]) => {
  ui.panes['iii-cloud:mini:open'] = Object.fromEntries(handoffs.map((id) => [id, true]))
}
/** The page's text as seen: without the screen-reader live region (it repeats the page) and the links' hidden hints. */
export const text = () => {
  const copy = el.cloneNode(true) as HTMLElement
  // A screen-reader word stays when it is a step's sentence or the deploy's announcement; the links' hints go.
  for (const n of copy.querySelectorAll('[data-live-region], .iii-cloud-sr'))
    if (n.hasAttribute('data-live-region') || !(n.hasAttribute('aria-live') || n.closest('.iii-cloud-pipe-step')))
      n.remove()
  return copy.textContent ?? ''
}
export const click = (node: Element | null | undefined) => act(async () => void (node as HTMLElement).click())
export const byText = (sel: string, t: string) =>
  [...el.querySelectorAll(sel)].find((n) => n.textContent?.replace(' (opens in a new tab)', '').trim() === t)
/** A button by its text or label; the frame's scope tabs are `tab(…)`, not buttons here. */
export const btn = (t: string) =>
  [...el.querySelectorAll('button')].find(
    (n) => !n.closest('.cl-tabs') && n.textContent?.replace(' (opens in a new tab)', '').trim() === t,
  ) ?? el.querySelector(`button[aria-label="${t}"]`)
/** A scope tab of the frame (Overview, Check, Deployments, Logs ..) by its word. */
export const tab = (t: string) =>
  [...el.querySelectorAll('.cl-tabs [role=tab]')].find((n) => n.firstChild?.textContent === t)
/** A row of a list (the mock renders ListItem as `[role=row]`) whose text starts with `t`. */
export const row = (t: string) => [...el.querySelectorAll('[role=row]')].find((r) => r.textContent?.startsWith(t))
/**
 * Where the page is, as a path: "Home", "Home / Add a project", "Home / registry · dev / Check". In the project's
 * shell the top bar names the project and environment and the place's title says the rest; elsewhere (Home, setup,
 * a phone) it is the path bar.
 */
export const where = () => {
  const top = el.querySelector('nav[aria-label="Location"]')
  if (!top?.querySelector('[aria-label^="Project:"]'))
    return el.querySelector('[role=toolbar] nav, [role=toolbar] h2, .cl-pagehead h2')?.textContent
  const name = (label: string) => top.querySelector(`[aria-label^="${label}"] .iii-cloud-topname`)?.textContent
  // A place's title: the bar's, or a title row of its own (Deployments, canvas Ov6).
  // (the Overview's head is the project's name, not a place's title; Logs has an sr-only h1)
  const place = [
    ...el.querySelectorAll(
      '[role=toolbar] h2, .iii-cloud-placetitle h2, .iii-cloud-set .iii-cloud-ovtitle, .cl-pagehead h2, h1.iii-cloud-sr',
    ),
  ].find((h) => !h.closest('.cl-ov-home'))?.textContent
  // A phone has one switcher for both: "registry · dev".
  const at = [name('Project:'), name('Environment:')].filter(Boolean).join(' · ')
  return `Home / ${at}${place ? ` / ${place}` : ''}`
}
/** The sidebar's environment switch (canvas Ov1): an environment's item in its menu, by name. */
export const envItem = (name: string) =>
  [...el.querySelectorAll('[role=menu][aria-label$=" environments"] [role=menuitemradio]')].find(
    (r) => r.querySelector('.iii-cloud-selitem-name')?.textContent === name,
  )
/** The scope tabs (Overview, Check, Logs, Secrets & variables ..): the one that is the page, by its word. */
export const place = () =>
  [...(el.querySelector('.cl-tabs [role=tab][aria-selected=true]')?.childNodes ?? [])][0]?.textContent
/** Home's table (canvas b01): the projects in order, a project's group, an environment's chip and its words. */
export const homeNames = () =>
  [...el.querySelectorAll('[role=table][aria-label="Projects on this machine"] [role=rowgroup]:not([hidden])')].map(
    (g) => g.getAttribute('aria-label'),
  )
export const homeGroup = (name: string) =>
  el.querySelector(`[role=table][aria-label="Projects on this machine"] [role=rowgroup][aria-label="${name}"]`)
/** An environment's chip of a project. */
export const homeRow = (name: string, env: string) =>
  [...(homeGroup(name)?.querySelectorAll('.iii-cloud-prow-chip') ?? [])].find(
    (r) => r.querySelector('.cl-envchip-name')?.textContent === env,
  )
/** The chip's own tone (ok, warn, alert, info, idle). */
export const homeTone = (name: string, env: string) =>
  homeRow(name, env)?.querySelector('.cl-envchip')?.getAttribute('data-tone')
/** What a chip says: `now` its number ("#40"), `line` the words under its name ("ready · 12:00"), `last` the whole of it (its tooltip: "1 value iii cloud doesn't have yet. · since 14:20"). */
export const homeCell = (name: string, env: string, cell: 'now' | 'last' | 'line') => {
  const chip = homeRow(name, env)
  if (cell === 'last') return chip?.getAttribute('title') ?? chip?.querySelector('.cl-envchip-line')?.textContent
  return chip?.querySelector(cell === 'now' ? '.cl-envchip-num' : '.cl-envchip-line')?.textContent
}
/** A project's ⋮ menu opened, and one of its items by its words. */
export const openMenu = (name: string) =>
  act(
    async () =>
      void homeGroup(name)?.querySelector<HTMLButtonElement>(`button[aria-label="More for ${name}"]`)?.click(),
  )
export const menuItem = (name: string, label: string) =>
  [...(homeGroup(name)?.querySelectorAll('[role=menuitem]') ?? [])].find((b) => b.textContent === label) as
    | HTMLButtonElement
    | undefined
/** The chip that opens an environment from its row. */
export const homeOpen = (name: string, env: string) =>
  homeRow(name, env)?.querySelector('button.cl-envchip') as HTMLButtonElement | null

/** Types into a controlled input the way React sees it. */
export async function type(input: Element | null, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, value)
    input?.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

/** `panelContext` for a mount: a route or an old `{tab}` context. */
export const ctx = (context: unknown, id = 1): Partial<PageRenderProps> => ({
  panelContext: { id, pageId: 'iii-cloud', context: context as JsonValue },
})

/**
 * Answers `iii-cloud::api` (and `::write`) from `map`, keyed by the full path (with `?query` when the call
 * has one, else the bare path); a path not in the map answers 404 the way iii cloud does.
 */
export function cloudAnswers(map: Record<string, unknown>) {
  const answer = (p: Record<string, unknown>) => {
    const path = String(p.path)
    const q = p.query ? `?${new URLSearchParams(p.query as Record<string, string>)}` : ''
    const key = `${path}${q}` in map ? `${path}${q}` : path
    return key in map
      ? { status: 200, body: map[key] }
      : { status: 404, body: { code: 'NOT_FOUND', message: 'No such environment, deployment or resource.' } }
  }
  return { 'iii-cloud::api': answer, 'iii-cloud::api::write': answer }
}

export async function mount(
  status: Parameters<typeof fakeHost>[0],
  extra: Partial<PageRenderProps> = {},
  answers: Parameters<typeof fakeHost>[1] = {},
) {
  const fake = fakeHost(status, answers)
  // As the console mounts it (`page.tsx`): the page is a screen, on a project of its own.
  const h = { ...fake, host: onScreen(fake.host) }
  await act(async () =>
    root.render(<CloudPage host={h.host} panelSide="right" tabId="t" onRequestClose={onClose} {...extra} />),
  )
  await flush()
  return h
}

/** Mounts a board with its context and its cloud answers (`answers` adds or overrides). */
export async function board(id: keyof typeof boards, extra: Partial<PageRenderProps> = {}, answers = {}) {
  // Typed as a Board: an area module keyed with `satisfies` keeps each board's narrow type.
  const b: Board = boards[id]
  const h = await mount(
    b.status,
    { ...(b.context ? ctx(b.context) : {}), ...extra },
    {
      ...cloudAnswers(b.cloud ?? {}),
      ...(b.values ? { 'iii-cloud::values': b.values } : {}),
      ...(b.configImport ? { 'iii-cloud::config::import': b.configImport } : {}),
      ...answers,
    },
  )
  // What the worker pushes once the page follows, as the observer delivers it.
  // (a board whose screen follows nothing, like a deployment that is not this environment's, gets none)
  const follows = (kind: string) =>
    h.calls.some((c) => c.id === 'iii-cloud::stream::follow' && c.payload?.kind === kind)
  if (follows('deployment'))
    for (const event of b.stream?.deployment ?? []) await pushEvent(h, { kind: 'deployment' }, event)
  if (follows('machines')) for (const event of b.stream?.machines ?? []) await pushEvent(h, { kind: 'machines' }, event)
  return h
}

/** One `on-stream` event of the follow the page opened (`match`: its request's fields), inside `act`. */
export async function pushEvent(h: Parameters<typeof push>[0], match: Record<string, unknown>, event: object) {
  await act(async () => push(h, 'stream', match, { type: 'event', event }))
  await flush()
}
