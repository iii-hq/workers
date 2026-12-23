// Add a project, once signed in (canvas Ov14 to Ov19): step 1 picks the folder (a folder of this machine, or a
// project iii cloud has and the folder to work on it in), step 2 reviews what goes to iii cloud, and its button
// creates what is new, selects it and opens the environment, where the first check is next. The check, the values
// and the deploy are Deploy's.

import { Button, ConfirmDialog, Eyebrow, Select, Skeleton } from '@iii-dev/console-ui'
import { useCallback, useEffect, useRef, useState } from 'react'
import { CloudStep, FolderStep } from './AddFolder'
import { GitHubStep } from './AddGitHub'
import { AddPage, type AddTab, AddTabs, NumRow, RowAction, Where } from './AddParts'
import { type Listed, Refusal, useAccountProjects } from './AddProject'
import { AddFoot, appFiles, Choices, EnvLive, fileNote, NextSteps, Open, pickFile } from './AddReview'
import type { Cloud } from './api'
import { useLaunch } from './asked'
import {
  type Created,
  CreateError,
  createEnvironment,
  createProject,
  type NewEnv,
  NewEnvironmentFields,
  type NewProject,
  NewProjectFields,
  newEnvProblem,
  validName,
} from './CreateForms'
import { handOff } from './handoff'
import { hubOf, isTransportError, useActions, useChecking } from './hub'
import { OpenInIde } from './ide'
import { MarkIcon } from './marks'
import {
  ASSISTED,
  assistedHow,
  composeFile,
  hasAgentContext,
  liveOf,
  looksLikeTest,
  plural,
  pullRequestWay,
  roleLabel,
  sha7,
  tilde,
} from './model'
import { ErrorPanel, Mono, Notice, PathMono, secretsNote, uncommittedCount } from './parts'
import type { AreaProps, Route, RouteAt } from './route'
import { FeedReader } from './Sidebar'
import { placesOf } from './Start'
import type { CloudProjectChoice, DeploymentList, Project, Status } from './types'

const NEW = '__new__'
const DELETED = ['PROJECT_DELETED', 'ENVIRONMENT_DELETED']
/** Refusals a browser sign-in clears. */
const SIGN_IN = ['NOT_CONNECTED', 'SIGN_IN_REQUIRED', 'NEEDS_BROWSER_SIGN_IN']
type Row = 'project' | 'env' | 'file'

/** The folder under review, as the worker read it, and its compose files. */
type Reviewed = { project: Project; files: Status['compose_files'] }

export function AddFlow({
  host,
  status,
  route,
  go,
  narrow,
  workingDir,
  cancel,
}: AreaProps<RouteAt<'setup'>> & { cancel: Route | null }) {
  const actions = useActions(host)
  // The ways out of a refusal (a sign-in, stopping a local run): their own calls, so the refusal stays on screen.
  const helper = useActions(host)
  const checking = useChecking(host)
  const launching = useLaunch()?.kind === 'launching'
  const adding = !!route.adding
  const selected = status.project
  // Adding leaves the project in use selected: the screen reads the folder `resolve` read beside it (the
  // candidate), once this screen read it with success, and only for the folder picked.
  const [fresh, setFresh] = useState(false)
  const [path, setPath] = useState(route.path ?? (adding ? '' : (selected?.path ?? workingDir)) ?? '')
  // The folder read by this visit: beside a project in use it is the candidate, else the selection itself.
  const now: Reviewed | null = !fresh
    ? null
    : status.candidate?.path === path
      ? { project: status.candidate, files: status.candidate_compose_files ?? [] }
      : !selected?.workspace && selected?.path === path
        ? { project: selected, files: status.compose_files ?? [] }
        : null
  // The worker keeps one selection for every tab, device and agent of this machine: another project taken up there
  // meanwhile drops the folder under review from the status. The review keeps what it read: it never goes back to
  // step 1, nor shows the other project, by itself.
  const reviewed = useRef<Reviewed | null>(null)
  if (now) reviewed.current = now
  const mine = now ?? (fresh && reviewed.current?.project.path === path ? reviewed.current : null)
  const view: Status =
    adding || (mine && selected?.path !== path)
      ? { ...status, project: mine?.project ?? null, check: null, compose_files: mine?.files ?? [] }
      : status
  const project = view.project

  const [tab, setTab] = useState<AddTab>('folder')
  // Back from the review: step 1 again, with the project still read until another folder replaces it.
  const [picking, setPicking] = useState(false)
  // The folder being read, and whether the page is reading the one it arrived with (a skeleton, not step 1).
  const [reading, setReading] = useState<string | null>(null)
  // The folder the page arrived with when it could not be read: it stays in step 1's Folder field.
  const [kept, setKept] = useState('')
  const [arriving, setArriving] = useState(!!route.path || (!!path && !selected))
  const [open, setOpen] = useState<Row | null>(route.open ?? null)
  const [mode, setMode] = useState<'worktree' | 'checkout'>((adding ? null : selected?.workspace?.mode) ?? 'worktree')
  const [askCheckout, setAskCheckout] = useState(false)
  const [cpPick, setCpPick] = useState<string | null>(route.newProject ? NEW : null)
  const [envPick, setEnvPick] = useState<string | null>(null)
  const [manifest, setManifest] = useState<string | null>(null)
  const [localCps, setLocalCps] = useState<CloudProjectChoice[] | null>(null)
  // A project of another repository, picked in step 1: its folder is asked there.
  const [pin, setPin] = useState<Listed | null>(null)
  const account = useAccountProjects(status)
  const [np, setNp] = useState<NewProject>({ team: '', env: 'test', production: false })
  const [ne, setNe] = useState<NewEnv>({ name: '', branch: '', copy: '' })
  const [feeds, setFeeds] = useState<Record<string, Cloud<DeploymentList>>>({})
  const onRead = useCallback((id: string, c: Cloud<DeploymentList>) => setFeeds((f) => ({ ...f, [id]: c })), [])
  const places = placesOf(status)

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
    setReading(dir)
    void actions
      .call<Project>('resolve', 'iii-cloud::project::resolve', {
        path: dir,
        ...(team ? { team_id: team } : {}),
        ...(pinned ? { cloud_project_id: pinned.id } : {}),
      })
      .then(async (out) => {
        setArriving(false)
        // The folder the page arrived with is the chat's, not the person's pick: one that is gone or not a repository
        // leaves step 1 with that folder in its field, instead of an error about a folder nobody chose. Any other reason (no commits, no GitHub
        // remote, the agent's copy) is the person's to fix, and stays.
        // The one "Put it online" was pressed on is the person's: it stays in the field with its error.
        if (out === null && (arrival || dir === route.path)) setKept(dir)
        if (out === null && arrival) actions.setError((e) => (e?.code === 'NOT_A_GIT_REPO' ? null : e))
        if (out === null) return
        setKept('')
        // The worker reads the repository's top folder; the candidate arrives with the status (no event).
        if (out?.path && !pinned) setPath(out.path)
        await hubOf(host).refresh(false)
        if (pinned) {
          reset()
          if (out?.path) setPath(out.path)
          setPin(null)
        }
        setPicking(false)
        setFresh(true)
      })
      .finally(() => setReading(null))
  }
  // The folder resolves once, on arrival: the chat's folder. Adding starts on step 1, with nothing read.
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
    else if (route.path) read(route.path)
    else if (path && !selected) read(path, undefined, true)
    else setArriving(false)
  }, [])
  const pickFolder = (dir: string, pinned: Listed | null = null) => {
    if (!pinned) setPin(null)
    setOpen(null)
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
  // Each environment's deployments, read when this sign-in's team can read them (the readers render below).
  const readable = !!cp && (!cp.team || cp.team.id === project?.team?.id)
  const liveOfEnv = (id?: string) => (id ? liveOf(feeds[id]?.data?.deployments, feeds[id]?.data?.next_cursor) : null)
  const isLiveEnv = (e: { id: string }) => liveOfEnv(e.id)?.label === 'Live'
  const env =
    creatingProject || creatingEnv
      ? undefined
      : (envList.find((e) => e.id === envPick) ??
        // The environment in use counts only once the project is in use; before, a live one (one that isn't
        // production first), else the one that isn't production.
        (project?.workspace ? envList.find((e) => e.id === project.environment?.id) : undefined) ??
        envList.find((e) => !e.production && isLiveEnv(e)) ??
        envList.find(isLiveEnv) ??
        envList.find((e) => !e.production) ??
        envList.find((e) => e.production) ??
        envList[0])
  const repoName = project?.repository.split('/').pop() ?? ''
  // An environment iii cloud already has, live: the screen opens it instead of setting it up (nothing to check
  // before it).
  const live = env && readable ? liveOfEnv(env.id) : null
  const isLive = live?.label === 'Live'
  // A team that has a project built from this repository already is refused another one: only the others can take it.
  const lacking = teams.filter((t) => !cloudProjects.some((c) => (c.team?.id ?? project?.team?.id) === t.id))
  const canNew = !project || teams.length === 0 || lacking.length > 0
  // A new project's team: the one the folder names, then one where the role can create (Owner or Admin), never a
  // team the role cannot create in while another is open to it.
  const creates = (t: { role: string }) => /^(owner|admin)$/i.test(t.role)
  const own = lacking.find((t) => t.id === project?.team?.id)
  const team =
    np.team ||
    (own && creates(own) ? own : (lacking.find(creates) ?? own ?? lacking[0]))?.id ||
    project?.team?.id ||
    teams[0]?.id ||
    ''
  const teamName = teams.find((t) => t.id === team)?.name
  const teamRole = teams.find((t) => t.id === team)?.role
  // Said above Create, before the refusal: the picked team's role cannot create a project.
  const cannotCreate =
    creatingProject && teamRole && !creates({ role: teamRole })
      ? `Creating a project in team ${teamName} takes Owner or Admin. You are ${roleLabel(teamRole)}.`
      : null
  // GitHub access is authorized on iii cloud's website, outside this page: read it again when the person comes back,
  // and on Check now, without resetting what they picked here.
  const noAccess = creatingProject && project?.github_access === false && !project.cloud_project
  // One return to the window fires `visibilitychange` and `focus`: one read at a time.
  const rechecking = useRef(false)
  // The folder read again, the screen and the picks kept. The project on screen by its id (every team's list, so
  // it stays listed); with none, the team only when the person picked one (the project has it then): another team
  // may hold the authorization.
  const reread = () => {
    if (!project || actions.busy || rechecking.current) return
    rechecking.current = true
    void actions
      .call<Project>('resolve', 'iii-cloud::project::resolve', {
        path: project.path,
        ...(cp ? { cloud_project_id: cp.id } : project.team ? { team_id: project.team.id } : {}),
      })
      .then((out) => (out === null ? undefined : hubOf(host).refresh(false)))
      .finally(() => {
        rechecking.current = false
      })
  }
  const recheck = () => {
    if (noAccess) reread()
  }
  const again = useRef(recheck)
  again.current = recheck
  useEffect(() => {
    if (!noAccess || picking) return
    const back = () => {
      if (document.visibilityState !== 'hidden') again.current()
    }
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', back)
    return () => {
      window.removeEventListener('focus', back)
      document.removeEventListener('visibilitychange', back)
    }
  }, [noAccess, picking])
  const base = project?.default_branch ?? 'main'
  const newEnv: NewEnv = { ...ne, branch: ne.branch || base }
  // Shown on the row even when it is closed, and in the bar: a name the cloud refuses never hides behind Change.
  const envProblem = creatingEnv
    ? newEnvProblem(
        newEnv,
        envList.map((e) => e.name),
      )
    : null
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
  const file = pickFile(view, manifest, ownFile, !!env)
  const files = appFiles(view)
  // No file iii cloud can run: a new project's are iii cloud's list of the default branch on GitHub, else this folder's.
  const noFile = (creatingProject && !file) || (creatingEnv && !file && !manifestOf(envList[0]))
  const fromGitHub = !!project?.importable
  // A new project is imported from GitHub: with no list from iii cloud, the folder's own files would be refused.
  const unlisted = creatingProject && !fromGitHub
  // iii cloud reads GitHub's default branch: named only when the folder knows it (`base` falls back to main).
  const ghBranch = project?.default_branch ?? "the repository's default branch"
  const importChoice =
    (project?.importable?.manifests.length ?? 0) > 1 && file
      ? { path: file.path, environment: file.suggested_environment }
      : undefined
  const err = actions.error
  const refused = err && ['AGENT_COPY', 'REPOSITORY_MISMATCH'].includes(err.code) ? err : null

  const pickProject = (id: string) => {
    setCpPick(id)
    // The default of that project's list: a live one first, as on arrival.
    setEnvPick(null)
  }

  // Why the button waits, in words; null when it can go.
  const why = !project
    ? 'Pick the folder of your project first.'
    : !project.team && project.teams.length > 0
      ? 'Choose a team first.'
      : noAccess
        ? `iii cloud can't see ${project.repository} on GitHub yet.`
        : creatingProject && (!team || !np.env.trim())
          ? 'Name the first environment first.'
          : creatingProject && !validName(np.env.trim())
            ? 'Name the first environment with lowercase letters, digits and hyphens, at most 30.'
            : envProblem
              ? envProblem
              : !creatingProject && !creatingEnv && !env
                ? 'Pick an environment first.'
                : unlisted
                  ? `iii cloud could not read ${project.repository}'s files on GitHub yet. Press Read again.`
                  : noFile
                    ? `iii cloud runs your app from a worker-compose.yaml ${fromGitHub ? `on ${ghBranch}` : 'in this folder'}, and there isn't one yet. ${fromGitHub ? `Push one to ${ghBranch}` : 'Add one'}, then press Read again.`
                    : null
  const busy = !!actions.busy || checking
  // No compose file on the default branch: the agent writes one and opens the pull request (DJ-02).
  const writeIt = () =>
    void handOff(
      host,
      status,
      'import',
      undefined,
      importChoice,
      `Add a worker-compose.yaml to ${project?.repository ?? 'this repository'} so iii cloud can run the app from it, and open a pull request to ${ghBranch}.`,
      { candidate: adding },
    )

  const create = async () => {
    if (!project || why) return
    let cpId = cp?.id
    let envId = env?.id
    let note: string | undefined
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
      note = `${made.name} and its ${np.env.trim()} environment are in iii cloud. Nothing deploys until the check passes.`
      setLocalCps(list)
      setCpPick(made.id)
      setEnvPick(envId ?? null)
    } else if (creatingEnv && cp) {
      // The worker makes it in a project it has read: one it dropped for another selection is read again first.
      if (
        !now &&
        adding &&
        !(await actions.call('resolve', 'iii-cloud::project::resolve', { path, cloud_project_id: cp.id }))
      )
        return
      const out: Created | null = await createEnvironment(
        actions.call,
        cp,
        envList.map((e) => ({ id: e.id, name: e.name })),
        file?.path ?? manifestOf(envList[0]),
        newEnv,
      )
      if (out === null) {
        setOpen('env')
        return
      }
      const list = out.cloud_projects ?? cloudProjects
      const pid = out.project_id ?? cp.id
      envId =
        out.environment_id ??
        list.find((c) => c.id === pid)?.environments?.find((x) => x.name === newEnv.name.trim())?.id
      note = `${newEnv.name.trim()} is in ${cp.name}. Nothing deploys until the check passes.`
      setLocalCps(list)
      setCpPick(pid)
      setEnvPick(envId ?? null)
    }
    if (!envId) return
    const used = await actions.call('use', 'iii-cloud::project::use', {
      path: project.path,
      ...(cpId ? { cloud_project_id: cpId } : {}),
      environment_id: envId,
      mode,
    })
    if (used === null) return
    // The compose file the row shows is the one the later check uses, always: with none, the worker takes the
    // one the environment's newest check used, which can be another. An older pick (a refused Change) never
    // outlives it. Creating checks nothing: the environment's page has the first check next.
    // An environment whose file is not known here keeps its own: nothing is picked for it.
    hubOf(host).setPickedManifest(envId, file?.path ?? (ownFile || null))
    go({ at: 'env', env: envId, ...(note ? { note } : {}) })
  }

  const toStepOne = () => {
    if (refused) actions.setError(null)
    setOpen(null)
    setPicking(true)
  }
  const errors = err ? (
    refused ? (
      pin ? null : (
        <Refusal error={refused} onPath={pickFolder} />
      )
    ) : err.code === 'TEAM_FORBIDDEN' ? (
      <CreateError error={err} />
    ) : isTransportError(err) && project ? (
      // The worker may have done it before the answer was lost: reading the folder again shows what iii cloud has.
      <Notice
        variant="warn"
        headline="This is taking longer than expected."
        detail="It may be done in iii cloud already: read the folder again before you try once more."
        action={
          <Button size="sm" variant="secondary" disabled={!!actions.busy} onClick={reread}>
            Read again
          </Button>
        }
      />
    ) : (
      <ErrorPanel
        error={err}
        action={
          DELETED.includes(err.code) ? (
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                // The one deleted is gone from the next read; with no other left, a new one is the way on.
                actions.setError(null)
                reread()
                if (err.code === 'ENVIRONMENT_DELETED')
                  return setEnvPick(envList.find((e) => e.id !== env?.id)?.id ?? NEW)
                const next = cloudProjects.find((c) => c.id !== cp?.id)
                if (next) pickProject(next.id)
                else if (canNew) setCpPick(NEW)
              }}
            >
              Choose another
            </Button>
          ) : SIGN_IN.includes(err.code) ? (
            <Button
              size="sm"
              variant="secondary"
              disabled={helper.busy === 'connect'}
              onClick={() => void helper.call('connect', 'iii-cloud::connect', { method: 'browser' })}
            >
              Sign in with your browser
            </Button>
          ) : err.code === 'RUN_BUSY' ? (
            <Button
              size="sm"
              variant="secondary"
              disabled={helper.busy === 'cancel'}
              onClick={() =>
                void helper
                  .call('cancel', 'iii-cloud::check::cancel', {})
                  .then((out) => out !== null && actions.setError(null))
              }
            >
              Stop the local run
            </Button>
          ) : err.code === 'PROJECT_EXISTS' ? (
            <Button size="sm" variant="secondary" disabled={!!actions.busy} onClick={reread}>
              Read again
            </Button>
          ) : undefined
        }
      />
    )
  ) : null

  const back = cancel ? { label: 'Back to Projects', onClick: () => go(cancel) } : undefined
  const onClose = cancel ? () => go(cancel) : undefined

  // ── step 1 ──
  if (!project || picking) {
    if (arriving && !err)
      return (
        <AddPage step={1} narrow={narrow} back={back} onClose={onClose} title="Add a project">
          <Skeleton className="iii-cloud-setup-skel" />
        </AddPage>
      )
    return (
      <AddPage
        step={1}
        narrow={narrow}
        back={back}
        onClose={onClose}
        title="Add a project"
        lead={
          tab === 'folder'
            ? 'Pick the folder of a project on this machine. iii cloud builds your app from its GitHub repository, so the folder needs a GitHub remote. The page reads its repository, then you review what goes to iii cloud before anything is created.'
            : 'A project your teams have in iii cloud, worked on from this machine: pick it, then its folder here.'
        }
      >
        {account.readers(host)}
        <AddTabs
          value={tab}
          onChange={(t) => {
            setTab(t)
            actions.setError(null)
          }}
        />
        {pin && tab === 'cloud' ? null : errors}
        {tab === 'folder' ? (
          <FolderStep
            host={host}
            places={places}
            account={account}
            reading={reading}
            initial={kept}
            onPick={(dir) => pickFolder(dir)}
            narrow={narrow}
          />
        ) : (
          <CloudStep
            host={host}
            status={status}
            places={places}
            account={account}
            reading={reading}
            onUse={(p, dir) => {
              setPin(p)
              pickFolder(dir, p)
            }}
            refusal={
              pin && err
                ? {
                    id: pin.id,
                    node: refused ? <Refusal error={refused} onPath={(dir) => pickFolder(dir, pin)} /> : errors,
                  }
                : null
            }
          />
        )}
      </AddPage>
    )
  }

  // ── step 2: iii cloud cannot see the repository ──
  const envShown = creatingProject ? np.env.trim() : creatingEnv ? ne.name.trim() : (env?.name ?? '')
  if (noAccess)
    return (
      <GitHubStep
        onClose={onClose}
        host={host}
        status={status}
        narrow={narrow}
        repository={project.repository}
        team={team}
        teams={teams}
        onTeam={(id) => setNp({ ...np, team: id })}
        waiting={{ folder: tilde(project.path), project: `New · ${repoName}`, environment: envShown || '…' }}
        checking={resolving}
        onCheck={recheck}
        onBack={toStepOne}
        failed={errors}
      />
    )

  // ── step 2: the review ──
  // Production deploys by pull request; every other environment gets an assisted deploy.
  const wayRow = (e: { production?: boolean; branch: string }) => (e.production ? pullRequestWay(e.branch) : ASSISTED)
  const wayNote = (e: { production?: boolean; branch: string }) =>
    e.production ? pullRequestWay(e.branch) : assistedHow()
  const projectValue = creatingProject ? `New project · ${repoName}` : (cp?.name ?? '')
  const projectNote = creatingProject ? (
    narrow ? (
      `In team ${teamName ?? ''}`.trim()
    ) : (
      <>
        {`No project in ${teams.length > 1 ? 'your teams' : `team ${teamName ?? 'iii'}`} is built from this repository yet.`}
        {teamName ? (
          <>
            {' In team '}
            <span className="iii-cloud-add-val">{teamName}</span>.
          </>
        ) : null}
      </>
    )
  ) : (
    `Built from this repository · ${plural(envList.length, 'environment')}${cp?.team?.name && teams.length > 1 ? ` · team ${cp.team.name}` : ''}`
  )
  const envValue = creatingEnv ? `New environment · ${envShown || '…'}` : (env?.name ?? 'None yet')
  // What a new environment copies (the editor's default: a non-production one first), named on the closed row.
  const source = envList.find((e) => e.id === newEnv.copy) ?? envList.find((e) => !e.production) ?? envList[0]
  const envNote = creatingEnv
    ? `${assistedHow()} ${
        newEnv.copy === 'start-empty' || !source
          ? 'You set everything.'
          : `Its secrets and variables start as a copy of ${source.name}${source.production ? ', production secrets included' : ''}.`
      }`
    : env
      ? wayNote(env)
      : undefined
  const fileValue = file?.path ?? (env || ownFile ? composeFile(ownFile) : '')
  // Ov16 names the other file when there is just one: "(worker-compose.test.yaml looks like a test file)".
  const otherFile = (all: typeof files, path: string) => {
    const rest = all.filter((f) => f.path !== path)
    return rest.length === 1
      ? ` (${rest[0].path}${looksLikeTest(rest[0].path) ? ' looks like a test file' : ' is the other'})`
      : ''
  }
  const fileNoteText = file
    ? [
        'The file the cloud runs',
        files.length > 1
          ? `1 of ${files.length} ${fromGitHub ? `on GitHub's ${ghBranch}` : 'in this folder'}${otherFile(files, file.path)}`
          : null,
        fileNote(file, false, false),
      ]
        .filter(Boolean)
        .join(' · ')
    : fileValue
      ? `The file ${env?.name ?? 'the environment'} deploys from${files.length && env ? ' · not in this folder' : ''}`
      : files.length
        ? files.map((f) => `${f.path}: ${fileNote(f, false, false)}`).join(' · ')
        : fromGitHub
          ? `None on ${ghBranch} on GitHub yet`
          : 'None found in this folder yet'
  const onBranch = `${project.checkout.branch ?? 'a detached HEAD'}${project.checkout.ahead ? ` · ${plural(project.checkout.ahead, 'commit')} ahead of ${base}` : ''}`
  const copyNote = `Your folder stays as it is${changed ? `: the ${plural(changed, 'uncommitted change')} ${changed === 1 ? 'is' : 'are'} not in the separate copy` : ''}.${secrets ? ` ${secrets}` : ''}`
  const needsTeam = !project.team && project.teams.length > 0
  const changeProject = cloudProjects.length > 0 || (creatingProject && lacking.length > 1)
  const choosing = (id: string) => {
    if (id === NEW) setCpPick(NEW)
    else pickProject(id)
  }
  const toggle = (r: Row) => () => {
    if (refused) actions.setError(null)
    setOpen(r)
  }
  const done = () => setOpen(null)

  const projectEditor = (
    <Open label="Project" onDone={done}>
      {cloudProjects.length ? (
        <>
          <span className="iii-cloud-desc">{`Built from ${project.repository} (this folder)`}</span>
          <Choices
            label={`Built from ${project.repository} (this folder)`}
            value={creatingProject ? NEW : cp?.id}
            items={[
              ...cloudProjects.map((c) => ({
                id: c.id,
                label: c.name,
                description: [
                  plural(c.environments?.length ?? project.environments.length, 'environment'),
                  new Set(cloudProjects.map((x) => x.team?.id)).size > 1 && c.team ? `team ${c.team.name}` : null,
                ]
                  .filter(Boolean)
                  .join(' · '),
              })),
              ...(canNew
                ? [
                    {
                      id: NEW,
                      label: 'New project',
                      description: `Imports ${project.repository} and creates its first environment`,
                    },
                  ]
                : []),
            ]}
            onPick={choosing}
          />
        </>
      ) : null}
      {!canNew ? (
        <p className="iii-cloud-desc">
          {`${teams.length > 1 ? 'Every team you are in' : 'Your team'} already has a project built from ${project.repository}, so iii cloud would refuse a second one.`}
        </p>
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
  )

  const envEditor = (
    <Open
      label="Environment"
      help="Each environment is one live copy of the app, with its own address, database and secrets."
      onDone={done}
    >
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
    </Open>
  )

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

  const what = creatingProject
    ? 'Creates 1 project and 1 environment in iii cloud'
    : creatingEnv
      ? `Adds 1 environment to ${cp?.name ?? 'the project'} in iii cloud`
      : `Uses ${cp?.name ?? 'the project'} · ${env?.name ?? 'the environment'} in iii cloud`
  const production = creatingProject ? np.production : creatingEnv ? false : !!env?.production
  const steps =
    isLive && env
      ? [
          {
            title: `Use ${cp?.name} · ${env.name}`,
            detail: 'Nothing is created in iii cloud: this folder is linked to it.',
          },
          { title: `Open ${env.name}`, detail: `What is live, its deployments and logs. ${wayNote(env)}` },
        ]
      : [
          {
            title: creatingProject
              ? `Create ${repoName} and its ${envShown || '…'} environment`
              : creatingEnv
                ? `Add the ${envShown || '…'} environment to ${cp?.name}`
                : `Use ${cp?.name} · ${env?.name ?? '…'}`,
            detail:
              creatingProject || creatingEnv
                ? `In iii cloud${creatingProject && teamName ? `, in team ${teamName}` : ''}. No machine, build or resource is made yet.`
                : 'Nothing is created in iii cloud: this folder is linked to it.',
          },
          {
            title: 'The first check, here',
            detail: 'It reads the compose file, the values it needs and the build, the way iii cloud runs it.',
          },
          {
            title: `Deploy ${envShown || env?.name || '…'}`,
            detail: production
              ? pullRequestWay(base)
              : 'When the check passes: you, or your agent for you. Production stays a pull request.',
          },
        ]

  const gh =
    project.github_access === null ? null : (
      <div className="iii-cloud-add-access" data-ok={project.github_access ? '' : undefined}>
        <Where kind={project.github_access ? 'machine' : 'plain'}>
          {project.github_access
            ? `iii cloud can see ${narrow ? 'it' : project.repository}`
            : `iii cloud can't see ${project.repository}`}
        </Where>
      </div>
    )

  return (
    <AddPage
      step={2}
      narrow={narrow}
      onClose={onClose}
      title={isLive ? `${cp?.name ?? repoName} is already on iii cloud` : `Put ${repoName} on iii cloud`}
      last={isLive ? 'Open' : undefined}
      lead={
        isLive && env
          ? `${env.name} is live${live?.sha ? ` at ${sha7(live.sha)}` : ''}. Open it: nothing changes in iii cloud.`
          : `${creatingProject ? `iii cloud has no project built from ${project.repository} yet. ` : ''}${narrow ? 'Change' : 'The page read your folder and filled this in: change'} what is wrong, then ${creatingProject ? 'create it' : 'continue'}.`
      }
      foot={
        <AddFoot
          what={what}
          narrow={!!narrow}
          note={
            actions.busy === 'use'
              ? `Preparing the copy of ${repoName} your agent works in.`
              : (why ??
                cannotCreate ??
                (checking
                  ? 'A check is running on this page: this waits until it ends.'
                  : isLive
                    ? 'Nothing changes in iii cloud.'
                    : 'Nothing deploys yet.'))
          }
          working={actions.busy === 'create' || actions.busy === 'use'}
          busy={busy}
          disabled={!!why}
          onBack={toStepOne}
          onGo={create}
        >
          {/* Nothing is checked yet: the environment's page has the first check next. */}
          {creatingProject || creatingEnv ? 'Create' : isLive && env ? `Open ${env.name}` : 'Use'}
        </AddFoot>
      }
    >
      {readable
        ? envList.map((e) => <FeedReader key={e.id} host={host} status={view} envId={e.id} onRead={onRead} />)
        : null}
      {isLive ? <Eyebrow>What this folder links to</Eyebrow> : null}
      <section
        className="iii-cloud-add-rows"
        aria-label={isLive ? 'What this folder links to' : 'What goes to iii cloud'}
      >
        <NumRow
          n="01"
          label="Folder"
          why="Read from this machine."
          changeLabel="Change folder"
          onChange={toStepOne}
          note={`${project.repository}${narrow ? '' : ' on GitHub'} · ${narrow ? '' : 'you are on '}${onBranch}${changed ? ` · ${plural(changed, 'uncommitted change')} stay${changed === 1 ? 's' : ''} ${narrow ? 'here' : 'in your folder'}` : ''}${project.github_access === false ? " · iii cloud can't see it yet" : ''}`}
        >
          <PathMono path={tilde(project.path)} />
          {changed ? (
            <OpenInIde
              host={host}
              context={{ type: 'source-control', cwd: project.path }}
              what="the uncommitted changes"
            />
          ) : null}
        </NumRow>
        {open === 'project' ? (
          projectEditor
        ) : (
          <NumRow
            n="02"
            label="Project"
            why="Where the app is built from this repository."
            changeLabel="Change project"
            onChange={changeProject && !needsTeam ? toggle('project') : undefined}
            action={
              changeProject && !needsTeam && creatingProject && !cloudProjects.length ? (
                <RowAction onClick={toggle('project')}>Change team</RowAction>
              ) : undefined
            }
            note={needsTeam ? 'Choose the team the project belongs to.' : projectNote}
          >
            {needsTeam ? (
              <Select
                aria-label="Team"
                placeholder="Choose a team"
                value={undefined}
                options={project.teams.map((t) => ({ value: t.id, label: t.name }))}
                onChange={(id: string) => read(project.path, id)}
              />
            ) : (
              <span className="iii-cloud-add-val">{projectValue}</span>
            )}
          </NumRow>
        )}
        {creatingProject ? (
          <NumRow n="03" label="First environment" why="Production comes later, as a pull request." bare>
            <NewProjectFields
              part="env"
              teams={teams}
              value={{ ...np, team }}
              onChange={setNp}
              branch={base}
              narrow={narrow}
            />
          </NumRow>
        ) : creatingEnv && envList.length === 0 && cp && open !== 'env' ? (
          // A project with no environment yet: its first one is named here, as a new project's is.
          <NumRow n="03" label="First environment" why="Production comes later, as a pull request." note={envNote} bare>
            <NewEnvironmentFields
              project={cp}
              copyFrom={[]}
              baseBranch={project.default_branch}
              value={newEnv}
              onChange={setNe}
            />
          </NumRow>
        ) : open === 'env' ? (
          envEditor
        ) : (
          <NumRow
            n="03"
            label="Environment"
            why="One live copy of the app, with its own address."
            changeLabel="Change environment"
            onChange={toggle('env')}
            note={
              envProblem ? (
                <>
                  <MarkIcon mark="warn" size="sm" decorative /> {envProblem}
                </>
              ) : (
                envNote
              )
            }
          >
            <span className="iii-cloud-add-val">{envValue}</span>
          </NumRow>
        )}
        {open === 'file' ? (
          fileEditor
        ) : (
          <NumRow
            n="04"
            label="Compose file"
            why="The file iii cloud runs."
            changeLabel="Change compose file"
            // The environment's own file not in this folder: the folder's one can still be picked instead.
            onChange={files.length > 1 || (!file && !!env && files.length > 0) ? toggle('file') : undefined}
            action={
              noFile || unlisted ? (
                <span className="iii-cloud-add-acts">
                  <RowAction disabled={!!actions.busy} onClick={reread}>
                    Read again
                  </RowAction>
                  {noFile && fromGitHub && host.chat?.compose && hasAgentContext(status) ? (
                    <RowAction disabled={launching} onClick={writeIt}>
                      Ask your agent to write it
                    </RowAction>
                  ) : null}
                </span>
              ) : undefined
            }
            note={narrow && !noFile ? undefined : fileNoteText}
          >
            {fileValue ? <Mono>{fileValue}</Mono> : <span className="iii-cloud-faint">None</span>}
          </NumRow>
        )}
        <NumRow
          n="05"
          label="Your agent"
          why={mode === 'checkout' ? 'It would change this folder.' : 'It never edits your folder.'}
          action={
            mode === 'worktree' ? (
              <RowAction onClick={() => setAskCheckout(true)}>Edit this folder instead</RowAction>
            ) : (
              <RowAction onClick={() => setMode('worktree')}>Use a separate copy instead</RowAction>
            )
          }
          note={
            mode === 'checkout'
              ? narrow
                ? 'It would change this folder directly.'
                : 'An agent would change the files in this folder directly, with no separate copy.'
              : narrow && !changed
                ? undefined
                : copyNote
          }
        >
          {mode === 'checkout' ? 'It works in your own files' : 'It works in a separate copy of what is committed'}
        </NumRow>
      </section>
      {gh}
      <section className="iii-cloud-add-next" aria-label="What happens next">
        <Eyebrow>What happens next</Eyebrow>
        <NextSteps steps={steps} />
      </section>
      {errors}
      <ConfirmDialog
        open={askCheckout}
        onOpenChange={setAskCheckout}
        title="Let your agent edit your own files?"
        description="An agent would change the files in your folder directly, with no separate copy. Anything you have not saved or committed could get mixed with its changes. A separate copy is safer."
        confirmLabel="Edit my own files"
        onConfirm={() => {
          setMode('checkout')
          setAskCheckout(false)
        }}
      />
    </AddPage>
  )
}
