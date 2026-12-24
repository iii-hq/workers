/** What gave up on a wide window: a table to pick from, and the message under the cursor beside it, ready to fix. */

import {
  Button,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  DataGrid,
  Divider,
  EmptyState,
  type GridSort,
  IconButton,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { type Outcome, putBack, putBackAll, replace, throwAway, tryOne } from '../actions'
import { useAim } from '../aim'
import { Apart, Changes, createDraft, hasFields, Inside, letterLine, typedTooLong, Why } from '../letter'
import { troubled } from '../many'
import type { Letter } from '../model/api'
import { isExpired, titleText } from '../model/letters'
import { putBackAt, unheardText } from '../model/pace'
import { columnsOf, sorted, WHEN } from '../model/table'
import { count, grouped, whenText } from '../model/time'
import { usePicking } from '../picking'
import {
  allRead,
  anyOnes,
  clock,
  deadCount,
  deadOf,
  eachHere,
  isActing,
  lettersOf,
  now,
  overview,
  queueOf,
  readingOf,
  useLetters,
} from '../store'
import { hasKeyboard, Inset, NoQueue, panelWidth, Stale, Waiting } from '../ui'
import { Empty, NoneShown, NotCompared } from './gave-up'
import { callsOf } from './queue'

const PANEL = 388

export function TriagePage(props: { params: JsonObject }) {
  const [name, setName] = createSignal(String(props.params.queue ?? ''))
  const queue = () => queueOf(name())
  useLetters(() => [name()])
  const p = usePicking(name, typeof props.params.kind === 'string' ? props.params.kind : null)
  const [sort, setSort] = createSignal<GridSort>({ id: WHEN, dir: 'asc' })
  const [cursor, setCursor] = createSignal<string | null>(typeof props.params.id === 'string' ? props.params.id : null)
  const total = () => {
    const q = queue()
    return q ? deadCount(q) : 0
  }
  const columns = createMemo(() => columnsOf(lettersOf(name()), p.reading(), p.kind(), clock(), now()))
  const rows = createMemo(() => sorted(p.shown(), columns(), sort()))
  const source = createList<Letter>({ key: 'id' })
  createEffect(() => source.set(rows()))
  /** The odd one first: it is the one that needs a person. */
  const letter = () =>
    rows().find((l) => l.id === cursor()) ?? rows().find((l) => p.reading().odd.has(l.id)) ?? rows()[0]
  // It stays until the person moves on: another reading may put another one first.
  createEffect(() => {
    const id = letter()?.id
    if (id && id !== untrack(cursor)) setCursor(id)
  })
  /** Grows when the person goes to another message. */
  const [moves, setMoves] = createSignal(0)
  const go = (id: string | null) => {
    setMoves((n) => n + 1)
    setCursor(id)
  }
  /** The queues with something to go through, and this one. */
  const tabs = createMemo(() => {
    const all = troubled().map((q) => q.name)
    return all.includes(name()) ? all : [name(), ...all]
  })
  const change = (next: string) => {
    setName(next)
    go(null)
    p.setPicked(new Set<string>())
    p.setKind(null)
    p.setText('')
  }
  const step = (by: number, pickToo = false) => {
    const all = rows()
    const i = all.findIndex((l) => l.id === letter()?.id)
    const next = all[Math.max(0, Math.min(all.length - 1, i + by))]
    if (!next) return
    if (pickToo) p.setPicked(new Set([...p.picked(), ...(letter() ? [letter()?.id as string] : []), next.id]))
    go(next.id)
  }
  const keys = (id: string) => {
    if (id === 'down') step(1)
    else if (id === 'up') step(-1)
    else if (id === 'pick-down') step(1, true)
    else if (id === 'pick-up') step(-1, true)
    else if (id === 'pick' && letter()) p.toggle(letter()?.id as string, !p.picked().has(letter()?.id as string))
  }
  const good = () => p.shown().filter((l) => !isExpired(l, p.reading(), now()))
  const chosen = () => p.chosen()
  const aim = useAim({ letters: p.chosen, by: p.by })
  const free = () => iii.env.online && !isActing(name()) && !p.looking() && aim().ready
  /** The picked ones that are not like the others, which "all that haven't expired" takes too. */
  const oddOnes = () => chosen().filter((l) => p.reading().odd.has(l.id))
  const nextOdd = () => {
    const all = oddOnes()
    return all[(all.findIndex((l) => l.id === letter()?.id) + 1) % all.length]
  }
  const behind = () => {
    const q = queue()
    if (!q || q.waiting === null) return ''
    const at = putBackAt(q, chosen().length, now())
    const many = chosen().length > 1
    if (q.unheard) return unheardText(q)
    if (!q.waiting) return `Nothing waits: ${many ? 'they are' : 'it is'} next.`
    const line = `${many ? 'They' : 'It'} would go behind the ${grouped(q.waiting)} that wait.`
    return at === null
      ? line
      : `${line} ${many ? 'The last leaves' : 'It leaves'} at about ${whenText(clock(), at, now())}.`
  }
  const subtitle = () => {
    const calls = callsOf(name())
    return [name(), calls ? `calls ${calls}` : queue()?.rules ? null : 'a topic'].filter(Boolean).join(' · ')
  }
  return (
    <Page
      title="Gave up"
      subtitle={subtitle()}
      shortcuts={[
        { id: 'down', keys: 'arrowdown', label: 'Next message' },
        { id: 'up', keys: 'arrowup', label: 'Message before' },
        { id: 'pick', keys: 'space', label: 'Pick this message' },
        { id: 'pick-down', keys: 'shift+arrowdown', label: 'Pick and go down' },
        { id: 'pick-up', keys: 'shift+arrowup', label: 'Pick and go up' },
      ]}
      onShortcut={keys}
      actions={
        <Row gap={12} align="center">
          <Segmented
            testTag="queues"
            visible={tabs().length > 1}
            options={tabs().map((t) => {
              const q = queueOf(t)
              return `${t} ${q ? grouped(deadCount(q)) : 0}`
            })}
            selected={tabs().indexOf(name())}
            onSelect={(i) => change(tabs()[i])}
          />
          <TextField
            testTag="search-field"
            width={240}
            clearable
            autocorrect={false}
            leadingIcon="search"
            placeholder="Anything inside"
            value={p.text()}
            onChange={p.setText}
          />
        </Row>
      }
    >
      <Show when={queue() || !overview()} fallback={<NoQueue name={name()} />}>
        <Show when={deadOf(name()) || (overview() && total() === 0)} fallback={<Waiting />}>
          <Row weight={1} align="stretch">
            <Column weight={1}>
              <Column padding={[8, 16, 0, 16]}>
                <Stale />
                {/* The table's own mark of the filter is on the kinds that are left. */}
                <Row visible={p.kind() !== null && !p.reading().kinds.some((k) => k.value === p.kind())}>
                  <Chip testTag="kind-left" selected onPress={() => p.setKind(null)}>
                    {`${p.kind()} ${p.shown().length}`}
                  </Chip>
                </Row>
                <NotCompared picking={p} />
                <Text role="small" tone="muted" visible={!!p.partly() && p.shown().length > 0} testTag="searched-part">
                  {p.partly() ?? ''}
                </Text>
              </Column>
              <DataGrid
                testTag="letters"
                weight={1}
                source={source}
                columns={columns()}
                sort={sort()}
                checked={[...p.picked()]}
                selected={letter()?.id}
                onCheck={(all) => p.setPicked(new Set(all.map(String)))}
                onSelect={(id) => go(String(id))}
                onSort={(id) => setSort({ id, dir: sort().id === id && sort().dir !== 'desc' ? 'desc' : 'asc' })}
                onFilter={(id, value) => {
                  if (id === p.reading().kind) p.setKind(p.kind() === value ? null : String(value))
                }}
                empty={
                  <Show when={lettersOf(name()).length === 0} fallback={<NoneShown queue={name()} picking={p} />}>
                    <Empty queue={name()} />
                  </Show>
                }
              />
              <Divider />
              <Row gap={8} align="center" padding={[10, 16]} testTag="triage-footer">
                <Show
                  when={p.onPicks()}
                  fallback={
                    <>
                      <Text role="strong" testTag="footer-count">
                        {p.shown().length === total()
                          ? count(total(), 'message')
                          : `${p.shown().length} of ${count(total(), 'message')}`}
                      </Text>
                      <Text role="small" tone="muted" weight={1} maxLines={1} testTag="footer-part">
                        {allRead(queue() ?? ({ name: name(), dead: 0 } as never))
                          ? hasKeyboard()
                            ? '↑ ↓ move · Space picks · Shift ↓ picks as you go'
                            : ''
                          : anyOnes(queue())
                            ? 'The others show as these leave'
                            : lettersOf(name()).length
                              ? `The first ${lettersOf(name()).length} are here`
                              : ''}
                      </Text>
                      <Show
                        when={queue() && !eachHere(queue() as never)}
                        fallback={
                          <Button
                            testTag="pick-good"
                            kind="outline"
                            small
                            visible={good().length > 0}
                            onPress={() => p.setPicked(new Set(good().map((l) => l.id)))}
                          >
                            {good().length === p.shown().length
                              ? `Pick all ${good().length}`
                              : `Pick the ${good().length} that ${good().length === 1 ? 'hasn’t' : 'haven’t'} expired`}
                          </Button>
                        }
                      >
                        <Button
                          testTag="back-all"
                          kind="outline"
                          small
                          enabled={free()}
                          onPress={() => void putBackAll(name(), total())}
                        >
                          {`Put back all ${grouped(total())}`}
                        </Button>
                      </Show>
                    </>
                  }
                >
                  <Column weight={1}>
                    <Row gap={8} align="center">
                      <Text role="strong" testTag="footer-count">
                        {chosen().length ? `${chosen().length} picked` : 'The ones you picked left'}
                      </Text>
                      <Show when={oddOnes().length > 0}>
                        <Show
                          when={nextOdd().id !== letter()?.id}
                          fallback={
                            <Text role="small" tone="attention" maxLines={1} testTag="footer-odd-beside">
                              The one beside isn’t like the others
                            </Text>
                          }
                        >
                          <Text
                            role="small"
                            tone="attention"
                            maxLines={1}
                            testTag="footer-odd"
                            onPress={() => go(nextOdd().id)}
                          >
                            {`${oddOnes().length} ${oddOnes().length === 1 ? 'isn’t' : 'aren’t'} like the others`}
                          </Text>
                        </Show>
                      </Show>
                    </Row>
                    <Text role="small" tone="muted" maxLines={1} visible={chosen().length > 0} testTag="footer-behind">
                      {behind()}
                    </Text>
                  </Column>
                  <Button testTag="pick-none" kind="ghost" small onPress={() => p.setPicked(new Set<string>())}>
                    Pick none
                  </Button>
                  <Button
                    testTag="throw"
                    kind="outline"
                    small
                    visible={aim().letters.length > 0}
                    enabled={free()}
                    onPress={() => {
                      const { letters } = aim()
                      if (!free()) return
                      void throwAway(name(), letters, { name: letters[0] && titleText(letters[0], p.reading()) })
                    }}
                  >
                    {`Throw away ${aim().letters.length}`}
                  </Button>
                  <Button
                    testTag="put-back"
                    kind="primary"
                    small
                    visible={aim().letters.length > 0}
                    enabled={free()}
                    onPress={() => free() && void putBack(name(), aim().letters)}
                  >
                    {`Put back ${aim().letters.length}`}
                  </Button>
                </Show>
              </Row>
            </Column>
            <Divider vertical />
            <Scroll width={panelWidth(PANEL)} gap={16} padding={[16, 0, 32, 0]} testTag="triage-panel">
              <Show
                when={letter()}
                fallback={
                  <EmptyState
                    testTag="pick-one"
                    icon="inbox"
                    title="Pick a message"
                    description="What is inside shows here."
                  />
                }
              >
                {(l) => <Beside queue={name()} letter={l()} moves={moves()} />}
              </Show>
            </Scroll>
          </Row>
        </Show>
      </Show>
    </Page>
  )
}

/** The message under the cursor: the same as its own page, in a column, with its fields open to change. */
function Beside(props: { queue: string; letter: Letter; moves: number }) {
  const draft = createDraft(props.queue, () => props.letter)
  const [busy, setBusy] = createSignal(false)
  const canFix = () =>
    overview()?.can.replace === true && !(props.letter.calls && !queueOf(props.queue)?.rules) && hasFields(props.letter)
  // The next one takes its place when it leaves, and the finger was on its way to the one before.
  const aim = useAim({
    letters: () => [props.letter],
    what: () => props.letter.id,
    by: () => [props.queue, props.moves],
  })
  const free = () => iii.env.online && !busy() && !isActing(props.queue) && aim().ready
  const go = async (act: () => Promise<Outcome>, said?: string) => {
    if (!free()) return
    setBusy(true)
    if ((await act()) === 'done' && said) iii.ui.toast(said, 'success')
    setBusy(false)
  }
  const title = () => titleText(props.letter, readingOf(props.queue))
  const back = () =>
    draft.changes().length
      ? go(() => replace(props.queue, props.letter, draft.data(), draft.changes()), 'Fixed, and back in line')
      : go(() => tryOne(props.queue, props.letter), `${title()} is back in line`)
  return (
    <>
      <Inset>
        <Column gap={2}>
          <Text role="title" testTag="beside-title">
            {draft.title()}
          </Text>
          <Text role="small" tone="muted">
            {letterLine(props.queue, props.letter)}
          </Text>
        </Column>
        <Row gap={8}>
          <Button
            testTag="beside-back"
            kind="primary"
            weight={1}
            loading={busy()}
            enabled={free() && !typedTooLong(draft).length}
            onPress={() => void back()}
          >
            {draft.changes().length ? 'Put back fixed' : 'Put back'}
          </Button>
          <Show
            when={!draft.changes().length}
            fallback={
              <Button testTag="beside-discard" kind="outline" onPress={draft.reset}>
                Discard
              </Button>
            }
          >
            <IconButton
              testTag="beside-throw"
              icon="trash-2"
              label="Throw away"
              tone="danger"
              enabled={free()}
              onPress={() => void go(() => throwAway(props.queue, [props.letter], { name: title() }))}
            />
          </Show>
        </Row>
        <Apart draft={draft} />
      </Inset>
      <Show when={draft.changes().length}>
        <Changes draft={draft} />
      </Show>
      <Inset>
        <Inside
          draft={draft}
          editable={canFix()}
          ready={() => aim().ready}
          title={canFix() && panelWidth(PANEL) === PANEL ? 'WHAT IS INSIDE, TYPE TO FIX IT' : 'WHAT IS INSIDE'}
        />
        <Divider />
        <Why letter={props.letter} small />
      </Inset>
    </>
  )
}
