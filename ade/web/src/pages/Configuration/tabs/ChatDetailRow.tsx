import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  CHAT_DETAIL_OPTIONS,
  type ChatDetail,
  saveChatDetail,
  useChatDetail,
} from '@/lib/chat-detail'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** Settings › Chat › "Detail in chats": how much of the agent's work shows. */
export function ChatDetailRow() {
  const detail = useChatDetail()
  const chosen = CHAT_DETAIL_OPTIONS.find((option) => option.value === detail)
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.chatDetail}
      label="Detail in chats"
      description={
        detail === 'all'
          ? chosen?.description
          : `${chosen?.description} Approvals and questions always show, failures while the agent works.`
      }
      control={
        <Select
          value={detail}
          onValueChange={(value) => saveChatDetail(value as ChatDetail)}
          items={CHAT_DETAIL_OPTIONS}
        >
          <SelectTrigger aria-label="Detail in chats" className="min-w-48">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {CHAT_DETAIL_OPTIONS.map((option) => (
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
