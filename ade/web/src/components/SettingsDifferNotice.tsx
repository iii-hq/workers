import { Button } from '@/components/shadcn/button'
import { useAppearance } from '@/lib/appearance-prefs'
import {
  settleDifferences,
  useDifferences,
} from '@/lib/personal/personal-setting'

/**
 * Asked once in a browser that had settings of its own before they followed
 * the person, when another device's took their place. It is there again after
 * a reload until one of the two is pressed; an agent's change of the look,
 * which stands in the same place, goes first.
 */
export function SettingsDifferNotice() {
  const differences = useDifferences()
  const [{ agentLook }] = useAppearance()
  const shown = agentLook ? [] : differences
  const [first] = shown
  const alone = shown.length === 1
  return (
    <>
      {/* Always there: a screen reader only hears a place it knows. */}
      <span role="status" className="sr-only">
        {first
          ? 'This browser had other settings than your other device.'
          : null}
      </span>
      {first ? (
        <section
          aria-label="Settings of this browser"
          className="fixed inset-x-4 top-30 z-40 mx-auto flex max-w-sm flex-col gap-2 rounded-lg bg-popover px-4 py-3 font-sans text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge"
        >
          <p>
            {alone
              ? `${first.name}: this browser had ${first.had}, your other device has ${first.now}. Use ${first.had} everywhere?`
              : 'This browser had other settings than your other device. Use them everywhere?'}
          </p>
          {alone ? null : (
            <ul className="flex max-h-48 flex-col gap-1 overflow-y-auto text-muted-foreground">
              {shown.map(({ id, name, had, now }) => (
                <li key={id}>
                  {name}: <span className="text-ink">{had}</span>, now {now}
                </li>
              ))}
            </ul>
          )}
          <div className="flex gap-2">
            <Button
              type="button"
              size="sm"
              variant="secondary"
              onClick={() => settleDifferences(true)}
            >
              Use everywhere
            </Button>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => settleDifferences(false)}
            >
              No
            </Button>
          </div>
        </section>
      ) : null}
    </>
  )
}
