/** What runs now: the kinds of text, the models and the chat projects. */
import type { ExtensionIii, ModelOption } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'

/** A row of `router::kinds`. */
export interface Kind {
  id: string
  label: string
  /** `null` while the worker that brings it is stopped, `defaults` too. */
  worker: string | null
  running: boolean
  defaults: { instructions: string; template: string | null; max_chars: number | null } | null
  /** The models that may get a text of it, in order; `null` when that can't be told now. */
  asks?: string[] | null
  /** Why its worker's description of it doesn't count. */
  refused?: string
}

/** What `router::kinds` answers. */
interface KindsAnswer {
  kinds: Kind[]
  refused: { id: string | null; problem: string }[]
  automatic_model: string | null
  chosen_model: string | null
  complete: boolean
}

/** A kind that isn't there because its description is wrong says so. */
function withReasons({ kinds, refused }: KindsAnswer): Kind[] {
  return kinds.map((kind) => {
    const problem = kind.running ? undefined : refused.find(({ id }) => id === kind.id)?.problem
    return problem ? { ...kind, refused: problem } : kind
  })
}

export interface Project {
  id: string
  name: string
}

/** A list, and why it could not be read. */
interface Answer<T> {
  list: T
  error: string | null
}

export interface Found {
  kinds: Answer<Kind[]>
  /** The model that writes while none is chosen. */
  automaticModel: string | null
  /** The model that the saved choice for all texts stands for. */
  chosenModel: string | null
  models: Answer<ModelOption[]>
  /** `null` without a harness, or with one from before there were projects. */
  projects: Answer<Project[]> | null
}

export interface Live extends Found {
  /** Nothing has answered yet. */
  loading: boolean
  refresh(): void
}

type Engine = Pick<ExtensionIii, 'call'>

const TIMEOUT = { timeoutMs: 15_000 }
const SOURCES = [
  // It returns once the router has read the saved settings again.
  'router::on_config_changed',
  // A worker that brings a kind started or stopped.
  'engine::on-functions-changed',
  'router::models::on-changed',
  'router::provider::on-changed',
  'harness::projects::on-changed',
]

function answer<R, T>(result: PromiseSettledResult<R>, read: (value: R) => T[]): Answer<T[]> {
  return result.status === 'fulfilled'
    ? { list: read(result.value), error: null }
    : { list: [], error: errorMessage(result.reason) }
}

interface ModelRow {
  id: string
  provider: string
  display_name?: string | null
  context_window?: number | null
  supports_vision?: boolean | null
}

export async function find(iii: Engine): Promise<Found> {
  const [kinds, models, projects] = await Promise.allSettled([
    iii.call<KindsAnswer>('router::kinds', {}, TIMEOUT),
    iii.call<{ models: ModelRow[] }>('router::models::list', {}, TIMEOUT),
    iii.call<{ version?: number; projects: Project[] }>('harness::projects::list', { version: 2 }, TIMEOUT),
  ])
  const noProjects =
    projects.status === 'fulfilled'
      ? projects.value.version !== 2
      : errorCode(projects.reason)?.toLowerCase() === 'function_not_found'
  return {
    // An old list would show running kinds as stopped.
    kinds:
      kinds.status === 'fulfilled' && !kinds.value.complete
        ? { list: [], error: 'The engine did not list the kinds of text.' }
        : answer(kinds, withReasons),
    automaticModel: kinds.status === 'fulfilled' ? kinds.value.automatic_model : null,
    chosenModel: kinds.status === 'fulfilled' ? kinds.value.chosen_model : null,
    models: answer(models, (value) =>
      value.models.map((model) => ({
        id: `${model.provider}::${model.id}`,
        label: model.display_name || model.id,
        contextWindow: model.context_window ?? undefined,
        supportsVision: model.supports_vision ?? undefined,
      })),
    ),
    projects: noProjects ? null : answer(projects, (value) => value.projects),
  }
}

const NOTHING_YET: Found = {
  kinds: { list: [], error: null },
  automaticModel: null,
  chosenModel: null,
  models: { list: [], error: null },
  projects: null,
}

export function useLive(iii: ExtensionIii): Live {
  const { data, error, refresh } = useWorkerLive({
    iii,
    sources: SOURCES,
    fetch: () => find(iii),
    handlerId: 'iii::llm-router-ui::texts',
  })
  if (data) return { ...data, loading: false, refresh }
  // Without a connection no call is made at all.
  return { ...NOTHING_YET, kinds: { list: [], error }, loading: error === null, refresh }
}
