import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import test from 'node:test'
import esbuild from 'esbuild'

const EXPECTED_IDS = [
  'a2ui',
  'acp-client',
  'approval-gate',
  'bridge',
  'chat-server',
  'claude-code',
  'codex',
  'computer',
  'cursor',
  'devin',
  'document',
  'editor',
  'email',
  'fp',
  'github',
  'grok',
  'harness',
  'http',
  'memory',
  'memory-consolidate',
  'opencode',
  'openwiki',
  'pdf',
  'pi',
  'provider-xai',
  'pubsub',
  'queue',
  'rbac-proxy',
  'sandbox-code-runner',
  'security-scan',
  'session-manager',
  'shell',
  'slack',
  'tailscale',
  'telegram-bot',
  'vscode',
  'web',
  'workflow',
  'worktree',
]

async function loadManifest() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/manifest.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

async function loadTracePreferences() {
  const result = await esbuild.build({
    entryPoints: ['src/injectable-ui-form/preferences.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

async function loadStructuredValueHelpers() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/structured-value.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

async function loadConfigurationNormalization() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/normalization.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

async function loadConfigurationValues() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/value.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

async function loadSpecHelpers() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/spec-helpers.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

async function loadModelCatalog() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/model-catalog.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

test('manifest covers the 39 worker-owned configuration entries', async () => {
  const manifest = await loadManifest()
  assert.doesNotThrow(() => manifest.validateWorkerConfigurationManifest())
  assert.equal(manifest.workerConfigurationManifest.length, 39)
  assert.equal(new Set(manifest.workerConfigurationIds).size, 39)
  assert.deepEqual([...manifest.workerConfigurationIds].sort(), EXPECTED_IDS)
  assert.equal(manifest.workerConfigurationIds.includes('shell-ui'), false)
})

test('entry registers every manifest id explicitly', async () => {
  const manifest = await loadManifest()
  const entry = await readFile('config-form.tsx', 'utf8')
  for (const id of manifest.workerConfigurationIds) {
    assert.match(
      entry,
      new RegExp(
        `host\\.configForms\\.register\\('${id.replace(/[.*+?^${}()|[\\]\\\\]/g, '\\$&')}'`,
      ),
      `missing explicit registration for ${id}`,
    )
  }
})

test('acp-client edits a map of agents, each with a string map for env', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('acp-client')
  const agents = spec.sections[0].fields[0]
  assert.equal(agents.kind, 'object-map')
  assert.deepEqual(agents.path, ['agents'])
  const env = agents.fields.find((f) => f.path.join('.') === 'env')
  assert.equal(env.kind, 'dynamic-map')
  // Not 'Name': the agent's own Name field sits in the same panel.
  assert.equal(env.keyLabel, 'Variable name')
  assert.deepEqual(agents.createValue, { name: '', command: '', args: [] })
  assert.deepEqual(manifest.declaredFields(spec), [...spec.expectedFields].sort())
})

test('a new agent gets a default id the acp-client id rule accepts; other maps keep theirs', async () => {
  const manifest = await loadManifest()
  const { defaultMapKey } = await loadConfigurationValues()
  const agents = manifest.workerConfigurationSpecs.get('acp-client').sections[0].fields[0]
  const id = defaultMapKey(agents, { 'agent-1': {} })
  assert.equal(id, 'agent-2')
  assert.match(id, /^[a-z][a-z0-9-]*$/)
  const mail = manifest.workerConfigurationSpecs
    .get('email')
    .sections.flatMap((s) => s.fields)
    .find((f) => f.kind === 'object-map')
  assert.equal(defaultMapKey(mail, {}), 'account_1')
  assert.equal(defaultMapKey({ itemLabel: 'Named queue' }, { named_queue_2: {} }), 'named_queue_3')
})

test('acp-client says next to mode that the agent runs commands with no iii approval', async () => {
  const manifest = await loadManifest()
  const agents = manifest.workerConfigurationSpecs.get('acp-client').sections[0].fields[0]
  const mode = agents.fields.find((f) => f.path.join('.') === 'mode')
  assert.match(mode.description, /no iii approval/)
})

test('acp-client states the checks an agent entry must pass', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('acp-client')
  const agents = spec.sections[0].fields[0]
  assert.match(agents.description, /`client` is reserved/)
  assert.match(agents.description, /Up to 60 characters/)
  assert.match(agents.description, /starting with a letter/)
  const field = (path) => agents.fields.find((f) => f.path.join('.') === path)
  assert.match(field('name').description, /Up to 48 characters/)
  assert.match(field('cwd').description, /`~` isn’t expanded/)
  for (const timeout of spec.sections[1].fields.filter((f) => f.kind === 'number')) {
    assert.equal(timeout.max, 604800, timeout.path.join('.'))
  }
})

test('acp-client has a switch, on by default, for the iii command line note', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('acp-client')
  const iiiCli = spec.sections[1].fields.find((f) => f.path.join('.') === 'iii_cli')
  assert.equal(iiiCli.kind, 'switch')
  assert.equal(iiiCli.label, 'Tell agents about the iii CLI')
  assert.equal(
    iiiCli.description,
    'Agents learn to call iii functions with `iii call`. Applies to agents started after the change.',
  )
  assert.equal(iiiCli.defaultValue, true)
  assert.ok(spec.expectedFields.includes('iii_cli'))
})

test('acp-client has a select for permission requests that stores "chat", true, "edits" or false', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('acp-client')
  const paths = spec.sections[1].fields.map((f) => f.path.join('.'))
  assert.equal(paths.indexOf('auto_allow'), paths.indexOf('iii_cli') + 1)
  const autoAllow = spec.sections[1].fields.find((f) => f.path.join('.') === 'auto_allow')
  assert.equal(autoAllow.kind, 'select')
  assert.equal(autoAllow.label, 'Permission requests')
  assert.deepEqual(
    autoAllow.options.map((o) => [o.value, o.label]),
    [
      ['"chat"', "Follow the chat's permission mode"],
      ['true', 'Allow every request'],
      ['"edits"', "Allow file changes in the chat's folder, ask for the rest"],
      ['false', 'Ask for every request'],
    ],
  )
  assert.equal(autoAllow.json, true)
  assert.equal(autoAllow.defaultValue, '"chat"')
  // acp-client reads a value it does not know as "ask": the form offers that one in its place.
  assert.equal(autoAllow.rawFallback, 'false')
  assert.ok(spec.expectedFields.includes('auto_allow'))

  const values = await loadConfigurationValues()
  assert.equal(values.jsonChoice(undefined, '"chat"'), '"chat"')
  assert.equal(values.jsonChoice('chat', '"chat"'), '"chat"')
  assert.equal(values.jsonChoice(true, 'true'), 'true')
  assert.equal(values.jsonChoice(false, 'true'), 'false')
  assert.equal(values.jsonChoice('edits', 'true'), '"edits"')
  // A hand-written value is no choice: the form shows it as it is.
  assert.equal(values.jsonChoice('all', 'true'), '"all"')
  assert.equal(values.jsonChoice('true', 'true'), '"true"')
  assert.deepEqual(['true', '"edits"', 'false', 'x'].map(values.jsonChoiceValue), [true, 'edits', false, 'x'])
  // An environment value's default names its choice, as JSON text or as a bare word.
  const texts = ['true', '"edits"', 'false']
  assert.equal(values.jsonSelectLiteralForRawValue('${AUTO_ALLOW:false}', texts, 'false'), 'false')
  assert.equal(values.jsonSelectLiteralForRawValue('${AUTO_ALLOW:edits}', texts, 'false'), '"edits"')
  assert.equal(values.jsonSelectLiteralForRawValue('${AUTO_ALLOW:"edits"}', texts, 'false'), '"edits"')
  assert.equal(values.jsonSelectLiteralForRawValue('${AUTO_ALLOW:true}', texts, 'false'), 'true')
  assert.equal(values.jsonSelectLiteralForRawValue('${AUTO_ALLOW}', texts, 'false'), 'false')
  assert.equal(values.jsonSelectLiteralForRawValue('${AUTO_ALLOW:all}', texts, 'false'), 'false')
  assert.equal(values.jsonSelectLiteralForRawValue('all', texts, 'false'), 'false')

  // The worker's default entry has no key, so the select shows its default.
  const normalization = await loadConfigurationNormalization()
  const shown = normalization.normalizeWorkerConfiguration('acp-client', { agents: {} })
  assert.equal('auto_allow' in shown, false)
  const saved = values.setAtPath(shown, autoAllow.path, values.jsonChoiceValue('"edits"'))
  assert.deepEqual(saved, { agents: {}, auto_allow: 'edits' })
})

test('acp-client has a switch, on by default, for ACP version 2 with Codex', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('acp-client')
  const paths = spec.sections[1].fields.map((f) => f.path.join('.'))
  assert.equal(paths.indexOf('protocol_v2'), paths.indexOf('auto_allow') + 1)
  const protocolV2 = spec.sections[1].fields.find((f) => f.path.join('.') === 'protocol_v2')
  assert.equal(protocolV2.kind, 'switch')
  assert.equal(protocolV2.label, 'Speak ACP version 2 with Codex')
  assert.equal(protocolV2.defaultValue, true)
  assert.ok(spec.expectedFields.includes('protocol_v2'))

  // The worker's default entry has no key, so the switch shows its default.
  const normalization = await loadConfigurationNormalization()
  const shown = normalization.normalizeWorkerConfiguration('acp-client', { agents: {} })
  assert.equal('protocol_v2' in shown, false)
  const values = await loadConfigurationValues()
  const saved = values.setAtPath(shown, protocolV2.path, false)
  assert.deepEqual(saved, { agents: {}, protocol_v2: false })
})

test('acp-client has the switches, on by default, that find agent CLIs', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('acp-client')
  const section = spec.sections[2]
  assert.equal(section.title, 'Finding agents')
  assert.deepEqual(
    section.fields.map((f) => f.path.join('.')),
    ['auto_detect', 'login_shell_path'],
  )
  const [autoDetect, loginShellPath] = section.fields
  assert.equal(autoDetect.kind, 'switch')
  assert.equal(autoDetect.label, 'Find installed agent CLIs')
  assert.equal(
    autoDetect.description,
    'Adds every agent CLI found on this computer. To hide one, add its id with Disabled on.',
  )
  assert.equal(autoDetect.defaultValue, true)
  assert.equal(loginShellPath.kind, 'switch')
  assert.equal(loginShellPath.label, 'Read PATH from the login shell')
  assert.equal(
    loginShellPath.description,
    'Also looks in the folders your login shell adds to PATH.',
  )
  assert.equal(loginShellPath.defaultValue, true)
  assert.deepEqual(spec.expectedFields.slice(-2), ['auto_detect', 'login_shell_path'])
  assert.deepEqual(manifest.declaredFields(spec), [...spec.expectedFields].sort())

  const normalization = await loadConfigurationNormalization()
  const shown = normalization.normalizeWorkerConfiguration('acp-client', { agents: {} })
  assert.equal('auto_detect' in shown, false)
  assert.equal('login_shell_path' in shown, false)
  const values = await loadConfigurationValues()
  assert.deepEqual(values.setAtPath(shown, autoDetect.path, false), { agents: {}, auto_detect: false })
})

test('the ide configuration entry (ui_form "ide") renders the shell spec', async () => {
  const entry = await readFile('config-form.tsx', 'utf8')
  assert.match(entry, /host\.configForms\.register\('ide', configurationForm\('shell'\)\)/)
  assert.match(entry, /host\.configForms\.register\('shell', configurationForm\('shell'\)\)/)
})

test('IDE worktrees show both defaults and let a disk limit of zero be saved', async () => {
  const manifest = await loadManifest()
  const ide = manifest.workerConfigurationSpecs.get('shell')
  const [group] = ide.sections.find((section) => section.title === 'Worktrees').fields
  assert.deepEqual(group.path, ['worktrees'])
  const [free, fast, packages] = group.fields
  assert.deepEqual([free.kind, free.path, free.min, free.placeholder], ['number', ['keep_free_mb'], 0, '10240'])
  assert.deepEqual([fast.kind, fast.path, fast.defaultValue], ['switch', ['fast_checkout'], true])
  assert.deepEqual([packages.kind, packages.path, packages.defaultValue], ['switch', ['packages'], true])
  const { setAtPath } = await loadConfigurationValues()
  const value = { worktrees: { packages: false } }
  assert.deepEqual(setAtPath(value, [...group.path, ...free.path], 0), { worktrees: { packages: false, keep_free_mb: 0 } })
})

test('ide declares commit-message controls: a model with its thinking level, and multiline instructions', async () => {
  const manifest = await loadManifest()
  const ide = manifest.workerConfigurationSpecs.get('shell')
  const section = ide.sections.find((candidate) => candidate.title === 'Commit messages')
  const [commitMessages] = section.fields
  assert.equal(commitMessages.kind, 'object')
  assert.equal(commitMessages.path.join('.'), 'commit_messages')

  const [model, instructions] = commitMessages.fields
  assert.equal(model.kind, 'model')
  assert.equal(model.thinkingKey, 'thinking')
  assert.equal(model.thinkingDefault, 'low')
  assert.equal(model.optional, true)
  // Unset, the router's small model writes: not the chat's, as in other forms.
  assert.equal(model.placeholder, 'Default')
  assert.equal(instructions.kind, 'text')
  assert.equal(instructions.multiline, true)
  assert.equal(instructions.optional, true)

  const declared = manifest.declaredFields(ide)
  for (const leaf of ['commit_messages.model', 'commit_messages.thinking', 'commit_messages.instructions']) {
    assert.ok(declared.includes(leaf), `${leaf} is declared`)
    assert.ok(ide.expectedFields.includes(leaf), `${leaf} is expected`)
  }
})

test('harness declares the co-author switch, on by default like the Rust default', async () => {
  const manifest = await loadManifest()
  const harness = manifest.workerConfigurationSpecs.get('harness')
  const field = harness.sections.flatMap((section) => section.fields).find((f) => f.path.join('.') === 'co_author')
  assert.equal(field?.kind, 'switch')
  assert.equal(field.defaultValue, true)
  assert.ok(harness.expectedFields.includes('co_author'))
})

test('a model field declares its thinking sibling as a second leaf, and only when it has one', async () => {
  const manifest = await loadManifest()
  const helpers = await loadSpecHelpers()
  const specOf = (...fields) => ({ sections: [{ title: 't', fields }] })
  assert.deepEqual(
    manifest.declaredFields(specOf(helpers.model('a.b.model', 'Model', undefined, { thinkingKey: 'effort' }))),
    ['a.b.effort', 'a.b.model'],
  )
  assert.deepEqual(manifest.declaredFields(specOf(helpers.model('model', 'Model'))), ['model'])
})

async function loadModule(entry) {
  const result = await esbuild.build({
    entryPoints: [entry],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  const source = result.outputFiles[0].text
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

test('iii-sandbox custom images become choices that show the OCI ref; presets are not desktops', async () => {
  const { sandboxCatalogChoices } = await loadModule('src/configuration-forms/specs/sandbox-catalog.ts')
  assert.deepEqual(
    sandboxCatalogChoices({
      images: [
        { kind: 'preset', name: 'python', oci_ref: 'docker.io/iiidev/python:latest' },
        { kind: 'custom', name: ' desktop ', oci_ref: 'ghcr.io/trycua/linux:24.04-slim' },
        { kind: 'custom', name: 'bare' },
        { name: '   ' },
        null,
      ],
    }),
    [
      { value: 'desktop', label: 'desktop — ghcr.io/trycua/linux:24.04-slim' },
      { value: 'bare', label: 'bare' },
    ],
  )
  for (const unreadable of [undefined, null, {}, { images: 'nope' }, 'nope']) {
    assert.deepEqual(sandboxCatalogChoices(unreadable), [])
  }
})

test('remote choices follow the static ones and never hide the stored value', async () => {
  const { mergeChoices } = await loadModule('src/configuration-forms/remote-choices.ts')
  const fixed = [{ value: 'a', label: 'A' }]
  const remote = [
    { value: 'a', label: 'A again' },
    { value: 'b', label: 'B' },
  ]
  assert.deepEqual(mergeChoices(fixed, remote, 'b'), [
    { value: 'a', label: 'A' },
    { value: 'b', label: 'B' },
  ])
  // The catalog is down or dropped it: the configured value stays selectable.
  assert.deepEqual(mergeChoices(fixed, [], 'gone'), [
    { value: 'a', label: 'A' },
    { value: 'gone', label: 'gone', description: 'Not listed by the running worker' },
  ])
  assert.deepEqual(mergeChoices([], [], ''), [])
  assert.deepEqual(mergeChoices([], [], undefined), [])
})

test('computer picks its sandbox image from the live catalog and sizes the VM', async () => {
  const manifest = await loadManifest()
  const fields = manifest.workerConfigurationSpecs.get('computer').sections.flatMap((section) => section.fields)
  const byPath = (path) => fields.find((field) => field.path.join('.') === path)
  const image = byPath('sandbox_image')
  assert.equal(image.kind, 'select')
  assert.equal(image.optional, true)
  assert.equal(image.optionsFrom.functionId, 'sandbox::catalog::list')
  assert.deepEqual(image.optionsFrom.choices({ images: [{ name: 'desktop', oci_ref: 'r' }] })[0].value, 'desktop')
  assert.equal(byPath('sandbox_memory_mb').kind, 'number')
  assert.equal(byPath('sandbox_cpus').kind, 'number')
})

test('computer picks its judge provider from the judges registered next to the hub in its namespace', async () => {
  const manifest = await loadManifest()
  const fields = manifest.workerConfigurationSpecs.get('computer').sections.flatMap((section) => section.fields)
  const judge = fields.find((field) => field.path.join('.') === 'judge_provider')
  assert.equal(judge.kind, 'judge-provider')
  assert.equal(judge.optional, true)
  assert.equal(judge.owner, 'computer::run')

  const { judgeCatalog, statusProblem, judgeOptions, judgeSetup, operationNote } = await loadModule(
    'src/configuration-forms/judge-providers.ts',
  )
  const row = (function_id, namespace = 'proj') => ({ function_id, namespace, metadata: { internal: true } })
  const listed = {
    functions: [
      row('computer::run'),
      row('judge::evaluate'),
      row('judge-typesafe::evaluate'),
      row('judge-typesafe::status'),
      row('judge-clef::evaluate'),
      row('judge-clef::models::list'),
      // A provider that only registered its status is not one yet; another project's is not ours.
      row('judge-openai::status'),
      row('judge-decider::evaluate', 'other'),
      row('judge::evaluate', 'other'),
      { function_id: 7 },
      null,
    ],
  }
  assert.deepEqual(judgeCatalog(listed, 'computer::run'), {
    namespace: 'proj',
    hub: true,
    providers: [
      { key: 'clef', hosted: false },
      { key: 'typesafe', hosted: true },
    ],
  })
  // Without the owner registered, the hub's namespace stands in; without either, nothing is usable.
  assert.equal(judgeCatalog({ functions: [row('judge::evaluate', 'x')] }, 'computer::run').namespace, 'x')
  for (const unreadable of [undefined, null, {}, { functions: 'nope' }]) {
    assert.deepEqual(judgeCatalog(unreadable, 'computer::run'), { namespace: '', hub: false, providers: [] })
  }

  assert.equal(statusProblem({ configured: true }), null)
  assert.equal(statusProblem({}), null)
  assert.equal(statusProblem({ configured: false, reason: ' TYPESAFE_API_KEY is not set ' }), 'TYPESAFE_API_KEY is not set')
  assert.equal(statusProblem({ configured: false }), 'No usable API key')

  const providers = [
    { key: 'clef', hosted: false, problem: null },
    { key: 'typesafe', hosted: true, problem: 'TYPESAFE_API_KEY is not set' },
  ]
  assert.deepEqual(judgeOptions(providers, 'semif'), [
    { value: 'clef', label: 'clef', description: 'Local model, loads on first use', disabled: false },
    { value: 'typesafe', label: 'typesafe', description: 'TYPESAFE_API_KEY is not set', disabled: true },
    { value: 'semif', label: 'semif', description: 'judge-semif is not installed' },
  ])
  assert.equal(judgeOptions(providers, 'clef').length, 2)

  const compose = { projects: [{ namespace: 'proj', containers: [{ container: 'judge', state: 'stopped' }] }] }
  const usable = judgeCatalog(listed, 'computer::run')
  assert.equal(judgeSetup(usable, compose), null, 'a registered hub and provider need nothing')
  assert.deepEqual(judgeSetup({ ...usable, hub: false }, compose), { start: ['judge'], add: [] })
  assert.deepEqual(judgeSetup({ ...usable, hub: false }, null), { start: [], add: ['judge'] })
  assert.deepEqual(judgeSetup({ ...usable, providers: [] }, compose), { start: [], add: ['judge-typesafe'] })

  assert.equal(
    operationNote({ phase: 'installing', completed: 1, total: 3, last_event: { container: 'judge', detail: 'downloading' } }),
    'installing · judge · downloading · 1 of 3',
  )
  assert.equal(operationNote({}), null)
})

test('router catalog rows become picker options the way the agent editor maps them', async () => {
  const catalog = await loadModelCatalog()
  const options = catalog.modelOptionsFromCatalog({
    models: [
      {
        id: ' sonnet ',
        provider: 'anthropic',
        display_name: ' Claude Sonnet ',
        context_window: 200000,
        supports_thinking: true,
        supports_vision: false,
        reasoning_efforts: [{ effort: ' low ', description: ' Fast ' }, { effort: '' }, null, { effort: 'high' }],
      },
      { id: 'openai::gpt', provider: 'openai' },
      { id: 'bare' },
      { id: '   ', provider: 'x' },
      null,
    ],
  })
  assert.deepEqual(options, [
    {
      id: 'anthropic::sonnet',
      label: 'Claude Sonnet',
      contextWindow: 200000,
      supportsThinking: true,
      supportsVision: false,
      reasoningEfforts: [{ effort: 'low', description: 'Fast' }, { effort: 'high', description: undefined }],
    },
    {
      id: 'openai::gpt',
      label: 'openai::gpt',
      contextWindow: undefined,
      supportsThinking: undefined,
      supportsVision: undefined,
      reasoningEfforts: undefined,
    },
    {
      id: 'bare',
      label: 'bare',
      contextWindow: undefined,
      supportsThinking: undefined,
      supportsVision: undefined,
      reasoningEfforts: undefined,
    },
  ])
  for (const unreadable of [undefined, null, {}, { models: 'nope' }, 'nope']) {
    assert.deepEqual(catalog.modelOptionsFromCatalog(unreadable), [])
  }
})

test('the stored model stays selectable when the catalog does not list it', async () => {
  const catalog = await loadModelCatalog()
  const listed = [{ id: 'anthropic::sonnet', label: 'Sonnet' }]
  assert.equal(catalog.withStoredModel(listed, null), listed)
  assert.equal(catalog.withStoredModel(listed, 'anthropic::sonnet'), listed)
  assert.deepEqual(catalog.withStoredModel(listed, 'openai::gone'), [
    ...listed,
    { id: 'openai::gone', label: 'openai::gone', supportsThinking: true },
  ])
  assert.deepEqual(catalog.withStoredModel([], 'openai::gone'), [
    { id: 'openai::gone', label: 'openai::gone', supportsThinking: true },
  ])
})

// The automatic model rule. memory/tests/fixtures/automatic-model-cases.json is
// the one case table; `automatic_model` in memory/src/extract.rs and
// memory-consolidate/src/llm.rs runs it too. Change the rule there first.
test('the automatic model follows the shared case table', async () => {
  const catalog = await loadModelCatalog()
  const cases = JSON.parse(
    await readFile(new URL('../../memory/tests/fixtures/automatic-model-cases.json', import.meta.url), 'utf8'),
  )
  assert.ok(cases.length > 0)
  for (const c of cases) {
    const pick = catalog.automaticModel(
      catalog.providerRowsFromList({ providers: c.providers }),
      catalog.modelOptionsFromCatalog({ models: c.models }),
    )
    // The Rust twins name each skip; this copy only needs to know nothing is usable.
    assert.deepEqual(pick, c.expect.error ? null : { id: c.expect.model, reason: c.expect.reason }, c.name)
  }
})

test('an unreadable provider list has no rows', async () => {
  const catalog = await loadModelCatalog()
  for (const unreadable of [undefined, null, {}, { providers: 'nope' }, { providers: [null, { id: ' ' }] }]) {
    assert.deepEqual(catalog.providerRowsFromList(unreadable), [])
  }
})

test('a model field shows each catalog state', async () => {
  const catalog = await loadModelCatalog()
  const providers = catalog.providerRowsFromList({
    providers: [{ id: 'anthropic', available: true, configured: true, credential_env_var: null, default_model: 'sonnet' }],
  })
  const options = [
    { id: 'anthropic::sonnet', label: 'Claude Sonnet' },
    { id: 'anthropic::opus', label: 'Claude Opus' },
  ]
  const settled = { options, providers, loading: false, failed: false, automatic: true }
  const state = (overrides) => catalog.modelFieldState({ ...settled, stored: null, ...overrides })

  // Loading: no pick yet; the stored model stays selectable.
  const loading = { options: [], providers: [], loading: true }
  assert.deepEqual(state(loading), {
    value: null,
    options: [],
    automaticLabel: 'Automatic',
    notice: 'none',
    meta: undefined,
  })
  assert.deepEqual(state({ ...loading, stored: 'openai::gpt' }).options, [
    { id: 'openai::gpt', label: 'openai::gpt', supportsThinking: true },
  ])
  assert.equal(state({ ...loading, stored: 'openai::gpt' }).meta, undefined)

  // Unset, resolved: the row and the trigger name the model.
  assert.equal(state({}).automaticLabel, 'Automatic · Claude Sonnet')
  assert.equal(state({}).notice, 'none')

  // Unset, nothing usable: a warning, but only where unset means automatic.
  const nothing = state({ providers: [] })
  assert.equal(nothing.automaticLabel, catalog.NO_USABLE_MODEL_LABEL)
  assert.equal(nothing.notice, 'no-usable-model')
  assert.equal(state({ providers: [], automatic: false }).notice, 'none')
  assert.equal(state({ providers: [], stored: 'anthropic::opus' }).notice, 'none')

  // Pinned and listed.
  assert.deepEqual(state({ stored: 'anthropic::opus' }), {
    value: 'anthropic::opus',
    options,
    automaticLabel: 'Automatic · Claude Sonnet',
    notice: 'none',
    meta: undefined,
  })

  // A bare id with one owner reads as that option; with two it stays bare and says why.
  assert.equal(state({ stored: 'opus' }).value, 'anthropic::opus')
  assert.equal(state({ stored: 'opus' }).meta, undefined)
  const twoOwners = [...options, { id: 'bedrock::opus', label: 'Opus' }]
  assert.equal(state({ options: twoOwners, stored: 'opus' }).value, 'opus')
  assert.equal(state({ options: twoOwners, stored: 'opus' }).meta, 'Listed by more than one provider')

  // Pinned but not listed: kept and selected.
  const gone = state({ stored: 'openai::gone' })
  assert.equal(gone.value, 'openai::gone')
  assert.equal(gone.options.at(-1).id, 'openai::gone')
  assert.equal(gone.meta, 'Not in the router catalog')

  // Router unreachable: nothing is known, so nothing is called missing.
  const down = state({ options: [], providers: [], failed: true, stored: 'openai::gone' })
  assert.equal(down.notice, 'unreachable')
  assert.equal(down.automaticLabel, 'Automatic')
  assert.equal(down.meta, undefined)
  assert.equal(down.value, 'openai::gone')
  // A retry keeps the notice, and the focused Retry button in it, until the router answers.
  assert.equal(state({ options: [], providers: [], failed: true, loading: true }).notice, 'unreachable')
})

test('memory and memory-consolidate model fields are automatic pickers', async () => {
  const manifest = await loadManifest()
  const fieldOf = (id, path) =>
    manifest.workerConfigurationSpecs
      .get(id)
      .sections.flatMap((section) => section.fields)
      .find((field) => field.path.join('.') === path)
  for (const [id, path] of [
    ['memory', 'extraction_model'],
    ['memory-consolidate', 'llm_model'],
  ]) {
    const field = fieldOf(id, path)
    assert.equal(field.kind, 'model', `${id}.${path}`)
    assert.equal(field.automatic, true, `${id}.${path}`)
    assert.equal(field.thinkingKey, undefined, `${id}.${path} declares one leaf`)
    assert.match(field.description, /Automatic uses your first available provider's default model\./)
  }
  assert.doesNotMatch(JSON.stringify(manifest.workerConfigurationManifest), /first router model/)
})

async function loadMemoryProviders() {
  const result = await esbuild.build({
    entryPoints: ['src/configuration-forms/memory-providers.ts'],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent',
  })
  return import(`data:text/javascript;base64,${Buffer.from(result.outputFiles[0].text).toString('base64')}`)
}

test('memory opens with privacy, then each feature that calls a model', async () => {
  const manifest = await loadManifest()
  const { sections } = manifest.workerConfigurationSpecs.get('memory')
  assert.deepEqual(
    sections.map((section) => section.title),
    ['Privacy', 'Extraction', 'Embeddings', 'Storage and recall', 'Learned rules'],
  )
  const fields = sections.flatMap((section) => section.fields)
  const byPath = (path) => fields.find((field) => field.path.join('.') === path)
  // An entry stored before the switch existed reads as off, as in Rust.
  assert.equal(byPath('local_only').defaultValue, undefined)
  assert.equal(byPath('extraction_model').localOnlyKey, 'local_only')
  const provider = byPath('embedding_provider')
  assert.equal(provider.optional, true)
  assert.equal(provider.optionsFrom.functionId, 'router::embed::providers')
  assert.deepEqual(
    provider.optionsFrom.choices({
      providers: [
        { id: 'openai', display_name: 'OpenAI', configured: false, locality: 'remote' },
        { id: 'minilm', display_name: 'minilm', configured: true, locality: 'local' },
        { id: 'custom', configured: true },
        { id: ' ' },
      ],
    }),
    [
      { value: 'openai', label: 'OpenAI (remote, not configured)' },
      { value: 'minilm', label: 'minilm (local)' },
      { value: 'custom', label: 'custom (location unknown)' },
    ],
  )
  assert.deepEqual(provider.optionsFrom.choices(undefined), [])
})

test('memory asks about the draft: cleared choices are automatic, templates stay out', async () => {
  const { providersRequest } = await loadMemoryProviders()
  assert.deepEqual(providersRequest({}), {
    extraction_model: '',
    embedding_provider: '',
    embedding_model: '',
    local_only: false,
  })
  assert.deepEqual(
    providersRequest({
      local_only: '${MEMORY_LOCAL}',
      extraction_enabled: false,
      embeddings_enabled: true,
      extraction_model: null,
      embedding_provider: ' minilm ',
      embedding_model: '${EMBEDDING_MODEL:nomic}',
    }),
    {
      extraction_model: '',
      embedding_provider: 'minilm',
      extraction_enabled: false,
      embeddings_enabled: true,
    },
  )
})

test('memory says when a template keeps an edit out of the preview', async () => {
  const { templateNote } = await loadMemoryProviders()
  const draft = { embedding_provider: '${EMBEDDER:minilm}', extraction_model: 'llamacpp::qwen' }
  assert.match(templateNote('embeddings', draft), /environment variable/)
  assert.equal(templateNote('extraction', draft), '')
  assert.match(templateNote('extraction', { local_only: '${LOCAL}' }), /environment variable/)
  assert.equal(templateNote('embeddings', {}), '')
})

test('memory says where each feature sends data and when that can cost money', async () => {
  const { featureView, memoryProvidersFrom } = await loadMemoryProviders()
  const read = (extraction, embeddings = { state: 'off' }) => memoryProvidersFrom({ extraction, embeddings })
  assert.equal(memoryProvidersFrom(undefined), null)
  assert.equal(memoryProvidersFrom({ extraction: { state: 'new-state' }, embeddings: { state: 'off' } }), null)

  const remote = read({
    state: 'ready',
    provider: 'anthropic',
    provider_name: 'Anthropic',
    model: 'anthropic::claude-fixture',
    locality: 'remote',
    reason: 'provider_default',
    last_error: 'provider error 429',
  })
  const view = featureView('extraction', remote.extraction)
  assert.equal(view.badge.label, 'Remote')
  assert.equal(view.lines[0], 'Anthropic · anthropic::claude-fixture')
  assert.match(view.lines.join(' '), /Automatic: .*may charge/)
  assert.equal(view.problem, 'provider error 429')
  assert.deepEqual(featureView('embeddings', remote.embeddings).lines, ['Nothing is sent.'])

  const local = read({ state: 'ready', provider: 'llamacpp', locality: 'local', reason: 'pinned' })
  assert.match(featureView('extraction', local.extraction).lines.join(' '), /no provider charge/)

  // A provider that does not say, or a router that reports nothing, is never called local.
  const silent = read({ state: 'ready', provider: 'custom' })
  assert.equal(featureView('extraction', silent.extraction).badge.label, 'Unknown')
  assert.match(featureView('extraction', silent.extraction).lines.join(' '), /Treat it as remote/)

  // A backfill failure is not a recall failure, and an untried model is not called confirmed.
  const waiting = read({ state: 'off' }, { ...remote.embeddings, state: 'ready', provider: 'openai', model: 'm', confirmed: false, backfill_error: 'bank main: 429' })
  const pending = featureView('embeddings', waiting.embeddings)
  assert.match(pending.lines.join(' '), /Not confirmed yet/)
  assert.equal(pending.problem, 'Some memories are not embedded yet. bank main: 429')

  // Blocked: what stops, and where it would go once allowed, before it is allowed.
  const blocked = read({ state: 'blocked', detail: 'local-only mode: none' })
  const held = featureView('extraction', blocked.extraction, remote.extraction)
  assert.equal(held.badge.label, 'Blocked')
  assert.match(held.lines[0], /not remembered/)
  assert.match(held.lines[1], /With Local only off, it goes to Anthropic .*may charge/)
  assert.equal(featureView('embeddings', blocked.extraction).lines.length, 1)
})

test('memory-consolidate groups schedule, scope and model', async () => {
  const manifest = await loadManifest()
  const spec = manifest.workerConfigurationSpecs.get('memory-consolidate')
  assert.deepEqual(
    spec.sections.map((section) => [section.title, section.fields.map((field) => field.path.join('.'))]),
    [
      ['Schedule', ['enabled', 'interval_hours', 'dry_run']],
      ['Scope and limits', ['banks', 'max_supersedes_per_run', 'max_llm_calls_per_run']],
      [
        'Model assistance',
        [
          'llm_model',
          'llm_assist_enabled',
          'promote_corroboration_threshold',
          'semantic_enabled',
          'promote_decisions_enabled',
          'verify_enabled',
          'alias_merge_enabled',
        ],
      ],
    ],
  )
  const fields = spec.sections.flatMap((section) => section.fields)
  const byPath = (path) => fields.find((field) => field.path.join('.') === path)
  assert.equal(byPath('max_llm_calls_per_run').min, 0)
  // Rust defaults: the semantic tier and alias merge are on, the promote and verify tiers are off.
  assert.equal(byPath('semantic_enabled').defaultValue, true)
  assert.equal(byPath('alias_merge_enabled').defaultValue, true)
  assert.equal(byPath('promote_decisions_enabled').defaultValue, undefined)
  assert.equal(byPath('verify_enabled').defaultValue, undefined)
})

test('banks says what an empty list means', async () => {
  const manifest = await loadManifest()
  const banks = manifest.workerConfigurationSpecs
    .get('memory-consolidate')
    .sections.flatMap((section) => section.fields)
    .find((field) => field.path.join('.') === 'banks')
  assert.equal(banks.kind, 'string-list')
  assert.equal(banks.emptyLabel, 'Every bank')
  assert.equal(banks.addLabel, 'Add bank')
  assert.equal(banks.description, 'Only these banks are consolidated.')
})

test('queue declares explicit controls for every known adapter', async () => {
  const manifest = await loadManifest()
  const queue = manifest.workerConfigurationSpecs.get('queue')
  const adapter = queue.sections
    .flatMap((section) => section.fields)
    .find((field) => field.path.join('.') === 'adapter')

  assert.equal(adapter.kind, 'variant')
  assert.deepEqual(
    adapter.options.map((option) => option.value),
    ['builtin', 'redis', 'rabbitmq', 'in_memory', 'file_based'],
  )
  assert.equal(
    adapter.options.some((option) => option.fields.some((field) => field.kind === 'structured-value')),
    false,
  )
  assert.deepEqual(
    adapter.options.find((option) => option.value === 'builtin').defaultValue,
    { name: 'builtin', config: { store_method: 'in_memory' } },
  )
})

test('variant selection preserves opaque and future adapter settings', async () => {
  const values = await loadConfigurationValues()
  const opaqueConfig = `\${QUEUE_ADAPTER_CONFIG}`
  const declaredPaths = [
    ['config', 'redis_url'],
    ['config', 'amqp_url'],
  ]
  const rabbitDefaults = {
    name: 'rabbitmq',
    config: { amqp_url: 'amqp://localhost:5672' },
  }

  const opaque = values.selectVariantValue(
    { name: 'redis', config: opaqueConfig, future: true },
    'name',
    'config',
    'rabbitmq',
    rabbitDefaults,
    declaredPaths,
    true,
  )
  assert.deepEqual(opaque, {
    name: 'rabbitmq',
    config: opaqueConfig,
    future: true,
  })

  const futureAdapter = values.selectVariantValue(
    {
      name: 'next-generation',
      config: { amqp_url: 'amqp://future', future_option: { keep: true } },
      future: true,
    },
    'name',
    'config',
    'rabbitmq',
    rabbitDefaults,
    declaredPaths,
    false,
  )
  assert.deepEqual(futureAdapter, {
    name: 'rabbitmq',
    config: {
      amqp_url: 'amqp://future',
      future_option: { keep: true },
    },
    future: true,
  })
})

test('known object variants replace declared fields and retain unknown siblings', async () => {
  const values = await loadConfigurationValues()
  const next = values.selectVariantValue(
    {
      name: 'redis',
      config: {
        redis_url: 'redis://remote',
        future_option: { keep: true },
      },
      future: true,
    },
    'name',
    'config',
    'rabbitmq',
    { name: 'rabbitmq', config: { amqp_url: 'amqp://localhost:5672' } },
    [
      ['config', 'redis_url'],
      ['config', 'amqp_url'],
    ],
    true,
  )

  assert.deepEqual(next, {
    name: 'rabbitmq',
    config: {
      future_option: { keep: true },
      amqp_url: 'amqp://localhost:5672',
    },
    future: true,
  })
})

test('adapter structured-value controls cover every JSON shape without text serialization', async () => {
  const helpers = await loadStructuredValueHelpers()
  const cases = [
    [{ nested: true }, 'object'],
    [[1, 'two'], 'list'],
    ['text', 'string'],
    [42, 'number'],
    [false, 'boolean'],
    [null, 'null'],
  ]
  for (const [value, kind] of cases) {
    assert.equal(helpers.structuredValueKind(value), kind)
    assert.equal(helpers.structuredValueKind(helpers.emptyStructuredValue(kind)), kind)
  }
})

test('renaming a structured adapter key preserves order, nested values and collision safety', async () => {
  const helpers = await loadStructuredValueHelpers()
  const original = {
    redis_url: 'redis://localhost',
    nested: { sentinels: ['one', 'two'] },
  }
  assert.deepEqual(
    helpers.renameStructuredKey(original, 'redis_url', 'endpoint'),
    {
      endpoint: 'redis://localhost',
      nested: { sentinels: ['one', 'two'] },
    },
  )
  assert.equal(
    helpers.renameStructuredKey(original, 'redis_url', 'nested'),
    original,
  )
})

test('legacy computer and tailscale envelopes migrate without losing unrelated values', async () => {
  const values = await loadConfigurationValues()

  for (const [wrapper, editedField, editedValue] of [
    ['computer', 'max_sessions', 9],
    ['tailscale', 'allow_funnel', true],
  ]) {
    const root = {
      tenant: { keep: true },
      [editedField]: 'stale-flat-value',
      [wrapper]: {
        [editedField]: wrapper === 'computer' ? 3 : false,
        future_worker_field: { keep: true },
      },
    }
    const editable = values.legacyConfigurationValue(root, wrapper)
    assert.equal(editable[editedField], wrapper === 'computer' ? 3 : false)

    const migrated = values.migrateLegacyConfiguration(
      root,
      wrapper,
      { ...editable, [editedField]: editedValue },
      [editedField],
    )
    assert.equal(Object.hasOwn(migrated, wrapper), false)
    assert.equal(migrated[editedField], editedValue)
    assert.deepEqual(migrated.tenant, { keep: true })
    assert.deepEqual(migrated.future_worker_field, { keep: true })
  }
})

test('computer and tailscale declarative specs opt into their legacy envelopes', async () => {
  const manifest = await loadManifest()
  assert.equal(manifest.workerConfigurationSpecs.get('computer').legacyWrapper, 'computer')
  assert.equal(manifest.workerConfigurationSpecs.get('tailscale').legacyWrapper, 'tailscale')
})

test('typed controls preserve environment values and derive deliberate literal replacements', async () => {
  const values = await loadConfigurationValues()

  assert.equal(values.isRawTypedValue('${PORT:3111}'), true)
  assert.equal(values.isEnvironmentValue('${PORT}'), true)
  assert.equal(values.numberLiteralForRawValue('${PORT:3111}', 1), 3111)
  assert.equal(values.numberLiteralForRawValue('${PORT}', 7), 7)

  assert.equal(values.booleanLiteralForRawValue('${HEADLESS:true}', false), true)
  assert.equal(values.booleanLiteralForRawValue('${HEADLESS:FALSE}', true), false)
  assert.equal(values.booleanLiteralForRawValue('${HEADLESS}', true), true)

  // A hand-edited `0` or `1` reads as off in the worker, so the switch shows off.
  assert.equal(values.switchChecked(undefined, true), true)
  assert.equal(values.switchChecked(null, true), true)
  assert.equal(values.switchChecked(false, true), false)
  assert.equal(values.switchChecked(true, false), true)
  assert.equal(values.switchChecked(0, true), false)
  assert.equal(values.switchChecked(1, true), false)
  assert.equal(values.switchChecked({}, true), false)

  assert.equal(
    values.selectLiteralForRawValue(
      '${MODE:auto}',
      ['manual', 'auto', 'full'],
      'manual',
    ),
    'auto',
  )
  assert.equal(
    values.selectLiteralForRawValue(
      '${MODE}',
      ['manual', 'auto', 'full'],
      'manual',
    ),
    'manual',
  )
})

test('the setup switch reads on by default and keeps worker_sources when set', async () => {
  const preferences = await loadTracePreferences()
  assert.equal(preferences.onboardingAutoOpen({}), true)
  assert.equal(preferences.onboardingAutoOpen({ onboarding: { auto_open: true } }), true)
  assert.equal(preferences.onboardingAutoOpen({ onboarding: { auto_open: false } }), false)

  const sources = { judge: '/src/judge' }
  const off = preferences.withOnboardingAutoOpen({ http_port: 3113, onboarding: { worker_sources: sources } }, false)
  assert.deepEqual(off, { http_port: 3113, onboarding: { worker_sources: sources, auto_open: false } })
  assert.equal(preferences.onboardingAutoOpen(off), false)
})

test('trace preference edits preserve opaque view and sibling fields', async () => {
  const preferences = await loadTracePreferences()
  const value = {
    futureRoot: { keep: true },
    traces: {
      futureTracePreference: 'keep',
      activeViewId: 'view-a',
      views: [
        {
          id: 'view-a',
          name: 'Original',
          groupBy: 'iii.session.id',
          filters: { status: 'error' },
          futureViewField: { keep: true },
        },
      ],
      spanFilters: {
        hiddenGroups: ['old'],
        futureSpanFilter: { keep: true },
      },
    },
  }

  const renamed = preferences.renameTraceView(value, 'view-a', 'Renamed')
  assert.equal(renamed.traces.views[0].name, 'Renamed')
  assert.deepEqual(renamed.traces.views[0].futureViewField, { keep: true })
  assert.deepEqual(renamed.traces.views[0].filters, { status: 'error' })

  const filtered = preferences.withTraceFilterList(
    renamed,
    'hiddenWorkers',
    ['console', 'console', '  context-manager  '],
  )
  assert.deepEqual(filtered.traces.spanFilters.hiddenWorkers, [
    'console',
    'context-manager',
  ])
  assert.deepEqual(filtered.traces.spanFilters.futureSpanFilter, { keep: true })
  assert.equal(filtered.traces.futureTracePreference, 'keep')
  assert.deepEqual(filtered.futureRoot, { keep: true })
})

test('removing the active trace view selects all traces without rewriting siblings', async () => {
  const preferences = await loadTracePreferences()
  const value = {
    traces: {
      activeViewId: 'view-a',
      views: [
        { id: 'view-a', name: 'A', custom: true },
        { id: 'view-b', name: 'B', custom: true },
      ],
      followTurns: true,
    },
  }
  const next = preferences.removeTraceView(value, 'view-a')
  assert.equal(next.traces.activeViewId, null)
  assert.deepEqual(next.traces.views, [
    { id: 'view-b', name: 'B', custom: true },
  ])
  assert.equal(next.traces.followTurns, true)
})

test('telegram aliases migrate with Rust timeout precedence and preserve future fields', async () => {
  const normalization = await loadConfigurationNormalization()
  const value = {
    bot_token: 'token',
    harness_send_timeout_ms: 1200,
    approval_timeout_ms: 2300,
    state_timeout_ms: 3400,
    thinking_display: 'compact',
    use_rich: true,
    edit_throttle_ms: 50,
    futureRoot: { keep: true },
    updates: {
      name: 'webhook',
      futureAdapterField: ['keep'],
      config: {
        url: 'https://engine.example/telegram-bot/webhook',
        secret: 'secret',
        futureWebhookField: { keep: true },
      },
    },
  }

  const next = normalization.normalizeTelegramBotConfiguration(value)

  assert.equal(next.timeout_ms, 1200)
  assert.equal(next.harness_send_timeout_ms, undefined)
  assert.equal(next.approval_timeout_ms, undefined)
  assert.equal(next.state_timeout_ms, undefined)
  assert.equal(next.thinking_display, undefined)
  assert.equal(next.use_rich, undefined)
  assert.equal(next.edit_throttle_ms, undefined)
  assert.deepEqual(next.futureRoot, { keep: true })
  assert.equal(
    next.updates.config.base_url,
    'https://engine.example/telegram-bot/webhook',
  )
  assert.equal(next.updates.config.url, undefined)
  assert.equal(next.updates.config.secret, 'secret')
  assert.deepEqual(next.updates.config.futureWebhookField, { keep: true })
  assert.deepEqual(next.updates.futureAdapterField, ['keep'])
})

test('telegram canonical keys win while known aliases are removed', async () => {
  const normalization = await loadConfigurationNormalization()
  const value = {
    timeout_ms: 9000,
    harness_send_timeout_ms: 1200,
    futureRoot: 'keep',
    updates: {
      name: 'webhook',
      config: {
        base_url: 'https://canonical.example',
        url: 'https://legacy.example/telegram-bot/webhook',
        futureWebhookField: 42,
      },
    },
  }

  const next = normalization.normalizeTelegramBotConfiguration(value)

  assert.equal(next.timeout_ms, 9000)
  assert.equal(next.harness_send_timeout_ms, undefined)
  assert.equal(next.futureRoot, 'keep')
  assert.equal(next.updates.config.base_url, 'https://canonical.example')
  assert.equal(next.updates.config.url, undefined)
  assert.equal(next.updates.config.futureWebhookField, 42)
})

test('telegram null timeout aliases follow Option fallback without coercion', async () => {
  const normalization = await loadConfigurationNormalization()
  const value = {
    timeout_ms: null,
    harness_send_timeout_ms: null,
    approval_timeout_ms: 2300,
    state_timeout_ms: 3400,
  }

  const next = normalization.normalizeTelegramBotConfiguration(value)
  assert.equal(next.timeout_ms, 2300)
  assert.equal(next.harness_send_timeout_ms, undefined)
  assert.equal(next.approval_timeout_ms, undefined)
  assert.equal(next.state_timeout_ms, undefined)
})

test('github normalization shows effective notification defaults without overriding stored values', async () => {
  const normalization = await loadConfigurationNormalization()
  const stored = {
    token: '',
    webhooks: { enabled: true, notifications: { profile: 'agent_actionable', quiet_ms: 5000 }, future: 1 },
  }
  const shown = normalization.normalizeWorkerConfiguration('github', stored)
  assert.equal(shown.webhooks.enabled, true)
  assert.equal(shown.webhooks.future, 1)
  assert.equal(shown.webhooks.queue, 'github-webhooks')
  assert.equal(shown.webhooks.notifications.profile, 'agent_actionable')
  assert.equal(shown.webhooks.notifications.quiet_ms, 5000)
  assert.equal(shown.webhooks.notifications.max_wait_ms, 120000)
  assert.equal(shown.webhooks.notifications.suppress_bot_noise, true)
  assert.deepEqual(shown.webhooks.notifications.ignored_actors, [])
  assert.equal(stored.webhooks.notifications.max_wait_ms, undefined, 'input is not mutated')
  const legacy = normalization.normalizeWorkerConfiguration('github', { token: '' })
  assert.equal(legacy.webhooks.notifications.profile, 'all')
  assert.equal(normalization.normalizeWorkerConfiguration('github', shown), shown, 'complete values are stable')
})

test('normalization leaves unrelated and already canonical values untouched', async () => {
  const normalization = await loadConfigurationNormalization()
  const canonical = {
    timeout_ms: 5000,
    updates: {
      name: 'webhook',
      config: { base_url: 'https://engine.example', future: true },
    },
    futureRoot: { keep: true },
  }
  const otherWorker = {
    url: 'https://example.test',
    approval_timeout_ms: 1234,
  }
  const futureAdapter = {
    updates: {
      name: 'future-adapter',
      config: { url: 'future-specific-value', keep: true },
    },
  }

  assert.equal(
    normalization.normalizeTelegramBotConfiguration(canonical),
    canonical,
  )
  assert.equal(
    normalization.normalizeWorkerConfiguration('http', otherWorker),
    otherWorker,
  )
  assert.equal(
    normalization.normalizeTelegramBotConfiguration('future-shape'),
    'future-shape',
  )
  assert.equal(
    normalization.normalizeTelegramBotConfiguration(futureAdapter),
    futureAdapter,
  )
})
