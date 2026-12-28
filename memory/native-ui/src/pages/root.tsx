/** The first page: the book on a phone; in a wide window, all it knows, what it learnt and what it is told, side by side. */

import { Button, createSignal, Page, Row, Segmented, Show, TextField } from '@iii-dev/native-ui'
import type { Memory } from '../model/api'
import { memories, ready, ruleCount } from '../store'
import { isWide, Notice, Waiting } from '../ui'
import { unsaved } from '../writing'
import { BookPage, Nothing, newMemory, totals } from './book'
import { LearntWide } from './learnt'
import { query, SHORTCUTS, Sweep, setQuery, shortcut, useSweep } from './sweep'
import { ToldWide } from './told'
import { Amiss, WhereItGoes } from './where'

const VIEWS = ['What it knows', 'What it learnt', 'What it is told']
const [view, setView] = createSignal(0)

export function RootPage() {
  return (
    <Show when={isWide()} fallback={<BookPage />}>
      <Wide />
    </Show>
  )
}

function Wide() {
  const sweep = useSweep()
  // Words begun for the only one there was are still there to be read.
  const some = () => ready() && memories().length + ruleCount() + unsaved().size > 0
  const knows = () => view() === 0
  const all = (m: Memory) => {
    sweep.reveal(m)
    setView(0)
  }
  return (
    <Page
      testTag="memory"
      title="Memory"
      subtitle={totals()}
      shortcuts={some() && knows() ? SHORTCUTS : []}
      onShortcut={(id: string) => void shortcut(id, sweep)}
      top={
        <>
          <Notice />
          <Amiss />
        </>
      }
      actions={
        <Row gap={8} align="center">
          <TextField
            testTag="wide-find"
            width={220}
            visible={some() && knows()}
            leadingIcon="search"
            placeholder="Find a memory"
            clearable
            value={query()}
            onChange={setQuery}
          />
          <Segmented testTag="view" compact visible={some()} options={VIEWS} selected={view()} onSelect={setView} />
          <Button testTag="new" kind="outline" small icon="plus" onPress={() => newMemory()}>
            Tell it something
          </Button>
        </Row>
      }
    >
      <WhereItGoes />
      <Show when={ready()} fallback={<Waiting />}>
        <Show when={some()} fallback={<Nothing />}>
          <Show when={view() === 0}>
            <Sweep sweep={sweep} />
          </Show>
          <Show when={view() === 1}>
            <LearntWide all={all} />
          </Show>
          <Show when={view() === 2}>
            <ToldWide />
          </Show>
        </Show>
      </Show>
    </Page>
  )
}
