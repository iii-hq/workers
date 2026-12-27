/** The page of one problem (N13), with what it stands on beside it where there is room. */

import {
  Column,
  createSignal,
  Divider,
  IconButton,
  iii,
  type JsonObject,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
} from '@iii-dev/native-ui'
import { copy, openChat } from '../actions'
import type { Cause, Problem } from '../model/api'
import { dailyOf } from '../model/hours'
import { isOpen, type Card as ProblemCard } from '../model/problems'
import { stateLine } from '../model/words'
import { clock, now } from '../store'
import { isWide, Notice, SilenceSheet } from '../ui'
import { Tabs } from './beside'
import { Actions, Body, Missing, useSubject } from './problem'

const causeText = (p: Problem, cause: Cause): string =>
  [`Problem: ${p.title} (${p.worker})`, cause.summary, cause.text, cause.fix ? `What to do: ${cause.fix.text}` : '']
    .filter(Boolean)
    .join('\n\n')

export function ProblemPage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const subject = useSubject(() => id)
  let menuButton: NodeRef | undefined
  const [silencing, setSilencing] = createSignal<Problem | null>(null)
  const menu = async (p: Problem) => {
    const items: [string, string, () => unknown][] = []
    if (isOpen(p) && p.status !== 'investigating') items.push(['Silence it', 'bell', () => setSilencing(p)])
    const cause = subject.details()?.cause
    if (cause) items.push(['Copy the cause', 'copy', () => copy(causeText(p, cause))])
    const session = cause?.sessionId || subject.card()?.look?.sessionId
    if (session) items.push(['Open the conversation', 'message-circle', () => openChat(session)])
    items.push(['Copy its id', 'hash', () => copy(p.id)])
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[choice]?.[2]()
  }
  const it = subject.card
  /** One nobody can solve yet is silenced for as long as it takes: with its pace in view, not in a hurry. */
  const silence = () => {
    const p = it()?.problem
    if (!p) return
    if (subject.details()?.cause && !it()?.found) void iii.nav.push('silence', { id: p.id })
    else setSilencing(p)
  }
  const [tab, setTab] = createSignal(0)
  const [piece, setPiece] = createSignal(0)
  const pickPiece = (i: number) => {
    setTab(0)
    setPiece(i)
  }
  return (
    <Page
      testTag="problem"
      title={it()?.problem.title ?? 'A problem'}
      subtitle={it() ? stateLine(it() as ProblemCard, clock(), now(), dailyOf(subject.hours(), clock(), now())) : null}
      actions={
        <IconButton
          testTag="problem-menu"
          ref={(node) => {
            menuButton = node
          }}
          icon="ellipsis"
          label="More"
          enabled={!!it()}
          onPress={() => {
            const c = it()
            if (c) void menu(c.problem)
          }}
        />
      }
      top={<Notice />}
      bottom={
        <Show when={it()}>
          <Actions subject={subject} onSilence={silence} />
        </Show>
      }
    >
      <Show when={it()} fallback={<Missing subject={subject} />}>
        <Row weight={1} align="stretch">
          <Scroll weight={1}>
            <Column gap={24} padding={[16, 0, 32, 0]}>
              <Body subject={subject} beside={isWide()} onPick={isWide() ? pickPiece : undefined} />
            </Column>
          </Scroll>
          <Show when={isWide()}>
            <Divider vertical />
            <Column width={360}>
              <Tabs subject={subject} tab={tab()} onTab={setTab} piece={piece()} />
            </Column>
          </Show>
        </Row>
      </Show>
      <SilenceSheet of={silencing()} onClose={() => setSilencing(null)} />
    </Page>
  )
}
