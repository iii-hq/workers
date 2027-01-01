// First, as in src/main.tsx: this scopes storage before anything reads it.
import '@/boot-engine'
import { savePaneChat } from '@/lib/chat-pane-selection'
import { __setIiiClientDepsForTests } from '@/lib/iii-client'
import { savePhoneChatView } from '@/lib/phone-chat-view'
import { demoWorld } from './demo'
import { FakeEngine } from './engine'
import { functionsOf } from './functions'
import { SCENES } from './scenes'
import { Turns } from './turn'

/** Reads the scene off the address and puts its engine where the app looks. */

// Nothing here may reach an engine, whatever the code of the day tries. Only
// Vite's own socket, to this page's server, opens.
const Socket = window.WebSocket
window.WebSocket = class extends Socket {
  constructor(url: string | URL, protocols?: string | string[]) {
    const host = new URL(url, location.href).host
    const own = [protocols].flat().some((name) => name?.startsWith('vite-'))
    if (!own || host !== location.host)
      throw new Error(`phone harness: blocked a socket to ${host}`)
    super(url, protocols)
  }
}

const params = new URLSearchParams(location.search)
export const sceneName = params.get('scene') ?? 'list'
const scene = SCENES[sceneName]
if (!scene)
  throw new Error(
    `No scene "${sceneName}". There is: ${Object.keys(SCENES).join(', ')}`,
  )

const world = demoWorld()
scene.patch?.(world)
if (sceneName === 'noharness')
  for (const row of world.harnesses) row.state = 'soon'

const engine = new FakeEngine()
engine.register(
  functionsOf(
    engine,
    world,
    new Turns(engine, world, Number(params.get('speed') ?? 1)),
  ),
)
for (const worker of [
  'harness',
  'session',
  'memory',
  'kanban',
  'tmux',
  'github',
])
  if (
    !world.workers.includes(worker === 'session' ? 'session-manager' : worker)
  )
    engine.unregister((id) => id.startsWith(`${worker}::`))
for (const provider of ['claude-code', 'openai-codex'])
  if (!world.workers.includes(`provider-${provider}`))
    engine.unregister((id) => id.startsWith(`provider::${provider}::`))

// The chat's own parts that live in the harness worker: the question card and
// the context meter.
engine.onObserved('ade::ui::on-assets-changed', (send) =>
  send({
    op: 'sync',
    assets: ['harness', ...(scene.interfaces ?? [])]
      .filter((worker) => world.workers.includes(worker))
      .flatMap((worker) => [
        { path: `${worker}/styles.css`, kind: 'style', hash: 'dev' },
        { path: `${worker}/page.js`, kind: 'script', hash: 'dev' },
      ]),
  }),
)

__setIiiClientDepsForTests({
  // Only a name to show: `registerWorker` opens nothing.
  resolveWsUrl: () => `ws://${location.host}/ws`,
  resolveNamespace: async () => undefined,
  savedEngine: () => undefined,
  registerWorker: () => engine.sdk(),
})

/** The chat's pane in the demo's workspace (demo.ts): `<tab>:<pane>`. */
const PANE = 'tab-home:pane-chat'
const open = params.get('chat') ?? scene.open
if (params.get('keep') !== '1') {
  localStorage.setItem('iii-chat-last-model', 'anthropic::claude-opus-5-5')
  localStorage.setItem('iii-chat-pinned', JSON.stringify(['webhook-retries']))
  localStorage.setItem(
    'iii-email-prompt',
    JSON.stringify({ status: 'dismissed', activeMs: 0, snoozeUntil: 0 }),
  )
  if (open !== 'list' && open !== 'new') {
    localStorage.setItem('iii-chat-active', open)
    savePaneChat(PANE, open)
  }
  savePhoneChatView(PANE, open === 'list' ? 'list' : 'chat')
}

declare global {
  interface Window {
    /** For the browser's console and shot.mjs. */
    __PHONE_HARNESS__?: {
      scene: string
      scenes: string[]
      engine: FakeEngine
      world: typeof world
      /** Functions the app asked for and the harness does not have. */
      asked: () => string[]
      /** How long the scene takes to show once the app is up, in ms. */
      shows: number
      /** Called once the app is mounted. */
      mounted: () => void
    }
  }
}
window.__PHONE_HARNESS__ = {
  scene: sceneName,
  scenes: Object.keys(SCENES),
  engine,
  world,
  asked: () => engine.asked(),
  shows: scene.shows ?? 0,
  mounted: () => scene.after?.(engine),
}
