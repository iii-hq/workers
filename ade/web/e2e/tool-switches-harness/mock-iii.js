/*
 * The skills-and-servers harness's engine: in memory, no socket. It answers
 * and merges the way the harness does (harness README, "Skills and MCP
 * servers, on or off") and records every call on
 * `window.__TOOL_SWITCHES__.calls`. `?old` is a harness without the
 * switches, `?skills=slow|empty` and `?servers=missing` the lists' states,
 * `?many` adds sixty skills and `?refuse` fails the first general write.
 */
const parameters = new URLSearchParams(location.search)

const skill = (id, name, title, description, source, extra = {}) => ({
  id,
  name,
  title,
  description,
  source,
  modified_at: '2026-12-27T08:00:00Z',
  disable_model_invocation: false,
  ...extra,
})

const SKILLS = [
  skill(
    'iii/base/claude-code/review',
    'review',
    'Review a change',
    'Reads the diff of a branch and says what is wrong with it, worst first.',
    { kind: 'kit', kit: 'iii/base' },
  ),
  skill('review', 'review', 'Review', 'My own review.', { kind: 'global' }),
  skill(
    'release',
    'release',
    'Cut a release',
    'Bumps the version, writes the changelog and tags the commit.',
    { kind: 'global' },
    { disable_model_invocation: true },
  ),
  skill('sandbox', 'sandbox', 'Sandbox', 'Runs code in a small machine.', {
    kind: 'worker',
    worker: 'sandbox',
  }),
]

if (parameters.has('many')) {
  for (let n = 1; n <= 60; n++) {
    const id = `how-to-${String(n).padStart(2, '0')}`
    SKILLS.push(
      skill(id, id, `How to ${n}`, 'One of the many a worker brings.', {
        kind: 'worker',
        worker: 'docs',
      }),
    )
  }
}

const SERVERS = [
  {
    name: 'linear-work',
    target: 'https://mcp.linear.app/mcp',
    state: 'ready',
    server_info: { name: 'linear', title: 'Linear', version: '1' },
  },
  { name: 'files', target: 'npx', state: 'disabled', server_info: null },
]

const tools = { skills: { 'old-notes': false }, servers: {} }
const settings = () => ({
  descriptions: { agent_writes: true },
  tools: structuredClone(tools),
})

function merge(stored, patch, general) {
  for (const kind of ['skills', 'servers']) {
    for (const [name, on] of Object.entries(patch?.[kind] ?? {})) {
      if (on === null || (general && on)) delete stored[kind][name]
      else stored[kind][name] = on
    }
  }
}

let revision = 1
const projects = [
  {
    id: 'prj_web',
    name: 'acme-web',
    color: 'blue',
    folders: ['/home/demo/acme/web'],
    created_at_ms: 1,
    updated_at_ms: 1,
    tools: { skills: { sandbox: false }, servers: {} },
  },
]

function write(project, { tools: patch, ...fields }) {
  Object.assign(project, fields)
  merge(project.tools, patch, false)
  revision += 1
  return { project: structuredClone(project), moved: 0 }
}

let refuse = parameters.has('refuse')

export const harness = { calls: [] }
window.__TOOL_SWITCHES__ = harness

async function call(functionId, input = {}) {
  harness.calls.push({ functionId, input: structuredClone(input) })
  switch (functionId) {
    case 'harness::projects::list':
      return {
        revision,
        projects: structuredClone(projects),
        ...(parameters.has('old')
          ? {}
          : { tool_switches: ['skills', 'servers'] }),
      }
    case 'harness::chat-settings::get':
      return { settings: settings() }
    case 'harness::chat-settings::set':
      if (refuse) {
        refuse = false
        throw new Error('The disk is full.')
      }
      merge(tools, input.patch.tools, true)
      return { settings: settings() }
    case 'harness::projects::update':
      return write(
        projects.find((p) => p.id === input.id),
        input,
      )
    case 'harness::projects::create': {
      const project = {
        id: `prj_${projects.length}`,
        created_at_ms: 1,
        updated_at_ms: 1,
        tools: { skills: {}, servers: {} },
      }
      projects.push(project)
      return write(project, input)
    }
    case 'directory::skills::list':
      if (parameters.get('skills') === 'slow') return new Promise(() => {})
      return { skills: parameters.get('skills') === 'empty' ? [] : SKILLS }
    case 'mcp-client::servers::list':
      if (parameters.get('servers') === 'missing') {
        throw { code: 'function_not_found', message: 'function not found' }
      }
      return { servers: SERVERS }
    default:
      return null
  }
}

const iii = {
  browserId: 'tool-switches-harness',
  call,
  on: () => () => {},
  observe: () => () => {},
}

export const getIiiClient = async () => iii
