/** The team's computers in iii cloud: which are on, turning one on and off, going in, and making a new one. */

import {
  Avatar,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  Slider,
  Spinner,
  Text,
  TextField,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import { copy, isBusy } from '../actions'
import { computersPath, create, createKey, turnKey, turnOff, turnOn } from '../actions-computers'
import type { Came } from '../change'
import type { Team } from '../model/api'
import {
  aboutText,
  type Computer,
  type Computers,
  countText,
  firstOf,
  fullText,
  nameOf,
  nameProblem,
  noneText,
  placed,
  readComputers,
  readSizes,
  type Size,
  type Sizes,
  STEP,
  STEPS,
  whoseText,
} from '../model/computers'
import { whenHeard } from '../model/heard'
import { DAY, MINUTE, OWNER_ASKED, SECOND, why } from '../model/words'
import { type Ask, again, cloud, now, sure, toast, useCanWrite, useRead, useWorld } from '../store'
import { roomOf, Tower } from '../ui/computer'
import { Gate } from '../ui/gate'
import { Choice, Dated, Each, Footed, Heading, HoldButton, low, room, Silence, Small } from '../ui/parts'
import { useSoon } from '../ui/soon'

const computersAsk = (t: Team): Ask<Computers> => ({
  key: `computers ${t.id}`,
  every: 30 * SECOND,
  run: async () => sure(readComputers, await cloud(computersPath(t))),
})
const sizesAsk = (t: Team): Ask<Sizes> => ({
  key: `sizes ${t.id}`,
  every: 5 * MINUTE,
  run: async () => sure(readSizes, await cloud(`/teams/${t.id}/computer-sizes`)),
})
/** This iii cloud has none at all, or is too old to say. */
const hasNone = (e: unknown): boolean => {
  const { status, code } = (e ?? {}) as { status?: number; code?: string }
  return status === 404 || code === 'NOT_CONFIGURED'
}
const makes = (t: Team): boolean => t.role !== 'viewer'

/** One more would fit: where it wouldn't there is no button, and the page says why. */
const hasRoom = (have: Computers | null | undefined, team: string): boolean => !!have && !fullText(have, team)

export function ComputersPage() {
  const world = useWorld()
  const teams = createMemo<readonly Team[]>(() => world.look().value?.teams ?? [], [], {
    equals: (a, b) => a.length === b.length && a.every((t, i) => t.id === b[i].id && t.role === b[i].role),
  })
  const only = () => (teams().length === 1 ? teams()[0] : null)
  const first = useRead<Computers>(() => (only() ? computersAsk(only() as Team) : null))
  const can = useCanWrite()
  return (
    <Page
      testTag="computers"
      title="Computers"
      subtitle={only() && first().value ? `${only()?.name} · ${countText(first().value?.all ?? [])}` : null}
      actions={
        <Show when={can() && only() && makes(only() as Team) && hasRoom(first().value, only()?.name ?? '')}>
          <IconButton
            testTag="new"
            icon="plus"
            label="A new computer"
            onPress={() => void iii.nav.push('computer-new', { team: only()?.id ?? '' })}
          />
        </Show>
      }
      top={<Silence world={world} />}
    >
      <Gate world={world} bare>
        <Scroll weight={1}>
          <Column gap={28} padding={room() === 'phone' ? [12, 16, 28, 16] : [18, 24, 32, 24]}>
            <For each={teams().map((t) => t.id)}>
              {(id) => (
                <Show when={teams().find((t) => t.id === id)}>
                  {(t) => <OfTeam team={t()} named={teams().length > 1} can={can()} />}
                </Show>
              )}
            </For>
          </Column>
        </Scroll>
      </Gate>
    </Page>
  )
}

function OfTeam(props: { team: Team; named: boolean; can: boolean }) {
  const t = () => props.team
  const read = useRead<Computers>(() => computersAsk(t()))
  const sizes = useRead<Sizes>(() => (read().value?.all.length ? sizesAsk(t()) : null))
  const all = () => read().value?.all ?? []
  const [order, setOrder] = createSignal<readonly string[]>([])
  createEffect(() => {
    const value = read().value
    if (value) setOrder((had) => placed(had, value.all))
  })
  const shown = createMemo(() => order().flatMap((id) => all().find((c) => c.id === id) ?? []))
  useSoon(
    () => all().some((c) => c.power === 'coming' || c.power === 'going'),
    () => again((k) => k === `computers ${t().id}`),
  )
  const wide = () => {
    const across = iii.env.width - (room() === 'phone' ? 32 : 48)
    const n = room() === 'phone' ? 1 : Math.max(2, Math.floor(across / 420))
    return Math.floor((across - 16 * (n - 1)) / n)
  }
  const add = () => void iii.nav.push('computer-new', { team: t().id })
  return (
    <Column gap={14} testTag={`team:${t().id}`}>
      <Show when={props.named}>
        <Row gap={8} align="center">
          <Column weight={1}>
            <Heading title={t().name.toUpperCase()} aside={read().value ? countText(all()) : undefined} />
          </Column>
          <Show when={props.can && makes(t()) && hasRoom(read().value, t().name)}>
            <IconButton testTag={`new:${t().id}`} icon="plus" label={`A new computer of ${t().name}`} onPress={add} />
          </Show>
        </Row>
      </Show>
      <Show
        when={read().value}
        fallback={
          <Show when={read().error} fallback={<Spinner />}>
            {(e) => (
              <EmptyState
                testTag="unread"
                icon="monitor"
                title={hasNone(e()) ? 'This iii cloud has no computers' : `Couldn’t read the computers of ${t().name}`}
                description={hasNone(e()) ? 'It runs projects only.' : `${why(e())}.`}
                actions={
                  <Button testTag="retry" small onPress={() => again((k) => k === `computers ${t().id}`)}>
                    Try again
                  </Button>
                }
              />
            )}
          </Show>
        }
      >
        <Show when={read().error}>
          {(e) => (
            <Dated
              testTag="old"
              words={`Couldn’t read them again: ${why(e())}. This is from`}
              at={read().at}
              style="relative"
              tone="warning"
              wrap
            />
          )}
        </Show>
        <Show
          when={shown().length}
          fallback={
            <EmptyState
              testTag="none"
              icon="monitor"
              title="No computer yet"
              description={
                read().value?.most === 0
                  ? `${t().name} may have none. ${OWNER_ASKED}.`
                  : 'One to work on from anywhere: its files stay in iii cloud, and it has an iii of its own.'
              }
              actions={
                <Show when={props.can && makes(t()) && read().value?.most !== 0}>
                  <Button testTag="first" kind="primary" icon="plus" onPress={add}>
                    Make one
                  </Button>
                </Show>
              }
            />
          }
        >
          <Row gap={16} wrap align="start">
            <Each of={shown()} id={(c) => c.id} first={4} step={3}>
              {(c) => <Unit c={c()} team={t()} sizes={sizes().value} width={wide()} can={props.can} />}
            </Each>
          </Row>
          <Show when={props.can && makes(t()) && read().value && fullText(read().value as Computers, t().name)}>
            {(text) => <Small testTag="no-more">{text()}</Small>}
          </Show>
          <Small testTag="about">
            The taller, the more memory. Files stay when one is off, open programs don’t. Its size, who goes in and
            deleting it are changed at iii cloud, under Computers.
          </Small>
        </Show>
      </Show>
    </Column>
  )
}

/** One of them: its screen, what it is, how to go in, and its switch. */
function Unit(props: { c: Computer; team: Team; sizes: Sizes | null | undefined; width: number; can: boolean }) {
  const c = () => props.c
  const busy = () => isBusy(turnKey(c()))
  const off = () => c().power === 'off' || c().power === 'failed'
  const power = () =>
    c().power === 'on'
      ? c().since === null
        ? 'On'
        : 'On since'
      : { coming: 'Starting', going: 'Turning off', off: 'Off', failed: 'It didn’t start' }[c().power as 'off']
  const far = () => c().since !== null && now() - (c().since as number) > DAY
  return (
    <Card testTag={`computer:${c().id}`} width={props.width} gap={14}>
      <Row gap={16} align="start">
        <Tower testTag={`tower:${c().id}`} memory={c().memory} power={c().power} step={c().step} />
        <Column weight={1} gap={2}>
          <Row
            gap={4}
            align="center"
            a11yLabel={c().since === null ? power() : whenHeard(power(), now() - (c().since ?? 0))}
          >
            <Small maxLines={1} tone={c().power === 'failed' ? 'danger' : 'muted'} testTag="power">
              {power()}
            </Small>
            <Timestamp
              visible={c().since !== null}
              at={c().since}
              style={far() ? 'dateTime' : 'time'}
              role="codeSmall"
              tone="muted"
            />
          </Row>
          <Text role="title" size={24} maxLines={2} tone={off() ? 'secondary' : 'default'} testTag="name">
            {c().name}
          </Text>
          <Small maxLines={2}>{aboutText(c(), props.sizes)}</Small>
          <Row gap={6} align="center" padding={[6, 0, 0, 0]}>
            <Show when={c().by}>{(by) => <Avatar name={by()} size={20} />}</Show>
            <Small weight={1} maxLines={2} testTag="whose">
              {whoseText(c())}
            </Small>
          </Row>
        </Column>
      </Row>
      <Show when={c().power === 'coming'}>
        <Steps step={c().step} />
      </Show>
      <Show when={c().failure}>
        {(text) => <Small tone="danger" testTag="failure" maxLines={4}>{`${text()}.`}</Small>}
      </Show>
      <Show when={c().power === 'on' && c().opens && c().ssh}>
        {(ssh) => (
          <Column gap={4}>
            <Row gap={8} align="center">
              <Text role="codeSmall" weight={1} maxLines={3} testTag="ssh" onPress={() => void copy(ssh())}>
                {ssh()}
              </Text>
              <IconButton testTag="copy" icon="copy" label="Copy the command" onPress={() => void copy(ssh())} />
            </Row>
            {/* Whether they gave one can't be read from here. */}
            <Small testTag="ssh-key">It asks for your SSH key at iii cloud.</Small>
          </Column>
        )}
      </Show>
      <Show when={props.can && c().turns}>
        <Show when={off()}>
          <Row gap={12} align="center">
            <Small weight={1}>{c().power === 'off' ? 'Its files are there.' : ''}</Small>
            <Button
              testTag={`on:${c().id}`}
              kind="primary"
              icon="power"
              loading={busy()}
              onPress={() => void turnOn(props.team, c())}
            >
              {c().power === 'failed' ? 'Turn it on again' : 'Turn on'}
            </Button>
          </Row>
        </Show>
        <Show when={c().power === 'on'}>
          <Row gap={12} align="center">
            <Small weight={1}>Turned off, what runs on it ends. Its files stay.</Small>
            <HoldButton
              testTag={`off:${c().id}`}
              kind="outline"
              icon="power"
              production={false}
              loading={busy()}
              what={[props.team, c()]}
              send={turnOff}
            >
              Turn off
            </HoldButton>
          </Row>
        </Show>
      </Show>
    </Card>
  )
}

/** The four things it waits for, one after the other: which is on its way is iii cloud's to say. */
const Steps = (props: { step: number | null }) => (
  <Column gap={8} testTag="steps">
    <For each={STEPS}>
      {(step, i) => {
        const at = () => (props.step === null ? null : props.step - i())
        return (
          <Row gap={10} align="center">
            <Show
              when={at() !== 0}
              fallback={<Icon name="loader-circle" tone="accent" size={16} a11yLabel="on its way" />}
            >
              <Icon
                name={(at() ?? -1) > 0 ? 'check' : 'circle'}
                tone={(at() ?? -1) > 0 ? 'success' : 'faint'}
                size={16}
                a11yLabel={(at() ?? -1) > 0 ? 'done' : 'to come'}
              />
            </Show>
            <Text role="small" tone={(at() ?? -1) >= 0 ? 'default' : 'muted'}>
              {STEP[step]}
            </Text>
          </Row>
        )
      }}
    </For>
  </Column>
)

// ── A new one ───────────────────────────────────────────────────────────────

export function NewComputerPage(props: { params: JsonObject }) {
  const world = useWorld()
  const me = usePage()
  const team = () => world.look().value?.teams.find((t) => t.id === props.params.team) ?? null
  return (
    <Page testTag="computer-new" title="A new computer" subtitle={team()?.name}>
      <Gate world={world} bare>
        <Show
          when={team()}
          fallback={<EmptyState testTag="no-team" icon="monitor" title="This team isn’t here any more" />}
        >
          {(t) => <Making team={t()} onDone={() => iii.nav.pop(me)} />}
        </Show>
      </Gate>
    </Page>
  )
}

function Making(props: { team: Team; onDone: () => void }) {
  const t = () => props.team
  const had = useRead<Computers>(() => computersAsk(t()))
  const sizes = useRead<Sizes>(() => sizesAsk(t()))
  const [typed, setTyped] = createSignal('')
  const [picked, setPicked] = createSignal<string | null>(null)
  const [disk, setDisk] = createSignal<number | null>(null)
  const [shared, setShared] = createSignal(false)
  const [failed, setFailed] = createSignal<string | null>(null)
  let here = true
  onCleanup(() => {
    here = false
  })
  const problem = () => nameProblem(typed(), had().value?.all ?? [], t().name)
  const full = () => {
    const [h, s] = [had().value, sizes().value]
    return (h && fullText(h, t().name)) || (s && noneText(s)) || null
  }
  const size = createMemo(() => {
    const s = sizes().value
    return s?.all.find((x) => x.size === (picked() ?? firstOf(s))) ?? null
  })
  const gib = () => disk() ?? sizes().value?.disk.first ?? 20
  const making = () => isBusy(createKey(t()))
  const make = async () => {
    const s = size()
    if (!s || s.no || !typed() || problem()) return
    setFailed(null)
    const tell = (came: Came<unknown> | null) => {
      if (came && !here) return void toast(came.says, came.is === 'done' ? 'success' : 'error')
      if (came?.is === 'done') return props.onDone()
      if (came) setFailed(came.says)
      if (came?.is === 'not_known') void came.later.then((x) => here && tell(x))
    }
    tell(await create(t(), { name: typed(), size: s.size, disk: gib(), shared: shared() }))
  }
  const can = useCanWrite()
  const phone = () => room() === 'phone'
  /** In reach while the keyboard is open for its name. */
  const Foot = () => (
    <>
      <Show when={!low()}>
        <Divider />
      </Show>
      <Column gap={8} padding={low() ? [0, 20, 24, 20] : [12, 20]} testTag="foot">
        <Show when={failed()}>
          {(text) => (
            <Text tone="danger" testTag="failed">
              {text()}
            </Text>
          )}
        </Show>
        <Row>
          <Button
            testTag="make"
            kind="primary"
            weight={phone() ? 1 : undefined}
            loading={making()}
            enabled={can() && iii.env.online && !!typed() && !problem() && !!size() && !size()?.no}
            onPress={() => void make()}
          >
            {typed() && !problem() ? `Make ${typed()}` : 'Make it'}
          </Button>
        </Row>
        <Small testTag="then" align={phone() ? 'center' : 'start'}>
          It starts by itself, and its files stay when it is off.
        </Small>
      </Column>
    </>
  )
  return (
    <Show
      when={sizes().value}
      fallback={
        <Show when={sizes().error} fallback={<Spinner padding={32} />}>
          {(e) => (
            <EmptyState
              testTag="no-sizes"
              icon="monitor"
              title={hasNone(e()) ? 'This iii cloud has no computers' : 'Couldn’t read what a new one may be'}
              description={hasNone(e()) ? 'It runs projects only.' : `${why(e())}.`}
              actions={
                <Button testTag="retry" small onPress={() => again((k) => k === `sizes ${t().id}`)}>
                  Try again
                </Button>
              }
            />
          )}
        </Show>
      }
    >
      {(s) => (
        <Show
          when={!full()}
          fallback={
            <EmptyState testTag="full" icon="monitor" title="There can’t be one more" description={full() ?? ''} />
          }
        >
          <Column weight={1}>
            <Footed foot={<Foot />} gap={24} padding={20}>
              <TextField
                testTag="name"
                role="title"
                value={typed()}
                placeholder="its-name"
                error={problem() ?? undefined}
                hint="Its address begins with it, and it never changes."
                autofocus
                autocorrect={false}
                keyboard="url"
                onChange={(text) => setTyped(nameOf(text))}
              />
              <Column gap={10}>
                <Heading title="ITS MEMORY" />
                <SizePicker sizes={s().all} picked={size()?.size ?? null} onPick={setPicked} />
                <Small testTag="size-said" tone={size()?.no ? 'warning' : 'muted'}>
                  {sizeSaid(size())}
                </Small>
              </Column>
              <Column gap={6}>
                <Heading title="ITS DISK" />
                <Slider
                  testTag="disk"
                  a11yLabel="Its disk"
                  min={s().disk.min}
                  max={s().disk.max}
                  step={10}
                  value={gib()}
                  label={`${gib()} GiB`}
                  onChange={setDisk}
                />
                <Small>It is chosen here and never changes.</Small>
              </Column>
              <Column gap={10}>
                <Heading title="WHO GOES IN" />
                <Choice
                  testTag="access"
                  options={['Only me', 'The whole team']}
                  selected={shared() ? 1 : 0}
                  onSelect={(i: number) => setShared(i === 1)}
                />
                <Small>
                  {shared()
                    ? 'Everybody who may change something in the team.'
                    : 'An owner or an admin can turn it off, and never goes in.'}
                </Small>
              </Column>
            </Footed>
          </Column>
        </Show>
      )}
    </Show>
  )
}
/** `4 GiB, and up to 4 CPUs.` */
const sizeSaid = (s: Size | null): string => {
  if (!s) return 'Pick one.'
  if (s.no) return `${s.name} can’t be had now. ${s.no}.`
  const cpu = s.cpu ? `, and up to ${s.cpu === 1 ? 'one CPU' : `${s.cpu} CPUs`}` : ''
  return `${s.memory} GiB${cpu}.${s.own ? ' It gets a machine of its own, which has to come first.' : ''}`
}

/** Three in a line of a phone, wide enough for `Medium` in twice the text. */
const plateWide = () => (room() === 'phone' ? Math.min(130, Math.floor((iii.env.width - 48) / 3)) : roomOf(0.5) + 64)

/** The sizes side by side, each as tall as its memory; the one picked is on. */
function SizePicker(props: { sizes: readonly Size[]; picked: string | null; onPick: (size: string) => void }) {
  return (
    <Row gap={8} wrap align="end" testTag="sizes">
      <Each of={props.sizes} id={(s) => s.size}>
        {(s) => (
          <Card
            testTag={`size:${s().size}`}
            width={plateWide()}
            padding={room() === 'phone' ? [14, 8] : undefined}
            gap={6}
            selected={props.picked === s().size}
            onPress={() => props.onPick(s().size)}
          >
            <Tower
              memory={s().memory}
              scale={0.5}
              power={props.picked === s().size ? 'on' : 'off'}
              label={s().no ? 'can’t be had now' : props.picked === s().size ? 'picked' : 'not picked'}
            />
            <Text role="smallStrong" maxLines={2} tone={s().no ? 'muted' : 'default'}>
              {s().name}
            </Text>
            <Small maxLines={1}>{`${s().memory} GiB`}</Small>
          </Card>
        )}
      </Each>
    </Row>
  )
}
