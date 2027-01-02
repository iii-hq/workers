import { Column, createSignal, For, onCleanup, Show, Text, useData } from '@iii-dev/native-ui'

interface Run {
  p95: number[]
  rows: { name: string; ms: number }[]
}

let made = 0

/** Says how many times it was made. */
function Row(its: { name: string; ms: number }) {
  const mine = ++made
  onCleanup(() => setGone(gone() + 1))
  return (
    <Text>
      {its.name}: {its.ms} of row {mine}
    </Text>
  )
}

const [gone, setGone] = createSignal(0)

/** Another part of the same widget, which reads it too. */
const Also = () => {
  const run = useData<Run>()
  return <Text>also: {run()?.p95.length ?? 'none'}</Text>
}

export default function Main() {
  const run = useData<Run>()
  return (
    <Column>
      <Text>p95: {run()?.p95.join(' ') ?? 'none'}</Text>
      <Text>state: {run.state ?? 'none'}</Text>
      <Text>progress: {run.progress ? `${run.progress.done}/${run.progress.all}` : 'none'}</Text>
      <Text>at: {run.at ?? 'never'}</Text>
      <Text>gone: {gone()}</Text>
      <For each={run()?.rows}>{(row) => <Row name={row.name} ms={row.ms} />}</For>
      <Show when={run.state !== 'done'}>
        <Also />
      </Show>
    </Column>
  )
}
