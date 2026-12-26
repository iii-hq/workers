// The fields of the review's Project and First environment rows when the choice is "New project" or "New
// environment", and the calls that make them. Nothing is created here: the confirm button does it, in order.

import { Input, Select, Selector } from '@iii-dev/console-ui'
import { type Choice as ChoiceItem, Choices } from './AddReview'
import { composeFile, deployWay, plainDetail, plainMessage, pullRequestWay } from './model'
import { Mono, Notice } from './parts'
import type { CloudProjectChoice, WorkerError } from './types'

/** `project::create` and `project::create_environment`: the projects read fresh and the ids to select. */
export type Created = {
  cloud_projects?: CloudProjectChoice[]
  project_id?: string | null
  environment_id?: string | null
}

type Call = <T>(key: string, id: string, payload?: Record<string, unknown>) => Promise<T | null>

/**
 * A create's error in plain words. A refusal by role keeps iii cloud's own sentence, which the worker puts in
 * parentheses (`create_error`): the page's role hint is only a hint, the cloud's answer is the rule.
 */
export function CreateError({ error }: { error: WorkerError }) {
  const cloud = error.code === 'TEAM_FORBIDDEN' ? error.message.match(/\(([^()]+)\)\s*$/)?.[1] : undefined
  return (
    <Notice
      variant="alert"
      headline={plainMessage(error)}
      detail={cloud ? `iii cloud says: ${cloud}` : plainDetail(error)}
    />
  )
}

const field = (id: string, label: string, control: React.ReactNode) => (
  <div className="iii-cloud-formrow">
    <label className="iii-cloud-lbl" htmlFor={id}>
      {label}
    </label>
    {control}
  </div>
)

/** A new project's own choices: its team, and the first environment's name and kind. */
export type NewProject = { team: string; env: string; production: boolean }

export function NewProjectFields({
  part,
  teams,
  value,
  onChange,
  branch = 'main',
  narrow,
}: {
  /** The Project row asks for the team; the Environment row for the first environment. */
  part: 'team' | 'env'
  teams: { id: string; name: string }[]
  value: NewProject
  onChange: (v: NewProject) => void
  /** The branch the project deploys from. */
  branch?: string
  /** A phone (canvas Ov19): a short note. */
  narrow?: boolean
}) {
  if (part === 'team' && teams.length < 2) return null
  const badEnv = value.env.trim() !== '' && !validName(value.env.trim())
  // A first environment named production that is not production would mislead everyone after: the name turns the
  // switch on (once, as it is typed), and a switch turned off again says so.
  const misnamed = !value.production && PRODUCTION_NAMES.includes(value.env.trim())
  return (
    <fieldset className="iii-cloud-form" aria-label="New project in iii cloud">
      {part === 'team'
        ? field(
            'iii-cloud-np-team',
            'Team',
            <Select
              id="iii-cloud-np-team"
              aria-label="Team"
              value={value.team}
              options={teams.map((t) => ({ value: t.id, label: t.name }))}
              onChange={(team: string) => onChange({ ...value, team })}
            />,
          )
        : null}
      {part === 'env' ? (
        <>
          <div className="iii-cloud-add-envrow">
            <Input
              id="iii-cloud-np-env"
              className="iii-cloud-add-envname"
              aria-label="First environment"
              value={value.env}
              onChange={(typed) => {
                // The switch follows the name across the production line: on as it becomes one, off as it stops.
                const env = nameOf(typed)
                const is = PRODUCTION_NAMES.includes(env)
                const was = PRODUCTION_NAMES.includes(value.env)
                onChange({ ...value, env, production: is === was ? value.production : is })
              }}
              aria-invalid={badEnv || undefined}
              aria-describedby="iii-cloud-np-env-hint"
            />
          </div>
          <div className="iii-cloud-optcards" role="radiogroup" aria-label="Production">
            {[
              { on: false, name: 'Not production', line: 'Your agent can deploy it after the check.' },
              { on: true, name: 'Production', line: 'Every deploy waits for you.' },
            ].map((o) => (
              <label
                key={o.name}
                className="iii-cloud-optcard"
                data-selected={value.production === o.on ? '' : undefined}
              >
                <input
                  type="radio"
                  name="iii-cloud-env-production"
                  className="iii-cloud-sr"
                  checked={value.production === o.on}
                  onChange={() => onChange({ ...value, production: o.on })}
                />
                <span className="iii-cloud-optcard-radio" aria-hidden />
                <span className="iii-cloud-optcard-text">
                  <span className="iii-cloud-optcard-name">{o.name}</span>
                  <span className="iii-cloud-optcard-line">{o.line}</span>
                </span>
              </label>
            ))}
          </div>
          <p id="iii-cloud-np-env-hint" className="iii-cloud-desc iii-cloud-add-hint">
            {badEnv
              ? 'Lowercase letters, digits and hyphens, at most 30.'
              : misnamed
                ? `Named ${value.env.trim()} but not production: turn Production on, or pick another name.`
                : value.production
                  ? pullRequestWay(branch)
                  : narrow
                    ? 'Not production: your agent can deploy it after the check.'
                    : 'Not production: after the check passes, your agent can deploy it for you.'}
          </p>
        </>
      ) : null}
    </fieldset>
  )
}

/** `project::create`: the project and its first environment. */
export const createProject = (call: Call, path: string, manifest: string, v: NewProject) =>
  call<Created>('create', 'iii-cloud::project::create', {
    path,
    team_id: v.team,
    manifest,
    environment_name: v.env.trim(),
    production: v.production,
  })

/** The environment name rule of iii cloud (`valid_env_name`): checked here so the person sees it before Create. */
export const validName = (n: string) => n.length <= 30 && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(n)
/** A name as it is typed: lower case, a space or an underscore a hyphen, the only way iii cloud takes it ("PRODUCTION"). */
export const nameOf = (typed: string) => typed.toLowerCase().replace(/[\s_]/g, '-')
/** The "Start empty" choice: environment ids are UUIDs, so it never names one. */
const START_EMPTY = 'start-empty'

/** A new environment's own choices: its name, the branch it deploys from, where its settings come from and, when picked, its compose file. */
export type NewEnv = {
  name: string
  branch: string
  copy: string
  manifest?: string
  /** It is the project's production: of "Set up production" only (D-346). */
  production?: boolean
}

/** The environments a new one can copy from, non-production first: a trial copies one of those. */
function copySources(project: CloudProjectChoice, copyFrom: { id: string; name: string }[]) {
  const prod = new Set(project.environments?.filter((e) => e.production).map((e) => e.id))
  const sources = [...copyFrom].sort((a, b) => Number(prod.has(a.id)) - Number(prod.has(b.id)))
  return { prod, sources, trial: sources.find((e) => !prod.has(e.id)) }
}

/**
 * Why the new environment can't be created yet, in words the person can act on; null when it can. `taken`: the
 * project's environment names (iii cloud refuses a second one).
 */
export function newEnvProblem(v: NewEnv, taken: string[]): string | null {
  const n = v.name.trim()
  if (!n) return 'Name the new environment first.'
  return (
    nameProblem(n, taken, v.production) ??
    (v.branch.trim() ? null : 'Pick the branch the new environment deploys from.')
  )
}
function nameProblem(n: string, taken: string[], production?: boolean): string | null {
  if (!validName(n)) return `${n} can't be an environment name: use lowercase letters, digits and hyphens, at most 30.`
  if (taken.includes(n)) return `The project already has an environment named ${n}. Pick another name.`
  // Any other new environment is not production: one named so would read as production everywhere.
  return !production && PRODUCTION_NAMES.includes(n)
    ? `A new environment here is never production, so it can't be named ${n}. Pick another name.`
    : null
}
/** Names that read as production. */
const PRODUCTION_NAMES = ['production', 'prod']

export function NewEnvironmentFields({
  project,
  copyFrom,
  baseBranch,
  address,
  value,
  onChange,
  branches,
  composeFiles,
}: {
  project: CloudProjectChoice
  copyFrom: { id: string; name: string }[]
  /** The repository's default branch: with it, the branch field says whether the environment gets its own branch. */
  baseBranch?: string | null
  /** The address a name would get (`null`: not known); with it the name's hint says so. */
  address?: (name: string, production: boolean) => string | null
  value: NewEnv
  onChange: (v: NewEnv) => void
  /** The repository's branches to pick from (any other name can be typed); none: a text field. */
  branches?: string[]
  /** The compose files it can run; with them, a picker before the branch. */
  composeFiles?: string[]
}) {
  const { prod, sources, trial } = copySources(project, copyFrom)
  const n = value.name.trim()
  const b = value.branch.trim()
  const problem =
    n !== ''
      ? nameProblem(
          n,
          copyFrom.map((e) => e.name),
          value.production,
        )
      : null
  const badName = !!problem
  const where = n !== '' && !badName ? address?.(n, !!value.production) : null
  // One that is not production is deployed after a check, on its own branch when this one is shared.
  const way = deployWay(
    baseBranch ?? null,
    { name: n || '…', production: !!value.production, branch: b },
    project.environments ?? [],
  )
  const how = !b
    ? null
    : way.way === 'pull_request'
      ? pullRequestWay(b)
      : way.way === 'assisted' && way.own
        ? `Its first checked deploy gives it its own branch, ${way.own}. ${b} is never pushed.`
        : `A deploy sends the checked commit to ${b}. A push to ${b} from anywhere else deploys without the check.`
  // What was tried is on another branch: production would begin without it (D-358).
  const from = project.environments?.find((e) => e.id === (value.copy || sources[0]?.id))
  const tried = value.production && b && from?.branch && from.branch !== b ? from : undefined
  const choices: ChoiceItem[] = [
    ...sources.map((e) => ({
      id: e.id,
      label: e.name,
      description: prod.has(e.id)
        ? 'copies production secrets'
        : e.id === trial?.id && !value.production
          ? 'recommended for a trial'
          : 'copies its settings and secrets',
    })),
    { id: START_EMPTY, label: 'Start empty', description: 'you set everything' },
  ]
  return (
    <fieldset className="iii-cloud-form iii-cloud-ne-form" aria-label="New environment in iii cloud">
      {field(
        'iii-cloud-ne-name',
        'Name',
        <>
          <Input
            id="iii-cloud-ne-name"
            value={value.name}
            onChange={(name) => onChange({ ...value, name: nameOf(name) })}
            aria-invalid={badName || undefined}
            aria-describedby={badName || where ? 'iii-cloud-ne-name-hint' : undefined}
          />
          {where ? (
            <span id="iii-cloud-ne-name-hint" className="iii-cloud-psmall">
              Its address will be <Mono>{where}</Mono>. Lowercase letters, digits and hyphens.
            </span>
          ) : problem ? (
            <span id="iii-cloud-ne-name-hint" className="iii-cloud-psmall">
              {problem}
            </span>
          ) : null}
        </>,
      )}
      {composeFiles?.length
        ? field(
            'iii-cloud-ne-file',
            'Compose file',
            <Select
              id="iii-cloud-ne-file"
              className="iii-cloud-mono"
              value={value.manifest}
              options={composeFiles.map((f) => ({ value: f, label: f }))}
              onChange={(manifest) => onChange({ ...value, manifest })}
            />,
          )
        : null}
      {field(
        'iii-cloud-ne-branch',
        'Branch',
        <>
          {branches?.length ? (
            <Selector
              id="iii-cloud-ne-branch"
              aria-label="Branch"
              className="iii-cloud-mono"
              value={b || undefined}
              options={[...new Set([...branches, b].filter(Boolean))].map((x) => ({
                value: x,
                label: x,
                description: x === baseBranch ? 'default branch' : undefined,
              }))}
              onChange={(branch) => onChange({ ...value, branch })}
              onCreate={(branch) => onChange({ ...value, branch: branch.trim() })}
              createOptionLabel={(q) => `Use ${q}`}
              searchPlaceholder="Find or type a branch"
              aria-describedby={how ? 'iii-cloud-ne-branch-hint' : undefined}
            />
          ) : (
            <Input
              id="iii-cloud-ne-branch"
              className="iii-cloud-mono"
              value={value.branch}
              onChange={(branch) => onChange({ ...value, branch })}
              aria-describedby={how ? 'iii-cloud-ne-branch-hint' : undefined}
            />
          )}
          {how ? (
            <span id="iii-cloud-ne-branch-hint" className="iii-cloud-psmall">
              {how}
            </span>
          ) : null}
          {tried ? (
            <span className="iii-cloud-psmall">
              {tried.name} runs <Mono>{tried.branch}</Mono>. What is only there doesn't go to production until it is on{' '}
              <Mono>{b}</Mono>.
            </span>
          ) : null}
        </>,
      )}
      {sources.length > 0 ? (
        <div className="iii-cloud-formrow">
          <span className="iii-cloud-lbl">Copy settings and secrets from</span>
          <Choices
            label="Copy settings and secrets from"
            value={value.copy || sources[0].id}
            items={choices}
            onPick={(copy) => onChange({ ...value, copy })}
          />
        </div>
      ) : null}
    </fieldset>
  )
}

/** `project::create_environment`, in the compose file picked. */
export function createEnvironment(
  call: Call,
  project: CloudProjectChoice,
  copyFrom: { id: string; name: string }[],
  manifest: string | null | undefined,
  v: NewEnv,
) {
  const { sources } = copySources(project, copyFrom)
  const copy = v.copy || sources[0]?.id || ''
  return call<Created>('create', 'iii-cloud::project::create_environment', {
    cloud_project_id: project.id,
    name: v.name.trim(),
    branch: v.branch.trim(),
    manifest: composeFile(v.manifest || manifest),
    ...(v.production ? { production: true } : {}),
    ...(copy === START_EMPTY ? { start_empty: true } : copy ? { copy_from: copy } : {}),
  })
}
