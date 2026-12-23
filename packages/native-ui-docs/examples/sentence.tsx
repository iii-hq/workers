/**
 * Sentence writes a rule as words with gaps. A tap on a gap is `onSelect(id)`:
 * the script opens an editor under it (chips, a TimePicker) and marks the gap
 * being edited with `active`.
 */
import {
  Chip,
  Column,
  createSignal,
  defineApp,
  For,
  Page,
  Row,
  Scroll,
  Sentence,
  Show,
  TimePicker,
} from '@iii-dev/native-ui'

const DAYS = ['day', 'weekday', 'Monday', 'first of the month']

function Root() {
  const [days, setDays] = createSignal('weekday')
  const [time, setTime] = createSignal('09:00')
  const [open, setOpen] = createSignal<string | null>(null)
  return (
    <Page title="Sentence">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <Sentence
            role="display"
            parts={[
              'Every',
              { id: 'days', text: days(), label: 'days' },
              'at',
              { id: 'time', text: time(), label: 'time' },
            ]}
            active={open()}
            onSelect={(id) => setOpen((o) => (o === id ? null : id))}
          />
          <Show when={open() === 'days'}>
            <Row gap={8} wrap>
              <For each={DAYS}>
                {(d) => (
                  <Chip selected={days() === d} onPress={() => setDays(d)}>
                    {d}
                  </Chip>
                )}
              </For>
            </Row>
          </Show>
          <Show when={open() === 'time'}>
            <TimePicker value={time()} step={5} onChange={setTime} />
          </Show>
          <Sentence
            role="body"
            parts={[
              'When',
              { id: 'scope', text: 'orders' },
              'changes, call',
              { id: 'fn', text: 'mailer::receipt' },
              '.',
            ]}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
