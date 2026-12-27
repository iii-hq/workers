import {
  type ExtensionIii,
  Input,
  type JsonValue,
  Select,
  SettingsList,
  SettingsRow,
  SettingsSection,
  Switch,
} from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import { type PhraseRow, phraseRows, phrasesIn, type SkillRow, savedPhrases, withPhrases } from './phrases-model'

/**
 * The words in a message that ask for a skill, per skill. A skill's own file
 * can list some; what is written here goes before them.
 */
export function SkillPhrases({
  value,
  iii,
  onChange,
}: {
  /** The setting `skill_phrases`. */
  value: JsonValue | undefined
  iii?: Pick<ExtensionIii, 'call'>
  onChange: (next: JsonValue | undefined) => void
}) {
  const [skills, setSkills] = useState<SkillRow[]>([])
  const [failed, setFailed] = useState(false)
  const [added, setAdded] = useState<string[]>([])
  useEffect(() => {
    let left = false
    iii
      ?.call<{ skills?: SkillRow[] }>('directory::skills::list', {}, { timeoutMs: 15_000 })
      .then((answer) => !left && setSkills(answer.skills ?? []))
      .catch(() => !left && setFailed(true))
    return () => {
      left = true
    }
  }, [iii])
  const saved = savedPhrases(value)
  const rows = phraseRows(skills, saved, added)
  const shown = new Set(rows.map((row) => row.id))
  const others = skills.filter((skill) => !shown.has(skill.id))
  const save = (id: string, phrases: string[] | null) => onChange(withPhrases(saved, id, phrases))
  return (
    <SettingsSection
      title="Skill phrases"
      description="Words in your message that ask for a skill, such as “babysit this PR”. Separate them with commas."
    >
      <SettingsList>
        {rows.map((row) => (
          <PhrasesField key={row.id} row={row} onSave={(phrases) => save(row.id, phrases)} />
        ))}
        {others.length > 0 ? (
          <SettingsRow
            data-field="skill_phrases"
            label={<label htmlFor="dir-cfg-skill-phrases-add">Another skill</label>}
            control={
              <Select
                id="dir-cfg-skill-phrases-add"
                name="skill_phrases"
                className="dir-ui-config-control dir-ui-config-select"
                value=""
                options={[
                  { value: '', label: 'Choose a skill' },
                  ...others.map((skill) => ({ value: skill.id, label: skill.title })),
                ]}
                aria-label="Give another skill phrases"
                sheetTitle="Give a skill phrases"
                sheetDescription="Any skill, also one you didn’t write."
                onChange={(id: string) => id && setAdded((ids) => [...ids, id])}
              />
            }
          />
        ) : null}
      </SettingsList>
      {failed ? (
        <p role="status" className="dir-ui-config-notice">
          Your skills couldn’t be loaded. What you saved is kept.
        </p>
      ) : null}
    </SettingsSection>
  )
}

function PhrasesField({ row, onSave }: { row: PhraseRow; onSave: (phrases: string[] | null) => void }) {
  const id = `dir-cfg-skill-phrases-${row.id}`
  const written = row.own?.join(', ') ?? ''
  // Commas and spaces stay as they are typed until the field is left.
  const [draft, setDraft] = useState<string | null>(null)
  useEffect(() => setDraft(null), [written])
  const off = row.own?.length === 0
  // Switched off and on again, the person's phrases are back.
  const last = useRef(row.own)
  if (row.own?.length !== 0) last.current = row.own
  const commit = () => {
    if (draft === null) return
    const phrases = phrasesIn(draft)
    // An empty field: back to what the skill's file says.
    if (phrases.join(', ') !== written) onSave(phrases.length > 0 ? phrases : null)
    setDraft(null)
  }
  return (
    <SettingsRow
      label={
        <label className="dir-ui-config-label" htmlFor={id}>
          {row.title}
        </label>
      }
      description={
        <span id={`${id}-description`}>
          {off
            ? 'Never starts by a phrase.'
            : row.own
              ? 'Your phrases.'
              : row.inFile.length > 0
                ? 'From the skill’s file.'
                : 'No phrases yet.'}
        </span>
      }
      control={
        <span className="dir-ui-config-phrases">
          <Input
            id={id}
            name={id}
            type="text"
            className="dir-ui-config-control"
            value={draft ?? written}
            disabled={off}
            placeholder={row.inFile.join(', ') || 'e.g. babysit, keep an eye on'}
            autoComplete="off"
            aria-describedby={`${id}-description`}
            onChange={setDraft}
            onBlur={commit}
            onKeyDown={(event) => {
              if (event.key === 'Enter') event.currentTarget.blur()
            }}
          />
          <Switch
            checked={!off}
            aria-label={`Phrases for ${row.title}`}
            onChange={(event) => onSave(event.currentTarget.checked ? last.current : [])}
          />
        </span>
      }
    />
  )
}
