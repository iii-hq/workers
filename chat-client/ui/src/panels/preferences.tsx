import { Input, Select, SettingsField, SettingsList, Skeleton, StatusPanel, Switch, Toggle } from '@iii-dev/console-ui'
import { CircleAlert } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { Level, Prefs, Quiet, Writer } from '../api'
import { ActButton } from '../bits'
import { Field } from '../form'
import { Group } from '../invites'
import { useChat } from '../model'
import { DAYS, keywordsIn, overNight, quietOf, SERVER_SEES, withDay } from '../people'
import { say } from '../say'
import { useScreen } from '../screen'
import { Part, usePlace } from '../when'
import { Panel } from './panel'

const LEVELS: { value: Level; label: string }[] = [
  { value: 'all', label: 'All new messages' },
  { value: 'mentions', label: 'Mentions and direct messages' },
  { value: 'nothing', label: 'Nothing' },
]
/** A time is typed in parts, and each of them would be one. */
const TYPED_AFTER = 800

export function Preferences({ onClose }: { onClose: () => void }) {
  const { model } = useScreen()
  const prefs = useChat(model, (s) => s.prefs)
  const [problem, setProblem] = useState<string | null>(null)
  const read = useCallback(async () => {
    try {
      await model.readPrefs()
      setProblem(null)
    } catch (error) {
      setProblem(say(error))
    }
  }, [model])
  useEffect(() => void read(), [read])
  return (
    <Panel onClose={onClose} title="Preferences">
      {prefs ? (
        <Settings prefs={prefs} />
      ) : problem ? (
        <StatusPanel
          action={
            <ActButton onAct={read} size="sm" variant="secondary">
              Try again
            </ActButton>
          }
          className="tc-told"
          detail={problem}
          headline="Your preferences did not come"
          icon={<CircleAlert size={16} />}
          role="alert"
          variant="alert"
        />
      ) : (
        [60, 90, 40, 75].map((width) => <Skeleton key={width} style={{ width: `${width}%` }} />)
      )}
    </Panel>
  )
}

/** Kept as soon as it is changed; what could not be kept is said right under it. */
function useKept() {
  const { model } = useScreen()
  const [error, setError] = useState<string | null>(null)
  const keep = async (change: Partial<Prefs>) => {
    setError(null)
    try {
      await model.setPrefs(change)
      return true
    } catch (e) {
      setError(say(e))
      return false
    }
  }
  const wrong: ReactNode = error ? (
    <p className="tc-form__error" role="alert">
      {error}
    </p>
  ) : null
  return { keep, wrong }
}

function Settings({ prefs }: { prefs: Prefs }) {
  const told = useScreen().status.can.people
  const level = useKept()
  const rest = useKept()
  return (
    <>
      <Group title="Notify me about">
        <Select
          aria-label="Notify me about"
          onChange={(value) => void level.keep({ level: value })}
          options={LEVELS}
          sheetTitle="Notify me about"
          value={prefs.level}
        />
        {level.wrong}
        <p className="tc-panel__faint tc-small">A conversation can have its own level, in its Details.</p>
      </Group>
      <Keywords words={prefs.keywords} />
      <QuietHours prefs={prefs} />
      <div className="tc-hours">
        <SettingsList className="tc-switch">
          <SettingsField
            controlSize="fit"
            label="Sound"
            layout="inline"
            renderControl={(control) => (
              <Switch
                {...control}
                checked={prefs.sound}
                onChange={(e) => void rest.keep({ sound: e.target.checked })}
              />
            )}
          />
          <SettingsField
            controlSize="fit"
            description="This machine opens the link and sends its title and picture along."
            label="Previews for links I send"
            layout="inline"
            renderControl={(control) => (
              <Switch
                {...control}
                checked={prefs.previews}
                onChange={(e) => void rest.keep({ previews: e.target.checked })}
              />
            )}
          />
        </SettingsList>
        {rest.wrong}
      </div>
      <Writers />
      {told ? (
        <div>
          <p className="tc-panel__faint tc-small">{SERVER_SEES}</p>
        </div>
      ) : null}
    </>
  )
}

/** Whom the person lets write down what they say. There is nothing to say while it is nobody. */
function Writers() {
  const { model } = useScreen()
  const [services, setServices] = useState<readonly Writer[]>([])
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let here = true
    model.call<{ services: Writer[] }>('voice::agreed').then(
      (answer) => here && setServices(answer.services),
      () => {},
    )
    return () => {
      here = false
    }
  }, [model])
  const stop = async (service: string) => {
    setError(null)
    try {
      await model.call('voice::forget', { service })
      setServices((all) => all.filter((s) => s.service !== service))
    } catch (e) {
      setError(say(e))
    }
  }
  if (services.length === 0) return null
  return (
    <div className="tc-hours">
      <SettingsList className="tc-switch">
        {services.map(({ service, name }) => (
          <SettingsField
            controlSize="fit"
            key={service}
            label={`${name} writes the words of your voice messages down`}
            layout="inline"
            // Without the row's id: a press on its words would be one on the button.
            renderControl={() => (
              <ActButton
                aria-label={`Stop ${name}`}
                onAct={() => stop(service)}
                size="sm"
                type="button"
                variant="secondary"
              >
                Stop
              </ActButton>
            )}
          />
        ))}
      </SettingsList>
      {error ? (
        <p className="tc-form__error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}

function Keywords({ words }: { words: readonly string[] }) {
  const { keep, wrong } = useKept()
  const kept = words.join(', ')
  /** Null while nobody writes in it: it shows what is kept, also what another machine changed. */
  const [text, setText] = useState<string | null>(null)
  const save = async () => {
    if (text === null) return
    const next = keywordsIn(text)
    // What could not be kept stays in the field, over the reason.
    if (next.join(', ') === kept || (await keep({ keywords: next }))) setText(null)
  }
  const last = useRef(save)
  last.current = save
  // A panel that is closed right after keeps what was typed.
  useEffect(() => () => void last.current(), [])
  return (
    <Group title="Keywords">
      <Input
        aria-label="Keywords"
        onBlur={() => void save()}
        onChange={setText}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.nativeEvent.isComposing) void save()
        }}
        placeholder="billing, invoice"
        value={text ?? kept}
      />
      {wrong}
      <p className="tc-panel__faint tc-small">
        You get a notice when somebody writes one of them, and find it in Activity. Put a comma between two.
      </p>
    </Group>
  )
}

function QuietHours({ prefs }: { prefs: Prefs }) {
  const { keep, wrong } = useKept()
  const { zone } = usePlace()
  const quiet = quietOf(prefs, zone)
  const on = prefs.quiet !== null && !prefs.quiet.off
  const change = (next: Quiet) => void keep({ quiet: next })
  return (
    <div className="tc-hours">
      <SettingsList className="tc-switch">
        <SettingsField
          controlSize="fit"
          description="No notices at these times"
          label="Quiet hours"
          layout="inline"
          renderControl={(control) => (
            <Switch {...control} checked={on} onChange={(e) => change({ ...quiet, off: !e.target.checked })} />
          )}
        />
      </SettingsList>
      {on ? (
        <>
          {/* biome-ignore lint/a11y/useSemanticElements: a fieldset can not be the grid the days stand in */}
          <div aria-label="Days" className="tc-days" role="group">
            {DAYS.map((name, i) => (
              <Toggle
                aria-label={name}
                key={name}
                onPressedChange={(pressed) => change(withDay(quiet, i + 1, pressed))}
                pressed={quiet.days.includes(i + 1)}
                size="sm"
                variant="outline"
              >
                {name.slice(0, 3)}
              </Toggle>
            ))}
          </div>
          <div className="tc-when">
            <Field label="From">
              {(id) => <Time id={id} onChange={(from) => change({ ...quiet, from })} value={quiet.from} />}
            </Field>
            <Field label={overNight(quiet) ? 'To, the next day' : 'To'}>
              {(id) => <Time id={id} onChange={(to) => change({ ...quiet, to })} value={quiet.to} />}
            </Field>
          </div>
        </>
      ) : null}
      {wrong}
    </div>
  )
}

function Time({ id, value, onChange }: { id: string; value: string; onChange: (time: string) => void }) {
  const [typed, setTyped] = useState<string | null>(null)
  const last = useRef({ typed, value, onChange })
  last.current = { typed, value, onChange }
  const done = useCallback(() => {
    const { typed, value, onChange } = last.current
    if (typed && typed !== value) onChange(typed)
    setTyped(null)
  }, [])
  useEffect(() => {
    // An empty field is one that is being typed in.
    if (!typed) return
    const timer = setTimeout(done, TYPED_AFTER)
    return () => clearTimeout(timer)
  }, [typed, done])
  // A panel that is closed right after keeps what was typed.
  useEffect(() => done, [done])
  return <Part id={id} onBlur={done} onChange={setTyped} type="time" value={typed ?? value} />
}
