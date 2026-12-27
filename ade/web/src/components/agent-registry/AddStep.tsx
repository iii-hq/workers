// Copyright (c) 2026 T3 Tools Inc. MIT License (ade/NOTICE). From T3 Code's
// AddProviderInstanceDialog and AcpRegistrySearchStep: one place for all that
// can be added, the main ones first and the ACP registry with its search
// behind "Show more". Reads iii's workers, says why an agent can't be added,
// and "Add" leads to a page about the agent instead of downloading it.

import { formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { type ReactNode, useEffect, useId, useRef, useState } from 'react'
import { AddProviderPanel } from '@/components/chat/AddProviderPanel'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { Button } from '@/components/shadcn/button'
import { SearchField } from '@/components/ui/SearchField'
import * as W from '@/lib/agent-registry-words'
import type { RegistryAgent } from '@/lib/backend/acp-registry'
import type { AcpAgentRow } from '@/lib/backend/acp-sign-in'
import { type HarnessEntry, harnessStateLabel } from '@/lib/harnesses'
import { cn } from '@/lib/utils'
import type { Opened } from './AgentPage'
import { type InstalledAgentsStore, isRunning } from './use-installed-agents'
import type { useRegistrySearch } from './use-registry-search'

/** The agents most people look for, by the registry's ids, in this order. */
const MAIN = [
  'opencode',
  'gemini',
  'github-copilot-cli',
  'grok-build',
  'kimi-code',
  'qwen-code',
]

export interface Waiting {
  harness: HarnessEntry
  agent: AcpAgentRow | undefined
}

export function AddStep({
  search,
  agents,
  store,
  waiting,
  onOpen,
  onSignIn,
  onConfigureProvider,
  onProviders,
}: {
  search: ReturnType<typeof useRegistrySearch>
  /** Whether this engine has a worker that installs agents. */
  agents: boolean
  /** What iii installed, or is installing. */
  store: InstalledAgentsStore
  /** The harnesses this computer has that aren't ready. */
  waiting: Waiting[]
  onOpen: (agent: Opened) => void
  onSignIn: (agent: AcpAgentRow) => void
  onConfigureProvider: (id: string) => void
  /** To the model providers that are there already. */
  onProviders: () => void
}) {
  const { list, error, pending, query } = search
  const [all, setAll] = useState(false)
  const [providers, setProviders] = useState<number | null>(null)
  const [busy, setBusy] = useState(false)
  const format = useDateTimeFormat()
  const restList = useRef<HTMLUListElement>(null)
  // The button that showed them is gone, and the focus would go with it.
  useEffect(() => {
    if (all) restList.current?.focus()
  }, [all])
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
  const searching = words.length > 0
  // Until the list for these words is here, the overview stays.
  const found = search.words !== ''
  const fits = (name: string) =>
    words.every((word) => name.toLowerCase().includes(word))
  const { installs } = store
  const nowOf = (id: string) =>
    store.agents.find((agent) => agent.id === id)?.now?.version ?? null
  const moving = Object.values(installs).filter(
    (install) => install.step !== 'done' && fits(install.name),
  )
  const still = store.agents.filter(
    ({ id }) => !moving.some((install) => install.id === id),
  )
  const ready = still.flatMap(({ id, now, next, changed }) =>
    next && fits(next.name) ? [{ id, now, next, changed }] : [],
  )
  const broken = still.flatMap(({ id, now, next, changed, listed, npm }) =>
    changed && now && !next && fits(now.name) ? [{ id, now, listed, npm }] : [],
  )
  // These three say what to do about an agent; only a sign-in stands beside.
  const here = waiting.filter(
    ({ harness, agent: row }) =>
      fits(harness.name) &&
      (row?.canSignIn ||
        !store.agents.some(
          ({ id, agent }) =>
            harness.id === `acp-${agent}` &&
            [...moving, ...ready, ...broken].some((shown) => shown.id === id),
        )),
  )
  const waits = here.length + moving.length + ready.length + broken.length > 0
  const stateOf = (agent: RegistryAgent) => {
    const install = installs[agent.id]
    if (install && isRunning(install)) return W.INSTALLING
    if (store.agents.some(({ id }) => id === agent.id)) return W.ADDED
    return agent.present ? W.HERE : undefined
  }
  const rows = list?.agents ?? []
  const main = MAIN.flatMap((id) => rows.filter((agent) => agent.id === id))
  const rest = rows.filter((agent) => !main.includes(agent))
  const agentRows = (shown: RegistryAgent[]) =>
    shown.map((agent) => (
      <AgentRow
        key={agent.id}
        agent={agent}
        state={stateOf(agent)}
        disabled={busy}
        onPick={({ id, name, npm }) =>
          onOpen({ id, name, npm, now: null, view: 'page' })
        }
      />
    ))
  const problem = error ? (
    <p role="alert" className="text-sm text-alert">
      {error}
    </p>
  ) : list?.problem ? (
    <p className="text-sm text-warn">
      {list.problem} {W.oldList(formatDateTime(list.readAt, {}, format))}
    </p>
  ) : null
  const more = list && list.more > 0 && (
    <p className="pt-3 text-sm text-ink-faint">{W.more(list.more)}</p>
  )
  const nothing =
    searching &&
    !waits &&
    (!agents || (!pending && !error && found && rows.length === 0)) &&
    providers === 0
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <form
        className="px-5"
        onSubmit={(event) => {
          event.preventDefault()
          search.submit()
        }}
      >
        <SearchField
          aria-label={W.search(agents)}
          autoFocus
          enterKeyHint="search"
          maxLength={200}
          placeholder={W.search(agents)}
          // What is being added can't be filtered away.
          readOnly={busy}
          value={query}
          onChange={search.type}
        />
      </form>
      <div role="status" className="sr-only">
        {nothing
          ? W.NONE_TITLE
          : agents && pending
            ? W.SEARCHING
            : agents && list
              ? `${rows.length} ${rows.length === 1 ? 'agent' : 'agents'} found.`
              : ''}
      </div>
      <div
        className={cn(
          'flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto overscroll-contain px-5 pt-1 pb-5 transition-opacity',
          agents && pending && list && 'opacity-60',
        )}
      >
        {waits ? (
          <Group title={W.WAITING}>
            <ul className="divide-y divide-border">
              {moving.map((install) => (
                <OwnRow
                  key={install.id}
                  id={install.id}
                  name={install.name}
                  text={W.stands(install, nowOf(install.id))}
                  action="Show"
                  disabled={busy}
                  onClick={() =>
                    onOpen({
                      id: install.id,
                      name: install.name,
                      npm: install.npm,
                      now: nowOf(install.id),
                      view: 'install',
                    })
                  }
                />
              ))}
              {ready.map(({ id, now, next, changed }) => (
                <OwnRow
                  key={id}
                  id={id}
                  name={next.name}
                  text={
                    now
                      ? W.waits(next.version, now.version, changed)
                      : W.WAITS_FOR_YES
                  }
                  action={W.takeLabel(next.version, now?.version ?? null)}
                  disabled={busy}
                  onClick={() =>
                    onOpen({
                      id,
                      name: next.name,
                      npm: false,
                      now: now?.version ?? null,
                      view: 'use',
                    })
                  }
                />
              ))}
              {broken.map(({ id, now, listed, npm }) => (
                <OwnRow
                  key={id}
                  id={id}
                  name={now.name}
                  text={W.CHANGED}
                  action={listed ? 'Update' : W.INSTALL_AGAIN}
                  disabled={busy}
                  onClick={() =>
                    onOpen({
                      id,
                      name: now.name,
                      npm,
                      now: now.version,
                      again: !listed,
                      view: 'page',
                    })
                  }
                />
              ))}
              {here.map(({ harness, agent }) => (
                <WaitingRow
                  key={harness.id}
                  harness={harness}
                  agent={agent}
                  disabled={busy}
                  onSignIn={onSignIn}
                />
              ))}
            </ul>
          </Group>
        ) : null}
        {agents && (!found || rows.length > 0 || problem) ? (
          <Group title={W.AGENTS}>
            {problem}
            {list ? (
              <ul className="divide-y divide-border">
                {agentRows(found ? rows : main)}
              </ul>
            ) : pending ? (
              <p className="py-3 text-sm text-ink-faint">{W.SEARCHING}</p>
            ) : null}
            {found ? more : null}
          </Group>
        ) : null}
        <Group
          title={W.PROVIDERS}
          hidden={searching && providers === 0}
          action={
            searching ? null : (
              <Button
                type="button"
                size="sm"
                variant="quiet"
                disabled={busy}
                onClick={onProviders}
              >
                {W.OWN_PROVIDERS}
              </Button>
            )
          }
        >
          <AddProviderPanel
            flow
            query={query}
            onMatchCount={setProviders}
            onBusyChange={setBusy}
            onConfigureProvider={onConfigureProvider}
          />
        </Group>
        {agents && !found && rest.length > 0 ? (
          <Group title={W.REST}>
            {all ? (
              <>
                <ul
                  ref={restList}
                  tabIndex={-1}
                  aria-label={W.REST}
                  className="divide-y divide-border outline-none"
                >
                  {agentRows(rest)}
                </ul>
                {more}
              </>
            ) : (
              <Button
                type="button"
                variant="outline"
                className="self-start"
                onClick={() => setAll(true)}
              >
                {W.showRest(rest.length)}
              </Button>
            )}
          </Group>
        ) : null}
        {nothing ? (
          <div className="flex min-h-28 flex-col items-center justify-center rounded-lg border border-dashed border-border px-4 text-center">
            <p className="text-sm font-medium text-ink">{W.NONE_TITLE}</p>
            <p className="mt-1 text-sm text-ink-faint">{W.NONE_BODY}</p>
          </div>
        ) : null}
      </div>
    </div>
  )
}

/** `hidden`: still there, as what is in it says whether anything fits. */
function Group({
  title,
  action,
  hidden = false,
  children,
}: {
  title: string
  action?: ReactNode
  hidden?: boolean
  children: ReactNode
}) {
  const id = useId()
  return (
    <section
      aria-labelledby={id}
      hidden={hidden}
      className={hidden ? 'hidden' : 'flex min-w-0 flex-col gap-1'}
    >
      <div className="flex min-h-control-sm items-center justify-between gap-3">
        <h3 id={id} className="text-sm text-ink-faint">
          {title}
        </h3>
        {action}
      </div>
      {children}
    </section>
  )
}

function Row({
  id,
  mark,
  faint = false,
  title,
  text,
  whole = false,
  children,
}: {
  id: string
  mark: ReactNode
  faint?: boolean
  title: ReactNode
  text: ReactNode
  /** The text is a reason, which is read in full. */
  whole?: boolean
  children: ReactNode
}) {
  return (
    <li
      data-registry-agent={id}
      className="flex min-w-0 items-center gap-3 py-3"
    >
      <span className={cn('flex shrink-0', faint && 'opacity-50')}>{mark}</span>
      <div className="min-w-0 flex-1">
        <h4
          className={cn(
            'truncate text-sm font-medium',
            faint ? 'text-ink-faint' : 'text-ink',
          )}
        >
          {title}
        </h4>
        <p
          className={cn(
            'text-sm text-ink-faint',
            whole ? 'text-pretty' : 'truncate',
          )}
        >
          {text}
        </p>
      </div>
      {children}
    </li>
  )
}

/** One that is being installed, failed, or waits for the person's yes. */
function OwnRow({
  id,
  name,
  text,
  action,
  disabled,
  onClick,
}: {
  id: string
  name: string
  text: string
  action: string
  disabled: boolean
  onClick: () => void
}) {
  return (
    <Row
      id={id}
      mark={<HarnessMark harness={{ id, name }} className="size-6" />}
      title={name}
      text={text}
      whole
    >
      <Button
        type="button"
        size="sm"
        variant="outline"
        aria-label={`${action}: ${name}`}
        disabled={disabled}
        onClick={onClick}
      >
        {action}
      </Button>
    </Row>
  )
}

function WaitingRow({
  harness,
  agent,
  disabled,
  onSignIn,
}: Waiting & { disabled: boolean; onSignIn: (agent: AcpAgentRow) => void }) {
  return (
    <Row
      id={harness.id}
      mark={<HarnessMark harness={harness} className="size-6" />}
      title={harness.name}
      text={
        agent?.canSignIn
          ? harness.description
          : (harness.detail ?? harnessStateLabel(harness, ''))
      }
      whole={!agent?.canSignIn}
    >
      {agent?.canSignIn ? (
        <Button
          type="button"
          size="sm"
          variant="outline"
          aria-label={`Sign in to ${harness.name}`}
          disabled={disabled}
          onClick={() => onSignIn(agent)}
        >
          Sign in
        </Button>
      ) : null}
    </Row>
  )
}

function AgentRow({
  agent,
  state,
  disabled,
  onPick,
}: {
  agent: RegistryAgent
  /** Why there is nothing to add: it is there already. */
  state: string | undefined
  disabled: boolean
  onPick: (agent: RegistryAgent) => void
}) {
  const refusal = state ? null : agent.refusal
  return (
    <Row
      id={agent.id}
      mark={<HarnessMark harness={agent} className="size-6" />}
      faint={refusal !== null}
      title={
        <>
          {agent.name}{' '}
          <span className="font-normal text-ink-faint tabular-nums">
            {agent.version}
          </span>
        </>
      }
      text={refusal ?? agent.description}
      whole={refusal !== null}
    >
      {state ? (
        <span className="shrink-0 text-sm text-ink-faint">{state}</span>
      ) : refusal ? null : (
        <Button
          type="button"
          size="sm"
          variant="outline"
          aria-label={`Add ${agent.name}`}
          disabled={disabled}
          onClick={() => onPick(agent)}
        >
          Add
        </Button>
      )}
    </Row>
  )
}
