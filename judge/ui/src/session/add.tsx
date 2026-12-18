import { Button, Skeleton, uiClasses } from '@iii-dev/console-ui'
import { Check, Plus, RefreshCw } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { CODEX_JUDGE } from './engine'
import { CODEX_RUNS, type ConfigureTarget, JudgeMark, judgeName, judgeRuns, judgeSummary } from './judges'

/**
 * The public registry's `evaluation` tag, which every judge provider publishes
 * (judge-typesafe has no `judge` tag). One page (20 rows) holds them all.
 */
const REGISTRY_JUDGES_URL = 'https://api.workers.iii.dev/w?tag=evaluation'
const JUDGE_WORKER = /^judge-([a-z0-9-]{1,64})$/

interface RegistryJudge {
  /** Registry slug — also the `compose::add` worker name (`judge-<provider>`). */
  name: string
  provider: string
  version: string | null
  description: string | null
}

/** A judge being added from this session's picker. */
export type AddState =
  | { kind: 'adding'; since: number; note?: string }
  | { kind: 'done' }
  | { kind: 'failed'; error: string; at: number }

function text(value: unknown): string | null {
  return typeof value === 'string' && value.trim() ? value : null
}

/** Every `judge-<provider>` worker in the registry, in its order (downloads). */
async function fetchRegistryJudges(signal: AbortSignal): Promise<RegistryJudge[]> {
  const response = await fetch(REGISTRY_JUDGES_URL, { signal, headers: { accept: 'application/json' } })
  if (!response.ok) throw new Error(`registry returned HTTP ${response.status}`)
  const body = (await response.json()) as { workers?: Record<string, unknown>[] }
  return (body?.workers ?? []).flatMap((row) => {
    const name = text(row?.name)
    const match = name ? JUDGE_WORKER.exec(name) : null
    return name && match
      ? [{ name, provider: match[1], version: text(row.version), description: text(row.description) }]
      : []
  })
}

export interface AddJudgePanelProps {
  /** Providers registered on the engine now (`judge-<provider>` answering). */
  registered: ReadonlySet<string>
  adds: ReadonlyMap<string, AddState>
  /** Settings of registered providers, by provider: an added decision model links to them. */
  targets: ReadonlyMap<string, ConfigureTarget>
  /**
   * Registered decision models that cannot answer yet, by provider, with why (a
   * hosted decision model that came without its key): listed here too, so the way to
   * make one answer is on the same page as the way to add another.
   */
  problems?: ReadonlyMap<string, string>
  /** Codex is signed in here: the OpenAI judge can answer with it, no key. */
  codex?: boolean
  onAdd(worker: string): void
  onConfigure(target: ConfigureTarget): void
  /** Answer with the Codex sign-in: adds the judge when it is not running. */
  onUseCodex?(worker: string): void
}

/**
 * The picker's "Add a judge" page, as the model picker's "Add a provider":
 * every judge worker the registry publishes that is not installed yet, one
 * tap to add. Adding runs `compose::add`; the row follows it until the new
 * judge registers, then offers its settings — a hosted judge needs a key.
 */
export function AddJudgePanel({
  registered,
  adds,
  targets,
  problems,
  codex = false,
  onAdd,
  onConfigure,
  onUseCodex,
}: AddJudgePanelProps) {
  const [registry, setRegistry] = useState<{ judges: RegistryJudge[] | null; error: boolean }>({
    judges: null,
    error: false,
  })
  // Bumped by Retry; the effect reloads.
  const [attempt, setAttempt] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` is the reload signal
  useEffect(() => {
    const controller = new AbortController()
    setRegistry({ judges: null, error: false })
    fetchRegistryJudges(controller.signal)
      .then((judges) => setRegistry({ judges, error: false }))
      .catch(() => {
        if (!controller.signal.aborted) setRegistry({ judges: [], error: true })
      })
    return () => controller.abort()
  }, [attempt])

  // What is installed and answering stays off this page; a judge added from
  // here stays listed so its progress and outcome remain visible, and so
  // does one that is installed but cannot answer yet. The registry does not
  // have to answer for those: they are listed from the engine.
  const known = new Set((registry.judges ?? []).map((judge) => judge.provider))
  const waiting: RegistryJudge[] = [...(problems?.keys() ?? [])]
    .filter((provider) => !known.has(provider))
    .map((provider) => ({ name: `judge-${provider}`, provider, version: null, description: null }))
  const rows = [...waiting, ...(registry.judges ?? [])]
    .filter((judge) => adds.has(judge.name) || !registered.has(judge.provider) || problems?.has(judge.provider))
    // The judge that needs nothing typed leads.
    .sort((a, b) => Number(viaCodex(b)) - Number(viaCodex(a)))
  const everythingInstalled = (registry.judges?.length ?? 0) > 0 && rows.length === 0

  // Focus stays on the row whose action ran. Its button gives way to a
  // status while the judge is added, and the menu would otherwise send focus
  // to the last button on the page; once the row offers its next step
  // (Configure, Add key, Retry), focus moves onto it.
  const rowRefs = useRef(new Map<string, HTMLLIElement>())
  const following = useRef<string | null>(null)
  const act = (name: string, run: () => void) => {
    const row = rowRefs.current.get(name)
    if (row) {
      following.current = name
      row.focus()
    }
    run()
  }
  useEffect(() => {
    const row = following.current ? rowRefs.current.get(following.current) : undefined
    if (!row) return
    // Focus went elsewhere: it is not ours to move.
    if (document.activeElement !== row) {
      following.current = null
      return
    }
    const next = row.querySelector<HTMLButtonElement>('button:not(:disabled)')
    if (!next) return
    following.current = null
    next.focus()
  })

  function viaCodex(judge: RegistryJudge): boolean {
    return codex && judge.provider === CODEX_JUDGE && onUseCodex !== undefined
  }

  return (
    <>
      <div className="judge-ui-session-scroll">
        {registry.judges === null ? (
          <div className="judge-ui-session-card" role="status" aria-busy="true" aria-label="Loading decision models">
            {[0, 1, 2].map((row) => (
              <div key={row} className="judge-ui-session-add-row">
                <Skeleton className="judge-ui-session-skeleton-mark" />
                <span className="judge-ui-session-add-copy">
                  <Skeleton className="judge-ui-session-skeleton-title" />
                  <Skeleton className="judge-ui-session-skeleton-line" />
                </span>
                <Skeleton className="judge-ui-session-skeleton-action" />
              </div>
            ))}
          </div>
        ) : registry.error && rows.length === 0 ? (
          <div className="judge-ui-session-notice">
            <p>The workers registry is unreachable right now.</p>
            <Button variant="pill" size="sm" onClick={() => setAttempt((n) => n + 1)}>
              Retry
            </Button>
          </div>
        ) : rows.length === 0 ? (
          <p className="judge-ui-session-notice">
            {everythingInstalled
              ? 'Every decision model in the registry is already installed.'
              : 'The registry lists no decision workers.'}
          </p>
        ) : (
          <ul className="judge-ui-session-card" aria-label="Decision models in the workers registry">
            {rows.map((judge) => {
              const add = adds.get(judge.name)
              const problem = registered.has(judge.provider) ? problems?.get(judge.provider) : undefined
              const through = viaCodex(judge)
              // Its settings: once an add from here landed, or when it runs but cannot answer.
              const target = add?.kind === 'done' || problem ? targets.get(judge.provider) : undefined
              const runs = through ? CODEX_RUNS : judgeRuns(judge.provider)
              return (
                <li
                  key={judge.name}
                  ref={(element) => {
                    if (element) rowRefs.current.set(judge.name, element)
                    else rowRefs.current.delete(judge.name)
                  }}
                  // Focus waits here while the row has no button: see `act`.
                  tabIndex={-1}
                  data-judge-row={judge.name}
                  className="judge-ui-session-add-row"
                  data-failed={add?.kind === 'failed' || undefined}
                >
                  <JudgeMark provider={judge.provider} />
                  <span className="judge-ui-session-add-copy">
                    <span className="judge-ui-session-add-title">
                      <span data-label>{judgeName(judge.provider)}</span>
                    </span>
                    <span className="judge-ui-session-add-description">
                      {judgeSummary(judge.provider) ?? judge.description ?? judge.name}
                    </span>
                    {runs ? <span className="judge-ui-session-add-runs">{runs}</span> : null}
                    {add?.kind === 'failed' ? (
                      <span className="judge-ui-session-error" role="alert">
                        {add.error}
                      </span>
                    ) : null}
                  </span>
                  {add?.kind === 'adding' ? (
                    <span className="judge-ui-session-status" role="status" title={add.note}>
                      <RefreshCw size={16} aria-hidden className={uiClasses.spin} />
                      {add.note ? 'Waiting for Compose' : 'Adding'}
                    </span>
                  ) : through && (problem || !registered.has(judge.provider)) ? (
                    // Nothing to type: one tap adds it (when it is not running) and points it at Codex.
                    <Button
                      variant="pill"
                      size="sm"
                      aria-label={`${add?.kind === 'failed' ? 'Retry' : 'Use'} ${judgeName(judge.provider)} with your ChatGPT plan`}
                      onClick={() => act(judge.name, () => onUseCodex?.(judge.name))}
                    >
                      {add?.kind === 'failed' ? <RefreshCw size={16} aria-hidden /> : <Plus size={16} aria-hidden />}
                      {add?.kind === 'failed' ? 'Retry' : 'Use'}
                    </Button>
                  ) : target ? (
                    <Button variant="pill" size="sm" onClick={() => onConfigure(target)}>
                      {problem ? 'Add key' : 'Configure'}
                    </Button>
                  ) : add?.kind === 'done' ? (
                    <span className="judge-ui-session-status">
                      <Check size={16} aria-hidden />
                      Added
                    </span>
                  ) : (
                    <Button
                      variant="pill"
                      size="sm"
                      aria-label={`${add?.kind === 'failed' ? 'Retry adding' : 'Add'} ${judgeName(judge.provider)}`}
                      onClick={() => act(judge.name, () => onAdd(judge.name))}
                    >
                      {add?.kind === 'failed' ? <RefreshCw size={16} aria-hidden /> : <Plus size={16} aria-hidden />}
                      {add?.kind === 'failed' ? 'Retry' : 'Add'}
                    </Button>
                  )}
                </li>
              )
            })}
          </ul>
        )}
      </div>
      <p className="judge-ui-session-hint">
        Adds the worker to this project with <code>compose::add</code>.{' '}
        {codex
          ? 'With Codex signed in, Decisions needs no key; other hosted decision models need theirs once added.'
          : 'A hosted decision model needs its key once it is added.'}
      </p>
    </>
  )
}
