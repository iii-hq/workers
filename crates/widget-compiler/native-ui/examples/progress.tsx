import { Chart, Column, Show, Text, useData } from '@iii-dev/native-ui'

interface Run {
  /** Of each round so far, in ms. */
  p95: number[]
}

export default function Main() {
  const run = useData<Run>()
  const last = () => run()?.p95.slice(-1)[0]

  // How many rounds there were, and when they ended or stopped, the app says by itself around this.
  return (
    <Show when={last() !== undefined} fallback={<Text tone="muted">The first round isn’t over yet</Text>}>
      <Column gap={12}>
        <Column gap={2}>
          <Text role="display">{last()} ms</Text>
          <Text tone="muted">for 95 of 100 checkouts, {run()?.p95[0]} ms in the first round</Text>
        </Column>
        <Chart kind="line" series={run()?.p95 ?? []} height={120} />
      </Column>
    </Show>
  )
}
