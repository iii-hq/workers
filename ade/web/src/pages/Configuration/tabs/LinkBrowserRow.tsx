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
  type LinkBrowser,
  opensAddresses,
  saveLinkBrowser,
  useLinkBrowser,
} from '@/lib/open-link'
import { useExtPages } from '@/lib/ui-slots'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const OPTIONS: { value: LinkBrowser; label: string }[] = [
  { value: 'own', label: 'Your browser' },
  { value: 'iii', label: "iii's browser" },
]

function describe(browser: LinkBrowser, hasBrowser: boolean): string {
  if (!hasBrowser)
    return "iii's browser isn't there, so every link opens in yours."
  if (browser === 'own')
    return "Links to localhost open in iii's browser, on the machine iii runs on."
  const key = shortcutPlatform() === 'mac' ? 'Cmd' : 'Ctrl'
  return `Beside the chat. Hold ${key} while you click for your own.`
}

/** Settings › Chat: which browser a click on a link in a chat opens. */
export function LinkBrowserRow() {
  const browser = useLinkBrowser()
  const hasBrowser = useExtPages().some(
    (page) => page.id === BROWSER_PAGE_ID && opensAddresses(page),
  )
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.linkBrowser}
      label="Open links in"
      description={describe(browser, hasBrowser)}
      control={
        <Select
          value={browser}
          onValueChange={(value) => saveLinkBrowser(value as LinkBrowser)}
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
