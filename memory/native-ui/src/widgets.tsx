/**
 * What memory puts on Home. They read what the pages read (one VM, one
 * store), so Home asks the worker once.
 */

import { Column, createSignal, defineWidget, type JSX, Row, Show, Spinner, Text, Widget } from '@iii-dev/native-ui'
import { type Answer, answer, takeBack } from './answers'
import type { Question } from './model/tidy'
import { heard } from './model/words'
import { loadError, memory, moment, ready, useMemory } from './store'
import { useQuestions } from './tidying'
import { Busy } from './ui'

/** The widget's view once there is something to draw; before that, why not. */
function Ready(props: { children: JSX.Element }) {
  return (
    <Show
      when={ready()}
      fallback={
        <Column weight={1} justify="center" align="center">
          <Show when={loadError()} fallback={<Spinner />}>
            <Text testTag="widget-error" role="small" tone="muted" align="center" maxLines={4}>
              {loadError()}
            </Text>
          </Show>
        </Column>
      }
    >
      {props.children}
    </Show>
  )
}

// ── Is this still true? ─────────────────────────────────────────────────────

export const still = defineWidget({
  title: 'Is this still true?',
  icon: 'circle-question-mark',
  blurb: 'One thing it is not sure of, answered in a tap',
  sizes: ['M'],
  size: 'M',
  view: StillView,
})

function StillView() {
  useMemory()
  const { all } = useQuestions()
  const [last, setLast] = createSignal<{ q: Question; answer: Answer } | null>(null)
  // Two answers to one question need the page: here are the ones a tap settles.
  const asked = () => all().filter((q) => q.keys.length === 1)
  const q = () => asked()[0] ?? null
  const m = () => (q() ? memory(q()?.keys[0] ?? '') : null)
  const give = async (yes: boolean) => {
    const asking = q()
    if (!asking) return
    const given = await answer(asking, yes, 0)
    if (given) setLast({ q: asking, answer: given })
  }
  return (
    <Widget
      testTag="still"
      title={q() ? 'Is this still true?' : 'Is it still true?'}
      badge={asked().length > 1 ? `1 of ${asked().length}` : null}
      open="tidy"
    >
      <Ready>
        <Show
          when={m()}
          fallback={
            <Column weight={1} justify="center" gap={4}>
              <Text role="heading">Nothing else to ask today.</Text>
              <Row align="center" gap={8} visible={last() !== null}>
                <Text role="small" tone="muted" weight={1} maxLines={1}>
                  {last()?.answer.said ?? ''}
                </Text>
                <Busy
                  testTag="still-undo"
                  kind="outline"
                  act={async () => {
                    const l = last()
                    if (l && (await takeBack(l.q, l.answer))) setLast(null)
                  }}
                >
                  Undo
                </Busy>
              </Row>
            </Column>
          }
        >
          {(m) => (
            <Column weight={1} gap={2}>
              <Text role="heading" maxLines={2} testTag="still-text">
                {m().text}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {heard(m(), moment())}
              </Text>
              <Column weight={1} />
              <Row gap={8}>
                <Busy testTag="still-yes" kind="primary" weight={1} act={() => give(true)}>
                  Still true
                </Busy>
                <Busy testTag="still-no" kind="outline" weight={1} act={() => give(false)}>
                  Forget it
                </Busy>
              </Row>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}
