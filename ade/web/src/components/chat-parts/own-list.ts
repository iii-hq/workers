import { ConversationSidebar } from '@/components/sidebar/ConversationSidebar'
import { BUILT_IN_PART, chatLists } from '@/lib/chat-parts'

/** The console's own list, offered as any other. */
chatLists.offer({
  key: BUILT_IN_PART,
  title: "The ADE's own",
  Component: ConversationSidebar,
})
