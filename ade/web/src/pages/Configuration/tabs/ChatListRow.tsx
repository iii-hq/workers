import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  BUILT_IN_PART,
  chooseChatList,
  useChatLists,
  useChosenChatList,
} from '@/lib/chat-parts'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** Which list the chats stand in. Hidden while no worker offers one. */
export function ChatListRow() {
  const lists = useChatLists()
  const chosen = useChosenChatList()
  if (lists.length === 0 && chosen === BUILT_IN_PART) return null
  const options = [
    { value: BUILT_IN_PART, label: "The ADE's own" },
    ...lists.map(({ key, title, path }) => ({
      value: key,
      label: `${title} (${path})`,
    })),
  ]
  const current = lists.find((list) => list.key === chosen)
  if (chosen !== BUILT_IN_PART && !current)
    options.push({ value: chosen, label: `${chosen}, not running` })
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.chatList}
      label="Chat list"
      description={
        current
          ? [current.description, `From ${current.path}.`]
              .filter(Boolean)
              .join(' ')
          : 'How your chats are listed, in this browser.'
      }
      control={
        <Select
          value={chosen}
          onValueChange={(value) => chooseChatList(value as string)}
          items={options}
        >
          <SelectTrigger aria-label="Chat list" className="min-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent
            align="end"
            className="w-auto min-w-(--anchor-width) max-w-(--available-width)"
          >
            {options.map(({ value, label }) => (
              <SelectItem key={value} value={value}>
                <span className="whitespace-normal wrap-anywhere">{label}</span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
