// The configured workspace tab limit, read from the engine's `console`
// configuration entry (`tabs.limit`) the same way the traces preferences
// are. The entry is shared by every browser pointing at this engine and is
// edited through the ADE configuration form, so a change there reaches the
// strip on the next read without any code knowing the number.

import { parseTabLimit } from '@/lib/tab-limit'
import { useConsoleConfig } from './use-console-config'

export function useTabLimit(): number {
  return parseTabLimit(useConsoleConfig().data)
}
