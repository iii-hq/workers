import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'
import { test } from 'node:test'
import type { IIIClient } from 'iii-sdk'
import { INSTALL_COMMAND } from '../src/antigravity.ts'
import { CONFIG_ID } from '../src/configuration.ts'
import { registerUi } from '../src/ui.ts'
import { STYLES_CSS } from '../src/ui-page.ts'

// The console's import map serves these to the page; here React builds plain element objects and
// its hooks do nothing, and console-ui components are their names.
const FAKES: Record<string, string> = {
  react: `export const createElement = (type, props, ...children) => ({ type, props: { ...props, children } });
export const useState = (value) => [value, () => {}];
export const useCallback = (fn) => fn;
export const useEffect = () => {};`,
  '@iii-dev/console-ui': `export const SettingsField = 'SettingsField';
export const Badge = 'Badge';`,
}
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier in FAKES) {
      return { url: `data:text/javascript,${encodeURIComponent(FAKES[specifier])}`, shortCircuit: true }
    }
    return nextResolve(specifier, context)
  },
})

type Handler = (payload: any) => Promise<any>

class MockIII {
  readonly functions = new Map<string, Handler>()
  readonly observed: Array<{ source: any; target: string }> = []

  registerFunction(id: string, handler: Handler) {
    this.functions.set(id, handler)
    return {}
  }

  observe(source: unknown, target: string) {
    this.observed.push({ source, target })
    return { onStateChange: () => () => undefined }
  }

  client(): IIIClient {
    return this as unknown as IIIClient
  }
}

function served() {
  const iii = new MockIII()
  registerUi(iii.client())
  return { iii, content: iii.functions.get('provider-antigravity::ui-content') as Handler }
}

test('the content function serves the page and its styles, and the ADE is told about both', async () => {
  const { iii, content } = served()
  const page = await content({ path: 'provider-antigravity/page.js' })
  assert.equal(page.content_type, 'text/javascript')
  assert.ok(
    page.content.startsWith(
      `const CONFIG_ID = ${JSON.stringify(CONFIG_ID)};\nconst INSTALL_COMMAND = ${JSON.stringify(INSTALL_COMMAND)};\n`,
    ),
  )
  assert.deepEqual(await content({ path: 'provider-antigravity/styles.css' }), {
    content: STYLES_CSS,
    content_type: 'text/css',
  })
  await assert.rejects(content({ path: 'provider-antigravity/other.js' }), /unknown ui asset/)
  assert.deepEqual(iii.observed, [
    {
      source: { function_id: 'ade::ui::asset', args: { kind: 'style', path: 'provider-antigravity/styles.css' } },
      target: 'provider-antigravity::ui-content',
    },
    {
      source: { function_id: 'ade::ui::asset', args: { kind: 'script', path: 'provider-antigravity/page.js' } },
      target: 'provider-antigravity::ui-content',
    },
  ])
})

async function loadPage() {
  const { content } = served()
  const { content: source } = await content({ path: 'provider-antigravity/page.js' })
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

// A shallow render: function components are called, so their hooks run against the fake React.
// The fake useState never loads a status, so `status` is handed to SetupGuide directly.
function* elements(node: any, status?: unknown): Generator<any> {
  if (Array.isArray(node)) for (const child of node) yield* elements(child, status)
  else if (typeof node?.type === 'function') {
    const props =
      status && node.type.name === 'SetupGuide' ? { ...node.props, state: { ...node.props.state, status } } : node.props
    yield* elements(node.type(props), status)
  } else if (node && typeof node === 'object') {
    yield node
    yield* elements(node.props.children, status)
  }
}

/** The rendered text: string children and descriptions, in order. */
function textOf(nodes: any[]): string {
  return nodes
    .flatMap((node) => [node.props.description, node.props.children].flat(Infinity))
    .filter((part) => typeof part === 'string' || typeof part === 'number')
    .join(' ')
}

const NOT_INSTALLED = {
  host: 'build-box',
  binary: { path: 'agy', source: 'path', version: null, error: 'agy binary not found (agy)' },
  signed_in: null,
  credentials: { token_file: false, api_key: false, adc: false },
  models: {
    count: 1,
    listed_at: 1,
    error: 'The Antigravity CLI is not installed on build-box',
    error_kind: 'permanent',
  },
  registered: true,
  last_turn_error: null,
  login: { command: 'agy acp --login', cwd: '/home/u' },
}
const SIGNED_OUT = {
  ...NOT_INSTALLED,
  binary: { path: '/home/u/.local/bin/agy', source: 'home', version: '1.5.18', error: null },
  signed_in: false,
  models: {
    count: 1,
    listed_at: 1,
    error: 'The Antigravity CLI is not signed in on build-box. (agy: agy models exited with 1: UNAUTHENTICATED)',
    error_kind: 'auth_expired',
  },
  login: { command: '/home/u/.local/bin/agy acp --login', cwd: '/home/u' },
}

test('the setup checklist walks through installing agy, then signing in, on the worker host', async () => {
  const page = await loadPage()
  let card: () => unknown = () => null
  let form: (form: unknown) => unknown = () => null
  page.default({
    configForms: { register: (_id: string, component: typeof form) => (form = component) },
    providerConfigForms: { register: (_id: string, component: typeof card) => (card = component) },
  })
  const badges = (nodes: any[]) => nodes.filter((node) => node.type === 'Badge').map((node) => node.props.children[0])
  const commands = (nodes: any[]) => nodes.filter((node) => node.type === 'code').map((node) => node.props.children[0])

  const missing = [...elements(card(), NOT_INSTALLED)]
  assert.deepEqual(badges(missing), ['To do', 'Waiting', 'Waiting'], 'sign-in waits for the install')
  assert.deepEqual(commands(missing), [INSTALL_COMMAND])
  const missingText = textOf(missing)
  assert.match(missingText, /Run these on build-box, the machine where provider-antigravity runs\./)
  assert.match(missingText, /not installed on build-box/)
  assert.match(missingText, /~\/\.local\/bin\/agy/)
  assert.match(missingText, /Settings > Antigravity/)

  const signedOut = [...elements(form({ value: { agy_bin: '' }, onChange() {} }), SIGNED_OUT)]
  assert.deepEqual(badges(signedOut), ['Done', 'To do', 'Waiting'])
  assert.deepEqual(commands(signedOut), ['/home/u/.local/bin/agy acp --login'])
  const signedOutText = textOf(signedOut)
  assert.match(signedOutText, /\/home\/u\/\.local\/bin\/agy · ~\/\.local\/bin · agy 1\.5\.18/)
  assert.match(signedOutText, /not signed in on build-box/)
  assert.match(signedOutText, /Over SSH.*open it in your own browser.*paste the code/)
  assert.match(signedOutText, /"modelProvider": "gemini".*GEMINI_API_KEY/)
  assert.match(signedOutText, /AGY_ADC_AUTH=true/)
  assert.match(signedOutText, /Last error: .*agy models exited with 1: UNAUTHENTICATED/, "agy's own text stays visible")
  const turnSignedOut = { ...SIGNED_OUT, last_turn_error: { kind: 'auth_expired', message: 'turn: 401', at: 2 } }
  assert.match(textOf([...elements(card(), turnSignedOut)]), /Last error: turn: 401/, 'a newer signed-out turn wins')

  const links = signedOut.filter((node) => node.type === 'a')
  assert.deepEqual(
    links.map((link) => link.props.href),
    ['https://antigravity.google/docs/install?tab=cli'],
    'only the sign-in docs link shows once agy is installed',
  )
  assert.deepEqual(
    missing.filter((node) => node.type === 'a').map((link) => link.props.href),
    ['https://antigravity.google/docs/getting-started?tab=cli'],
  )
  for (const link of [...links, ...missing.filter((node) => node.type === 'a')]) {
    assert.equal(link.props.target, '_blank')
    assert.equal(link.props.rel, 'noopener noreferrer')
  }

  const ready = [
    ...elements(card(), {
      ...SIGNED_OUT,
      signed_in: true,
      credentials: { token_file: true, api_key: false, adc: false },
      models: { count: 7, listed_at: 1, error: null },
    }),
  ]
  assert.deepEqual(badges(ready), ['Done', 'Done', 'Done'])
  assert.match(textOf(ready), /Signed in · Google sign-in token.*7 models in the model picker/)
})

test('the page is an ES module whose setup registers the settings form and the provider card', async () => {
  const page = await loadPage()
  const registered: string[] = []
  const slot = (name: string) => ({
    register: (id: string, component: unknown) => registered.push(`${name}:${id}:${typeof component}`),
  })
  page.default({ configForms: slot('configForms'), providerConfigForms: slot('providerConfigForms') })
  assert.deepEqual(registered, [
    'configForms:provider-antigravity:function',
    'providerConfigForms:antigravity:function',
  ])
  page.default({ configForms: slot('configForms') }) // an older console without the provider slot
})

test('the agy path field has the id the ADE focuses for a Settings search hit or a field link', async () => {
  const page = await loadPage()
  let form: (form: unknown) => unknown = () => null
  page.default({ configForms: { register: (_id: string, component: typeof form) => (form = component) } })
  const field = [...elements(form({ value: { agy_bin: '' }, onChange() {} }))].find(
    (node) => node.type === 'SettingsField',
  )
  // pathToDomId(['agy_bin']) in the ADE's Configuration page.
  assert.equal(field?.props.id, 'configuration-field-agy_bin')
})

test('every style rule is scoped to the provider-antigravity scope', () => {
  const selectors = STYLES_CSS.split('}')
    .map((rule) => rule.split('{')[0].trim())
    .filter(Boolean)
    .flatMap((selector) => selector.split(',').map((part) => part.trim()))
  assert.ok(selectors.length > 0)
  for (const selector of selectors) assert.ok(selector.startsWith('[data-iii-ui="provider-antigravity"] '), selector)
})
