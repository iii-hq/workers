/** Out of draft: who looks at it, and whether it goes in by itself after that. */

import { Checkbox, Column, createMemo, createSignal, For, ListRow, Show, Text } from '@iii-dev/native-ui'
import { merge, takeOut } from '../actions'
import type { Item, Person, Problem, Pull, PullFacts } from '../model/api'
import { failureText, listed, nameOf, same, waySay, whoOf } from '../model/say'
import { Moved, type Seen } from '../seen'
import { choicesSlot, useSlot } from '../store'
import { Act, useHere, Who } from '../ui'
import { flipIn, Narrow } from './issue'

/** Why GitHub thinks of somebody, '' when it doesn't say. */
const because = (s: { wrote: boolean; reviewed: boolean }): string =>
  s.wrote || s.reviewed
    ? `${s.wrote ? (s.reviewed ? 'Wrote and reviewed' : 'Wrote') : 'Reviewed'} some of this before`
    : ''

/** `onSent` hears what became of it, `onDone` that the sheet is to go. */
export function ReadyIt(props: { item: Item; seen: Seen; onDone: () => void; onSent?: (what: string) => void }) {
  const card = () => props.item.card
  const pull = () => props.item.pull as Pull
  const asked = () => (card().pr as PullFacts).waitsFor
  const choices = useSlot(() => choicesSlot(card().repo, card().number))
  const people = createMemo(() => {
    const c = choices.value()
    const all = [
      ...(c?.suggested ?? []).map((s) => ({ who: s.who, reason: because(s), first: true })),
      ...(c?.people ?? []).map((who) => ({ who, reason: '', first: false })),
    ]
    const not = [card().author, ...asked()]
    return all.filter(
      ({ who }, i) =>
        !not.some((p) => same(p.login, who.login)) && all.findIndex((x) => same(x.who.login, who.login)) === i,
    )
  })
  // Whom GitHub names first is asked, unless the person says otherwise.
  const [on, setOn] = createSignal<string[] | null>(null)
  const picked = () => {
    const first = people().filter((p) => p.first)
    return on() ?? first.slice(0, 1).map((p) => p.who.login)
  }
  const chosen = (): Person[] =>
    people()
      .map((p) => p.who)
      .filter((p) => picked().includes(p.login))
  const [find, setFind] = createSignal('')
  const shown = () => {
    const q = find().trim().toLowerCase()
    return people()
      .filter(({ who }) => !q || `${who.login} ${who.name ?? ''}`.toLowerCase().includes(q))
      .slice(0, 60)
  }
  const allows = () => props.item.can.autoMerge && !card().pr?.conflicts
  const [itself, setItself] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  const here = useHere()
  const label = () => {
    const who = chosen().map((p) => whoOf(p, props.item.viewer))
    return who.length
      ? `Take out of draft and ask ${who.length > 2 ? `${who.length} people` : listed(who)}`
      : 'Take out of draft'
  }
  const go = async () => {
    if (busy()) return
    setBusy(true)
    const way = { method: pull().methods[0] ?? 'merge', sha: props.seen.sha(), base: props.seen.base() }
    // Out of draft, what it allows is read anew: whether it goes in by itself is GitHub's to say, and is told.
    const auto = itself() && allows()
    const what = await takeOut(card(), chosen())
    if (what && auto) await merge(card(), { ...way, deleteBranch: false, auto: true })
    setBusy(false)
    if (!what) return
    if (here()) props.onDone()
    props.onSent?.(what)
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <Text testTag="asked" role="small" tone="muted" visible={asked().length > 0}>
        {`${listed(asked().map(nameOf))} ${asked().length > 1 ? 'were' : 'was'} asked already.`}
      </Text>
      <Narrow many={people().length} value={find()} set={setFind} placeholder="A name" />
      <Column testTag="reviewers">
        <For each={shown()}>
          {({ who, reason }) => {
            const flip = () => void setOn(flipIn(picked(), who.login))
            return (
              <ListRow
                testTag={`ask-${who.login}`}
                title={nameOf(who)}
                subtitle={reason || undefined}
                padding={[4, 0]}
                leading={<Who who={who} />}
                trailing={
                  <Checkbox text="" a11yLabel={nameOf(who)} checked={picked().includes(who.login)} onChange={flip} />
                }
                onPress={flip}
              />
            )
          }}
        </For>
      </Column>
      <Show when={!choices.value()}>
        <Text testTag="who-not-read" role="small" tone="muted">
          {choices.error()
            ? `Who can be asked could not be read: ${failureText((choices.error() as Problem).code, (choices.error() as Problem).message).title}`
            : 'Reading who can be asked…'}
        </Text>
      </Show>
      <Show when={allows()}>
        <Checkbox testTag="by-itself" checked={itself()} text="Merge it by itself" onChange={setItself} />
        <Text role="small" tone="muted">
          {`As soon as the rules of ${pull().base} let it in, at once when they ask for nothing. ${waySay(pull().methods[0] ?? 'merge', 0, pull().base)}`}
        </Text>
      </Show>
      <Moved seen={props.seen} />
      <Act
        testTag="ready-go"
        about={props.seen.about()}
        width={-1}
        kind="primary"
        loading={busy()}
        enabled={props.seen.ready()}
        onPress={() => void go()}
      >
        {label()}
      </Act>
    </Column>
  )
}
