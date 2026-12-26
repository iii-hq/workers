/**
 * What each worker of an environment is told, version by version: the "i" of
 * each one, what it changed, and the fields as they were in it. A change goes
 * into the draft, and the draft is held to be applied.
 */

import {
  type Accessor,
  Button,
  batch,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  type JsonValue,
  ListRow,
  Row,
  Scroll,
  Segmented,
  Show,
  Slider,
  Text,
  Timestamp,
  useContext,
  ValueView,
} from '@iii-dev/native-ui'
import { isBusy, waitsFor } from '../actions'
import { applyConfig, configKey, mayChange, setDraft } from '../actions-inside'
import { ended } from '../change'
import { type Act, type Env, readActivity } from '../model/api'
import {
  type Change,
  type Config,
  type ConfigVersion,
  changedOf,
  dropOf,
  type Field,
  fieldsOf,
  idOf,
  isUnseen,
  pastOf,
  readChanges,
  readConfig,
  readVersions,
  restartsOf,
  rulerOf,
  said,
  same,
  stuckOf,
  unseenText,
} from '../model/config'
import { clean } from '../model/logs'
import { and, DAY, MINUTE, many, notFromHere, why } from '../model/words'
import { type Ask, again, cloud, envPath, FN, OnScreen, sure, toast, useRead, useReads, type World } from '../store'
import { SAVING, takeBack, type, typedOf, unsaved, watch } from '../typing'
import { along } from './along'
import { HoldOr } from './give'
import { Each, Heading, low, room, Small } from './parts'
import { Release, type ReleaseState } from './release'
import { useSoon } from './soon'
import { Until } from './until'

const configAsk = (e: Env): Ask<Config> => ({
  key: `config ${e.id}`,
  every: MINUTE,
  run: async () => sure(readConfig, await cloud(`${envPath(e)}/config`)),
})
const versionsAsk = (e: Env): Ask<ConfigVersion[]> => ({
  key: `config-versions ${e.id}`,
  every: MINUTE,
  run: async () => sure(readVersions, await cloud(`${envPath(e)}/config/versions`)),
})
/** What a version changed; against another one, what going to it from there would. A version never changes again. */
export const changesAsk = (e: Env, n: number, against?: number): Ask<Change[]> => ({
  key: `changes config ${e.id} ${n} ${against ?? ''}`,
  every: DAY,
  run: async () =>
    sure(readChanges, await cloud(`${envPath(e)}/config/versions/${n}/diff`, against ? { against } : undefined)),
})
/** Who applied them: a version has only the number of the person. */
const appliedAsk = (e: Env): Ask<readonly Act[]> => ({
  key: `config-acts ${e.id}`,
  every: 5 * MINUTE,
  run: async () =>
    sure(
      readActivity,
      await cloud(`/teams/${e.teamId}/projects/${e.projectId}/activity`, { type: 'config', environment: e.id }),
    ),
})
/** As many versions as stand side by side. */
const SHOWN = 8
const UNSEEN = 'changed, not shown'
const SOURCE: Record<Field['source'], string> = {
  default: 'default',
  manifest: 'set in worker-compose.yaml',
  managed: 'set by iii cloud',
  ui: 'set here',
}

export function ConfigView(props: {
  world: World
  env: Accessor<Env>
  /** The versions and what they changed beside the fields, and not over them. */
  halves: boolean
}) {
  const env = () => props.env()
  const kept = useRead<Config>(() => configAsk(env()))
  const history = useRead<ConfigVersion[]>(() => versionsAsk(env()))
  const config = () => kept().value
  const versions = () => history().value ?? []
  const pending = createMemo(() => versions().find((v) => v.status === 'pending') ?? null)
  // Who applied it doesn't tell when it is there, and what they are told doesn't change by it.
  useSoon(
    () => pending()?.number,
    () => again((k) => k === versionsAsk(env()).key),
  )
  const recent = createMemo(() => versions().slice(-SHOWN))
  const next = () => Math.max(config()?.version ?? 0, versions()[versions().length - 1]?.number ?? 0) + 1
  const activity = useRead<readonly Act[]>(() => appliedAsk(env()))
  const who = (v: ConfigVersion) => activity().value?.find((a) => a.person && a.person === v.by)?.who ?? null

  const changes = useReads<Change[]>(() => recent().map((v) => changesAsk(env(), v.number)))
  const changed = createMemo(
    () =>
      new Map(recent().map((v) => [v.number, changes().get(`changes config ${env().id} ${v.number} `)?.value ?? []])),
  )

  const drafted = createMemo(() => {
    const c = config()
    return c ? changedOf(c) : []
  })
  const [picked, setPicked] = createSignal<number | null>(null)
  const [open, setOpen] = createSignal<string | null>(null)
  /** The one typed in: what looks like a secret since is still theirs to type. */
  const [mine, setMine] = createSignal<string | null>(null)
  const [all, setAll] = createSignal(false)
  /** The row pressed last, null once it was pressed again; until then the only change there is opens over the list. */
  const [pressed, setPressed] = createSignal<string | null>()
  const [stood, setStood] = createSignal<ConfigVersion | null>(null)
  /** Pressed in the one list of a phone: it is turned where it was pressed, for over the list it may be out of sight. */
  const inList = () => !props.halves && !!open() && pressed() === open()
  const close = () =>
    batch(() => {
      setPressed(undefined)
      setOpen(null)
    })
  const id = createMemo(() => env().id)
  createEffect(() => {
    id()
    setPicked(null)
    close()
  })
  /** The version in view; null: the draft. Until one is picked, the draft where it has something, else the one in use. */
  const view = createMemo<ConfigVersion | null>(() => {
    const n = picked()
    if (n === next() || (n === null && (drafted().length || open()))) return null
    return versions().find((v) => v.number === (n ?? config()?.version)) ?? null
  })
  const goesBack = createMemo(() => {
    const [v, c] = [view(), config()]
    return v && c?.version && v.number !== c.version && v.status === 'good' ? { v, from: c.version } : null
  })
  const back = useReads<Change[]>(() => {
    const g = goesBack()
    return g ? [changesAsk(env(), g.v.number, g.from)] : []
  })
  const would = createMemo<readonly Change[]>(() => back().values()[0]?.value ?? [])
  const wouldBe = createMemo(() => new Map(would().map((c) => [idOf(c), c])))
  const drafts = createMemo<readonly Change[]>(() =>
    drafted().map((f) => ({ worker: f.worker, key: f.key, before: f.value, after: f.draft })),
  )
  /**
   * What is over the list. While a value is changed in its row nothing there gets taller or shorter: the row would move
   * from under the finger, and its field behind the keyboard. So it stays with the version in use where that was in
   * view, else it is the draft's, as the rows and the foot are: what the value was, and is now, stands in the row.
   */
  const over = () => (inList() ? stood() : view())
  /** There is a draft, or it is begun: a row is open. */
  const begun = () => !!drafted().length || inList()
  const lines = createMemo<readonly Change[]>(() => {
    const v = over()
    if (v) return changed().get(v.number) ?? []
    return inList() ? drafts().filter((c) => idOf(c) !== open()) : drafts()
  })
  const fields = createMemo(() => {
    const c = config()
    return c ? fieldsOf(c) : []
  })
  const lost = (f: Field) => !!typedOf(env(), f)?.failed
  const isSet = (f: Field) => f.source === 'ui' || f.changed || lost(f) || wouldBe().has(idOf(f))
  /** Those that were listed as one was pressed: none of them goes from over it. */
  const [listed, setListed] = createSignal<ReadonlySet<string>>(new Set())
  const some = () => fields().some(isSet)
  const workers = createMemo(() =>
    (config()?.workers ?? [])
      .map((w) => ({
        ...w,
        fields: all() || !some() ? w.fields : w.fields.filter((f) => isSet(f) || listed().has(idOf(f))),
      }))
      .filter((w) => w.fields.length),
  )
  const past = (id: string) => pastOf(id, recent(), changed())
  /** Nobody set it here before the draft did, as far as every version there was says. */
  const bare = (f: Field): boolean =>
    f.source === 'ui' &&
    !!history().value &&
    versions().length <= SHOWN &&
    changes()
      .values()
      .every((c) => c.value) &&
    (past(idOf(f)).pop()?.value ?? null) === null
  const stuck = () => stuckOf(drafted(), bare)
  const setBy = (f: Field): string => {
    if (f.source !== 'ui') return SOURCE[f.source]
    const [last] = [...past(idOf(f))].reverse()
    const v = last?.version ? versions().find((x) => x.number === last.version) : undefined
    return v ? `${who(v) ?? 'set'}, version ${v.number}` : SOURCE.ui
  }
  const may = () => props.world.can(FN.write) && mayChange(props.world, env())
  /** The one that may be turned: the one tapped, else the only one the draft changes, as the page opens. */
  const opened = createMemo(() => {
    const only =
      !view() && drafted().length === 1 && (props.halves || pressed() === undefined) ? idOf(drafted()[0]) : null
    const is = open() ?? only
    return (may() && fields().find((f) => idOf(f) === is && (f.editable || is === mine()))) || null
  })
  const turning = createMemo(() => {
    const f = opened()
    return f && `${env().id} ${idOf(f)}`
  })
  /** Why nothing here is held yet. */
  const shut = createMemo(() => waitsFor(configKey(env())) ?? unsaved(env()))
  const busy = () => isBusy(configKey(env())) && !shut()
  const ready = () => !busy() && !shut()
  /** Pressed as something is typed: the app sends that first. */
  const early = () => {
    const w = shut()
    if (w) toast(`${ended(w)} Nothing was sent.`, 'error')
    return !!w
  }
  const seen = () => config() as Config
  const send = async (e: Env, was: Config, back: number | null) => {
    if (early()) return false
    if (back === null) close()
    return applyConfig(e, was, back)
  }

  const stateOf = (v: ConfigVersion): ReleaseState =>
    v.status === 'failed'
      ? 'failed'
      : v.status === 'pending'
        ? 'coming'
        : v.number === config()?.version
          ? 'live'
          : 'past'
  const slots = () => [...recent().map((v) => v.number), ...(may() ? [next()] : [])]
  const word = (v: ConfigVersion) =>
    v.status === 'failed'
      ? 'failed'
      : v.status === 'pending'
        ? 'starting'
        : v.number === config()?.version
          ? 'in use'
          : 'was good'

  const Versions = () => (
    <Column gap={10} testTag="versions">
      <Row gap={8} align="center" wrap={room() === 'phone'}>
        <Show
          when={over()}
          fallback={
            <Text role="small" tone="muted" testTag="in-view" weight={1}>
              {begun()
                ? `Version ${next()}, not applied yet`
                : may()
                  ? `Version ${next()} starts with your first change`
                  : history().value
                    ? 'Nobody changed anything here yet'
                    : history().error
                      ? `Its versions can’t be read: ${why(history().error)}`
                      : 'Reading its versions…'}
            </Text>
          }
        >
          {(v) => (
            <>
              <Text role="small" tone="muted" testTag="in-view">
                {`Version ${v().number}${who(v()) ? `, ${who(v())}` : ''}`}
              </Text>
              <Timestamp
                at={v().at}
                style="dateTime"
                role="codeSmall"
                tone="muted"
                weight={room() === 'phone' ? undefined : 1}
              />
              <Text role="small" tone={v().status === 'failed' ? 'danger' : 'muted'} testTag="is">
                {word(v())}
              </Text>
            </>
          )}
        </Show>
      </Row>
      <Show when={recent().length}>
        <Column gap={6}>
          <Row align="end">
            <For each={slots()}>
              {(n) => (
                <Column weight={1} align="center">
                  <Release
                    size="large"
                    label={`Version ${n}`}
                    state={
                      (recent().find((v) => v.number === n) &&
                        stateOf(recent().find((v) => v.number === n) as ConfigVersion)) ??
                      (begun() ? 'coming' : 'missing')
                    }
                  />
                </Column>
              )}
            </For>
          </Row>
          <Segmented
            testTag="version"
            compact
            options={slots().map(String)}
            selected={slots().indexOf(over()?.number ?? next())}
            onSelect={(i) => {
              setPicked(slots()[i])
              close()
            }}
          />
        </Column>
      </Show>
    </Column>
  )
  const Changed = () => (
    <Column gap={10} testTag="changes">
      <Show when={!over() && !lines().length && may()}>
        <Text role="title" size={24}>
          Change a value below
        </Text>
      </Show>
      <For each={lines().slice(0, 6)}>
        {(l) => {
          const [was, is] = isUnseen(l)
            ? ['', UNSEEN]
            : [clean(said(l.key, l.before, false), 60), clean(said(l.key, l.after), 60)]
          const size = () => (lines().length > 2 || was.length + is.length > 18 ? 15 : 26)
          return (
            <Column>
              <Text role="small" tone="muted" maxLines={1} overflow="middle">
                {`${l.worker} ${l.key}`}
              </Text>
              <Row gap={8} align="center" wrap>
                {/* The arrow points at what it becomes, whatever way the language is read. */}
                {along([
                  <Text role="code" size={size()} tone="muted" maxLines={2} visible={!!was}>
                    {`${was} →`}
                  </Text>,
                  <Text role="code" size={size()} maxLines={2}>
                    {is}
                  </Text>,
                ])}
              </Row>
            </Column>
          )
        }}
      </For>
      <Text role="small" tone="muted" visible={lines().length > 6}>
        {`and ${lines().length - 6} more`}
      </Text>
    </Column>
  )
  const Turn = () => {
    const e = env()
    const f = createMemo<Field>((had) => opened() ?? had, opened() as Field)
    const id = idOf(f())
    const onScreen = useContext(OnScreen)
    createEffect(() => {
      if (onScreen()) watch(e, f())
    })
    const typed = () => typedOf(e, f())
    /** What was typed, until iii cloud has it. */
    const is = () => typed()?.value ?? f().draft
    const [turned, setTurned] = createSignal<number | null>(null)
    // The app leaves its own text in a field with the cursor: what comes from anywhere else is shown in a new one.
    const [drawn, setDrawn] = createSignal(1)
    const write = (value: JsonValue) => {
      setOpen(id)
      setMine(id)
      type(e, f(), value)
    }
    const set = (value: JsonValue) => {
      write(value)
      setTurned(null)
      setDrawn((n) => n + 1)
    }
    const numbers = createMemo(() => {
      const had = past(id).flatMap((p) => (typeof p.value === 'number' ? [p.value] : []))
      return [f().value, is()].every((v) => typeof v === 'number')
        ? { had, ruler: rulerOf([...had, f().value as number]) }
        : null
    })
    return (
      <Column gap={10} testTag="turn">
        <Text role="small" tone="muted">
          {f().groups.length
            ? `${and(f().groups)} ${f().groups.length > 1 ? 'restart' : 'restarts'} to read it.`
            : `${f().worker} reads it at once.`}
        </Text>
        <Show when={numbers()?.ruler}>
          {(r) => (
            <Slider
              testTag="ruler"
              a11yLabel={`${f().worker} ${f().key}`}
              value={turned() ?? (is() as number)}
              min={r().min}
              max={r().max}
              step={r().step}
              marks={numbers()?.had ?? []}
              label={said(f().key, turned() ?? is())}
              onChange={setTurned}
              onCommit={set}
            />
          )}
        </Show>
        <Show when={drawn()} keyed>
          {(_n: number) => (
            <ValueView
              testTag="exact"
              value={is()}
              base={f().value}
              editable
              onEdit={(path, v) => write(put(is(), path, v))}
            />
          )}
        </Show>
        <Text role="small" testTag="typed" tone={typed()?.failed ? 'danger' : 'muted'}>
          {typed() ? (typed()?.says ?? waitsFor(configKey(e)) ?? SAVING) : 'Nothing reads it until it is applied.'}
        </Text>
        <Row gap={8} wrap>
          <Show when={typed()?.failed}>
            <Button testTag="save-again" kind="outline" small onPress={() => write(is())}>
              Save again
            </Button>
            <Button
              testTag="take-back"
              kind="outline"
              small
              onPress={() => {
                takeBack(e, f())
                setDrawn((n) => n + 1)
              }}
            >
              Take it back
            </Button>
          </Show>
          <For
            each={past(id)
              .filter((p) => p.version && !same(p.value, is()))
              .slice(-3)}
          >
            {(p) => (
              <Button testTag={`had:${p.version}`} kind="outline" small onPress={() => set(p.value)}>
                {`${clean(said(f().key, p.value), 20)}, version ${p.version}`}
              </Button>
            )}
          </For>
          <Show when={f().source === 'ui'}>
            <Button testTag="default" kind="outline" small onPress={() => set(null)}>
              Its default
            </Button>
          </Show>
        </Row>
      </Column>
    )
  }
  const Fields = () => (
    <Column gap={18} testTag="fields">
      <Each of={workers()} id={(w) => w.name} first={3} step={2}>
        {(w) => (
          <Column>
            <Row gap={8} align="center">
              <Text role="strong" weight={1} maxLines={1}>
                {w().name}
              </Text>
              <Text role="small" tone="muted">
                {w().ours === true ? 'yours' : w().ours === false ? 'from the registry' : ''}
              </Text>
            </Row>
            <Divider />
            <Each of={w().fields} id={idOf} first={6} step={4}>
              {(f) => {
                const other = () => wouldBe().get(idOf(f()))
                const changes = () => (view() ? !!other() : f().changed)
                const locked = () => f().hidden || isUnseen(other() ?? { ...f(), before: f().value, after: f().draft })
                const is = () =>
                  locked() && changes()
                    ? UNSEEN
                    : clean(said(f().key, view() ? (other() ? other()?.after : f().value) : f().draft), 24)
                // Two long ones would leave no room for its name: what it was is over the list too.
                const was = () => {
                  const w = `${clean(said(f().key, f().value, false), 12)} →`
                  return changes() && !locked() && w.length + is().length < 25 ? w : ''
                }
                return (
                  <Column testTag={`row:${idOf(f())}`}>
                    <ListRow
                      testTag={`field:${idOf(f())}`}
                      title={f().key}
                      subtitle={lost(f()) ? 'not saved' : setBy(f())}
                      selected={!!opened() && idOf(opened() as Field) === idOf(f())}
                      leading={!f().editable ? <Icon name="lock" size={14} tone="faint" /> : undefined}
                      trailing={
                        <Row gap={6} align="center">
                          {along([
                            <Text role="codeSmall" tone="muted" maxLines={1} visible={!!was()}>
                              {was()}
                            </Text>,
                            <Text role="code" tone={isSet(f()) ? 'default' : 'muted'} maxLines={1}>
                              {is()}
                            </Text>,
                          ])}
                        </Row>
                      }
                      onPress={
                        (f().editable || idOf(f()) === mine()) && may()
                          ? () => {
                              setMine(null)
                              const is = open() === idOf(f()) ? null : idOf(f())
                              batch(() => {
                                if (!some()) setAll(true)
                                setListed(new Set(workers().flatMap((w) => w.fields.map(idOf))))
                                if (!inList()) setStood(view()?.number === config()?.version ? view() : null)
                                setPressed(is)
                                setOpen(is)
                                setPicked(is === null ? null : next())
                              })
                            }
                          : undefined
                      }
                    />
                    <Show when={inList() && open() === idOf(f()) && turning()} keyed>
                      {(_place: string) => (
                        <Column padding={[0, 0, 14, 0]}>
                          <Turn />
                        </Column>
                      )}
                    </Show>
                    <Small padding={[0, 0, 10, 0]} visible={locked()}>
                      It may be a secret, so it isn’t shown. Change it where it is set.
                    </Small>
                  </Column>
                )
              }}
            </Each>
          </Column>
        )}
      </Each>
      <Show when={some()}>
        <Button
          testTag="all-fields"
          kind="ghost"
          onPress={() => {
            setListed(new Set<string>())
            setAll((on) => !on)
          }}
        >
          {all() ? 'Only what somebody set' : 'Show every field'}
        </Button>
      </Show>
    </Column>
  )
  const restarts = (groups: readonly string[]) =>
    groups.length ? `${and(groups)} ${groups.length > 1 ? 'restart' : 'restarts'}` : 'Read at once, nothing restarts'
  const Foot = () => (
    <Show
      when={pending()}
      fallback={
        <Show
          when={!view() && begun()}
          fallback={
            <Show when={would().length ? goesBack() : null}>
              {(g) => (
                <Half
                  title={`${many(would().length, 'field')} would change`}
                  text={shut() ?? restarts(restartsOf(fields().filter((f) => wouldBe().has(idOf(f)))))}
                  unseen={unseenText(would())}
                >
                  <Show when={may()}>
                    <HoldOr
                      testTag="go-back"
                      env={env()}
                      primary
                      text="Go back"
                      loading={busy()}
                      enabled={ready()}
                      what={[env(), seen(), g().v.number]}
                      send={send}
                      onSent={(ok) => ok && setPicked(null)}
                    />
                  </Show>
                </Half>
              )}
            </Show>
          }
        >
          <Half
            title={drafted().length ? many(drafted().length, 'change') : 'No change yet'}
            text={shut() ?? (drafted().length ? restarts(restartsOf(drafted())) : 'Change a value, then apply it here')}
            unseen={unseenText(drafts())}
            stuck={may() ? and(stuck().map(idOf)) : ''}
          >
            <Show when={may()}>
              <Show when={!drafted().length || drafted().length > stuck().length}>
                <Button
                  testTag="drop"
                  kind="outline"
                  enabled={ready() && !!drafted().length}
                  onPress={() => {
                    if (!early()) void setDraft(env(), dropOf(drafted(), bare))
                  }}
                >
                  Drop
                </Button>
              </Show>
              <HoldOr
                testTag="apply"
                env={env()}
                primary
                text="Apply"
                loading={busy()}
                enabled={ready() && !!drafted().length}
                what={[env(), seen(), null]}
                send={send}
                onSent={(ok) => ok && setPicked(null)}
              />
            </Show>
          </Half>
        </Show>
      }
    >
      {(v) => (
        <Half
          title={`Version ${v().number} is starting`}
          text={v().restarts.length ? `${restarts(v().restarts)} now` : 'Nothing restarts'}
        />
      )}
    </Show>
  )
  const Top = () => (
    <Column gap={14} padding={16}>
      <Versions />
      <Changed />
      <Show when={!inList() && (!opened()?.changed || drafted().length > 1) ? opened() : null}>
        {(f) => <Heading title={`${f().worker} ${f().key}`} />}
      </Show>
      <Show when={!inList() && turning()} keyed>
        {(_place: string) => <Turn />}
      </Show>
      <Text role="small" tone="muted" visible={!may()} testTag="cant-change">
        {props.world.can(FN.write)
          ? 'Your part in the team reads these. Ask an owner of the team to change one.'
          : notFromHere('They can’t be changed')}
      </Text>
    </Column>
  )
  return (
    <Show
      when={config()}
      fallback={
        <Until
          error={kept().error}
          testTag="config-failed"
          icon="sliders-horizontal"
          title="Couldn’t read what they are told"
        />
      }
    >
      <Show
        when={fields().length}
        fallback={
          <EmptyState
            testTag="no-config"
            icon="sliders-horizontal"
            title="Nothing to tell them"
            description="No worker here takes a configuration."
          />
        }
      >
        <Show
          when={props.halves}
          fallback={
            <Column weight={1}>
              <Scroll weight={1} testTag="config-body">
                <Top />
                <Show when={low() && !inList()}>
                  <Foot />
                </Show>
                <Divider />
                <Column padding={16}>
                  <Fields />
                </Column>
                <Show when={low() && inList()}>
                  <Foot />
                </Show>
              </Scroll>
              <Show when={!low()}>
                <Foot />
              </Show>
            </Column>
          }
        >
          <Row weight={1} align="stretch">
            <Column weight={1}>
              <Scroll weight={1}>
                <Top />
              </Scroll>
              <Foot />
            </Column>
            <Divider vertical />
            <Column weight={1}>
              <Scroll weight={1} padding={16}>
                <Fields />
              </Scroll>
            </Column>
          </Row>
        </Show>
      </Show>
    </Show>
  )
}

/** The value with another one at this place in it. */
function put(value: JsonValue, path: readonly (string | number)[], to: JsonValue): JsonValue {
  if (!path.length) return to
  const [at, ...rest] = path
  if (Array.isArray(value)) return value.map((v, i) => (i === at ? put(v, rest, to) : v))
  const o = (value ?? {}) as Record<string, JsonValue>
  return { ...o, [at]: put(o[at] ?? null, rest, to) }
}

/** What would happen on one side and the hand on the other. */
function Half(props: { title: string; text: string; unseen?: string | null; stuck?: string; children?: unknown }) {
  return (
    <>
      <Divider />
      <Row gap={10} align="center" padding={[10, 16]} testTag="foot">
        <Column weight={1}>
          <Text role="smallStrong">{props.title}</Text>
          <Text role="small" tone="muted">
            {props.text}
          </Text>
          <Text role="small" testTag="unseen" visible={!!props.unseen}>
            {props.unseen ?? ''}
          </Text>
          <Text role="small" testTag="stuck" visible={!!props.stuck}>
            {`${props.stuck} can’t be dropped from here.`}
          </Text>
        </Column>
        {props.children as never}
      </Row>
    </>
  )
}
