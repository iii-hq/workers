/** What goes on the Home: how far a project is, when it lands, a block for each ticket, and what is done each day. */
import {
  Blocks,
  Column,
  defineWidget,
  For,
  Pin,
  param,
  Ring,
  Road,
  Row,
  Show,
  Spine,
  Text,
  Tiles,
  Timeline,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import {
  arcsOf,
  currentOf,
  dateOf,
  dayOf,
  daysOf,
  healthOf,
  isDone,
  lateOf,
  milestoneTracks,
  PROJECTS,
  type Project,
  partsOf,
  percentOf,
  WEBHOOKS,
  wordsOf,
} from './acme'
import { milestoneBlocks, Pulse } from './boards'
import { How, Square } from './shared'

function Far(props: { project: Project; size?: number }) {
  const p = () => props.project
  return (
    <Ring
      testTag={`far-${p().id}`}
      label={`${p().name}, ${p().done} of ${p().all} done, ${p().health.text}`}
      parts={partsOf(p())}
      arcs={arcsOf(p())}
      hue={p().hue}
      text={String(percentOf(p()))}
      unit="%"
      size={props.size}
    />
  )
}

/** When a widget is: a host that fixes its clock says so, since a widget has no page to say it on. 0 = the script's own. */
const NOW = param.number({ label: 'Now, in epoch ms', default: 0 })
const DATED = { now: NOW }
const widgetNow = () => (useWidget().params().now as number) || Date.now()
const PARAMS = {
  project: param.one(
    PROJECTS.map((p) => ({ value: p.id, label: p.name })),
    { label: 'Project', default: 'webhooks' },
  ),
  now: NOW,
}

/** How far a project is; the largest one shows them all. */
export const farWidget = defineWidget({
  title: 'How far it is',
  icon: 'layers',
  sizes: ['S', 'M', 'L'],
  params: PARAMS,
  view: () => {
    const w = useWidget()
    const now = widgetNow()
    const p = () => PROJECTS.find((x) => x.id === w.params().project) ?? WEBHOOKS
    return (
      <Show
        when={w.size() === 'L'}
        fallback={
          <Widget title={p().name} badge={w.size() === 'M' ? `${p().done} of ${p().all}` : undefined}>
            <Row gap={w.size() === 'M' ? 18 : 12} weight={1}>
              <Far project={p()} size={w.size() === 'M' ? 108 : 96} />
              <Column weight={1} gap={w.size() === 'M' ? 6 : 2}>
                <Show
                  when={w.size() === 'M'}
                  fallback={
                    <>
                      <Text role="strong">{String(p().done)}</Text>
                      <Text role="small" tone="muted">{`of ${p().all}`}</Text>
                      <Text role="small" tone={p().health.tone} maxLines={2}>
                        {p().health.text}
                      </Text>
                    </>
                  }
                >
                  <For each={p().milestones}>
                    {(m) => (
                      <Row gap={9}>
                        <Pin n={m.n} hue={p().hue} size={18} />
                        <Text role="smallStrong" weight={1} maxLines={1}>
                          {m.name}
                        </Text>
                        <How health={{ ...healthOf(m.lands - m.due), text: wordsOf(now, m) }} />
                      </Row>
                    )}
                  </For>
                </Show>
              </Column>
            </Row>
          </Widget>
        }
      >
        <Widget title="Every project" badge="7 agents">
          <Tiles
            weight={1}
            ids={PROJECTS.map((x) => x.id)}
            layouts={[{ rows: [{ each: PROJECTS.map((x) => x.id), min: 100, grow: true }] }]}
          >
            <For each={PROJECTS}>
              {(x) => (
                <Column align="center" justify="center" gap={8}>
                  <Far project={x} size={88} />
                  <Row gap={6}>
                    <Square hue={x.hue} label={x.name} size={8} />
                    <Text role="micro" maxLines={1}>
                      {x.name}
                    </Text>
                  </Row>
                </Column>
              )}
            </For>
          </Tiles>
        </Widget>
      </Show>
    )
  },
})

/** When a project lands: its milestones on one axis, or what lands next of them all. */
export const landsWidget = defineWidget({
  title: 'When it lands',
  icon: 'calendar',
  sizes: ['M', 'L', 'XL'],
  params: DATED,
  view: () => {
    const w = useWidget()
    const now = widgetNow()
    const next = PROJECTS.flatMap((p) =>
      p.milestones.filter((m) => !isDone(m) && m.from < 0).map((m) => ({ p, m })),
    ).sort((a, b) => a.m.due - b.m.due)
    return (
      <Show
        when={w.size() === 'XL'}
        fallback={
          <Widget title="What lands next" badge="every project">
            <Spine
              testTag="lands-spine"
              weight={1}
              items={next.map(({ m }) => ({ label: dateOf(dayOf(now, m.due)), detail: daysOf(m.due) }))}
            >
              <For each={next}>
                {({ p, m }) => (
                  <Column gap={7} padding={[2, 0]}>
                    <Row gap={7}>
                      <Square hue={p.hue} label={p.name} />
                      <Text role="smallStrong" weight={1} maxLines={1}>
                        {m.name}
                      </Text>
                      <How health={{ ...healthOf(m.lands - m.due), text: lateOf(m.lands - m.due) }} />
                    </Row>
                    <Blocks label={`${m.done} of ${m.all}`} hue={p.hue} items={milestoneBlocks(m.id)} />
                  </Column>
                )}
              </For>
            </Spine>
          </Widget>
        }
      >
        <Widget title={WEBHOOKS.name} badge={`Lands ${dateOf(dayOf(now, 25))}, 4 days late`} tone="attention">
          <Timeline
            testTag="lands-time"
            weight={1}
            from={dayOf(now, -34)}
            to={dayOf(now, 32)}
            zone="Etc/UTC"
            now
            tracks={milestoneTracks(now, WEBHOOKS)}
          />
        </Widget>
      </Show>
    )
  },
})

/** What a project is at now, a block for each ticket. */
export const milestoneWidget = defineWidget({
  title: 'A milestone',
  icon: 'flag',
  sizes: ['S', 'M'],
  params: DATED,
  view: () => {
    const w = useWidget()
    const now = widgetNow()
    const m = currentOf(WEBHOOKS) ?? WEBHOOKS.milestones[0]
    const label = `${m.name}, ${m.done} of ${m.all} done`
    return (
      <Widget title={m.name} subtitle={w.size() === 'M' ? `${m.done} of ${m.all}` : undefined}>
        <Column weight={1} justify="spaceBetween" gap={8}>
          <Show
            when={w.size() === 'M'}
            fallback={
              <Row gap={8} align="end">
                <Text role="display">{String(m.done)}</Text>
                <Text role="small" tone="muted">{`of ${m.all}`}</Text>
              </Row>
            }
          >
            <Blocks testTag="milestone-blocks" label={label} size="square" hue="blue" items={milestoneBlocks(m.id)} />
          </Show>
          <Show when={w.size() === 'M'} fallback={<How health={healthOf(m.lands - m.due)} />}>
            <Road
              testTag="milestone-road"
              label={`Due ${dateOf(dayOf(now, m.due))}, lands ${dateOf(dayOf(now, m.lands))}`}
              hue="blue"
              from={dayOf(now, m.from)}
              due={dayOf(now, m.due)}
              lands={dayOf(now, m.lands)}
              words={{ due: `Due ${dateOf(dayOf(now, m.due))}`, lands: `Lands ${dateOf(dayOf(now, m.lands))}` }}
            />
          </Show>
          <Show when={w.size() === 'S'}>
            <Blocks label={label} hue="blue" items={milestoneBlocks(m.id)} />
          </Show>
        </Column>
      </Widget>
    )
  },
})

/** What is done each day, 16 weeks of it. */
export const doneWidget = defineWidget({
  title: 'Tickets done',
  icon: 'activity',
  sizes: ['M'],
  params: DATED,
  view: () => (
    <Widget title="Tickets done" badge="16 weeks">
      <Row gap={16} align="stretch" weight={1}>
        <Column gap={0} width={82}>
          <Text role="display">23</Text>
          <Text role="small" tone="muted">
            this week, 2 less
          </Text>
        </Column>
        <Pulse tag="done-heat" now={widgetNow()} />
      </Row>
    </Widget>
  ),
})
