/** The wall of values: a name a row, a plate for what each environment has, and one plate where they have the same. */

import {
  Card,
  Column,
  createMemo,
  For,
  type Hue,
  Icon,
  Row,
  Show,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import { litBy, type Row as Named, type Picked, type Plate, runsOf, type Section } from '../model/plates'
import { and, many } from '../model/words'
import { Each, EnvTag, room, ShortTag } from './parts'
import { Release } from './release'

/** Where names stand beside their plates. */
const NAMES = 236
const GAP = 6
/** A finger needs more than a pointer. */
const tall = () => (room() === 'desk' ? 38 : 44)

const WORDS: Partial<Record<Plate['kind'], string>> = {
  missing: 'missing',
  bare: 'not set',
  absent: 'not read here',
  set: 'set',
  filled: 'only for a try',
  unread: 'can’t be read',
}
/** What is on a plate, but for a secret's author and day. */
const words = (p: Plate): string =>
  p.kind === 'default'
    ? p.text
      ? `${p.text} default`
      : 'its default'
    : (p.kind === 'set' && !p.secret && p.text) || (WORDS[p.kind] as string)

function PlateOf(props: {
  row: Named
  of: readonly Env[]
  /** null: what is left of its row. */
  width: number | null
  /** Little room: a secret says only its day. */
  brief: boolean
  /** Another filter is on: it stays in its place, and only its words do. */
  faded: boolean
  /** What a column is called, to a screen reader. */
  nameOf: (e: Env) => string
  selected: boolean
  onPick: () => void
}) {
  const env = () => props.of[0]
  const p = createMemo(() => props.row.plates.get(env().id) as Plate)
  const kind = () => p().kind
  const there = () => kind() === 'set' || kind() === 'filled'
  const waits = () => (kind() === 'missing' && env().latest?.status === 'needs_action' ? env().latest : null)
  const own = {
    get testTag() {
      return `plate:${props.row.name}:${env().id}`
    },
    get a11yLabel() {
      return `${props.row.name} on ${and(props.of.map(props.nameOf))}: ${words(p())}${p().late ? ', not in use yet' : ''}`
    },
    get width() {
      return props.width ?? undefined
    },
    get weight() {
      return props.width === null ? 1 : undefined
    },
    onPress: () => props.onPick(),
  }
  return (
    <Show
      when={props.selected || (!props.faded && (there() || kind() === 'missing' || kind() === 'bare'))}
      // Nothing is there and nothing is wrong: words, without a plate.
      fallback={
        <Text {...own} role="small" tone={props.faded ? 'dim' : 'muted'} maxLines={2} padding={[(tall() - 18) / 2, 11]}>
          {words(p())}
        </Text>
      }
    >
      <Card
        {...own}
        height={tall()}
        padding={[0, props.brief ? 6 : 10]}
        tone={kind() === 'missing' || kind() === 'filled' || p().late ? 'attention' : 'default'}
        selected={props.selected}
      >
        <Row gap={props.brief ? 4 : 6} align="center" height={tall() - 2}>
          <Show when={waits()}>
            <Release state="coming" label={null} />
          </Show>
          <Icon name="lock" size={14} tone="muted" visible={there() && p().secret} />
          <Show
            when={there() && p().secret && p().at}
            fallback={
              <Text
                role={kind() === 'set' ? 'code' : 'small'}
                tone={there() ? 'default' : kind() === 'missing' ? 'attention' : 'muted'}
                maxLines={1}
                weight={1}
              >
                {waits() ? `#${waits()?.number} waits` : words(p())}
              </Text>
            }
          >
            <Text role="small" maxLines={1} visible={!!p().by && !props.brief}>
              {`${p().by},`}
            </Text>
            <Timestamp at={p().at} style="date" role="small" weight={1} />
          </Show>
          <Icon name="rotate-cw" size={14} tone="attention" visible={p().late} />
        </Row>
      </Card>
    </Show>
  )
}

export function Wall(props: {
  sections: readonly Section[]
  /** Every environment on it, by its id. */
  envs: ReadonlyMap<string, Env>
  /** What is over each column: an environment, or one of each project with that name. */
  heads: readonly Env[]
  /** Columns are projects, and each is its production. */
  across: boolean
  /** A project's name over its rows, where there are several. */
  titleOf?: (id: string) => { name: string; hue: Hue }
  hue: (projectId: string) => Hue
  /** How wide it is, names and plates. */
  width: number
  /** The one on screen. */
  id: string
  filter: string | null
  picked: Picked | null
  onPick: (p: Picked) => void
  onHead: (e: Env) => void
}) {
  const wide = () => room() !== 'phone'
  const brief = () => !wide() && props.heads.length > 2
  const Tag = (of: { env: Env; onPress?: () => void }) => (brief() ? <ShortTag {...of} /> : <EnvTag {...of} />)
  const nameOf = (e: Env) => (props.across ? e.project : e.name)
  /** As wide as so many columns and what is between them; the last of a row takes what is left. */
  const across = (from: number, n: number): number | null => {
    const all = props.width - (wide() ? NAMES + GAP : 0)
    const of = props.heads.length
    return from + n >= of ? null : Math.floor((all - GAP * (of - 1)) / of) * n + GAP * (n - 1)
  }
  return (
    <Column gap={wide() ? GAP : 12} testTag="wall">
      <Row gap={GAP} align="center">
        <Column width={NAMES} visible={wide()} />
        <For each={props.heads}>
          {(e, i) => (
            <Row
              width={across(i(), 1) ?? undefined}
              weight={across(i(), 1) === null ? 1 : undefined}
              gap={8}
              align="center"
            >
              <Show
                when={props.across}
                fallback={<Tag env={e} onPress={props.titleOf ? undefined : () => props.onHead(e)} />}
              >
                <StatusDot hue={props.hue(e.projectId)} />
                <Text role="smallStrong" maxLines={1}>
                  {e.project}
                </Text>
              </Show>
              <Text role="codeSmall" tone="muted" maxLines={1} visible={!!e.current && !brief() && !props.titleOf}>
                {`#${e.current?.number}`}
              </Text>
            </Row>
          )}
        </For>
      </Row>
      <Each of={props.sections} id={(s) => s.id} first={2} step={1}>
        {(section) => (
          <>
            <Show when={section().rows.length ? props.titleOf?.(section().id) : undefined}>
              {(t) => (
                <Row gap={8} align="center" padding={[12, 0, 2, 0]} testTag={`of:${section().id}`}>
                  <StatusDot hue={t().hue} />
                  <Text role="strong" maxLines={1}>
                    {t().name}
                  </Text>
                  <Text role="small" tone="muted" maxLines={1}>
                    {`${many(section().rows.length, 'name')}, ${many(section().slots.filter(Boolean).length, 'environment')}`}
                  </Text>
                </Row>
              )}
            </Show>
            <Each of={section().rows} id={(r) => r.name} first={3} step={3}>
              {(row) => {
                const runs = createMemo(() => runsOf(row(), section().slots))
                const faded = () => !litBy(props.filter, row())
                const Names = () => (
                  <>
                    <Text
                      role="code"
                      tone={faded() ? 'dim' : 'default'}
                      maxLines={wide() ? 1 : 2}
                      overflow={wide() ? 'middle' : 'end'}
                    >
                      {row().name}
                    </Text>
                    <Text role="small" tone={faded() ? 'dim' : 'muted'} maxLines={1}>
                      {row().readers.length > 2 ? `${row().readers.length} workers` : row().readers.join(', ')}
                    </Text>
                  </>
                )
                const Plates = () => (
                  <Row gap={GAP} weight={wide() ? 1 : undefined}>
                    <For each={runs()}>
                      {(run) => (
                        <Show when={run.ids.length} fallback={<Column width={across(run.from, 1) ?? undefined} />}>
                          <PlateOf
                            row={row()}
                            of={run.ids.flatMap((id) => props.envs.get(id) ?? [])}
                            nameOf={nameOf}
                            width={across(run.from, run.ids.length)}
                            brief={brief()}
                            faded={faded()}
                            selected={props.picked?.name === row().name && run.ids.includes(props.picked.env)}
                            onPick={() =>
                              props.onPick({
                                name: row().name,
                                env: run.ids.includes(props.id) ? props.id : run.ids[0],
                              })
                            }
                          />
                        </Show>
                      )}
                    </For>
                  </Row>
                )
                return (
                  <Show
                    when={wide()}
                    fallback={
                      <Column gap={GAP} testTag={`value:${row().name}`}>
                        {/* In larger text who reads it goes under its name, and the name stays whole. */}
                        <Row gap={6} align="center" justify="spaceBetween" wrap>
                          <Names />
                        </Row>
                        <Plates />
                      </Column>
                    }
                  >
                    <Row gap={GAP} align="center" testTag={`value:${row().name}`}>
                      <Column width={NAMES} padding={[0, 10, 0, 0]}>
                        <Names />
                      </Column>
                      <Plates />
                    </Row>
                  </Show>
                )
              }}
            </Each>
          </>
        )}
      </Each>
    </Column>
  )
}
