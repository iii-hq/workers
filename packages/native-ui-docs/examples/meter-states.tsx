/**
 * With `states` the segments of a Meter are parts of one thing in one hue:
 * done, in review, in progress; what they leave of `max` is to do. A thing
 * with no colour of its own takes the tone `muted`.
 */
import { Column, defineApp, For, type Hue, Meter, Page, Pin, Row, Scroll, Text } from '@iii-dev/native-ui'

const PROJECTS: { name: string; hue: Hue; values: number[]; all: number }[] = [
  { name: 'Webhooks v2', hue: 'blue', values: [24, 3, 4], all: 44 },
  { name: 'Billing migration', hue: 'purple', values: [19, 2, 5], all: 50 },
  { name: 'Docs site', hue: 'none', values: [12, 2, 1], all: 20 },
]

function Root() {
  return (
    <Page title="How far they are">
      <Scroll weight={1}>
        <Column gap={18} padding={16}>
          <For each={PROJECTS}>
            {(p, i) => (
              <Column gap={8}>
                <Row gap={10}>
                  <Pin n={i() + 1} hue={p.hue} size={20} />
                  <Text role="strong" weight={1}>
                    {p.name}
                  </Text>
                  <Text role="small" tone="muted">{`${p.values[0]} of ${p.all}`}</Text>
                </Row>
                <Meter
                  values={p.values}
                  max={p.all}
                  states={['done', 'review', 'doing']}
                  hues={p.values.map(() => p.hue)}
                  tones={p.hue === 'none' ? p.values.map(() => 'muted') : null}
                  labels={['Done', 'In review', 'In progress']}
                  legend={i() === 0}
                />
              </Column>
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
