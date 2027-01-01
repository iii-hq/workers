/**
 * What the Chat shows where a schedule was made or changed: what runs, how often, when it runs next, and the runs of
 * its day as an i each. Pause and Resume are there, since they take nothing away. Several of one answer are a list.
 */

import {
  Band,
  Button,
  Column,
  Crew,
  createEffect,
  createMemo,
  createSignal,
  defineMessage,
  For,
  Head,
  iii,
  ListRow,
  on,
  onCleanup,
  Row,
  Show,
  Text,
  useMessage,
} from '@iii-dev/native-ui'
import { obj, readFires, readRunEvent, readSchedule, type Schedule, type Window } from './model/api'
import { nextOf } from './model/fires'
import { HOUR, SECOND, UTC } from './model/time'
import { around, latest, lineOf, standsOf, titleOf, toldBy, words } from './model/told'
import { codeOf, isDense, nameOf, why } from './model/words'
import { FN, read, toast } from './store'

const WIDE = 420
const ROWS = 6
/** The second click of a double one comes by then. As long as a card of the app's own waits once it changed. */
const AGAIN_BY = 700
const open = (id: string) => void iii.nav.push('schedule', { id })

/** One schedule: as the call said, then as the worker has it now. */
function One(props: { told: Schedule; width: number }) {
  const id = props.told.id
  const [schedule, setSchedule] = createSignal(props.told)
  const [day, setDay] = createSignal<Window | null>(null)
  const [gone, setGone] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  const [now, setNow] = createSignal(Date.now())
  let turn = 0
  const load = async () => {
    const me = ++turn
    try {
      const s = readSchedule(obj(await read(FN.get, { id }))?.schedule)
      if (!s || me !== turn) return
      const at = Date.now()
      const { from, to } = around(s, at)
      const fires = s.enabled && !isDense(s) ? readFires(await read(FN.fires, { from, to, ids: [id] }), from, to) : null
      if (me !== turn) return
      setNow(at)
      setSchedule(s)
      setDay(fires)
      setGone(false)
    } catch (e) {
      // Nobody answers: what is on screen was true of then.
      if (me === turn && codeOf(e) === 'SCHEDULE_NOT_FOUND') setGone(true)
    }
  }
  let soon: ReturnType<typeof setTimeout> | undefined
  /** Several events come together, and one that runs all the time has one each second. */
  const again = () => {
    soon ??= setTimeout(
      () => {
        soon = undefined
        load()
      },
      isDense(schedule()) ? 30 * SECOND : 300,
    )
  }
  const changed = iii.on(FN.onChanged, {}, again)
  const ran = iii.on(FN.onRun, {}, (e) => {
    if (readRunEvent(e)?.scheduleId === id) again()
  })
  onCleanup(() => {
    turn++
    clearTimeout(soon)
    changed()
    ran()
  })
  Promise.allSettled([changed.ready, ran.ready]).then(load)

  const fires = () => day()?.fires.get(id)
  const clock = () => day()?.clock ?? UTC
  // Its next time comes: what was to come has been.
  createEffect(() => {
    const next = nextOf(schedule(), fires(), now())
    if (next === null || isDense(schedule())) return
    const timer = setTimeout(load, Math.min(HOUR, Math.max(SECOND, next - Date.now() + SECOND)))
    onCleanup(() => clearTimeout(timer))
  })

  const wide = () => props.width >= WIDE
  const line = createMemo(() => (gone() ? null : lineOf(schedule(), fires(), clock(), now(), wide() ? 8 : 5)))
  // Pause is Resume now, or back, by this button or by somebody else: where one was takes no press of the other yet.
  const [rests, setRests] = createSignal(false)
  let rested: ReturnType<typeof setTimeout> | undefined
  const enabled = createMemo(() => schedule().enabled)
  createEffect(
    on(
      enabled,
      () => {
        setRests(true)
        clearTimeout(rested)
        rested = setTimeout(() => setRests(false), AGAIN_BY)
      },
      { defer: true },
    ),
  )
  onCleanup(() => clearTimeout(rested))
  const waits = () => busy() || rests()
  const flip = async () => {
    const s = schedule()
    if (waits()) return
    setBusy(true)
    try {
      await iii.call(s.enabled ? FN.pause : FN.resume, { id })
    } catch (e) {
      toast(`Couldn’t ${s.enabled ? 'pause' : 'resume'} ${nameOf(s)}: ${why(e)}`, 'error')
    }
    await load()
    setBusy(false)
  }
  return (
    <Band>
      <Head testTag="head">
        <Show when={!gone()}>
          <Row gap={8}>
            <Button small testTag="open" onPress={() => open(id)}>
              Open
            </Button>
            <Show when={!schedule().broken}>
              <Button small kind="primary" loading={waits()} testTag="flip" onPress={flip}>
                {schedule().enabled ? 'Pause' : 'Resume'}
              </Button>
            </Show>
          </Row>
        </Show>
      </Head>
      <Column padding={[0, 14, 16, 14]} gap={14}>
        <Column gap={4}>
          <Text role="title" maxLines={3} testTag="title">
            {titleOf(schedule(), clock(), now())}
          </Text>
          <Text maxLines={2} testTag="stands">
            {gone() ? 'Deleted' : standsOf(schedule(), fires(), clock(), now())}
          </Text>
        </Column>
        <Show when={line()}>
          {(l) => <Crew label="Its runs" items={l().items} axis={l().axis} size={l().axis ? 20 : 24} testTag="runs" />}
        </Show>
      </Column>
    </Band>
  )
}

export const schedule = defineMessage({
  id: 'schedule',
  of: [FN.create, FN.update, FN.pause, FN.resume, FN.skip],
  reads: [FN.get, FN.fires],
  params: toldBy,
  text: words,
  view: () => {
    const m = useMessage<typeof schedule>()
    const schedules = createMemo(() => latest(m.items()))
    return (
      <Show when={schedules().length > 1} fallback={<One told={schedules()[0]} width={m.width()} />}>
        <Column gap={0} padding={[0, 0, 6, 0]}>
          <Head code={`${schedules().length} schedules`} />
          <For each={schedules().slice(0, ROWS)}>
            {(s) => (
              <ListRow
                title={titleOf(s, UTC, 0)}
                subtitle={s.enabled ? undefined : 'Paused'}
                onPress={() => open(s.id)}
              />
            )}
          </For>
          <Show when={schedules().length > ROWS}>
            <Text role="small" tone="muted" padding={[6, 14, 8, 14]}>
              {`And ${schedules().length - ROWS} more`}
            </Text>
          </Show>
        </Column>
      </Show>
    )
  },
})
