/** Handing a problem to an agent: what it gets, and three buttons as long as what each allows. */

import { Button, Column, createSignal, Row, Sheet, Show, Spacer, Text } from '@iii-dev/native-ui'
import { hand, handKey, isBusy, type Problem, type Reach } from '../actions'
import type { Env } from '../model/api'
import { and } from '../model/words'
import type { World } from '../store'
import { HoldButton } from './parts'

interface Way {
  reach: Reach
  label: string
  means: string
  wide: number
}
/** What isn't production an agent may deploy by itself: there the third button would say nothing more. */
const waysOf = (env: Env): Way[] => [
  { reach: 'look', label: 'Explain it', means: 'Changes nothing', wide: 1 },
  {
    reach: 'prepare',
    label: env.production ? 'Fix it and show me' : 'Fix it',
    means: env.production ? 'You deploy it' : `It deploys to ${env.name}`,
    wide: 2,
  },
  ...(env.production
    ? [{ reach: 'production', label: 'Hold to fix it in production', means: '', wide: 3 } as const]
    : []),
]

export function HandButton(props: {
  env: Env
  world: World
  problem: () => Problem
  /** What the agent gets with it, as the ends of a sentence: `6 restarts`. */
  gets: () => readonly string[]
  kind?: 'outline' | 'primary'
  small?: boolean
  weight?: number
  /** What is handed over, where a page has more than one thing to hand. */
  label?: string
  testTag?: string
}) {
  const [open, setOpen] = createSignal(false)
  const busy = () => isBusy(handKey(props.env))
  const go = (reach: Reach) => {
    setOpen(false)
    void hand(props.env, props.problem(), reach)
  }
  return (
    <Show when={props.world.canHand()}>
      {/* The sheet takes no place beside the button, and no gap. */}
      <Row weight={props.weight}>
        <Button
          testTag={props.testTag ?? 'hand'}
          kind={props.kind ?? 'outline'}
          small={props.small}
          weight={props.weight}
          loading={busy()}
          onPress={() => setOpen(true)}
        >
          {props.label ?? 'Hand to an agent'}
        </Button>
        <Sheet open={open()} title="Hand it to an agent" onDismiss={() => setOpen(false)}>
          <Column gap={12} padding={[0, 0, 16, 0]} testTag="hand-sheet">
            <Text tone="secondary" visible={props.gets().length > 0} testTag="hand-gets">
              {`It gets ${and(props.gets(), 6)}.`}
            </Text>
            {waysOf(props.env).map((w) => (
              <Row gap={12} align="center">
                {w.reach === 'production' ? (
                  <HoldButton production weight={3} testTag={`hand:${w.reach}`} onHeld={() => go(w.reach)}>
                    {w.label}
                  </HoldButton>
                ) : (
                  <>
                    <Button testTag={`hand:${w.reach}`} kind="outline" weight={w.wide} onPress={() => go(w.reach)}>
                      {w.label}
                    </Button>
                    <Text role="small" tone="muted" weight={3 - w.wide} maxLines={2}>
                      {w.means}
                    </Text>
                  </>
                )}
              </Row>
            ))}
            <Text role="small" tone="muted">
              {`Only this environment. It never reads a secret and deletes nothing${props.env.production ? '. It asks you after 3 deploys to production.' : '.'}`}
            </Text>
            <Spacer size={4} />
          </Column>
        </Sheet>
      </Row>
    </Show>
  )
}
