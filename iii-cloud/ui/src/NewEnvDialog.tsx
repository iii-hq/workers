// The sidebar's New environment dialog (canvas Home3): the first-time flow's form and its one call
// (`project::create_environment`, page only), then the page opens the environment it made.

import type { Host } from '@iii-dev/console-ui'
import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from '@iii-dev/console-ui'
import { useState } from 'react'
import { CreateError, createEnvironment, type NewEnv, NewEnvironmentFields, nameOf, newEnvProblem } from './CreateForms'
import { hubOf, useActions } from './hub'
import { composeFile, envPageUrl } from './model'
import { Dot, NewTabHint, Spinner } from './parts'
import type { Route } from './route'
import type { CloudProjectChoice, Status } from './types'

/** Only Owners and Admins of the project's team add an environment, and only signed in with the browser. */
export function newEnvironmentWhy(s: Status): string | null {
  if (s.connection.api_key) return 'Adding one needs a browser sign-in, not an API key'
  const team = s.project?.team
  const role = s.connection.teams.find((t) => t.id === team?.id)?.role
  return role && /^(owner|admin)$/i.test(role) ? null : `Only Owners and Admins of team ${team?.name ?? ''} add one`
}

/**
 * `registry-2-staging.iii.cloud`: the selected environment's address, with its name swapped; null when it has none to copy.
 * Production has the project's own, `registry-2.iii.cloud`.
 */
function addressOf(s: Status): ((name: string, production: boolean) => string | null) | undefined {
  const p = s.project
  const url = p?.environment?.url
  if (!url || !p.cloud_project) return undefined
  let host: string
  try {
    host = new URL(url).host
  } catch {
    return undefined
  }
  const { slug } = p.cloud_project
  const own = p.environment?.production ? `${slug}.` : `${slug}-${p.environment?.name}.`
  return host.startsWith(own)
    ? (name, production) => `${production ? slug : `${slug}-${name}`}.${host.slice(own.length)}`
    : undefined
}

export function NewEnvDialog({
  host,
  status,
  go,
  name: typed = '',
  onClose,
}: {
  host: Host
  status: Status
  go: (r: Route) => void
  /** The name already typed. */
  name?: string
  onClose: () => void
}) {
  const p = status.project
  const { busy, error, call } = useActions(host)
  const [ne, setNe] = useState<NewEnv>({ name: nameOf(typed), branch: '', copy: '' })
  if (!p?.cloud_project) return null
  const listed = p.cloud_projects?.find((c) => c.id === p.cloud_project?.id)
  const cp: CloudProjectChoice = {
    ...p.cloud_project,
    team: p.team,
    ...listed,
    environments: listed?.environments ?? p.environments,
  }
  const copyFrom = p.environments.map((e) => ({ id: e.id, name: e.name }))
  const value: NewEnv = {
    ...ne,
    branch: ne.branch || (p.default_branch ?? 'main'),
    manifest: ne.manifest || composeFile(p.environment?.manifest),
    // "Set up production" opens this with its name typed, in a project that has none (D-346).
    production: typed === 'production' && !p.environments.some((e) => e.production),
  }
  // The folder's branches and origin's (`origin/x` is `x` on GitHub), the default first; any other can be typed.
  const branches = [
    ...new Set([
      p.default_branch ?? 'main',
      ...(p.checkout.branches ?? []).map((r) => (r.remote ? r.name.replace(/^origin\//, '') : r.name)),
    ]),
  ]
  const files = [
    ...new Set([value.manifest ?? '', ...(status.compose_files ?? []).filter((f) => f.choosable).map((f) => f.path)]),
  ].filter(Boolean)
  const name = value.name.trim()
  const problem = newEnvProblem(
    value,
    copyFrom.map((e) => e.name),
  )
  const url = envPageUrl(status, 'new-environment')
  const create = async () => {
    const out = await createEnvironment(call, cp, copyFrom, p.environment?.manifest, value)
    if (out === null) return
    const id =
      out.environment_id ??
      out.cloud_projects?.find((c) => c.id === cp.id)?.environments?.find((e) => e.name === name)?.id
    // A create only makes it in iii cloud; `use` gives it its copy, in the mode this project already works in.
    const used =
      id &&
      (await call('use', 'iii-cloud::project::use', {
        path: p.path,
        cloud_project_id: cp.id,
        environment_id: id,
        mode: p.workspace?.mode ?? 'worktree',
      }))
    if (used === null) return
    await hubOf(host).refresh(false)
    go({ at: 'env', env: id ?? '' })
  }
  return (
    <Dialog open onOpenChange={(open) => (open ? undefined : onClose())}>
      <DialogContent className="iii-cloud-ned" showCloseButton={false}>
        <DialogTitle className="iii-cloud-ned-title">{`New environment in ${cp.name}`}</DialogTitle>
        <DialogDescription>It runs the compose file you pick, from the branch you pick.</DialogDescription>
        <form
          className="iii-cloud-ned-form"
          onSubmit={(e) => {
            e.preventDefault()
            if (!problem && !busy) void create()
          }}
        >
          <NewEnvironmentFields
            project={cp}
            copyFrom={copyFrom}
            baseBranch={p.default_branch}
            address={addressOf(status)}
            value={value}
            onChange={setNe}
            branches={branches}
            composeFiles={files}
          />
        </form>
        {error ? <CreateError error={error} /> : null}
        <div className="iii-cloud-ned-note">
          <Dot tone="ghost" />
          <span>
            {`${name || 'The new environment'} shows under Environments as Not deployed yet, and the page opens it. Its first deploy goes through the check, like every deploy from this machine.`}
          </span>
        </div>
        {problem ? <p className="iii-cloud-desc">{problem}</p> : null}
        <div className="iii-cloud-ned-foot">
          {url ? (
            <a className="iii-cloud-linkbtn iii-cloud-small iii-cloud-grow" href={url} target="_blank" rel="noreferrer">
              Set it up in iii cloud's website instead
              <NewTabHint />
            </a>
          ) : (
            <span className="iii-cloud-grow" />
          )}
          <Button variant="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            disabled={!!problem || !!busy}
            aria-busy={!!busy || undefined}
            onClick={() => void create()}
          >
            {busy ? <Spinner /> : null}
            {name ? `Create ${name}` : 'Create'}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
