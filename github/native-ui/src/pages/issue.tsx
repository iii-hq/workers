/** An issue (G13): what it says, who has it, when it goes out, what closes it and what was said. */

import {
  type Accessor,
  Badge,
  Button,
  Checkbox,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  iii,
  ListRow,
  Row,
  Scroll,
  Sheet,
  Show,
  StatusDot,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import {
  closeIssue,
  copy,
  giveToAgent,
  type MenuItem,
  open,
  reopen,
  setAssignees,
  setLabels,
  setMilestone,
  whole,
} from '../actions'
import { Body } from '../body'
import { type Card, type Choices, type Item, keyOf, type Milestone, type Person, type Tie } from '../model/api'
import { hueOf, isMe, kindIcon, listed, nameOf, same, whoOf, why } from '../model/say'
import { choicesSlot, pendingSlot, type Reading, useSlot, useWords } from '../store'
import { Act, Section, useHere, Waiting, Who } from '../ui'
import { Answer, comments, Talk } from './shared'

type Which = '' | 'labels' | 'who' | 'when' | 'close'

export const stateText = (c: Card): string =>
  c.state === 'OPEN'
    ? 'Open'
    : c.reason === 'NOT_PLANNED'
      ? 'Closed, not planned'
      : c.reason === 'DUPLICATE'
        ? 'Closed, a duplicate'
        : 'Closed, done'

export function IssueView(props: { item: Item; reading: Reading<Item>; bare?: boolean }) {
  return (
    <Scroll weight={1} testTag="issue">
      <Column gap={18} padding={16}>
        <IssueHead item={props.item} bare={props.bare} />
        <Body
          text={props.item.body}
          at={props.item.card}
          on={props.item.card.url}
          cut={props.item.cut}
          empty="It has no description."
        />
        <Section title={comments(props.item)} aside="oldest first" testTag="comments">
          <Column padding={[8, 0]}>
            <Talk item={props.item} at={props.item.card} />
          </Column>
        </Section>
      </Column>
    </Scroll>
  )
}

export function IssueHead(props: { item: Item; bare?: boolean }) {
  const [sheet, setSheet] = createSignal<Which>('')
  const card = () => props.item.card
  const may = () => props.item.can.triage
  const pick = (w: Which) => (may() ? () => setSheet(w) : undefined)
  return (
    <Column gap={14}>
      <Row gap={10} align="center">
        <Badge testTag="state" text={stateText(card())} variant={card().state === 'OPEN' ? 'ok' : 'default'} />
        <Text tone="muted" maxLines={1}>
          {nameOf(card().author)}
        </Text>
        <Timestamp at={card().created} style="relative" tone="muted" />
      </Row>
      <Text testTag="title" role="title" size={24} selectable>
        {card().title}
      </Text>
      <Row gap={8} wrap>
        <For each={card().labels}>
          {(l) => (
            <Chip hue={hueOf(l.color)} onPress={pick('labels')}>
              {l.name}
            </Chip>
          )}
        </For>
        <Chip testTag="add-label" icon="plus" visible={may()} onPress={() => setSheet('labels')}>
          Label
        </Chip>
      </Row>
      <Show when={!props.bare}>
        <IssueFacts item={props.item} pick={pick} />
      </Show>
      <IssueSheets testTag="issue-sheet" item={props.item} which={sheet()} onClose={() => setSheet('')} />
    </Column>
  )
}

/** Who has it, when it goes out and what closes it, each a touch from being changed. */
function IssueFacts(props: { item: Item; pick: (w: Which) => (() => void) | undefined }) {
  const card = () => props.item.card
  const me = () => props.item.viewer
  const may = () => props.item.can.triage
  const has = () => {
    const names = card().assignees.map((p) => whoOf(p, me()))
    if (!names.length) return 'Nobody has it'
    const own = names.includes('You')
    const said = listed([...names.filter((n) => n === 'You'), ...names.filter((n) => n !== 'You')])
    return `${said} ${names.length > 1 || own ? 'have' : 'has'} it`
  }
  return (
    <Column>
      <Divider />
      <ListRow
        testTag="who"
        title={has()}
        padding={[4, 0]}
        chevron={may()}
        leading={
          <Show when={card().assignees[0]} fallback={<Icon name="user-round" size={18} tone="muted" />}>
            {(p: Accessor<Person>) => <Who who={p()} size={24} />}
          </Show>
        }
        onPress={props.pick('who')}
      />
      <Divider />
      <ListRow
        testTag="when"
        title={card().milestone ?? 'No release yet'}
        subtitle={milestoneText(props.item.milestone)}
        padding={[4, 0]}
        tone={card().milestone ? 'default' : 'muted'}
        chevron={may()}
        leading={<Icon name="milestone" size={18} tone="muted" />}
        onPress={props.pick('when')}
      />
      <Divider />
      <For each={props.item.ties}>{(t) => <Closer tie={t} me={me()} />}</For>
    </Column>
  )
}

/** The same on a wide page, beside the text, with the ways to close it. */
export function IssueSide(props: { item: Item }) {
  const [sheet, setSheet] = createSignal<Which>('')
  const card = () => props.item.card
  const isOpen = () => card().state === 'OPEN'
  return (
    <Column gap={16}>
      <Column gap={8}>
        <Badge testTag="state" text={stateText(card())} variant={isOpen() ? 'ok' : 'default'} alignSelf="start" />
        <Row gap={8} visible={isOpen() && props.item.can.close}>
          <Act testTag="close" weight={1} kind="outline" onPress={() => setSheet('close')}>
            Close it
          </Act>
        </Row>
        <Act
          testTag="reopen"
          width={-1}
          kind="outline"
          visible={!isOpen() && props.item.can.reopen}
          onPress={() => void reopen(card())}
        >
          Open again
        </Act>
        <Act
          testTag="to-agent"
          width={-1}
          kind="outline"
          icon="bot"
          visible={isOpen() && !props.item.ties.length}
          onPress={() => void giveToAgent(card(), props.item.body)}
        >
          Give it to an agent
        </Act>
      </Column>
      <IssueFacts item={props.item} pick={(w) => (props.item.can.triage ? () => setSheet(w) : undefined)} />
      <IssueSheets testTag="issue-sheet" item={props.item} which={sheet()} onClose={() => setSheet('')} />
    </Column>
  )
}

export const milestoneText = (m: Milestone | null): string | undefined =>
  m ? `${m.closed} of ${m.open + m.closed} are in` : undefined

/** The pull request that closes it, with how it stands when a list already says it. */
function Closer(props: { tie: Tie; me: Person }) {
  const known = createMemo(() =>
    pendingSlot()
      .value()
      ?.repos.flatMap((r) => r.items)
      .find((c) => c.number === props.tie.number && same(c.repo, props.tie.repo)),
  )
  const line = () => {
    const c = known()
    const how = c ? `. ${why(c, props.me).text}` : props.tie.state === 'MERGED' ? '. Merged' : ''
    return props.tie.kind === 'pr' ? `#${props.tie.number} closes this${how}` : `#${props.tie.number}`
  }
  return (
    <>
      <ListRow
        testTag={`tie-${props.tie.number}`}
        title={props.tie.title}
        subtitle={line()}
        padding={[4, 0]}
        chevron
        leading={
          <Icon
            name={kindIcon(props.tie.kind)}
            size={18}
            tone={known() ? toneOf(known() as Card, props.me) : 'muted'}
          />
        }
        onPress={() => open(props.tie)}
      />
      <Divider />
    </>
  )
}
const toneOf = (c: Card, me: Person) => {
  const { tone } = why(c, me)
  return tone === 'default' ? 'muted' : tone
}

/** The field, and Close beside it while nothing is written. */
export function IssueFooter(props: { item: Item }) {
  const [closing, setClosing] = createSignal(false)
  const isOpen = () => props.item.card.state === 'OPEN'
  return (
    <Column padding={[12, 16]} testTag="answers">
      <Answer
        item={props.item}
        idle={
          <Act
            testTag={isOpen() ? 'close' : 'reopen'}
            kind="outline"
            visible={isOpen() ? props.item.can.close : props.item.can.reopen}
            onPress={() => (isOpen() ? setClosing(true) : void reopen(props.item.card))}
          >
            {isOpen() ? 'Close' : 'Open again'}
          </Act>
        }
      />
      <IssueSheets
        testTag="close-sheet"
        item={props.item}
        which={closing() ? 'close' : ''}
        onClose={() => setClosing(false)}
      />
    </Column>
  )
}

function IssueSheets(props: { item: Item; which: Which; testTag: string; onClose: () => void }) {
  const title = () =>
    ({
      '': undefined,
      labels: 'Labels',
      who: 'Who has it',
      when: 'When it goes out',
      close: `Close ${whole(props.item.card)}`,
    })[props.which]
  return (
    <Sheet testTag={props.testTag} open={props.which !== ''} title={title()} onDismiss={props.onClose}>
      <Show when={props.which === 'labels'}>
        <PickLabels item={props.item} onDone={props.onClose} />
      </Show>
      <Show when={props.which === 'who'}>
        <PickWho item={props.item} onDone={props.onClose} />
      </Show>
      <Show when={props.which === 'when'}>
        <PickWhen item={props.item} onDone={props.onClose} />
      </Show>
      <Show when={props.which === 'close'}>
        <CloseIt item={props.item} onDone={props.onClose} />
      </Show>
    </Sheet>
  )
}

/** A long list gets a field that narrows it. */
export function Narrow(props: { many: number; value: string; set: (v: string) => void; placeholder: string }) {
  return (
    <TextField
      visible={props.many > 8}
      leadingIcon="search"
      placeholder={props.placeholder}
      value={props.value}
      clearable
      autocorrect={false}
      onChange={props.set}
    />
  )
}

export function LabelChecks(props: { choices: Choices; on: readonly string[]; flip: (name: string) => void }) {
  const [find, setFind] = createSignal('')
  const shown = () => {
    const q = find().trim().toLowerCase()
    const all = props.choices.labels
    return (q ? all.filter((l) => l.name.toLowerCase().includes(q)) : all).slice(0, 60)
  }
  return (
    <Column gap={8}>
      <Narrow many={props.choices.labels.length} value={find()} set={setFind} placeholder="A label" />
      <Column>
        <For each={shown()}>
          {(l) => (
            <Row gap={10} align="center" padding={[6, 0]}>
              <Checkbox
                testTag={`label-${l.name}`}
                weight={1}
                checked={props.on.includes(l.name)}
                text={l.name}
                onChange={() => props.flip(l.name)}
              />
              <StatusDot hue={hueOf(l.color)} />
            </Row>
          )}
        </For>
      </Column>
    </Column>
  )
}

const flipIn = (all: readonly string[], one: string) =>
  all.includes(one) ? all.filter((x) => x !== one) : [...all, one]

function PickLabels(props: { item: Item; onDone: () => void }) {
  const card = () => props.item.card
  const choices = useSlot(() => choicesSlot(card().repo))
  const before = card().labels.map((l) => l.name)
  const [on, setOn] = createSignal<string[]>(before)
  return (
    <Picker
      of={choices}
      done={() => {
        props.onDone()
        void setLabels(card(), before, on())
      }}
    >
      {(c) => <LabelChecks choices={c()} on={on()} flip={(n) => setOn(flipIn(on(), n))} />}
    </Picker>
  )
}

function PickWho(props: { item: Item; onDone: () => void }) {
  const card = () => props.item.card
  const me = () => props.item.viewer
  const choices = useSlot(() => choicesSlot(card().repo))
  const before = card().assignees.map((p) => p.login)
  const [on, setOn] = createSignal(before)
  const [find, setFind] = createSignal('')
  const people = () => {
    const all = [...card().assignees, ...(choices.value()?.people ?? [])]
    const once = all.filter((p, i) => all.findIndex((q) => same(q.login, p.login)) === i)
    return [...once.filter((p) => isMe(p, me())), ...once.filter((p) => !isMe(p, me()))]
  }
  const shown = () => {
    const q = find().trim().toLowerCase()
    return people()
      .filter((p) => !q || `${p.login} ${p.name ?? ''}`.toLowerCase().includes(q))
      .slice(0, 60)
  }
  const done = () => {
    props.onDone()
    void setAssignees(
      card(),
      before,
      people().filter((p) => on().includes(p.login)),
      me(),
    )
  }
  return (
    <Picker of={choices} done={done}>
      {() => (
        <Column gap={8}>
          <Narrow many={people().length} value={find()} set={setFind} placeholder="A name" />
          <Column>
            <For each={shown()}>
              {(p) => (
                <Row gap={10} align="center" padding={[6, 0]}>
                  <Who who={p} />
                  <Checkbox
                    testTag={`who-${p.login}`}
                    weight={1}
                    checked={on().includes(p.login)}
                    text={whoOf(p, me())}
                    onChange={() => setOn(flipIn(on(), p.login))}
                  />
                </Row>
              )}
            </For>
          </Column>
        </Column>
      )}
    </Picker>
  )
}

function Picker(props: {
  of: Reading<Choices>
  done: () => void
  children: (c: Accessor<Choices>) => import('@iii-dev/native-ui').JSX.Element
}) {
  return (
    <Show when={props.of.value()} fallback={<Waiting of={props.of} />}>
      {(c: Accessor<Choices>) => (
        <Column gap={14} padding={[0, 0, 16, 0]}>
          {props.children(c)}
          <Button testTag="picked" kind="primary" onPress={props.done}>
            Done
          </Button>
        </Column>
      )}
    </Show>
  )
}

function PickWhen(props: { item: Item; onDone: () => void }) {
  const card = () => props.item.card
  const choices = useSlot(() => choicesSlot(card().repo))
  const pick = (title: string | null) => {
    props.onDone()
    void setMilestone(card(), title)
  }
  return (
    <Show when={choices.value()} fallback={<Waiting of={choices} />}>
      {(c: Accessor<Choices>) => (
        <Column padding={[0, 0, 16, 0]}>
          <For each={c().milestones}>
            {(m) => (
              <ListRow
                testTag={`when-${m.title}`}
                title={m.title}
                subtitle={milestoneText(m)}
                selected={card().milestone === m.title}
                trailing={<Timestamp at={m.due} style="date" role="small" tone="muted" />}
                onPress={() => pick(m.title)}
              />
            )}
          </For>
          <ListRow
            testTag="when-none"
            title="No release yet"
            subtitle="It waits in the list"
            selected={card().milestone === null}
            onPress={() => pick(null)}
          />
        </Column>
      )}
    </Show>
  )
}

const REASONS = [
  ['completed', 'Done', 'It is solved, or it was already.'],
  ['not-planned', 'Not planned', 'We will not do it, or it is not ours.'],
] as const

function CloseIt(props: { item: Item; onDone: () => void }) {
  const [reason, setReason] = createSignal<'completed' | 'not-planned'>('completed')
  const [said, setSaid, send] = useWords(props.item.card.repo, `close ${keyOf(props.item.card)}`)
  const [busy, setBusy] = createSignal(false)
  const closer = () => props.item.ties.find((t) => t.kind === 'pr' && t.state === 'OPEN')
  const here = useHere()
  const go = async () => {
    setBusy(true)
    const ok = await send((text) => closeIssue(props.item.card, reason(), text))
    setBusy(false)
    if (ok && here()) props.onDone()
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <Text testTag="closes-itself" tone="muted" visible={!!closer()}>
        {`When #${closer()?.number} goes in, it closes this by itself.`}
      </Text>
      <Column>
        <For each={REASONS}>
          {([id, name, about]) => (
            <ListRow
              testTag={`reason-${id}`}
              title={name}
              subtitle={about}
              selected={reason() === id}
              leading={<Checkbox text="" a11yLabel={name} checked={reason() === id} onChange={() => setReason(id)} />}
              onPress={() => setReason(id)}
            />
          )}
        </For>
      </Column>
      <TextField testTag="last-words" placeholder="A last comment, if you want" value={said()} onChange={setSaid} />
      <Row gap={10}>
        <Button weight={1} kind="outline" onPress={props.onDone}>
          Leave it open
        </Button>
        <Act testTag="close-go" weight={1} kind="primary" loading={busy()} onPress={() => void go()}>
          Close issue
        </Act>
      </Row>
    </Column>
  )
}

export const issueMenu = (item: Item, reload: () => unknown): MenuItem[] => [
  ['Give it to an agent', 'bot', () => giveToAgent(item.card, item.body)],
  ['Copy the link', 'link', () => copy(item.card.url, 'The link is')],
  ['Open on GitHub', 'external-link', () => iii.openUrl(item.card.url)],
  ['Read it again', 'refresh-cw', reload],
]
