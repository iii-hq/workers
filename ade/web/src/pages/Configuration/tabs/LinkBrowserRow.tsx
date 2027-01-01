import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import {
  BROWSER_PAGE_ID,
  LINK_CHOICES,
  type LinkChoice,
  opensAddresses,
  saveLinkChoice,
  useLinkChoice,
} from '@/lib/open-link'
import { useExtPages } from '@/lib/ui-slots'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const LABELS: Record<LinkChoice, string> = {
  own: 'Your browser',
  'own-all': 'Your browser, localhost too',
  iii: "iii's browser",
}
const OPTIONS = LINK_CHOICES.map((value) => ({ value, label: LABELS[value] }))

function describe(choice: LinkChoice, hasBrowser: boolean): string {
  if (!hasBrowser)
    return "iii's browser isn't there, so every link opens in yours."
  if (choice === 'own')
    return "Links to localhost open in iii's browser, on the machine iii runs on."
  if (choice === 'own-all')
    return 'localhost is then the computer you read the chat on.'
  const key = shortcutPlatform() === 'mac' ? 'Cmd' : 'Ctrl'
  return `Beside the chat. Hold ${key} while you click for your own.`
}

/** Settings › Chat: which browser a click on a link in a chat opens. */
export function LinkBrowserRow() {
  const choice = useLinkChoice()
  const hasBrowser = useExtPages().some(
    (page) => page.id === BROWSER_PAGE_ID && opensAddresses(page),
  )
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.linkBrowser}
      label="Open links in"
      description={describe(choice, hasBrowser)}
      control={
        <Select
          value={choice}
          onValueChange={(value) => saveLinkChoice(value as LinkChoice)}
          items={OPTIONS}
        >
          <SelectTrigger aria-label="Open links in" className="h-9 min-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {OPTIONS.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
