/**
 * What it is told, in a wide window (M19): the question on top, why each
 * line on one side, and on the other the very text the agent reads.
 */

import { CodeView, Column, createMemo, Divider, iii, Row, Scroll, Show, Text, untrack } from '@iii-dev/native-ui'
import { questions, useAsking } from '../asking'
import type { Preview } from '../model/api'
import { count, grouped } from '../model/time'
import { tokens } from '../model/told'
import { memory, place } from '../store'
import { Heading, useOpened } from '../ui'
import { Always, Because, Close, Copy, Failed, From, fits, Question, Size, Tried } from './ask'
import { shown } from './book'

/**
 * How wide the side that says why is. A width and not a weight: the long
 * lines of the text beside it would take the room of a weight.
 */
const why = (): number => Math.round((iii.env.width || 1067) * 0.45)

export function ToldWide() {
  const first = untrack(questions)[0] ?? ''
  const asking = useAsking(shown()?.bank ?? '', () => first)
  const opened = useOpened()
  const at = () => {
    const p = place(asking.bank())
    return p.kind === 'you' ? 'a new chat without a repository' : `a new chat in ${p.name}`
  }
  return (
    <Column weight={1} testTag="told-wide">
      <Column gap={10} padding={[16, 16, 14, 16]}>
        <Question asking={asking} />
        <Row gap={16} align="center">
          <Column weight={1} visible={questions().length > 0}>
            <Tried asking={asking} />
          </Column>
          <Text role="small" tone="muted">
            Asked from
          </Text>
          <From asking={asking} />
        </Row>
      </Column>
      <Divider />
      <Failed asking={asking} />
      <Show when={asking.told()}>
        {(p) => (
          <Row weight={1}>
            <Scroll width={why()} padding={[14, 0, 20, 0]} testTag="told-why">
              <Because asking={asking} told={p()} opened={opened} />
              <Close told={p()} opened={opened} />
              <Always bank={asking.bank()} told={p()} />
            </Scroll>
            <Divider vertical />
            <Scroll weight={1} testTag="told-text">
              <Size asking={asking} told={p()} />
              <Row gap={8} align="center" padding={[0, 16, 6, 16]}>
                <Text testTag="fits" role="small" tone="muted" weight={1}>
                  {`As ${at()}. ${fits(p())}`}
                </Text>
                <Copy told={p()} />
              </Row>
              <Exact
                testTag="message"
                title={asking.query() ? 'With this question' : 'With its first message'}
                text={p().message}
                line={lineOf(p(), (m) => opened.is(memory(m)))}
              />
              <Exact testTag="section" title="Once, when the chat starts" text={p().section} line={null} />
              <Column height={20} />
            </Scroll>
          </Row>
        )}
      </Show>
    </Column>
  )
}

/** Where in the text the memory that is open is. */
function lineOf(p: Preview, open: (key: string) => boolean): number | null {
  const line = p.told.find((t) => open(t.memory.key))
  if (!line) return null
  const i = p.message.split('\n').findIndex((l) => l.includes(line.memory.text))
  return i < 0 ? null : i + 1
}

function Exact(props: { testTag: string; title: string; text: string; line: number | null }) {
  const size = createMemo(() => tokens(props.text))
  return (
    <Column gap={8} padding={[14, 16, 0, 16]} visible={props.text.trim() !== ''}>
      <Heading text={props.title} aside={`${grouped(size())} ${count(size(), 'token').split(' ').pop()}`} />
      <CodeView
        testTag={props.testTag}
        wrap
        selectable
        text={props.text.trim()}
        highlight={props.line === null ? null : [props.line]}
      />
    </Column>
  )
}
