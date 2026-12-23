/** The pages of the time pieces: Countdown, Timeline, Dial, HeatGrid, Sentence, TimePicker, Slider. */
import {
  Card,
  Chart,
  Chip,
  Column,
  Countdown,
  createSignal,
  Dial,
  For,
  HeatGrid,
  type Hue,
  LIMITS,
  Row,
  Sentence,
  Show,
  Slider,
  Text,
  Timeline,
  TimePicker,
} from '@iii-dev/native-ui'
import {
  clock,
  DAY,
  HOUR,
  hour,
  JOBS,
  lanes,
  MIN,
  midnight,
  noise,
  SECOND,
  week,
  weekDetails,
  weekRows,
  ZONE,
} from './acme'
import { Section, Sheet, useNow } from './shared'

export function CountdownPage() {
  const now = useNow()
  const [ended, setEnded] = createSignal(0)
  return (
    <Sheet title="Countdown" tag="cd" last={`ended ${ended()}`}>
      <Section title="RING">
        <Row gap={20} align="center">
          <Countdown
            testTag="cd-ring"
            kind="ring"
            from={now - 11 * MIN - 48 * SECOND}
            until={now + 3 * MIN + 12 * SECOND}
            hue="blue"
            size={160}
            role="display"
          />
          <Countdown
            testTag="cd-ring-small"
            kind="ring"
            from={now - HOUR}
            until={now + 3 * HOUR}
            size={48}
            role="codeSmall"
          />
          <Countdown testTag="cd-ring-no-from" kind="ring" until={now + 42 * MIN} size={72} role="code" />
        </Row>
      </Section>
      <Section title="DIGITS: MINUTES, HOURS, DAYS, ZERO">
        <Countdown testTag="cd-digits" until={now + 3 * MIN + 12 * SECOND} role="display" />
        <Countdown testTag="cd-digits-hours" until={now + HOUR + 2 * MIN + 33 * SECOND} role="heading" />
        <Countdown
          testTag="cd-digits-days"
          until={now + 3 * DAY + 4 * HOUR + 50 * MIN}
          role="heading"
          tone="secondary"
        />
        <Countdown testTag="cd-digits-zero" until={now - HOUR} role="heading" tone="muted" />
      </Section>
      <Section title="TEXT">
        <Countdown testTag="cd-text-seconds" kind="text" until={now + 45 * SECOND} />
        <Countdown testTag="cd-text-minutes" kind="text" until={now + 33 * MIN + 20 * SECOND} />
        <Countdown testTag="cd-text-hours" kind="text" until={now + HOUR + 33 * MIN} tone="warning" />
        <Countdown testTag="cd-text-days" kind="text" until={now + 3 * DAY + HOUR} />
      </Section>
      <Section title="BAR">
        <Countdown testTag="cd-bar" kind="bar" from={now - 6 * MIN} until={now + 4 * MIN} hue="teal" />
      </Section>
      <Section title="ENDS IN 5 SECONDS">
        <Countdown testTag="cd-ends" until={now + 5 * SECOND} role="heading" onEnd={() => setEnded((n) => n + 1)} />
      </Section>
      <Section title="NO MOMENT: NOTHING IS DRAWN">
        <Countdown testTag="cd-none" until={null} role="display" />
      </Section>
    </Sheet>
  )
}

export function TimelinePage() {
  const now = useNow()
  const today = midnight(now)
  const [track, setTrack] = createSignal<string>()
  const [last, setLast] = createSignal('none')
  const many = Array.from({ length: LIMITS.maxTimelineTracks + 6 }, (_, i) => ({
    id: `job-${i}`,
    label: `job-${i}`,
    marks: [{ at: today + Math.round(noise(i) * 23) * HOUR, for: 20 * MIN }],
  }))
  return (
    <Sheet title="Timeline" tag="tl" last={last()}>
      <Section title="TODAY">
        <Timeline
          testTag="tl-day"
          from={today}
          to={today + DAY}
          now
          zone={ZONE}
          tracks={lanes(now, today, 1)}
          highlights={[
            {
              at: today + 15 * HOUR,
              for: 21 * MIN,
              tone: 'warning',
              label: 'the backup and the sessions start together',
            },
          ]}
          selected={track()}
          onSelect={(id, mark) => {
            setTrack(id)
            setLast(`${id} ${mark}`)
          }}
        />
      </Section>
      <Section title="A CHART UNDER THE SAME HOURS">
        <Column gap={0}>
          <Timeline
            testTag="tl-aligned"
            from={today}
            to={today + DAY}
            now
            zone={ZONE}
            labelWidth={96}
            tracks={lanes(now, today, 1).slice(0, 2)}
          />
          <Row>
            <Text width={96} role="small" tone="muted">
              Writes
            </Text>
            <Chart weight={1} kind="bar" height={48} series={Array.from({ length: 24 }, (_, i) => 4 + noise(i) * 9)} />
          </Row>
        </Column>
      </Section>
      <Section title="SEVEN DAYS">
        <Timeline
          testTag="tl-week"
          from={today - 3 * DAY}
          to={today + 4 * DAY}
          now
          zone={ZONE}
          tracks={lanes(now, today - 3 * DAY, 7).slice(0, 5)}
        />
      </Section>
      <Section title="THREE HOURS, IN TOKYO">
        <Timeline
          testTag="tl-tokyo"
          from={now - 90 * MIN}
          to={now + 90 * MIN}
          now
          zone="Asia/Tokyo"
          tracks={lanes(now, today, 1).slice(0, 2)}
        />
      </Section>
      <Section title="DENSE, AS IN A WIDGET">
        <Card>
          <Timeline
            testTag="tl-dense"
            dense
            from={now - 12 * HOUR}
            to={now + 12 * HOUR}
            now
            zone={ZONE}
            tracks={lanes(now, today, 2).slice(0, 4)}
          />
        </Card>
      </Section>
      <Section title="PAST THE LIMIT OF TRACKS">
        <Timeline testTag="tl-limit" height={220} from={today} to={today + DAY} zone={ZONE} tracks={many} />
      </Section>
      <Section title="NO TRACKS, THEN NO SPAN">
        <Timeline testTag="tl-empty" from={today} to={today + DAY} now zone={ZONE} tracks={[]} />
        <Timeline testTag="tl-no-span" tracks={[{ id: 'waiting', label: 'Waiting for the first run', marks: [] }]} />
      </Section>
    </Sheet>
  )
}

export function DialPage() {
  const now = useNow()
  const minuteOf = (at: number) => Math.floor((at - midnight(at)) / MIN)
  const [minute, setMinute] = createSignal(minuteOf(now))
  const [last, setLast] = createSignal('none')
  const marks = JOBS.flatMap((job) =>
    job.minutes.map((m) => ({ id: `${job.id}@${m}`, minute: m, hue: job.hue, label: job.title })),
  )
  const crowd = Array.from({ length: 7 }, (_, i) => ({ id: `c${i}`, minute: 540 + (i > 5 ? 10 : 0) }))
  return (
    <Sheet title="Dial" tag="dl" last={last()}>
      <Section title="TODAY, WITH A HAND TO TURN">
        <Dial
          testTag="dl-today"
          value={minute()}
          now
          zone={ZONE}
          marks={marks}
          onChange={setMinute}
          onCommit={(m) => setLast(`let go at ${clock(m)}`)}
          onSelect={(id) => setLast(`mark ${id}`)}
        />
        <Text testTag="dl-minute" role="code">
          {clock(minute())}
        </Text>
      </Section>
      <Section title="THE CLOCK'S HAND, ANOTHER DAY, NO HAND">
        <Row gap={16}>
          <Dial testTag="dl-clock" now zone={ZONE} size={120} marks={marks.slice(0, 4)} />
          <Dial testTag="dl-other-day" value={495} size={120} marks={marks.slice(0, 4)} />
          <Dial testTag="dl-empty" size={96} />
        </Row>
      </Section>
      <Section title="SEVEN AT THE SAME TIME, TWO STATES">
        <Dial
          testTag="dl-crowd"
          value={540}
          size={220}
          marks={[
            ...crowd,
            { id: 'failed', minute: 1080, hue: 'blue', state: 'failed', label: 'Nightly report' },
            { id: 'missed', minute: 240, hue: 'blue', state: 'missed', label: 'Sync inventory' },
          ]}
        />
      </Section>
    </Sheet>
  )
}

export function HeatGridPage() {
  const now = useNow()
  const [cell, setCell] = createSignal<readonly [number, number]>([1, 3])
  const [last, setLast] = createSignal('none')
  const load = Array.from({ length: 7 * 12 }, (_, i) => ({ r: Math.floor(i / 12), c: i % 12, level: noise(i) ** 2 }))
  return (
    <Sheet title="HeatGrid" tag="hg" last={last()}>
      <Section title="WHAT STARTS WHEN">
        <HeatGrid
          testTag="hg-week"
          rows={weekRows(now)}
          details={weekDetails(now)}
          columns={Array.from({ length: 24 }, (_, h) => hour(h).slice(0, 2))}
          cells={week(now)}
          selected={cell()}
          onSelect={(r, c) => {
            setCell([r, c])
            setLast(`${weekRows(now)[r]} ${hour(c)}`)
          }}
        />
      </Section>
      <Section title="BY LEVEL">
        <HeatGrid
          testTag="hg-level"
          rows={['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']}
          columns={Array.from({ length: 12 }, (_, i) => hour(i * 2))}
          cells={load}
          hue="teal"
        />
      </Section>
      <Section title="EVERY KIND OF CELL">
        <HeatGrid
          testTag="hg-kinds"
          rows={['Dots', 'Tones', 'Level']}
          columns={['0', '1', '2', '3', '4', '5']}
          cells={[
            ...[1, 2, 3, 4, 5].map((n) => ({
              r: 0,
              c: n,
              dots: (['blue', 'teal', 'green', 'amber', 'rose'] as Hue[]).slice(0, n),
            })),
            ...(['accent', 'success', 'warning', 'danger'] as const).map((tone, i) => ({ r: 1, c: i + 1, tone })),
            ...[0.2, 0.4, 0.6, 0.8, 1].map((level, i) => ({ r: 2, c: i + 1, level })),
          ]}
        />
      </Section>
      <Section title="NOTHING IN IT, THEN NO ROWS">
        <HeatGrid testTag="hg-empty" rows={['Mon', 'Tue']} columns={['a', 'b', 'c']} cells={[]} />
        <HeatGrid testTag="hg-no-rows" rows={[]} columns={['a', 'b', 'c']} cells={[]} />
      </Section>
      <Section title="PAST THE LIMIT OF CELLS">
        <HeatGrid
          testTag="hg-limit"
          rows={Array.from({ length: 30 }, (_, i) => `Row ${i + 1}`)}
          columns={Array.from({ length: 40 }, (_, i) => String(i + 1))}
          cells={[{ r: 24, c: 0, level: 1 }]}
        />
      </Section>
    </Sheet>
  )
}

const DAYS = ['day', 'weekday', 'Monday', 'first of the month']
const PLACES = ['São Paulo', 'Lisbon', 'Tokyo']

export function SentencePage() {
  const [days, setDays] = createSignal('weekday')
  const [time, setTime] = createSignal('09:00')
  const [place, setPlace] = createSignal('São Paulo')
  const [active, setActive] = createSignal<string | null>(null)
  const Choice = (props: { of: string[]; value: string; onPick: (v: string) => void }) => (
    <Row gap={8}>
      <For each={props.of}>
        {(v) => (
          <Chip testTag={`sn-choice-${v}`} selected={props.value === v} onPress={() => props.onPick(v)}>
            {v}
          </Chip>
        )}
      </For>
    </Row>
  )
  return (
    <Sheet title="Sentence" tag="sn" last={`${days()} ${time()} ${place()}`}>
      <Section title="A SCHEDULE AS A SENTENCE">
        <Sentence
          testTag="sn-schedule"
          role="display"
          parts={[
            'Every',
            { id: 'days', text: days(), label: 'days' },
            'at',
            { id: 'time', text: time(), label: 'time' },
            'in',
            { id: 'place', text: place(), label: 'time zone' },
          ]}
          active={active()}
          onSelect={(slot) => setActive((s) => (s === slot ? null : slot))}
        />
        <Show when={active() === 'days'}>
          <Choice of={DAYS} value={days()} onPick={setDays} />
        </Show>
        <Show when={active() === 'time'}>
          <TimePicker testTag="sn-time" value={time()} step={5} onChange={setTime} />
        </Show>
        <Show when={active() === 'place'}>
          <Choice of={PLACES} value={place()} onPick={setPlace} />
        </Show>
      </Section>
      <Section title="PUNCTUATION, AN EMPTY GAP, A LONG ONE">
        <Sentence
          testTag="sn-long"
          role="title"
          parts={[
            'When',
            { id: 'what', text: '' },
            'changes (in',
            { id: 'scope', text: 'orders-of-the-marketplace-in-latin-america' },
            '), call',
            { id: 'fn', text: 'mailer::send-the-receipt-of-the-order' },
            ', then wait',
            { id: 'wait', text: '30 s' },
            '.',
          ]}
          onSelect={() => {}}
        />
      </Section>
      <Section title="TO READ, AND WITH NO PARTS">
        <Sentence
          testTag="sn-read"
          role="body"
          parts={['Every', { id: 'd', text: 'day' }, 'at', { id: 't', text: '02:00' }]}
        />
        <Sentence testTag="sn-empty" parts={[]} />
      </Section>
    </Sheet>
  )
}

export function PickerPage() {
  const [time, setTime] = createSignal('09:00')
  const [date, setDate] = createSignal('2026-12-24')
  const [moment, setMoment] = createSignal<string | null>(null)
  return (
    <Sheet title="TimePicker" tag="tp" last={`${time()} ${date()} ${moment() ?? 'nothing'}`}>
      <Section title="TIME, EVERY 5 MINUTES">
        <TimePicker testTag="tp-time" value={time()} step={5} onChange={setTime} />
      </Section>
      <Section title="DATE, FROM TODAY TO THE END OF JANUARY">
        <TimePicker testTag="tp-date" kind="date" value={date()} min="2026-12-18" max="2027-01-31" onChange={setDate} />
      </Section>
      <Section title="DATE AND TIME, NOTHING CHOSEN YET">
        <TimePicker testTag="tp-moment" kind="datetime" value={moment()} onChange={setMoment} />
      </Section>
      <Section title="DISABLED">
        <TimePicker testTag="tp-off" value="23:59" enabled={false} />
      </Section>
    </Sheet>
  )
}

export function SliderPage() {
  const versions = ['Mon 09:02', 'Mon 17:40', 'Tue 08:15', 'Wed 11:30', 'Thu 10:05', 'Fri 09:12', 'now']
  const [version, setVersion] = createSignal(3)
  const [share, setShare] = createSignal(25)
  const [shown, setShown] = createSignal(25)
  return (
    <Sheet title="Slider" tag="sl" last={`version ${version()}, share ${share()}`}>
      <Section title="BACK IN TIME, A MARK PER VERSION">
        <Slider
          testTag="sl-history"
          a11yLabel="Version"
          value={version()}
          max={versions.length - 1}
          step={1}
          marks={versions.map((_, i) => i)}
          label={versions[version()]}
          onChange={setVersion}
        />
        <Row>
          <Text weight={1} role="micro" tone="muted">
            Mon
          </Text>
          <Text role="micro" tone="muted">
            now
          </Text>
        </Row>
      </Section>
      <Section title="SHOWS WHILE IT MOVES, SAVES WHEN IT STOPS">
        <Slider
          testTag="sl-share"
          a11yLabel="Share"
          value={shown()}
          step={5}
          hue="teal"
          label={`${shown()}%`}
          onChange={setShown}
          onCommit={setShare}
        />
      </Section>
      <Section title="NO STEP, FROM -1 TO 1">
        <Slider testTag="sl-free" value={0} min={-1} max={1} marks={[0]} onCommit={() => {}} />
      </Section>
      <Section title="TO READ, DISABLED, NO RANGE">
        <Slider testTag="sl-read" value={60} hue="green" />
        <Slider testTag="sl-off" value={40} enabled={false} onCommit={() => {}} />
        <Slider testTag="sl-no-range" value={5} min={10} max={10} onCommit={() => {}} />
      </Section>
    </Sheet>
  )
}
