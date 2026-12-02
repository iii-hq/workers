// First time and Add a project, one screen (First1 to First2c): sign in once, then one screen that says what the
// page found (folder, project, environment, compose file), each row changeable in place. The button creates what
// is new, selects it and opens the environment. The check, the values, the review and "live" are Deploy's.

import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog, DirectoryPicker, List, ListItem, PageMain, Select, Skeleton } from '@iii-dev/console-ui'
import { Circle, CircleDot } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { type Listed, ReadFailure, Refusal, useAccountProjects } from './AddProject'
import { useCloud } from './api'
import { useLaunch } from './asked'
import { ConnectView } from './ConnectView'
import {
  type Created,
  CreateError,
  createEnvironment,
  createProject,
  type NewEnv,
  NewEnvironmentFields,
  type NewProject,
  NewProjectFields,
  newEnvReady,
  validName,
} from './CreateForms'
import { handOff } from './handoff'
import { hubOf, useActions, useChecking } from './hub'
import {
  ASSISTED,
  assistedHow,
  bestFile,
  COMPOSE_ISSUE,
  composeFile,
  liveOf,
  looksLikeTest,
  needsConnect,
  plural,
  pullRequestWay,
  roleOf,
  sha7,
  signInRequired,
  tilde,
} from './model'
import { DetailRow, ErrorPanel, Mono, Notice, PathBar, Spinner, StepLink, secretsNote, uncommittedCount } from './parts'
import { type AreaProps, pathOf, type Route, type RouteAt } from './route'
import type { CloudProjectChoice, ComposeFile, DeploymentList, Project, Status } from './types'

/** The compose files to pick from: the repository's on GitHub before it is imported, else the worktree's. */
const appFiles = (s: Status): ComposeFile[] =>
  [...(s.project?.importable?.manifests ?? s.compose_files ?? [])].sort(
    (a, b) => Number(looksLikeTest(a.path)) - Number(looksLikeTest(b.path)),
  )

/** The file shown: the person's pick, else the environment's own (`own`: the one on screen, not the selection's). */
function pickFile(s: Status, picked: string | null, own: string | null | undefined): ComposeFile | undefined {
  const ok = appFiles(s).filter((f) => f.choosable)
  const current = ok.find((f) => f.path === composeFile(own))
  // The environment's own file, unless it looks like a test file and one that does not exists (`bestFile`): among
  // test-looking files only, the environment keeps its own.
  const best = bestFile(ok)
  const keep = current && (!looksLikeTest(current.path) || !best || looksLikeTest(best.path))
  return ok.find((f) => f.path === picked) ?? (keep ? current : best)
}

function fileNote(f: ComposeFile, recommended: boolean, suggest = true): string {
  return [
    recommended ? 'Recommended' : null,
    looksLikeTest(f.path) ? 'Looks like a test file' : null,
    f.has_cloud_block === true
      ? 'Has its iii cloud settings'
      : f.has_cloud_block === false
        ? 'No iii cloud settings, so iii cloud picks them'
        : null,
    f.workers != null ? plural(f.workers, 'worker') : null,
    suggest && f.suggested_environment ? `as ${f.suggested_environment}` : null,
    f.choosable ? null : (COMPOSE_ISSUE[f.issue ?? ''] ?? f.issue ?? "iii cloud can't take it"),
  ]
    .filter(Boolean)
    .join(' · ')
}

const NEW = '__new__'
const DELETED = ['PROJECT_DELETED', 'ENVIRONMENT_DELETED']
type Row = 'folder' | 'project' | 'env' | 'file'

/** First time, from the route: sign in until the person is signed in, then confirm. */
export function SetupArea(props: AreaProps<RouteAt<'setup'>>) {
  const { host, status, route, go, narrow } = props
  const signedOut = needsConnect(status) || signInRequired(status)
  // Leaving the sign-in goes back to Projects once there is a project to go back to.
  const cancel: Route | null =
    route.adding || status.project?.workspace || status.recent_projects?.length ? { at: 'start' } : null
  return (
    <PageMain className="iii-cloud-main">
      <PathBar
        path={pathOf(route, status)}
        status={status}
        route={route}
        go={go}
        narrow={narrow}
        rule
        end={signedOut || narrow ? null : <Who status={status} />}
      />
      <div className="iii-cloud-setup" data-step={signedOut ? 'signin' : 'confirm'}>
        {signedOut ? (
          <SignIn host={host} status={status} cancel={cancel} go={go} />
        ) : (
          <Confirm
            {...props}
            route={route.newProject && status.project?.workspace ? { ...route, adding: true } : route}
            cancel={cancel}
          />
        )}
      </div>
    </PageMain>
  )
}

/** The path bar's end: who is signed in, and as what, as the console's header says it ("Ana · team iii (Owner)"). */
function Who({ status }: { status: Status }) {
  const c = status.connection
  const team = status.project?.team?.name ?? c.teams[0]?.name
  const role = roleOf(status)
  if (!c.user?.email) return null
  return (
    <span className="iii-cloud-desc">
      {c.user.name || c.user.email}
      {team ? ` · team ${team}${role ? ` (${role.charAt(0).toUpperCase()}${role.slice(1)})` : ''}` : ''}
    </span>
  )
}

function SignIn({
  host,
  status,
  cancel,
  go,
}: {
  host: Host
  status: Status
  cancel: Route | null
  go: (r: Route) => void
}) {
  const actions = useActions(host)
  if (needsConnect(status))
    return <ConnectView host={host} connection={status.connection} onCancel={cancel ? () => go(cancel) : undefined} />
  return (
    <>
      <h2 className="iii-cloud-setup-title">Sign in to iii cloud</h2>
      <Notice
        variant="warn"
        headline="Your sign-in expired"
        detail="iii cloud no longer accepts it. Sign in again, then this page goes on by itself."
        action={
          <Button
            size="sm"
            variant="primary"
            disabled={actions.busy === 'connect'}
            onClick={() => actions.call('connect', 'iii-cloud::connect', { method: 'browser' })}
          >
            Sign in again
          </Button>
        }
      />
    </>
  )
}

type Choice = { id: string; label: ReactNode; description?: ReactNode; trailing?: ReactNode; disabled?: boolean }

/** One choice of a few, as rows: the list walks with the arrows; Space or Enter picks. Selection stays neutral. */
function Choices({
  label,
  value,
  items,
  onPick,
}: {
  label: string
  value: string | undefined
  items: Choice[]
  onPick: (id: string) => void
}) {
  return (
    <List role="radiogroup" aria-label={label} className="iii-cloud-setup-choices">
      {items.map((c) => (
        <ListItem
          key={c.id}
          role="radio"
          aria-checked={c.id === value}
          // `data-selected`, not `selected`: a radio has no pressed state.
          data-selected={c.id === value ? '' : undefined}
          disabled={c.disabled}
          leading={c.id === value ? <CircleDot /> : <Circle />}
          label={c.label}
          description={c.description}
          trailing={c.trailing}
          onClick={() => onPick(c.id)}
        />
      ))}
    </List>
  )
}

/** "Live · 9c04e7f", "Failed" or "Not deployed yet": what iii cloud has in an environment. */
function EnvLive({ host, status, envId, readable }: { host: Host; status: Status; envId: string; readable: boolean }) {
  const { data } = useCloud<DeploymentList>(host, status, envId, readable ? '/deployments' : null)
  const live = liveOf(data?.deployments, data?.next_cursor)
  if (!live) return null
  const word =
    live.label === 'Nothing live yet'
      ? 'Not deployed yet'
      : live.label === 'Last deployment failed'
        ? 'Failed'
        : live.label === 'Live' && live.sha
          ? `Live · ${sha7(live.sha)}`
          : live.label
  return <span className="iii-cloud-desc">{word}</span>
}

/** A row that is open: its label, what it is for, the editor, and Done. */
function Open({
  label,
  help,
  children,
  onDone,
}: {
  label: string
  help?: string
  children: ReactNode
  /** None while no project is picked: there is nothing to close and no button below yet. */
  onDone?: () => void
}) {
  return (
    <div className="iii-cloud-detail-open">
      <div className="iii-cloud-detail-openhead">
        <span className="iii-cloud-setup-label">{label}</span>
        {help ? <span className="iii-cloud-desc">{help}</span> : null}
      </div>
      {children}
      {onDone ? (
        <div className="iii-cloud-row">
          <Button variant="secondary" size="sm" onClick={onDone}>
            Done
          </Button>
          <span className="iii-cloud-desc">Picking one changes nothing in iii cloud. Only the button below does.</span>
        </div>
      ) : null}
    </div>
  )
}

function Confirm({
  host,
  status,
  route,
  go,
  workingDir,
  cancel,
}: AreaProps<RouteAt<'setup'>> & { cancel: Route | null }) {
  const actions = useActions(host)
  const checking = useChecking(host)
  const launching = useLaunch()?.kind === 'launching'
  const adding = !!route.adding
  const selected = status.project
  // Adding leaves the project in use selected: the screen reads the folder `resolve` read beside it (the
  // candidate), once this screen read it with success, and only for the folder picked.
  const [fresh, setFresh] = useState(false)
  const [path, setPath] = useState(route.path ?? (adding ? '' : (selected?.path ?? workingDir)) ?? '')
  // The folder read by this visit: beside a project in use it is the candidate, else the selection itself.
  const candidate =
    fresh && status.candidate?.path === path
      ? status.candidate
      : fresh && !selected?.workspace && selected?.path === path
        ? selected
        : null
  const view: Status = adding
    ? { ...status, project: candidate, check: null, compose_files: status.candidate_compose_files ?? [] }
    : status
  const project = view.project

  const [open, setOpen] = useState<Row | null>(route.open ?? null)
  const [mode, setMode] = useState<'worktree' | 'checkout'>((adding ? null : selected?.workspace?.mode) ?? 'worktree')
  const [askCheckout, setAskCheckout] = useState(false)
  const [cpPick, setCpPick] = useState<string | null>(route.newProject ? NEW : null)
  const [envPick, setEnvPick] = useState<string | null>(null)
  const [manifest, setManifest] = useState<string | null>(null)
  const [localCps, setLocalCps] = useState<CloudProjectChoice[] | null>(null)
  // A project of another repository, picked in the Project row: its folder is asked there.
  const [pin, setPin] = useState<Listed | null>(null)
  const account = useAccountProjects(status)
  const [np, setNp] = useState<NewProject>({ team: '', env: 'test', production: false })
  const [ne, setNe] = useState<NewEnv>({ name: '', branch: '', copy: '' })

  const resolving = actions.busy === 'resolve'
  const read = (dir: string, team?: string, arrival = false, pinned: Listed | null = null) => {
    const reset = () => {
      setPath(dir)
      setManifest(null)
      setCpPick(pinned?.id ?? (route.newProject ? NEW : null))
      setEnvPick(null)
      setLocalCps(null)
    }
    // A project's folder keeps the screen as it is until the folder is accepted: a refusal leaves it where it was.
    if (!pinned) {
      reset()
      setFresh(false)
    }
    void actions
      .call<Project>('resolve', 'iii-cloud::project::resolve', {
        path: dir,
        ...(team ? { team_id: team } : {}),
        ...(pinned ? { cloud_project_id: pinned.id } : {}),
      })
      .then(async (out) => {
        // The folder the page arrived with is the chat's, not the person's pick: one that cannot be read (gone, not a
        // repository) leaves the picker empty instead of an error about a folder nobody chose.
        if (out === null && arrival) {
          setPath('')
          actions.setError(null)
        }
        if (out === null) return
        // The worker reads the repository's top folder; the candidate arrives with the status (no event).
        if (out?.path && !pinned) setPath(out.path)
        await hubOf(host).refresh(false)
        if (pinned) {
          reset()
          if (out?.path) setPath(out.path)
          setPin(null)
          setOpen((o) => (o === 'project' ? null : o))
        }
        setFresh(true)
      })
  }
  // The folder resolves once, on arrival: the chat's folder. Adding starts on the picker, with nothing read.
  // Home's "No environment yet" arrives with the folder and the project to read it for.
  useEffect(() => {
    if (route.path && route.cp)
      read(route.path, undefined, false, {
        id: route.cp,
        name: '',
        repository: '',
        team: { id: '', name: '' },
        environments: null,
      })
    else if (path && !selected) read(path, undefined, true)
  }, [])
  const pickFolder = (dir: string, pinned: Listed | null = null) => {
    if (!pinned) setPin(null)
    // Another folder while a project is in use is added beside it: the worker keeps it as the candidate.
    if (!adding && selected?.workspace && dir !== selected.path) go({ at: 'setup', step: 'confirm', adding: true })
    read(dir, undefined, false, pinned)
  }

  const teams = status.connection.teams
  const raw: CloudProjectChoice[] =
    localCps ?? project?.cloud_projects ?? (project?.cloud_project ? [project.cloud_project] : [])
  const cloudProjects = raw
    .filter((c) => !c.deleted)
    .map((c) => ({ ...c, environments: c.environments?.filter((e) => !e.deleted) }))
  const creatingProject = cpPick === NEW || (!!project && cloudProjects.length === 0 && !project.cloud_project)
  const cp = creatingProject
    ? undefined
    : (cloudProjects.find((c) => c.id === cpPick) ??
      cloudProjects.find((c) => c.id === project?.cloud_project?.id) ??
      cloudProjects[0])
  const envList = cp?.environments ?? project?.environments ?? []
  const creatingEnv = !creatingProject && (envPick === NEW || (!!cp && envList.length === 0))
  const env =
    creatingProject || creatingEnv
      ? undefined
      : (envList.find((e) => e.id === envPick) ??
        // The environment in use counts only once the project is in use; before, the one that isn't production.
        (project?.workspace ? envList.find((e) => e.id === project.environment?.id) : undefined) ??
        envList.find((e) => !e.production) ??
        envList.find((e) => e.production) ??
        envList[0])
  const repoName = project?.repository.split('/').pop() ?? ''
  // A team that has a project built from this repository already is refused another one: only the others can take it.
  const lacking = teams.filter((t) => !cloudProjects.some((c) => (c.team?.id ?? project?.team?.id) === t.id))
  const canNew = !project || teams.length === 0 || lacking.length > 0
  const team =
    np.team ||
    (lacking.find((t) => t.id === project?.team?.id) ?? lacking[0])?.id ||
    project?.team?.id ||
    teams[0]?.id ||
    ''
  // GitHub access is authorized on iii cloud's website, outside this page: read it again when the person comes back,
  // and on Refresh, without resetting what they picked here.
  const noAccessNow = creatingProject && project?.github_access === false && !project.cloud_project
  // One return to the window fires `visibilitychange` and `focus`: one read at a time.
  const rechecking = useRef(false)
  const recheck = () => {
    if (!project || !noAccessNow || actions.busy || rechecking.current) return
    rechecking.current = true
    // The team only when the person picked one (the project has it then): another team may hold the authorization.
    void actions
      .call<Project>('resolve', 'iii-cloud::project::resolve', {
        path: project.path,
        ...(project.team ? { team_id: project.team.id } : {}),
      })
      .then((out) => (out === null ? undefined : hubOf(host).refresh(false)))
      .finally(() => {
        rechecking.current = false
      })
  }
  const again = useRef(recheck)
  again.current = recheck
  useEffect(() => {
    if (!noAccessNow) return
    const back = () => {
      if (document.visibilityState !== 'hidden') again.current()
    }
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', back)
    return () => {
      window.removeEventListener('focus', back)
      document.removeEventListener('visibilitychange', back)
    }
  }, [noAccessNow])
  const envName = creatingProject ? np.env.trim() : creatingEnv ? ne.name.trim() : (env?.name ?? '')
  const base = project?.default_branch ?? 'main'
  const newEnv: NewEnv = { ...ne, branch: ne.branch || base }
  const changed = uncommittedCount(project?.checkout.changed_files ?? [])
  const secrets = secretsNote(project?.checkout.changed_files ?? [])
  const manifestOf = (e: typeof env) =>
    e && 'manifest' in e && e.manifest
      ? e.manifest
      : e?.id === project?.environment?.id
        ? project?.environment?.manifest
        : null
  // The environment on screen decides the file, never the selection's (a folder read selects production first).
  const ownFile = env ? manifestOf(env) : project?.environment?.manifest
  const file = pickFile(view, manifest, ownFile)
  const files = appFiles(view)
  const importChoice =
    (project?.importable?.manifests.length ?? 0) > 1 && file
      ? { path: file.path, environment: file.suggested_environment }
      : undefined
  const noAccess = noAccessNow
  const err = actions.error
  const refused = err && ['AGENT_COPY', 'REPOSITORY_MISMATCH'].includes(err.code) ? err : null

  const pickProject = (id: string) => {
    const list = cloudProjects.find((c) => c.id === id)?.environments ?? []
    setCpPick(id)
    setEnvPick((list.find((e) => !e.production) ?? list.find((e) => e.production) ?? list[0])?.id ?? null)
  }

  // Why the button waits, in words; null when it can go.
  const why = !project
    ? 'Pick the folder of your project first.'
    : pin
      ? `Pick the folder of ${pin.repository || pin.name} first.`
      : !project.team && project.teams.length > 0
        ? 'Choose a team first.'
        : noAccess
          ? `iii cloud can't see ${project.repository} on GitHub yet.`
          : creatingProject && (!team || !np.env.trim())
            ? 'Name the first environment first.'
            : creatingProject && !validName(np.env.trim())
              ? 'Name the first environment with lowercase letters, digits and hyphens, at most 30.'
              : creatingEnv && !newEnvReady(newEnv)
                ? 'Name the new environment first.'
                : !creatingProject && !creatingEnv && !env
                  ? 'Pick an environment first.'
                  : (creatingProject && !file) || (creatingEnv && !file && !manifestOf(envList[0]))
                    ? 'No compose file was found in this folder yet. Add one, then change the folder again.'
                    : null
  const busy = !!actions.busy || checking

  const go2 = async () => {
    if (!project || why) return
    let cpId = cp?.id
    let envId = env?.id
    if (creatingProject) {
      const out = await createProject(actions.call, project.path, file?.path ?? composeFile(null), {
        ...np,
        team,
      })
      if (out === null) return
      const list = out.cloud_projects ?? cloudProjects
      const made =
        list.find((c) => c.id === out.project_id) ??
        list.find((c) => !cloudProjects.some((o) => o.id === c.id)) ??
        list[list.length - 1]
      if (!made) return
      cpId = made.id
      envId =
        out.environment_id ?? (made.environments?.find((x) => x.name === np.env.trim()) ?? made.environments?.[0])?.id
      setLocalCps(list)
      setCpPick(made.id)
      setEnvPick(envId ?? null)
    } else if (creatingEnv && cp) {
      const out: Created | null = await createEnvironment(
        actions.call,
        cp,
        envList.map((e) => ({ id: e.id, name: e.name })),
        file?.path ?? manifestOf(envList[0]),
        newEnv,
      )
      if (out === null) return
      const list = out.cloud_projects ?? cloudProjects
      const pid = out.project_id ?? cp.id
      envId =
        out.environment_id ??
        list.find((c) => c.id === pid)?.environments?.find((x) => x.name === newEnv.name.trim())?.id
      setLocalCps(list)
      setCpPick(pid)
      setEnvPick(envId ?? null)
    }
    if (!envId) return
    const used = await actions.call(
      'use',
      'iii-cloud::project::use',
      {
        path: project.path,
        ...(cpId ? { cloud_project_id: cpId } : {}),
        environment_id: envId,
        mode,
      },
      { changesSource: true },
    )
    if (used === null) return
    // The compose file the row shows is the one the later check uses, always: with none, the worker takes the
    // one the environment's newest check used, which can be another. An older pick (a refused Change) never
    // outlives it. Importing checks nothing: the environment's page has Deploy.
    // An environment whose file is not known here keeps its own: nothing is picked for it.
    hubOf(host).setPickedManifest(envId, file?.path ?? (ownFile || null))
    go({ at: 'env', env: envId })
  }

  // ── the four rows, closed ──
  const pullRequest = pullRequestWay
  // Production deploys by pull request; every other environment gets an assisted deploy.
  const wayRow = (e: { production?: boolean; branch: string }) => (e.production ? pullRequest(e.branch) : ASSISTED)
  const wayNote = (e: { production?: boolean; branch: string }) =>
    e.production ? pullRequest(e.branch) : assistedHow()
  const projectValue = creatingProject ? `New project: ${repoName}` : (cp?.name ?? '')
  const projectNote = creatingProject
    ? `No project in ${teams.find((t) => t.id === team)?.name ? `team ${teams.find((t) => t.id === team)?.name}` : 'your team'} is built from this repository yet`
    : `It is built from this repository · ${plural(envList.length, 'environment')}`
  const envValue = creatingProject || creatingEnv ? `New environment: ${envName || '…'}` : (env?.name ?? 'None yet')
  const envNote = creatingProject
    ? wayNote({ production: np.production, branch: base })
    : creatingEnv
      ? `${assistedHow()} ${newEnv.copy === 'start-empty' ? 'You set everything.' : 'Its secrets and variables start as a copy.'}`
      : env
        ? wayNote(env)
        : undefined
  // A value only when a file exists: never the fallback name beside "None found".
  const fileValue = file?.path ?? (env || ownFile ? composeFile(ownFile) : '')
  // No file listed (a project already in iii cloud lists none here): the one shown is the environment's own.
  const fileNoteText = file
    ? fileNote(file, false, false)
    : fileValue
      ? `The file ${env?.name ?? 'the environment'} deploys from`
      : 'None found in this folder yet'
  const done = () => setOpen(null)
  const toggle = (r: Row) => () => {
    if (refused) actions.setError(null)
    setPin(null)
    setOpen(r)
  }

  const folderEditor = (
    <Open label="Folder" onDone={project ? done : undefined}>
      <DirectoryPicker
        value={path || null}
        defaultDir={workingDir ?? null}
        emptyLabel="Choose folder"
        triggerAppearance="chip"
        onChange={(dir) => pickFolder(dir)}
      />
      {refused && !project ? <Refusal error={refused} onPath={(dir) => pickFolder(dir, pin)} /> : null}
      {project ? (
        <>
          <dl className="iii-cloud-facts">
            <div className="iii-cloud-fact">
              <dt>Repository</dt>
              <dd>{project.repository} on GitHub</dd>
            </div>
            <div className="iii-cloud-fact">
              <dt>You are on</dt>
              <dd>
                {project.checkout.branch ?? 'a detached HEAD'}
                {project.checkout.ahead ? ` · ${plural(project.checkout.ahead, 'commit')} ahead of ${base}` : ''}
              </dd>
            </div>
            {changed ? (
              <div className="iii-cloud-fact">
                <dt>Not on GitHub</dt>
                <dd>{plural(changed, 'uncommitted change')}; they stay in your folder</dd>
              </div>
            ) : null}
            {secrets ? (
              <div className="iii-cloud-fact">
                <dt>Stays here</dt>
                <dd>{secrets}</dd>
              </div>
            ) : null}
          </dl>
          {refused && !pin ? <Refusal error={refused} onPath={pickFolder} /> : null}
          <p className="iii-cloud-desc">
            To use another folder, click the folder above. Its repository decides the project, the environment and the
            compose file below.
          </p>
          {mode === 'worktree' ? (
            <StepLink onClick={() => setAskCheckout(true)}>Let your agent edit this folder instead of a copy</StepLink>
          ) : (
            <>
              <p className="iii-cloud-desc">
                Your agent will change the files in this folder directly, with no separate copy.
              </p>
              <StepLink onClick={() => setMode('worktree')}>Use a separate copy instead</StepLink>
            </>
          )}
        </>
      ) : null}
    </Open>
  )

  const here = new Set(cloudProjects.map((c) => c.id))
  // One with no repository can't take any folder: the worker refuses every one.
  const others = account.projects.filter((p) => !here.has(p.id) && p.repository)
  const manyTeams = new Set(others.map((p) => p.team.id)).size > 1
  const choosing = (id: string) => {
    setPin(null)
    if (refused) actions.setError(null)
    if (id === NEW) setCpPick(NEW)
    else pickProject(id)
  }
  const projectEditor = project ? (
    <Open label="Project" onDone={done}>
      {cloudProjects.length ? (
        <>
          <span className="iii-cloud-desc">{`Built from ${project.repository} (this folder)`}</span>
          <Choices
            label={`Built from ${project.repository} (this folder)`}
            value={pin?.id ?? (creatingProject ? NEW : cp?.id)}
            items={cloudProjects.map((c) => ({
              id: c.id,
              label: c.name,
              description: [
                plural(c.environments?.length ?? project.environments.length, 'environment'),
                new Set(cloudProjects.map((x) => x.team?.id)).size > 1 && c.team ? `team ${c.team.name}` : null,
              ]
                .filter(Boolean)
                .join(' · '),
            }))}
            onPick={choosing}
          />
        </>
      ) : null}
      {others.length ? (
        <>
          <span className="iii-cloud-desc">
            {manyTeams ? 'Other projects' : `Other projects of team ${others[0].team.name}`}
          </span>
          <Choices
            label="Other projects"
            value={pin?.id ?? (creatingProject ? NEW : cp?.id)}
            items={others.map((p) => ({
              id: p.id,
              label: p.name,
              description: [
                p.repository ? `Built from ${p.repository}` : null,
                p.environments != null ? plural(p.environments, 'environment') : null,
                manyTeams ? `team ${p.team.name}` : null,
              ]
                .filter(Boolean)
                .join(' · '),
            }))}
            onPick={(id) => {
              if (refused) actions.setError(null)
              setPin(others.find((p) => p.id === id) ?? null)
            }}
          />
        </>
      ) : null}
      <ReadFailure failed={account.failed} teams={account.teams} error={account.error} retry={account.retry} />
      {canNew ? (
        <Choices
          label="New project"
          value={pin?.id ?? (creatingProject ? NEW : cp?.id)}
          items={[
            {
              id: NEW,
              label: 'New project',
              description: `Imports ${project.repository} and creates its first environment`,
            },
          ]}
          onPick={choosing}
        />
      ) : (
        <p className="iii-cloud-desc">
          {`${teams.length > 1 ? 'Every team you are in' : 'Your team'} already has a project built from ${project.repository}, so iii cloud would refuse a second one. Pick one of the projects above.`}
        </p>
      )}
      {pin ? (
        <>
          <span className="iii-cloud-desc">{`Where is ${pin.repository || pin.name} on this machine?`}</span>
          <DirectoryPicker
            value={null}
            defaultDir={workingDir ?? null}
            emptyLabel="Choose folder"
            triggerAppearance="chip"
            onChange={(dir) => pickFolder(dir, pin)}
          />
          {refused ? <Refusal error={refused} onPath={(dir) => pickFolder(dir, pin)} /> : null}
        </>
      ) : null}
      {creatingProject ? (
        <NewProjectFields
          part="team"
          teams={lacking.length ? lacking : teams}
          value={{ ...np, team }}
          onChange={setNp}
        />
      ) : null}
    </Open>
  ) : null

  const envEditor = project ? (
    <Open
      label="Environment"
      help="Each environment is one live copy of the app, with its own address, database and secrets."
      onDone={done}
    >
      {creatingProject ? (
        <NewProjectFields part="env" teams={teams} value={{ ...np, team }} onChange={setNp} branch={base} />
      ) : (
        <>
          <Choices
            label="Environment"
            value={creatingEnv ? NEW : env?.id}
            items={[
              ...envList.map((e) => ({
                id: e.id,
                label: e.name,
                description: wayRow(e),
                trailing: (
                  <EnvLive
                    host={host}
                    status={status}
                    envId={e.id}
                    readable={!cp?.team || cp.team.id === project.team?.id}
                  />
                ),
              })),
              {
                id: NEW,
                label: 'New environment',
                description:
                  'You pick a name. Its secrets and variables start as a copy, and it is deployed after a check.',
              },
            ]}
            onPick={setEnvPick}
          />
          {creatingEnv || envList.some((e) => !e.production) ? <p className="iii-cloud-desc">{assistedHow()}</p> : null}
          {creatingEnv && cp ? (
            <NewEnvironmentFields
              project={cp}
              copyFrom={envList.map((e) => ({ id: e.id, name: e.name }))}
              baseBranch={project.default_branch}
              value={newEnv}
              onChange={setNe}
            />
          ) : null}
        </>
      )}
    </Open>
  ) : null

  const fileEditor = (
    <Open label="Compose file" onDone={done}>
      <Choices
        label="Compose file the cloud runs"
        value={file?.path}
        items={files.map((f) => ({
          id: f.path,
          label: <Mono>{f.path}</Mono>,
          description: fileNote(f, f.path === pickFile(view, null, ownFile)?.path),
          disabled: !f.choosable,
        }))}
        onPick={setManifest}
      />
      <p className="iii-cloud-desc">
        The check runs with the file you pick.
        {env ? ` ${env.name} switches to it only when you confirm a deploy that passed with it.` : ''}
      </p>
    </Open>
  )

  const button = creatingProject
    ? `Create ${repoName} in iii cloud`
    : creatingEnv
      ? `Add ${envName || 'the environment'} to ${cp?.name ?? 'the project'}`
      : `Use ${cp?.name ?? 'the project'}`
  const nothing = 'Nothing is checked or deployed until you press Deploy.'
  const effect = creatingProject
    ? `This creates ${repoName} and its ${envName} environment in iii cloud. ${nothing}`
    : creatingEnv
      ? `This adds the ${envName} environment to ${cp?.name} in iii cloud. ${nothing}`
      : `This links the folder to ${cp?.name} · ${env?.name ?? 'the environment'}. ${nothing}`
  const agent =
    mode === 'checkout'
      ? 'Your agent changes the files in this folder directly, with no separate copy.'
      : `Your agent works in a clean copy of what is committed, so your folder stays as it is.${changed ? ` The ${plural(changed, 'uncommitted change')} in your folder ${changed === 1 ? 'stays' : 'stay'} there: commit ${changed === 1 ? 'it' : 'them'} to include ${changed === 1 ? 'it' : 'them'}.` : ''}${secrets ? ` ${secrets}` : ''}`
  const loading = resolving || (!project && !!path && !err)

  return (
    <>
      {account.readers(host)}
      <div className="iii-cloud-setup-head">
        <h2 className="iii-cloud-setup-title">
          {project ? `Put ${repoName} on iii cloud` : "Choose your project's folder"}
        </h2>
        <p className="iii-cloud-setup-lead">
          {project
            ? "The page read your folder and filled this in. Change anything that's wrong, then continue."
            : 'Pick the folder of your project. The page reads it and fills in the rest.'}
        </p>
      </div>
      {loading ? (
        <Skeleton className="iii-cloud-setup-skel" />
      ) : !project ? (
        <div className="iii-cloud-detailcard">{folderEditor}</div>
      ) : (
        <div className="iii-cloud-detailcard">
          {open === 'folder' ? (
            folderEditor
          ) : (
            <DetailRow
              label="Folder"
              changeLabel="Change folder"
              onChange={toggle('folder')}
              note={`${project.repository} on GitHub · you are on ${project.checkout.branch ?? 'a detached HEAD'}${project.checkout.ahead ? ` · ${plural(project.checkout.ahead, 'commit')} ahead of ${base}` : ''}${project.github_access === false ? " · iii cloud can't see it yet" : ''}`}
            >
              <Mono>{tilde(project.path)}</Mono>
            </DetailRow>
          )}
          {open === 'project' ? (
            projectEditor
          ) : (
            <DetailRow label="Project" changeLabel="Change project" onChange={toggle('project')} note={projectNote}>
              <strong>{projectValue}</strong>
            </DetailRow>
          )}
          {open === 'env' ? (
            envEditor
          ) : (
            <DetailRow label="Environment" changeLabel="Change environment" onChange={toggle('env')} note={envNote}>
              <strong>{envValue}</strong>
            </DetailRow>
          )}
          {open === 'file' ? (
            fileEditor
          ) : (
            <DetailRow
              label="Compose file"
              changeLabel="Change compose file"
              onChange={toggle('file')}
              note={fileNoteText}
            >
              {fileValue ? <Mono>{fileValue}</Mono> : <span className="iii-cloud-faint">None</span>}
            </DetailRow>
          )}
        </div>
      )}
      {project ? <p className="iii-cloud-desc">{agent}</p> : null}
      {project && !project.team && project.teams.length > 0 ? (
        <div className="iii-cloud-row">
          <span className="iii-cloud-setup-label">Team</span>
          <Select
            aria-label="Team"
            placeholder="Choose a team"
            value={undefined}
            options={project.teams.map((t) => ({ value: t.id, label: t.name }))}
            onChange={(id: string) => read(project.path, id)}
          />
        </div>
      ) : null}
      {noAccess && project ? (
        <Notice
          variant="info"
          headline={`iii cloud can't see ${project.repository} on GitHub yet`}
          detail={`Your agent imports it; iii cloud's website asks you to authorize it on GitHub once. This page checks again when you come back.${
            host.chat?.compose ? '' : " Open an agent chat in this console first: the import is the agent's step."
          }`}
          action={
            <span className="iii-cloud-agent-acts">
              <Button
                size="sm"
                variant="secondary"
                disabled={!host.chat?.compose || launching}
                onClick={() =>
                  void handOff(host, status, 'import', undefined, importChoice, undefined, { candidate: adding })
                }
              >
                Ask the agent to import it
              </Button>
              <Button size="sm" variant="secondary" disabled={resolving} onClick={recheck}>
                Refresh
              </Button>
            </span>
          }
        />
      ) : null}
      {err ? (
        refused ? null : err.code === 'TEAM_FORBIDDEN' ? (
          <CreateError error={err} />
        ) : (
          <ErrorPanel
            error={err}
            action={
              DELETED.includes(err.code) ? (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    actions.setError(null)
                    if (err.code === 'ENVIRONMENT_DELETED')
                      return setEnvPick(envList.find((e) => e.id !== env?.id)?.id ?? null)
                    const next = cloudProjects.find((c) => c.id !== cp?.id) ?? cloudProjects[0]
                    if (next) pickProject(next.id)
                  }}
                >
                  Choose another
                </Button>
              ) : undefined
            }
          />
        )
      ) : null}
      {project || cancel ? (
        <div className="iii-cloud-row">
          {project ? (
            <Button variant="primary" disabled={!!why || busy} aria-busy={busy || undefined} onClick={go2}>
              {actions.busy === 'create' || actions.busy === 'use' ? <Spinner /> : null}
              {button}
            </Button>
          ) : null}
          {cancel ? <StepLink onClick={() => go(cancel)}>Cancel</StepLink> : null}
        </div>
      ) : null}
      {project ? (
        <p className="iii-cloud-desc" role={actions.busy === 'use' ? 'status' : undefined}>
          {actions.busy === 'use' ? `Preparing the copy of ${repoName} your agent works in.` : (why ?? effect)}
        </p>
      ) : null}
      <ConfirmDialog
        open={askCheckout}
        onOpenChange={setAskCheckout}
        title="Let your agent edit your own files?"
        description="Your agent will change the files in your folder directly, with no separate copy. Anything you have not saved or committed could get mixed with its changes. A separate copy is safer."
        confirmLabel="Edit my own files"
        onConfirm={() => {
          setMode('checkout')
          setAskCheckout(false)
        }}
      />
    </>
  )
}
