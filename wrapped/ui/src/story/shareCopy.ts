// After T3 Code's `WrappedStory.tsx`: see NOTICE.
import type { Report } from '../../../src/report/types'
import * as format from './format'
import type { ShareCardCopy } from './shareCard'

const plural = (n: number, one: string, other: string) => (n === 1 ? one : other)

/** The words on the card, beside the numbers. */
export function shareCopyOf(report: Report, locale: string): ShareCardCopy {
  const days = report.mainModel?.ranking[0]?.days ?? 0
  const agents = Math.max(1, report.peakAgents)
  return {
    locale,
    mainModel: 'My main model',
    mainModelDays: `for ${format.count(days, locale)} ${plural(days, 'day', 'days')}`,
    prompts: plural(report.prompts, 'prompt', 'prompts'),
    longestThread: plural(report.longestThread?.prompts ?? 0, 'prompt in one chat', 'prompts in one chat'),
    threads: plural(report.settledThreads, 'chat done', 'chats done'),
    agents: plural(agents, 'agent at once', 'agents at once'),
    activeDays: plural(report.daily.length, 'active day', 'active days'),
    workdayHours: plural(
      Math.round(report.workday?.agentHours ?? 0),
      'agent hour in one day',
      'agent hours in one day',
    ),
    busiestHour: 'my busiest hour',
    others: 'Others',
    wrapped: `Wrapped ${report.year}`,
  }
}
