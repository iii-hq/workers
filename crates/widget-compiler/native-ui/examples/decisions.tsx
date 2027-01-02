import { Column, For, Show, Text, useData } from '@iii-dev/native-ui'

interface Design {
  decided: { what: string; why: string }[]
  /** What nobody decided yet. */
  open: string[]
}

export default function Main() {
  // The `data` of each cockpit::widgets::push: all of it, each time.
  const design = useData<Design>()

  return (
    <Show when={design()} fallback={<Text tone="muted">Nothing is decided yet</Text>}>
      {(now) => (
        <Column gap={12}>
          <For each={now().decided}>
            {(one) => (
              <Column gap={2}>
                <Text>{one.what}</Text>
                <Text tone="muted">{one.why}</Text>
              </Column>
            )}
          </For>
          <Show when={now().open.length}>
            <Text tone="muted">Still open: {now().open.join(', ')}</Text>
          </Show>
        </Column>
      )}
    </Show>
  )
}
