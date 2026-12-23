/**
 * Catalogue 5, time: a Countdown of each kind (one ends), a Slider, a
 * TimePicker and a Sentence that edit one schedule, a Timeline with every
 * kind of mark, a Dial and a HeatGrid. Each event writes what it got in the
 * `last` Text.
 */
import {
  Column,
  Countdown,
  createSignal,
  Dial,
  defineApp,
  HeatGrid,
  Page,
  Scroll,
  Sentence,
  Slider,
  Text,
  Timeline,
  TimePicker,
} from '@iii-dev/native-ui'

/** Friday 18 December 2026, 14:26 UTC: what the host's clock says when the flow starts. */
const NOW = Date.UTC(2026, 11, 18, 14, 26)
const SECOND = 1000
const MIN = 60 * SECOND
const HOUR = 60 * MIN
const ZONE = 'America/Sao_Paulo'

function Root() {
  const [last, setLast] = createSignal('')
  const [jitter, setJitter] = createSignal(10)
  const [time, setTime] = createSignal('09:00')
  const [slot, setSlot] = createSignal<string>()
  const [track, setTrack] = createSignal<string>()
  const [minute, setMinute] = createSignal(540)
  const [cell, setCell] = createSignal<[number, number]>()
  return (
    <Page title="Time">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Countdown
            testTag="ring"
            until={NOW + 3 * MIN + 12 * SECOND}
            from={NOW - 11 * MIN - 48 * SECOND}
            kind="ring"
            hue="blue"
            size={160}
            role="display"
          />
          <Countdown testTag="digits" until={NOW + 62 * MIN} role="heading" tone="warning" />
          <Countdown testTag="words" until={NOW + 3 * 24 * HOUR} kind="text" role="small" />
          <Countdown
            testTag="bar"
            until={NOW + 8 * SECOND}
            from={NOW - 2 * SECOND}
            kind="bar"
            onEnd={() => setLast('bar ended')}
          />
          <Countdown testTag="late" until={NOW - MIN} onEnd={() => setLast('late ended')} />
          <Slider
            testTag="jitter"
            a11yLabel="Jitter"
            value={jitter()}
            max={60}
            step={5}
            marks={[0, 30, 60]}
            label={`${jitter()} s`}
            hue="teal"
            onChange={setJitter}
            onCommit={(v) => setLast(`jitter ${v}`)}
          />
          <Slider testTag="stubborn" value={0.25} max={1} onChange={() => {}} />
          <Slider testTag="off" value={40} enabled={false} />
          <Sentence
            testTag="sentence"
            parts={[
              'Every',
              { id: 'days', text: 'weekday', label: 'days' },
              'at',
              { id: 'time', text: time(), label: 'time' },
              ', São Paulo time.',
            ]}
            active={slot()}
            onSelect={setSlot}
          />
          <TimePicker testTag="time" value={time()} step={15} onChange={setTime} />
          <TimePicker
            testTag="date"
            kind="date"
            value="2026-12-18"
            min="2026-12-18"
            max="2027-12-31"
            onChange={(v) => setLast(`date ${v}`)}
          />
          <TimePicker testTag="moment" kind="datetime" onChange={(v) => setLast(`moment ${v}`)} />
          <Timeline
            testTag="timeline"
            from={NOW - 12 * HOUR}
            to={NOW + 12 * HOUR}
            now
            zone={ZONE}
            selected={track()}
            tracks={[
              {
                id: 'nightly-report',
                label: 'nightly-report',
                detail: 'every day at 02:00',
                hue: 'blue',
                marks: [
                  { id: 'r1', at: NOW - 9 * HOUR - 26 * MIN, for: 4 * MIN },
                  { id: 'r2', at: NOW + 14 * HOUR - 26 * MIN },
                ],
              },
              {
                id: 'sync-orders',
                label: 'sync-orders',
                detail: 'every 5 min',
                hue: 'teal',
                band: { every: 5 * MIN },
                marks: [
                  { id: 'f1', at: NOW - 70 * MIN, for: 20 * SECOND, state: 'failed' },
                  { id: 'run', at: NOW - 40 * SECOND, state: 'running' },
                  { at: NOW - 3 * HOUR, state: 'missed' },
                ],
              },
              { id: 'invoices', label: 'invoices', hue: 'amber', marks: [], note: 'Next Mon 08:00' },
            ]}
            highlights={[{ at: NOW + 34 * MIN, for: 5 * MIN, tone: 'warning', label: 'two start together' }]}
            onSelect={(id, mark) => {
              setTrack(id)
              setLast(`timeline ${id} ${mark}`)
            }}
          />
          <Timeline testTag="dense" dense labelWidth={64} tracks={[{ id: 'a', label: 'a', marks: [] }]} />
          <Dial
            testTag="dial"
            value={minute()}
            now
            zone={ZONE}
            size={240}
            marks={[
              { id: 'nightly-report', minute: 120, hue: 'blue', label: 'nightly-report' },
              { id: 'backup', minute: 120, hue: 'purple', label: 'backup' },
              { id: 'digest', minute: 1080, state: 'failed' },
            ]}
            onCommit={setMinute}
            onSelect={(id) => setLast(`dial ${id}`)}
          />
          <HeatGrid
            testTag="week"
            rows={['Today', 'Tomorrow']}
            details={['18 Dec', '19 Dec']}
            columns={['00', '', '04', '', '08', '']}
            hue="green"
            cells={[
              { r: 0, c: 1, dots: ['blue', 'teal'], tone: 'warning', label: 'Today 02:00, 2 schedules' },
              { r: 0, c: 4, dots: ['amber'], dim: true },
              { r: 1, c: 5, level: 0.5 },
            ]}
            selected={cell()}
            onSelect={(r, c) => setCell([r, c])}
          />
          <Text testTag="last">{last()}</Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
