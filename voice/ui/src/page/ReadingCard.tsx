/**
 * How this person likes to be read to: kept in their browser, for every chat and
 * every voice. Who reads aloud, and with which model, is the engine's choice for
 * everybody, on Setup; it is named here, with the way there.
 */

import { type Host, Input, ShadcnButton, Switch } from '@iii-dev/console-ui'
import { useMemo } from 'react'
import { type Choice, optionOf, useChoices } from '../lib/choices'
import { changeReading, DEFAULT_READING, isTheirs, READING_SPEEDS, useReadingSettings } from '../lib/reading-settings'
import { hasOwnVolume } from '../lib/playback'
import { VoicePicker } from '../lib/VoicePicker'
import { OptionSelect } from '../ui/option-select'
import { Fact, Facts, SectionCard } from './shared'

const LANGUAGES = ['ar', 'cs', 'da', 'de', 'el', 'en', 'es', 'fi', 'fr', 'hi', 'hu', 'it', 'ja', 'ko', 'nl', 'no', 'pl', 'pt', 'ro', 'ru', 'sv', 'tr', 'uk', 'zh']

function languageOptions(chosen: string) {
  const names = new Intl.DisplayNames(undefined, { type: 'language', fallback: 'code' })
  const codes = chosen && !LANGUAGES.includes(chosen) ? [chosen, ...LANGUAGES] : LANGUAGES
  const named = codes.map((value) => ({ value, label: names.of(value) ?? value }))
  return [{ value: '', label: 'By itself', description: 'The voice reads what it finds.' }, ...named.sort((a, b) => a.label.localeCompare(b.label))]
}

/** `voiceChat`: that part is switched on. */
export function ReadingCard({ host, voiceChat, onSetup }: { host: Host; voiceChat: boolean; onSetup: () => void }) {
  const settings = useReadingSettings()
  const { choices } = useChoices(host)
  const reading = choices?.reading ?? null
  const option = reading?.chosen ? optionOf(reading, reading.chosen) : undefined
  const model = option?.models?.find((one) => one.id === option.model)?.name ?? option?.model
  const changed = Object.entries(settings).some(([key, value]) => value !== DEFAULT_READING[key as keyof typeof DEFAULT_READING])
  const speed = useMemo(() => new Intl.NumberFormat(), [])
  const volumeIsOurs = useMemo(hasOwnVolume, [])

  return (
    <SectionCard
      title="How you like it read"
      description="For you, in this browser: every chat and every voice follows it."
      actions={changed ? <ShadcnButton variant="ghost" size="sm" onClick={() => changeReading({ ...DEFAULT_READING })}>Back to the start</ShadcnButton> : null}
    >
      <Facts>
        <Fact label="Speed" hint="Also in the player while something is read.">
          <OptionSelect aria-label="Reading speed" value={settings.speed === null ? '' : String(settings.speed)}
            onChange={(next) => changeReading({ speed: next ? Number(next) : null })}
            options={[{ value: '', label: 'As it comes', description: 'The pace that is set for the engine.' },
              ...READING_SPEEDS.map((value) => ({ value: String(value), label: `${speed.format(value)}×` }))]} />
        </Fact>
        {volumeIsOurs ? <Fact label="Volume">
          <input type="range" className="voice-range" min={0} max={1} step={0.05} value={settings.volume} aria-label="Reading volume"
            onChange={(event) => changeReading({ volume: Number(event.target.value) })} />
        </Fact> : null}
        {option ? <YourVoice host={host} option={option} /> : null}
        <Fact label="Language" hint="Only if a voice gets it wrong by itself. A voice on this machine has to speak it.">
          <OptionSelect aria-label="Reading language" value={settings.language} onChange={(language) => changeReading({ language })}
            options={languageOptions(settings.language)} />
        </Fact>
        {voiceChat ? <Fact label="Read new answers by themselves" hint="In the chat you have open, while the answer is written. Stop in the player ends it for that chat.">
          <Switch aria-label="Read new answers by themselves" checked={settings.auto} onChange={(event) => changeReading({ auto: event.target.checked })} />
        </Fact> : null}
        <Fact label="Read code" hint="Blocks of code, line by line.">
          <Switch aria-label="Read code" checked={settings.code} onChange={(event) => changeReading({ code: event.target.checked })} />
        </Fact>
        <Fact label="Read tables">
          <Switch aria-label="Read tables" checked={settings.tables} onChange={(event) => changeReading({ tables: event.target.checked })} />
        </Fact>
        <Fact label="Read web addresses" hint="As the site they lead to. The words of a link are always read.">
          <Switch aria-label="Read web addresses" checked={settings.links} onChange={(event) => changeReading({ links: event.target.checked })} />
        </Fact>
        <Fact label="Who reads aloud" hint="For everybody on this engine.">
          <span className="voice-choice">
            <span className="voice-row-value">{option ? [option.name, model].filter(Boolean).join(' · ') : 'Nobody yet'}</span>
            <ShadcnButton variant="secondary" size="sm" onClick={onSetup}>Change</ShadcnButton>
          </span>
        </Fact>
      </Facts>
    </SectionCard>
  )
}

/** A voice of your own beside the one that is set for the engine, from the same service. */
function YourVoice({ host, option }: { host: Host; option: Choice }) {
  const { voice } = useReadingSettings()
  if (!option.voices || option.types_model) return null
  const reads = { option: option.id, model: option.model || null }
  const yours = voice && isTheirs(voice, reads) ? voice : null
  const choose = (id: string, name: string) => changeReading({ voice: id ? { ...reads, id, name: name || id } : null })
  const usual = yours ? 'It reads every language.'
    : voice ? `${voice.name} waits: you chose it while another service or model read.`
      : option.voice?.name ? `The one set for the engine is ${option.voice.name}.` : undefined
  return (
    <Fact label="Voice" hint={usual}>
      <span className="voice-choice">
        {option.voices === 'list' ? (
          <VoicePicker iii={host.iii} option={option.id} service={option.name} model={option.model}
            value={yours?.id ?? option.voice?.id ?? ''} name={yours?.name ?? option.voice?.name} onChange={choose} />
        ) : (
          <Input aria-label="Your voice" value={yours?.id ?? ''} preserveCase onChange={(id: string) => choose(id.trim(), '')} />
        )}
        {voice ? <ShadcnButton variant="ghost" size="sm" onClick={() => changeReading({ voice: null })}>The engine's</ShadcnButton> : null}
      </span>
    </Fact>
  )
}
