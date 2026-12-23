/** The values of a project's environments side by side, of every project, or of every production: what is missing, what isn't in use yet, and one of them opened. */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  Icon,
  iii,
  type JsonObject,
  ListDetail,
  ListRow,
  type NodeRef,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Spinner,
  Text,
  Timestamp,
  untrack,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import { SAVE } from '../actions-inside'
import { type Act, type Env, readActivity } from '../model/api'
import { missingOf } from '../model/needs'
import {
  columnsOf,
  exampleOf,
  FILTERS,
  litBy,
  type Picked,
  type Reads,
  readReads,
  type Section,
  type Side,
  slotsOf,
  stepFrom,
  wallOf,
  wallsTitle,
  wallTitle,
} from '../model/plates'
import type { Values } from '../model/values'
import { MINUTE, many, why } from '../model/words'
import { type Ask, cloud, envPath, sure, toast, useReads, useWorld, valuesAsk, type World } from '../store'
import { EnvFrame } from '../ui/envframe'
import { About, GiveIt, Story, sendIt, sourceOf, useDraft, type Worth, WorthHead, worthText } from '../ui/give'
import { SIDE } from '../ui/loglines'
import { EnvTag, How, huesOf, low, room } from '../ui/parts'
import { Wall } from '../ui/plates'

const NOTHING: ReadonlyMap<string, Reads> = new Map()
const readsAsk = (e: Env): Ask<ReadonlyMap<string, Reads>> => ({
  key: `variables ${e.id}`,
  every: 5 * MINUTE,
  run: async () => readReads(await cloud(`${envPath(e)}/variables`)) ?? NOTHING,
})
/** Who set what, and who restarted what: of the whole project. */
const settersAsk = (e: Env): Ask<readonly Act[]> => ({
  key: `setters ${e.projectId}`,
  every: 5 * MINUTE,
  run: async () => {
    const path = `/teams/${e.teamId}/projects/${e.projectId}/activity`
    const [set, started] = await Promise.all([cloud(path, { type: 'secret' }), cloud(path, { type: 'group.restart' })])
    return [...sure(readActivity, set), ...sure(readActivity, started)].sort((a, b) => b.at - a.at)
  },
})

/** Beside the wall and the value that is open there is room for the environments only on a wide desk. */
const treed = () => room() === 'desk' && iii.env.width >= SIDE
const WORTH = 340
/** The narrowest a list is beside its detail, in any of the apps. */
const LIST = 320
/** What the wall has: all of it but the edges, the side and the value that is open. */
const wallWide = (open: boolean) =>
  // With a value open beside it, a phone on its side gives the wall what the app gives a list.
  (open && iii.env.windowClass === 'wide' ? LIST : iii.env.width) -
  32 -
  (treed() ? 249 : 0) -
  (room() === 'desk' ? WORTH + 1 : 0)
/** As many projects as are read at once: each environment is a question or two. */
const PROJECTS = 10

/** What is on the wall. */
type Scope = 'project' | 'every' | 'production'
const KEYS = [
  { id: 'up', keys: 'arrowup', label: 'The name above' },
  { id: 'down', keys: 'arrowdown', label: 'The name below' },
  { id: 'left', keys: 'arrowleft', label: 'The environment before' },
  { id: 'right', keys: 'arrowright', label: 'The environment after' },
  { id: 'change', keys: 'enter', label: 'Change it' },
  { id: 'copy', keys: 'c', label: 'Copy it from beside' },
]
const STEPS: Record<string, readonly [number, number]> = { up: [0, -1], down: [0, 1], left: [-1, 0], right: [1, 0] }

export function ValuesPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const [scope, setScope] = createSignal<Scope>('project')
  let keys: ((id: string) => void) | undefined
  const [example, setExample] = createSignal<string | null>(null)
  return (
    <EnvFrame
      testTag="values"
      world={world}
      id={id()}
      tab="values"
      tree={treed()}
      onSelect={(to) => {
        setScope('project')
        setId(to)
      }}
      shortcuts={room() === 'desk' ? KEYS : undefined}
      onShortcut={(key) => keys?.(key)}
      actions={
        <Show when={room() === 'desk' && example()}>
          {(names) => (
            <Button
              testTag="example"
              kind="outline"
              small
              icon="copy"
              onPress={() => void copy(names(), 'Copied the names, without a value')}
            >
              Copy as .env.example
            </Button>
          )}
        </Show>
      }
    >
      {(e, hue) => (
        <Column weight={1}>
          <Beside
            world={world}
            env={e}
            hue={hue}
            scope={scope()}
            onScope={setScope}
            onEnv={setId}
            keys={(f) => {
              keys = f
            }}
            example={setExample}
          />
        </Column>
      )}
    </EnvFrame>
  )
}

function Beside(props: {
  world: World
  env: Accessor<Env>
  hue: Accessor<Hue>
  scope: Scope
  onScope: (s: Scope) => void
  onEnv: (id: string) => void
  keys: (f: (id: string) => void) => void
  example: (names: string | null) => void
}) {
  const env = () => props.env()
  const phone = () => room() === 'phone'
  const one = () => props.scope === 'project'
  const across = () => props.scope === 'production'
  const most = () => (phone() ? 3 : 4)
  const projects = createMemo(() => props.world.projects().filter((p) => p.envs.length))
  const hueOf = createMemo(() => huesOf(props.world.projects()))
  const project = () => projects().find((p) => p.id === env().projectId)
  /** What each section has a column for. */
  const plan = createMemo<{ id: string; envs: (Env | null)[] }[]>(() => {
    const mine = project()?.envs ?? [env()]
    if (one()) return [{ id: env().projectId, envs: columnsOf(mine, env().id, most()) }]
    // The project on screen first: it is the one a person came from.
    const all = [...projects()].sort((a, b) => Number(b.id === env().projectId) - Number(a.id === env().projectId))
    if (across()) {
      const live = all.flatMap((p) => p.envs.find((e) => e.production) ?? []).slice(0, most())
      return [{ id: 'production', envs: live }]
    }
    const read = all.slice(0, PROJECTS)
    const names = slotsOf(
      read.map((p) => p.envs),
      most(),
    )
    return read.map((p) => ({
      id: p.id,
      envs: [
        p.envs.find((e) => e.production) ?? null,
        ...names.map((name) => p.envs.find((e) => !e.production && e.name === name) ?? null),
      ],
    }))
  })
  const envs = createMemo(() => new Map(plan().flatMap((s) => s.envs.flatMap((e) => (e ? [[e.id, e] as const] : [])))))
  const list = () => [...envs().values()]
  const values = useReads<Values>(() => list().map(valuesAsk))
  const reads = useReads<ReadonlyMap<string, Reads>>(() => list().map(readsAsk))
  const setters = useReads<readonly Act[]>(() =>
    list()
      .filter((e, i, all) => all.findIndex((x) => x.projectId === e.projectId) === i)
      .map(settersAsk),
  )
  const sides = createMemo<readonly Side[]>(() =>
    list().map((e) => ({
      env: e,
      values: values().get(`values ${e.id}`)?.value ?? null,
      reads: reads().get(`variables ${e.id}`)?.value ?? null,
      waits: e.latest?.status === 'needs_action' ? e.latest : null,
    })),
  )
  const mine = () => values().get(`values ${env().id}`)
  const whose = createMemo(() => `${props.scope} ${env().id}`)
  /** Who reads each name is known a moment later: the wall waits for it, and not for long. */
  const [waited, setWaited] = createSignal('')
  createEffect(() => {
    const who = whose()
    const soon = setTimeout(() => setWaited(who), 500)
    onCleanup(() => clearTimeout(soon))
  })
  /**
   * What is only not read yet would look like what couldn't be. And the wall
   * is made once, not again for every answer that comes in time.
   */
  const isRead = (of: readonly Side[]): boolean =>
    of.every(
      (x) =>
        (x.values || values().get(`values ${x.env.id}`)?.error) &&
        (x.reads || reads().get(`variables ${x.env.id}`)?.error || waited() === whose()),
    )
  const sections = createMemo<readonly Section[]>(() => {
    const acts = setters()
      .values()
      .flatMap((k) => k.value ?? [])
    return plan().flatMap((s) => {
      const of = sides().filter((x) => s.envs.some((e) => e?.id === x.env.id))
      if (!isRead(of) || !of.some((x) => x.values)) return []
      return [{ id: s.id, rows: wallOf(of, one() ? env().id : null, acts), slots: s.envs.map((e) => e?.id ?? null) }]
    })
  })
  const rows = createMemo(() => sections().flatMap((s) => s.rows))
  /** Whose values can't be read: said by name, for nothing is known to be there or missing. */
  const unread = createMemo(() =>
    list().filter((e) => {
      const kept = values().get(`values ${e.id}`)
      return !!kept?.error && !kept.value
    }),
  )
  const reading = () => plan().some((s) => !isRead(sides().filter((x) => s.envs.some((e) => e?.id === x.env.id))))
  const isHere = (id: string) => !unread().some((e) => e.id === id)
  /** How much of it is told here. */
  const told = () => {
    const shown = [...envs().keys()].filter(isHere)
    const of = across() ? shown.length : plan().filter((s) => s.envs.some((e) => e && isHere(e.id))).length
    return `${many(rows().length, 'name')} in ${many(one() ? total() : shown.length, 'environment')}${one() ? '' : ` of ${many(of, 'project')}`}${reading() ? ', still reading' : ''}`
  }
  createEffect(() => props.example(one() && rows().length ? exampleOf(rows()) : null))
  const heads = createMemo(() =>
    (plan()[0]?.envs ?? []).flatMap((e, i) => e ?? plan().find((s) => s.envs[i])?.envs[i] ?? []),
  )
  const [filter, setFilter] = createSignal<string | null>(null)
  const counts = createMemo(() => FILTERS.map((f) => ({ ...f, n: rows().filter((r) => litBy(f.id, r)).length })))

  const [picked, setPicked] = createSignal<Picked | null>(null)
  /** Picked by the person, not by the page. */
  const [asked, setAsked] = createSignal(false)
  const pick = (p: Picked | null) => {
    setAsked(!!p)
    setPicked(p)
  }
  // What is missing is open at once; a desk always has one open beside the wall.
  let shown = ''
  createEffect(() => {
    const [who, all, desk] = [whose(), sections(), room() === 'desk']
    const first = all[0]?.rows[0]
    if (!first || (shown === who && (!desk || untrack(picked)))) return
    shown = who
    const lacks = (id: string | null) => !!id && first.plates.get(id)?.kind === 'missing'
    untrack(() => {
      const at = (one() ? env().id : (all[0].slots.find(lacks) ?? all[0].slots.find((id) => id))) ?? ''
      setAsked(false)
      setPicked(lacks(at) || desk ? { name: first.name, env: at } : null)
    })
  })
  const section = () => {
    const p = picked()
    return p ? sections().find((s) => s.slots.includes(p.env) && s.rows.some((r) => r.name === p.name)) : undefined
  }
  const worth = createMemo<Worth | null>(() => {
    const p = picked()
    const row = p && section()?.rows.find((r) => r.name === p.name)
    const side = p && sides().find((s) => s.env.id === p.env)
    const plate = p && row?.plates.get(p.env)
    if (!row || !side || !plate) return null
    const kept = side.values?.values ?? []
    return {
      env: side.env,
      row,
      plate,
      value: kept.find((v) => v.name === row.name),
      reads: side.reads?.get(row.name),
      save: side.values?.save ?? 'ok',
      lacks: side.waits ? missingOf(side.waits).filter((name) => kept.find((v) => v.name === name)?.had !== 'set') : [],
    }
  })
  const beside = () => (section()?.slots ?? []).flatMap((id) => envs().get(id ?? '') ?? [])
  const nameOf = (e: Env) => (across() ? e.project : e.name)

  const draft = useDraft(worth)
  /** On a phone a value has a page of its own, with its own way back; it opens when a person asks for it, or began on it. */
  const onTop = () => phone() && !!worth() && (asked() || draft.begun())
  const Says = (at: { of: Worth }) => (
    <Text role="small" tone="muted" testTag="worth-says">
      {worthText(at.of)}
    </Text>
  )
  /** What is missing, one press away on a phone. */
  const lacking = () => {
    // Who can't set it has no button that says so: the wall says what is missing.
    const may = one() && props.world.can(SAVE) && mine()?.value?.save === 'ok'
    const row = may ? rows().find((r) => r.plates.get(env().id)?.kind === 'missing') : undefined
    return row ? { name: row.name, env: env().id } : null
  }
  const Lacking = (at: { foot?: boolean }) => (
    <Show when={lacking()}>
      {(what) => (
        <>
          <Show when={at.foot}>
            <Divider />
          </Show>
          <Row padding={at.foot ? [12, 16] : 0}>
            <Button testTag="missing-one" kind="primary" weight={1} onPress={() => pick(what())}>
              Set what is missing
            </Button>
          </Row>
        </>
      )}
    </Show>
  )

  let field: NodeRef | undefined
  props.keys((key) => {
    const w = worth()
    const step = STEPS[key]
    if (step) pick(stepFrom(sections(), picked(), step[0], step[1]))
    else if (key === 'change' && field && w?.save === 'ok') iii.ui.focus(field)
    else if (key === 'copy' && w?.save === 'ok') {
      const from = sourceOf(w, beside())
      if (!from) toast('Nothing beside it to copy')
      else if (w.env.production) toast(`Hold “Copy ${from.name}’s”: it changes production`)
      else sendIt(w, { how: 'copy', from })
    }
  })

  const waits = () =>
    one() && env().latest?.status === 'needs_action' && rows().some((r) => r.plates.get(env().id)?.kind === 'missing')
      ? env().latest
      : null
  /** The change that isn't in use, where it is one: who made it and when. */
  const late = () => {
    const all = one() && !waits() ? rows().flatMap((r) => r.plates.get(env().id) ?? []) : []
    const [first, ...more] = all.filter((p) => p.late)
    return first && !more.length && !all.some((p) => p.kind === 'missing') ? first : null
  }
  const Because = () => (
    <>
      <Icon name={waits() ? 'circle-dashed' : 'rotate-cw'} tone="attention" size={16} />
      <Text role="small" tone="muted">
        {waits() ? `#${waits()?.number} waits for it since` : late()?.by ? `${late()?.by} changed it` : 'It changed'}
      </Text>
      <Timestamp at={waits()?.createdAt ?? late()?.at} style="dateTime" role="codeSmall" tone="muted" />
    </>
  )
  const total = () => (one() ? (project()?.envs.length ?? 1) : envs().size)
  const left = () =>
    one()
      ? many(total() - envs().size, 'more environment')
      : many(projects().length - (across() ? heads().length : plan().length), 'more project')
  /** What was chosen on a desk is still there when it is turned: with the way back to one project. */
  const scopes = (): readonly Scope[] =>
    (['project', 'every', 'production'] as const).filter(
      (s) => s !== 'every' || room() === 'desk' || props.scope === 'every',
    )

  const Body = () => (
    <Scroll weight={1} gap={16} padding={phone() ? [10, 16, 24, 16] : [14, 16, 24, 16]} testTag="values-body">
      <Show
        when={one()}
        fallback={
          <Text role="small" tone="muted">
            Whatever the project, side by side
          </Text>
        }
      >
        <How env={env()} hue={props.hue()} world={props.world}>
          {waits() || late() ? <Because /> : undefined}
        </How>
      </Show>
      <Row gap={16} align="center">
        <Column gap={4} weight={1}>
          <Text role="title" size={phone() ? 28 : 26} maxLines={3} testTag="wall-title">
            {one() ? wallTitle(rows(), env()) : wallsTitle(sections(), unread(), reading())}
          </Text>
          <Text tone="secondary" testTag="wall-count">
            {told()}
          </Text>
        </Column>
        <Show when={!phone() && projects().length > 1}>
          <Segmented
            testTag="scope"
            compact
            options={scopes().map((s) =>
              s === 'project' ? env().project : s === 'every' ? 'Every project' : 'All production',
            )}
            selected={scopes().indexOf(props.scope)}
            onSelect={(i) => props.onScope(scopes()[i])}
          />
        </Show>
      </Row>
      <Show when={phone() && !one()}>
        <Row>
          <Chip testTag="only-project" text={`Only ${env().project}`} onPress={() => props.onScope('project')} />
        </Row>
      </Show>
      <Show when={low()}>
        <Lacking />
      </Show>
      <Show when={room() === 'desk'}>
        <Row gap={8} wrap testTag="filters">
          <For each={counts()}>
            {(f) => (
              <Show when={f.n}>
                <Chip
                  testTag={`filter:${f.id}`}
                  text={`${f.name} ${f.n}`}
                  selected={filter() === f.id}
                  onPress={() => setFilter((on) => (on === f.id ? null : f.id))}
                />
              </Show>
            )}
          </For>
        </Row>
      </Show>
      <Wall
        sections={sections()}
        envs={envs()}
        heads={heads()}
        across={across()}
        titleOf={
          props.scope === 'every'
            ? (id) => ({ name: projects().find((p) => p.id === id)?.name ?? '', hue: hueOf()(id) })
            : undefined
        }
        hue={(id) => hueOf()(id)}
        width={wallWide(onTop())}
        id={env().id}
        filter={room() === 'desk' ? filter() : null}
        picked={phone() && !onTop() ? null : picked()}
        onPick={pick}
        onHead={(e) => props.onEnv(e.id)}
      />
      <Text role="small" tone="muted" visible={!left().startsWith('0 ')} testTag="more-envs">
        {`${left()}: open one to see its values`}
      </Text>
      <Show when={one()}>
        <ListRow
          testTag="open-config"
          icon="sliders-horizontal"
          title="What each worker is told"
          subtitle="Its configuration, version by version"
          chevron
          onPress={() => void iii.nav.push('config', { id: env().id })}
        />
      </Show>
      <Text role="small" tone="faint" testTag="no-values-out">
        A secret goes in and never comes out: here is only whether it is there, who set it and when.
      </Text>
      <Row gap={20} visible={room() === 'desk'}>
        <For each={['←↑↓→ move', 'Enter change it', 'C copy from beside']}>
          {(key) => (
            <Text role="codeSmall" tone="faint">
              {key}
            </Text>
          )}
        </For>
      </Row>
    </Scroll>
  )
  return (
    <Show
      when={rows().length}
      fallback={
        <Show
          when={mine()?.value && isRead(sides())}
          fallback={
            <Show
              when={!mine()?.value && mine()?.error}
              fallback={
                <Column padding={32} align="center" testTag="values-reading">
                  <Spinner />
                </Column>
              }
            >
              {(e) => (
                <EmptyState
                  testTag="values-failed"
                  icon="key-round"
                  title="Couldn’t read its values"
                  description={`${why(e())}.`}
                />
              )}
            </Show>
          }
        >
          <EmptyState
            testTag="no-values"
            icon="key-round"
            title={one() || !unread().length ? 'It asks for no values' : wallsTitle([], unread(), false)}
            description={
              one() || !unread().length
                ? 'Nothing in its code reads one. A name shows here once the code does.'
                : 'Nothing in the code of the others reads one.'
            }
          />
        </Show>
      }
    >
      {/* One body for every size: turned or folded, it stays where it was read. A desktop loses the height of a list right in a row. */}
      <ListDetail
        weight={1}
        listTitle="Values"
        testTag="values-panes"
        listFill
        showDetail={onTop()}
        onDismiss={() => pick(null)}
        list={
          <Column weight={1}>
            <Row weight={1} align="stretch">
              <Column weight={1}>
                <Body />
              </Column>
              <Show when={room() === 'desk'}>
                <Divider vertical />
                <Column width={WORTH} testTag="worth">
                  <Show when={worth()}>
                    {(w) => (
                      <>
                        <Scroll weight={1} gap={20} padding={16}>
                          <WorthHead of={w()} />
                          <Says of={w()} />
                          <Story of={w()} />
                          <About of={w()} rows={section()?.rows ?? []} envs={beside()} nameOf={nameOf} />
                        </Scroll>
                        <Divider />
                        <Column padding={16}>
                          <GiveIt
                            of={w()}
                            draft={draft}
                            envs={beside()}
                            world={props.world}
                            field={(node) => {
                              field = node
                            }}
                          />
                        </Column>
                      </>
                    )}
                  </Show>
                </Column>
              </Show>
            </Row>
            <Show when={room() === 'fold' && worth()}>
              {(w) => (
                <>
                  <Divider />
                  <Row gap={24} padding={16} align="start" testTag="worth">
                    <Column weight={1} gap={12}>
                      <WorthHead of={w()} />
                      <Says of={w()} />
                      <Story of={w()} flat />
                    </Column>
                    <Column weight={1}>
                      <GiveIt of={w()} draft={draft} envs={beside()} world={props.world} />
                    </Column>
                  </Row>
                </>
              )}
            </Show>
            <Show when={phone() && !low()}>
              <Lacking foot />
            </Show>
          </Column>
        }
        detail={
          <Show when={onTop() && worth()}>
            {(w) => (
              <Page
                testTag="worth"
                title={w().plate.secret || w().row.secret ? 'A secret' : 'A value'}
                subtitle={w().env.project}
              >
                <Scroll weight={1} gap={20} padding={[12, 16, 24, 16]}>
                  {/* Whole, on as many lines as it takes: a bar would cut it. */}
                  <Column gap={8}>
                    <Text role="code" size={18} maxLines={4} testTag="worth-name">
                      {w().row.name}
                    </Text>
                    <Row>
                      <EnvTag env={w().env} />
                    </Row>
                  </Column>
                  <Says of={w()} />
                  <GiveIt of={w()} draft={draft} envs={beside()} world={props.world} />
                  <Story of={w()} />
                  <About of={w()} rows={section()?.rows ?? []} envs={beside()} nameOf={nameOf} />
                </Scroll>
              </Page>
            )}
          </Show>
        }
      />
    </Show>
  )
}
