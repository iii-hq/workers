/** The queues inside other workers, where these keep the steps of their own work: after everything, in one line. */

import { Column, createSignal, Divider, For, Icon, iii, ListRow, Show } from '@iii-dev/native-ui'
import { moveText, namesText } from './model/pace'
import { count } from './model/time'
import { hueOfQueue, insiders, now } from './store'
import { transportName } from './ui'

/** `5 queues inside other workers`, and which workers; of one worker, which queues. */
export function InsidersLine(props: { onPress: () => void }) {
  const keepers = () => [...new Set(insiders().map((q) => q.keeper as string))].sort()
  const title = () => {
    const [first, ...others] = keepers()
    return `${count(insiders().length, 'queue')} inside ${others.length ? 'other workers' : first}`
  }
  return (
    <ListRow
      testTag="insiders"
      title={title()}
      subtitle={namesText(keepers().length > 1 ? keepers() : insiders().map((q) => q.name))}
      trailing={<Icon name="chevrons-up-down" size={16} tone="muted" />}
      onPress={props.onPress}
    />
  )
}

/** The line, and its queues under it once it is pressed. */
export function Insiders(props: { onPick?: (name: string) => void }) {
  const [open, setOpen] = createSignal(false)
  const pick = (name: string) => (props.onPick ? props.onPick(name) : void iii.nav.push('queue', { queue: name }))
  return (
    <Show when={insiders().length}>
      <Column>
        <InsidersLine onPress={() => setOpen(!open())} />
        <Divider />
        <For each={open() ? insiders() : []}>
          {(q) => (
            <>
              <ListRow
                testTag={`inside-${q.name}`}
                hue={hueOfQueue(q.name)}
                title={q.name}
                subtitle={q.waiting === null ? `${transportName()} doesn’t say more` : moveText(q, now())}
                chevron={!props.onPick}
                onPress={() => pick(q.name)}
              />
              <Divider />
            </>
          )}
        </For>
      </Column>
    </Show>
  )
}
