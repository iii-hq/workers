import { useEffect, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Switch } from '@/components/shadcn/switch'
import { Textarea } from '@/components/shadcn/textarea'
import {
  canUseOwnCss,
  checkOwnCss,
  MAX_OWN_CSS,
  OWN_CSS_PLACES,
  ownCssIsKept,
  useOwnCss,
  writeOwnCss,
} from '@/lib/own-css/own-css'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const EXAMPLE = `[data-own-css="reply"] {
  font-family: Georgia;
}
[data-own-css="reply"] h2 {
  color: var(--color-accent);
}`

const MOST_NAMED = 8

function Result({ css }: { css: string }) {
  const { count, leftOut } = checkOwnCss(css)
  const named = leftOut.slice(0, MOST_NAMED)
  const more = leftOut.length - named.length
  return (
    <>
      {count === 0
        ? 'Nothing in it works.'
        : `In use: ${count} ${count === 1 ? 'rule' : 'rules'}.`}
      {named.length > 0 ? (
        <>
          {' Left out:'}
          <ul className="mt-1 list-disc pl-5 text-xs">
            {named.map((one) => (
              <li key={one}>{one}</li>
            ))}
            {more > 0 ? <li>and {more} more</li> : null}
          </ul>
        </>
      ) : null}
    </>
  )
}

/** CSS typed in by hand, for this device and for the text of the chat only
 *  (see `lib/own-css`). It counts once "Use it" is pressed. */
export function OwnCssRow({
  onDirtyChange,
}: {
  /** Settings ask before they leave a text that isn't in use yet. */
  onDirtyChange?: (dirty: boolean) => void
}) {
  const [{ on, css }] = useOwnCss()
  const [draft, setDraft] = useState<string | null>(null)
  const [full, setFull] = useState(false)
  const help = useId()
  const works = canUseOwnCss()
  const text = draft ?? css
  const changed = draft !== null && draft !== css
  const tooLong = text.length > MAX_OWN_CSS

  useEffect(() => {
    onDirtyChange?.(changed)
    return () => onDirtyChange?.(false)
  }, [changed, onDirtyChange])

  const save = () => {
    writeOwnCss({ css: text, on: true })
    setFull(!ownCssIsKept())
    setDraft(null)
  }

  return (
    <SettingsRow
      id={GENERAL_ANCHOR.ownCss}
      layout="stacked"
      label="Your own CSS"
      description={
        works
          ? 'For the text of the chat and the list of chats. Approvals, questions and dialogs always keep their look.'
          : 'This browser is too old for it. It needs a newer version.'
      }
      control={
        <div className="flex w-full min-w-0 flex-col items-start gap-3">
          <span className="flex items-center gap-2 text-sm">
            <Switch
              aria-label="Your own CSS"
              checked={on && works}
              disabled={!works || (!on && !css)}
              onCheckedChange={(next) => writeOwnCss({ on: next })}
            />
            {on && works ? 'On' : 'Off'}
          </span>
          <Textarea
            aria-label="CSS"
            aria-describedby={help}
            className="max-h-96 min-h-32"
            disabled={!works}
            aria-invalid={tooLong}
            placeholder={EXAMPLE}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            value={text}
            onChange={(event) => setDraft(event.target.value)}
          />
          <div id={help} className="text-sm text-muted-foreground">
            It works in these places:
            <ul className="mt-1 list-disc pl-5">
              {Object.entries(OWN_CSS_PLACES).map(([place, what]) => (
                <li key={place}>
                  <code className="font-mono text-xs [overflow-wrap:anywhere]">
                    [data-own-css="{place}"]
                  </code>{' '}
                  {what}
                </li>
              ))}
            </ul>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              variant="outline"
              disabled={!works || !changed || tooLong}
              focusableWhenDisabled
              onClick={save}
            >
              Use it
            </Button>
            <Button
              type="button"
              variant="ghost"
              disabled={!changed}
              focusableWhenDisabled
              onClick={() => setDraft(null)}
            >
              Undo changes
            </Button>
          </div>
          {/* Always there: a screen reader only hears a place it knows. */}
          <div
            aria-live="polite"
            className="w-full text-sm text-muted-foreground [overflow-wrap:anywhere]"
          >
            {tooLong
              ? `Too long: ${text.length.toLocaleString()} of ${MAX_OWN_CSS.toLocaleString()} characters.`
              : null}
            {works && on && css && !changed ? <Result css={css} /> : null}
            {full
              ? ' This browser had no room to keep it: it counts until you reload.'
              : null}
          </div>
        </div>
      }
    />
  )
}
