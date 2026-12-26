/** The settings and the addresses of an environment, as iii cloud keeps them. */
import type { Json } from './world'

export const environment = (more: Json = {}): Json => ({
  id: 'cour-prod',
  project_id: 'courier',
  name: 'production',
  production: true,
  protected: true,
  branch: 'main',
  deploy_trigger: 'push',
  manifest: 'worker-compose.yaml',
  status: 'active',
  url: 'https://courier.acme.example',
  settings: {
    build_command: 'pnpm build',
    release: { worker: 'api', command: 'pnpm migrate', timeout: '5m' },
    healthcheck: { path: '/healthz', timeout: '30s' },
    web: { serve: 'container', port: 3000, access: 'public' },
    root_directory: null,
  },
  pending: [],
  from_file: [],
  web_access: { access: 'public', console: false },
  created_at: '2026-09-20T12:00:00Z',
  delete_after: null,
  ...more,
})
export const domain = (hostname: string, status: string): Json => ({
  id: `dom-${hostname}`,
  hostname,
  status,
  verification: { type: 'TXT', name: `_iii-cloud.${hostname}`, value: 'iii-verify=7f3a9c1e' },
  created_at: '2026-12-01T12:00:00Z',
})
export interface Set {
  /** By environment: what it has, over what every one has. */
  settings: Record<string, Json>
  domains: Record<string, Json[]>
}
const only = ({ id, name, production, branch, status, url }: Json): Json => ({
  id,
  name,
  production,
  protected: production,
  branch,
  status,
  url,
})
const PENDING: Record<string, string> = { build_command: 'build_command', healthcheck: 'healthcheck' }

/** `''`, `cloud-block`, `machines/stop`, `domains`, `domains/{id}/check`; undefined: not one of these. */
export function answerSettings(of: Set, env: Json, method: string, what: string, body: Json) {
  const id = String(env.id)
  const now = environment({ ...only(env), ...of.settings[id] })
  if (what === '' && method === 'GET') return { status: 200, body: now }
  if (what === '' && method === 'PATCH') {
    const { settings, ...rest } = body as { settings?: Json }
    of.settings[id] = {
      ...of.settings[id],
      ...rest,
      settings: { ...(now.settings as Json), ...settings },
      pending: [
        ...new globalThis.Set([
          ...(now.pending as string[]),
          ...Object.keys(settings ?? {}).map((k) => PENDING[k] ?? k),
        ]),
      ],
    }
    return { status: 200, body: environment({ ...only(env), ...of.settings[id] }) }
  }
  if (what === 'plan')
    return {
      status: 200,
      body: {
        can_deploy: false,
        fingerprint: 'f'.repeat(64),
        plan: {
          settings: { release: { worker: 'inbox', command: 'pnpm migrate', timeout: '5m' } },
          changes: {
            baseline: true,
            workers: {
              added: [],
              removed: [],
              changed: ['inbox', 'replies'].map((name) => ({ name, fields: ['code'] })),
            },
            resources: { added: ['storage/voice'], removed: [], changed: [] },
          },
        },
      },
    }
  if (what === 'cloud-block')
    return {
      status: 200,
      body: {
        yaml: 'cloud:\n  build:\n    command: pnpm build\n  healthcheck:\n    path: /healthz\n    timeout: 30s\n',
        keys: ['build', 'healthcheck'],
      },
    }
  of.domains[id] ??= []
  if (what === 'domains' && method === 'GET') return { status: 200, body: { domains: of.domains[id] } }
  if (what === 'domains') {
    const made = domain(String(body.hostname), 'pending_dns')
    of.domains[id].push(made)
    return { status: 201, body: made }
  }
  if (method === 'DELETE' && what.startsWith('domains/')) {
    of.domains[id] = of.domains[id].filter((d) => what !== `domains/${d.id}`)
    return { status: 202, body: { message: 'Removing the domain.' } }
  }
  const check = /^domains\/(.+)\/check$/.exec(what)
  const one = check && of.domains[id].find((d) => d.id === check[1])
  if (one) {
    if (one.status === 'pending_dns') one.status = 'verifying'
    return { status: 200, body: one }
  }
  return undefined
}
