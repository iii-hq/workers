/**
 * What an environment keeps, each as a vault: what is in it, a square for
 * every session it has room for, and, of one, its copies, its password and a
 * file with all of it.
 */

import {
  type Accessor,
  Box,
  Button,
  Card,
  Column,
  createMemo,
  Divider,
  For,
  iii,
  type JSX,
  Match,
  Row,
  Show,
  Spacer,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { isBusy } from '../actions'
import {
  askExport,
  changePassword,
  copyNow,
  download,
  dropExport,
  fileKey,
  isAdmin,
  passwordKey,
} from '../actions-inside'
import type { Bars, Env } from '../model/api'
import type { Rect } from '../model/png'
import {
  type Copies,
  changedText,
  changeText,
  type Exported,
  type Finding,
  findingOf,
  hasCopies,
  heldText,
  holds,
  isReady,
  type Login,
  opened,
  type Peak,
  peakOf,
  readCopies,
  readExport,
  readLate,
  type Store,
  squaresOf,
  stateText,
  storeName,
  TURNS,
  underIt,
  worstOf,
} from '../model/stores'
import { and, bytes, called, grouped, MINUTE, Refusal, SECOND, why } from '../model/words'
import {
  type Ask,
  again,
  cloud,
  cloudAsk,
  envPath,
  FN,
  type Kept,
  now,
  trafficAsk,
  useRead,
  useReads,
  type World,
} from '../store'
import { HoldOr } from './give'
import { storesAsk } from './house'
import { Boxes, type InkColor } from './ink'
import { Heading, Small } from './parts'
import { useSoon } from './soon'

/** What the vaults are drawn from. */
export interface Keeps {
  env: Accessor<Env>
  world: World
  stores: Accessor<Kept<readonly Store[]>>
  all: Accessor<readonly Store[]>
  name: (s: Store) => string
  peak: (s: Store) => Peak | null
  finding: (s: Store) => Finding | null
  worst: Accessor<Finding | null>
}
export function useKeeps(world: World, env: Accessor<Env>): Keeps {
  const stores = useRead<readonly Store[]>(() => storesAsk(env()))
  const day = useRead<Bars>(() => trafficAsk(env()))
  const all = createMemo(() => stores().value ?? [])
  const copies = useReads<Copies>(() =>
    all()
      .filter(hasCopies)
      .map((s) => copiesAsk(env(), s)),
  )
  // What is on its way is said to the minute, and what is guessed of the night doesn't change faster.
  const minute = createMemo(() => Math.floor(now() / MINUTE) * MINUTE)
  const said = createMemo(() => {
    const runs = env().status === 'active'
    return new Map(
      all().map((s) => {
        const peak = runs ? peakOf(s, day().value, minute()) : null
        return [s.id, { peak, finding: findingOf(s, all(), peak, minute(), copies().get(copiesKey(s))?.value) }]
      }),
    )
  })
  useSoon(
    () => all().some((s) => s.status === 'provisioning' || s.logins.some((l) => l.turn && l.turn !== 'stuck')),
    () => again((k) => k === storesAsk(env()).key),
  )
  return {
    env,
    world,
    stores,
    all,
    name: (s) => storeName(s, all()),
    peak: (s) => said().get(s.id)?.peak ?? null,
    finding: (s) => said().get(s.id)?.finding ?? null,
    worst: createMemo(() => worstOf(all().map((s) => said().get(s.id)?.finding ?? null))),
  }
}

// ── A vault ─────────────────────────────────────────────────────────────────

const [CELL, GAP] = [12, 3]
/** So wide are twenty of them in a row, in their card. */
export const TWENTY = 20 * (CELL + GAP) - GAP + 28
/**
 * One a session: taken, taken later if the day goes on like the one before,
 * and free. A picture a row: most are the same one. A picture has its own
 * width, whatever its card has: in half a page they are ten in a row.
 */
function Squares(props: { login: { open: number; limit: number }; peak: Peak | null; half?: boolean }) {
  const across = () => (props.half ? 10 : 20)
  const of = createMemo(() => squaresOf(props.login, props.peak))
  const total = () => of().open + of().soon + of().free
  const Some = (at: { row: number; from: number; to: number; color: InkColor; edge?: number; testTag?: string }) => {
    const cells = () => {
      const [a, b] = [Math.max(at.from, at.row * across()), Math.min(at.to, (at.row + 1) * across())]
      return Array.from(
        { length: Math.max(0, b - a) },
        (_, k): Rect => ({ x: ((a + k) % across()) * (CELL + GAP), y: 0, w: CELL, h: CELL, edge: at.edge }),
      )
    }
    return (
      <Show when={cells().length}>
        <Boxes testTag={at.testTag} color={at.color} width={wide()} height={CELL} of={cells()} />
      </Show>
    )
  }
  const wide = () => Math.min(across(), total()) * (CELL + GAP) - GAP
  const taken = () => of().open + of().soon
  return (
    <Column
      testTag="squares"
      gap={GAP}
      a11yLabel={`${props.login.open} of ${props.login.limit} sessions are open${props.peak ? `, about ${props.peak.open} later` : ''}`}
    >
      <For each={Array.from({ length: Math.ceil(total() / across()) }, (_, row) => row)}>
        {(row) => (
          <Box width={wide()} height={CELL}>
            <Some row={row} from={0} to={of().open} color="grey" />
            <Some row={row} from={taken()} to={total()} color="grey" edge={1} />
            <Some row={row} from={of().open} to={taken()} color="amber" edge={3} testTag="squares-soon" />
          </Box>
        )}
      </For>
    </Column>
  )
}

export function Vault(props: {
  keeps: Keeps
  s: Store
  selected?: boolean
  /** A worker is looked at, and doesn't use it. */
  apart?: boolean
  weight?: number
  /** It has less room than twenty squares in a row take. */
  half?: boolean
  onPress: () => void
}) {
  const s = () => props.s
  const finding = () => props.keeps.finding(s())
  const peak = () => props.keeps.peak(s())
  const quiet = () => (props.apart ? 'faint' : undefined)
  const late = () => readLate(s(), now())
  return (
    <Card
      testTag={`vault:${s().id}`}
      weight={props.weight}
      gap={4}
      selected={props.selected}
      tone={!props.apart && finding()?.tone === 'danger' ? 'danger' : 'default'}
      onPress={() => props.onPress()}
    >
      <Row gap={8} align="center">
        <Small maxLines={1} weight={1} tone={quiet() ?? 'muted'}>
          {props.keeps.name(s())}
        </Small>
        <Show when={late() && s().read}>
          {(r) => (
            <Row gap={4} testTag="late">
              <Small tone="warning">read</Small>
              <Timestamp at={r().at} style="relative" role="small" tone="warning" />
            </Row>
          )}
        </Show>
      </Row>
      <Text
        role="heading"
        maxLines={1}
        tone={quiet() ?? (s().kind === 'queue' && finding() ? finding()?.tone : 'default')}
      >
        {holds(s())}
      </Text>
      <Show when={s().read?.login} fallback={<Small maxLines={1}>{underIt(s())}</Small>}>
        {(login) => (
          <Column gap={8} padding={[6, 0, 0, 0]}>
            <Squares login={login()} peak={peak()} half={props.half} />
            <Row gap={5} align="center" wrap>
              <Small testTag="sessions">
                {`${opened(s())} sessions open${peak() ? `, about ${peak()?.open} at` : ''}`}
              </Small>
              <Show when={peak()}>{(p) => <Timestamp at={p().at} style="time" role="codeSmall" tone="warning" />}</Show>
            </Row>
          </Column>
        )}
      </Show>
    </Card>
  )
}

// ── Of one ──────────────────────────────────────────────────────────────────

const Fact = (props: { name: string; tag: string; children: JSX.Element }) => (
  <Column testTag={`fact:${props.tag}`}>
    <Row gap={12} align="center" padding={[8, 0]}>
      <Small weight={1} maxLines={2}>
        {props.name}
      </Small>
      {props.children}
    </Row>
    <Divider />
  </Column>
)
const Said = (props: { name: string; tag: string; text: string | null | undefined }) => (
  <Show when={props.text}>
    <Fact name={props.name} tag={props.tag}>
      <Text role="code" maxLines={1}>
        {props.text ?? ''}
      </Text>
    </Fact>
  </Show>
)

/** Its password: how old it is, a new one, and what that does. */
function Password(props: { keeps: Keeps; s: Store; l: Login; row?: boolean }) {
  const k = () => props.keeps
  const others = () => props.l.shared.map((id) => k().world.env(id))
  const names = () => others().map((e) => (e ? called(e) : 'another environment'))
  // What production comes in with is production's too, whichever environment it is changed from, and so may be one that isn't known here.
  const env = () => ({ ...k().env(), production: k().env().production || others().some((e) => !e || e.production) })
  const can = () => k().world.can(FN.write) && isAdmin(k().world, k().env()) && isReady(props.s) && !props.l.turn
  const twice = () => props.s.logins.length > 1
  const Change = () => (
    <Show when={can()}>
      <HoldOr
        testTag={`change:${props.s.id}:${props.l.alias}`}
        env={env()}
        text={env().production ? 'Hold to change it' : 'Change it'}
        enabled={iii.env.online}
        loading={isBusy(passwordKey(props.s, props.l))}
        what={[k().env(), k().name(props.s), props.s, props.l]}
        send={changePassword}
      />
    </Show>
  )
  const Who = () => (
    <Column weight={1} gap={2}>
      <Text role="smallStrong" maxLines={1}>
        {props.row ? `${k().name(props.s)}${twice() ? `, as ${props.l.alias}` : ''}` : 'Its password'}
      </Text>
      <Small testTag="changed" maxLines={2}>
        {`${props.row && props.l.usedBy.length ? `${and(props.l.usedBy)}, ` : twice() ? `as ${props.l.alias}, ` : ''}${changedText(props.l, now())}`}
      </Small>
    </Column>
  )
  return (
    <Column gap={6} testTag={`password:${props.s.id}:${props.l.alias}`}>
      <Row gap={12} align="center">
        <Who />
        <Change />
      </Row>
      <Show when={props.l.turn}>
        {(turn) => (
          <Column gap={4}>
            <Small testTag="turn" tone={turn() === 'stuck' ? 'warning' : 'muted'}>
              {TURNS[turn()]}
            </Small>
            <Show when={turn() === 'stuck'}>
              <Button
                testTag="its-deploys"
                kind="ghost"
                small
                trailingIcon="chevron-right"
                onPress={() => void iii.nav.push('env', { id: k().env().id, tab: 'deploys' })}
              >
                Its deploys
              </Button>
            </Show>
          </Column>
        )}
      </Show>
      <Small testTag="change-does" visible={can() && (!props.row || props.l.shared.length > 0)}>
        {changeText(props.l, k().env().status === 'active', names())}
      </Small>
    </Column>
  )
}

/** By their names, which stay: a reading that comes while a finger is down takes no button away. */
export function Passwords(props: { keeps: Keeps; of: readonly Store[]; row?: boolean }) {
  const of = (id: string) => props.of.find((s) => s.id === id)
  return (
    <For each={props.of.map((s) => s.id)}>
      {(id) => (
        <Show when={of(id)}>
          {(s) => (
            <For each={s().logins.map((l) => l.alias)}>
              {(alias) => (
                <Show when={s().logins.find((l) => l.alias === alias)}>
                  {(l) => <Password keeps={props.keeps} s={s()} l={l()} row={props.row} />}
                </Show>
              )}
            </For>
          )}
        </Show>
      )}
    </For>
  )
}

const storePath = (e: Env, s: Store) => `${envPath(e)}/resources/${s.id}`
const copiesKey = (s: Store) => `copies ${s.id}`
const copiesAsk = (e: Env, s: Store): Ask<Copies> =>
  cloudAsk(copiesKey(s), 5 * MINUTE, `${storePath(e, s)}/backups`, readCopies)
/** One layer a copy, as wide as what was in it. */
export function Layers(props: { keeps: Keeps; s: Store; named?: boolean }) {
  const copies = useRead<Copies>(() => copiesAsk(props.keeps.env(), props.s))
  const all = () => copies().value?.all.slice(0, 7) ?? []
  const most = () => Math.max(1, ...all().map((c) => c.bytes))
  const missed = () => props.keeps.finding(props.s)?.copies
  /** Both what is written on it have room on the smallest. */
  const wide = (n: number) => Math.max(0.55, n / most())
  return (
    <Column gap={8} testTag="copies">
      <Heading
        title={props.named ? `COPIES OF ${props.keeps.name(props.s).toUpperCase()}` : 'COPIES'}
        aside={
          !copies().value?.on
            ? undefined
            : missed()
              ? 'there should be one a night'
              : `one a night${props.s.days ? `, kept ${props.s.days} days` : ''}`
        }
      />
      <Choose>
        <Match when={all().length}>
          <Column gap={3}>
            <For each={all()}>
              {(c) => (
                <Row testTag={`copy:${c.id}`}>
                  <Card weight={wide(c.bytes)} padding={[6, 12]}>
                    <Row gap={8} align="center">
                      <Column weight={1}>
                        <Timestamp at={c.at} style="dateTime" role="codeSmall" tone="secondary" />
                      </Column>
                      <Text role="codeSmall" maxLines={1}>
                        {bytes(c.bytes)}
                      </Text>
                    </Row>
                  </Card>
                  <Spacer weight={1 - wide(c.bytes)} visible={wide(c.bytes) < 1} />
                </Row>
              )}
            </For>
          </Column>
        </Match>
        <Match when={copies().value?.on === true}>
          <Small testTag="no-copies">None yet.</Small>
        </Match>
        <Match when={copies().value}>
          <Small testTag="copies-off">
            iii cloud makes no copies of it for now. A file you export is the only one there is.
          </Small>
        </Match>
        <Match when={copies().error}>
          {(e) => <Small testTag="copies-unread">{`Couldn’t read its copies: ${why(e())}.`}</Small>}
        </Match>
      </Choose>
      <Show when={copies().value?.on && props.keeps.world.can(FN.write) && isReady(props.s)}>
        <Row>
          <Button
            testTag="copy-now"
            kind="outline"
            enabled={iii.env.online}
            loading={isBusy(fileKey(props.s))}
            onPress={() => void copyNow(props.keeps.env(), props.s, props.keeps.name(props.s))}
          >
            Copy it now
          </Button>
        </Row>
      </Show>
    </Column>
  )
}

/** The file with all of it: asked for, being written, and ready for an hour. */
export function useExport(keeps: Keeps, s: Accessor<Store | null>) {
  const may = () => {
    const of = s()
    return (
      !!of && of.kind === 'database' && isReady(of) && keeps.world.can(FN.write) && isAdmin(keeps.world, keeps.env())
    )
  }
  const file = useRead<{ of: Exported | null }>(() => {
    const of = s()
    if (!of || !may()) return null
    return {
      key: `export ${of.id}`,
      every: 30 * SECOND,
      run: async () => {
        try {
          return { of: readExport(await cloud(`${storePath(keeps.env(), of)}/exports`), Date.now()) }
        } catch (e) {
          if (e instanceof Refusal && e.status === 404) return { of: null }
          throw e
        }
      },
    }
  })
  const of = (): Exported | null => {
    const e = file().value?.of ?? null
    return e && e.until <= now() && e.state === 'ready' ? { ...e, state: 'expired' } : e
  }
  useSoon(
    () => of()?.state === 'queued',
    () => again((k) => k === `export ${s()?.id}`),
  )
  return { may, file, of }
}
type Export = ReturnType<typeof useExport>

export function ExportButton(props: { keeps: Keeps; s: Store; of: Export; primary?: boolean; weight?: number }) {
  const env = () => props.keeps.env()
  const state = () => props.of.of()?.state
  const press = () => {
    const e = props.of.of()
    if (e?.state === 'ready') void download(env(), props.s, e.id)
    else void askExport(env(), props.s, props.keeps.name(props.s))
  }
  return (
    <Show when={props.of.may() && props.of.file().value}>
      <Button
        testTag="export"
        kind={props.primary ? 'primary' : 'outline'}
        weight={props.weight}
        enabled={iii.env.online && state() !== 'queued'}
        loading={state() === 'queued' || isBusy(fileKey(props.s))}
        onPress={press}
      >
        {state() === 'ready' ? 'Download it' : state() === 'queued' ? 'Writing the file' : 'Export it'}
      </Button>
    </Show>
  )
}
function ExportPart(props: { keeps: Keeps; s: Store; of: Export }) {
  const e = () => props.of.of()
  const words = () => {
    const x = e()
    if (x?.state === 'queued') return 'It takes a few minutes. Nothing stops.'
    if (x?.state === 'failed') return `The last one failed. ${x.reason}.`
    if (x?.state === 'expired') return 'The last file is gone: each is kept for one hour.'
    return 'One file with everything in it, kept for one hour. Nothing stops while it is written.'
  }
  return (
    <Show when={props.of.may()}>
      <Column gap={8} testTag="export-part">
        <Heading title="A FILE WITH ALL OF IT" aside={e()?.by ? `asked by ${e()?.by}` : undefined} />
        <Show
          when={!props.of.file().error || props.of.file().value}
          fallback={<Small testTag="export-unread">{`It can’t be exported: ${why(props.of.file().error)}.`}</Small>}
        >
          <Show when={e()?.state === 'ready' && e()} fallback={<Small testTag="export-says">{words()}</Small>}>
            {(x) => (
              <Row gap={5} align="center" wrap testTag="export-ready">
                <Small>{`${x().bytes === null ? 'It is ready' : `${bytes(x().bytes ?? 0)}, ready`} until`}</Small>
                <Timestamp at={x().until} style="time" role="codeSmall" />
                <Small>Whoever opens it reads everything.</Small>
              </Row>
            )}
          </Show>
          <Row gap={8} wrap>
            <ExportButton keeps={props.keeps} s={props.s} of={props.of} />
            <Show when={(e()?.state === 'ready' || e()?.state === 'queued') && e()}>
              {(x) => (
                <Button
                  testTag="drop-export"
                  kind="ghost"
                  enabled={iii.env.online && !isBusy(fileKey(props.s))}
                  onPress={() => void dropExport(props.keeps.env(), props.s, x().id)}
                >
                  {x().state === 'ready' ? 'Throw it away' : 'Stop it'}
                </Button>
              )}
            </Show>
          </Row>
        </Show>
      </Column>
    </Show>
  )
}

export function StoreView(props: {
  keeps: Keeps
  s: Accessor<Store>
  /** By itself: with its copies, and with what is wrong as its title even where that is the page's. */
  alone?: boolean
}) {
  const k = () => props.keeps
  const s = () => props.s()
  const finding = () => {
    const f = k().finding(s())
    return f && (props.alone || k().worst()?.store.id !== s().id) ? f : null
  }
  const r = () => s().read
  const file = useExport(props.keeps, props.s)
  const only = () => (s().usedBy.length === 1 ? s().usedBy[0] : null)
  const text = () =>
    finding()?.detail ?? stateText(s()) ?? (s().kind === 'state' ? 'It lives in memory: no copy of it is kept.' : null)
  // Where a night was missed, they come first: the way out is there.
  const missed = () => !!props.alone && !!k().finding(s())?.copies
  const Copied = () => <Layers keeps={props.keeps} s={s()} />
  return (
    <Column gap={16} testTag="store-view">
      <Column gap={4}>
        <Small testTag="store-name">{`${k().name(s())}${k().name(s()).endsWith(s().alias) ? '' : `, ${s().alias}`}`}</Small>
        <Text role="title" size={26} maxLines={3} testTag="store-title">
          {finding()?.title ??
            (s().external ? 'Elsewhere' : r()?.login ? `${opened(s())} sessions open` : heldText(s()))}
        </Text>
        <Text role="small" tone="secondary" visible={!!text()} testTag="store-text">
          {text() ?? ''}
        </Text>
      </Column>
      <Show when={missed()}>
        <Copied />
      </Show>
      <Column>
        <Said name="Used by" tag="by" text={s().usedBy.length ? and(s().usedBy) : null} />
        <Said
          name={s().kind === 'database' ? 'On disk' : 'It holds'}
          tag="bytes"
          text={s().kind === 'queue' || typeof r()?.bytes !== 'number' ? null : bytes(r()?.bytes as number)}
        />
        <Said name="Files" tag="files" text={r()?.files === null || !r() ? null : grouped(r()?.files ?? 0)} />
        <Said name="Memory" tag="memory" text={s().memory === null ? null : bytes(s().memory ?? 0)} />
        <Said
          name="Open sessions"
          tag="sessions"
          text={r()?.sessions === null || !r() ? null : grouped(r()?.sessions ?? 0)}
        />
        <Said name={only() ? `Of them, ${only()}` : 'The fullest login'} tag="login" text={opened(s())} />
        <Show when={k().peak(s())}>
          {(p) => (
            <Fact name="If the day goes on like yesterday" tag="peak">
              <Text role="code">{`about ${p().open} at`}</Text>
              <Timestamp at={p().at} style="time" role="code" />
            </Fact>
          )}
        </Show>
        <Said name="Being worked on" tag="taken" text={r()?.taken === null || !r() ? null : grouped(r()?.taken ?? 0)} />
        <Show when={r()}>
          {(read) => (
            <Fact name="Read" tag="read">
              <Timestamp
                at={read().at}
                style="relative"
                role="code"
                tone={readLate(s(), now()) ? 'warning' : 'default'}
              />
            </Fact>
          )}
        </Show>
      </Column>
      <Passwords keeps={props.keeps} of={[s()]} />
      <Show when={props.alone && hasCopies(s()) && !missed()}>
        <Copied />
      </Show>
      <ExportPart keeps={props.keeps} s={s()} of={file} />
      <Show when={isReady(s())}>
        <Small testTag="store-notes">
          {[
            isAdmin(k().world, k().env()) ? null : 'Only an owner or an admin exports it or changes its password.',
            s().kind === 'storage' ? 'To export its files, go to iii cloud, among its resources.' : null,
            'To remove it, go to iii cloud, among its resources.',
          ]
            .filter((x) => x)
            .join(' ')}
        </Small>
      </Show>
    </Column>
  )
}
/** Those with squares, which take a whole row, and the others: by their ids, which stay from one reading to the next. */
export const vaultsOf = (all: readonly Store[]) => ({
  wide: all.filter((s) => s.read?.login).map((s) => s.id),
  rest: all.filter((s) => !s.read?.login).map((s) => s.id),
})
