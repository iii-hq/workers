import { Switch } from '@/components/shadcn/switch'
import { useWorkerPresence } from '@/hooks/use-worker-presence'
import {
  saveSkillMeaningOn,
  useSkillMeaningOn,
} from '@/lib/skill-meaning-source'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** Settings › Chat › "Skills by meaning": what it does, what leaves the page
 *  for it, and why it can't be on. */
export function SkillMeaningRow({ probe }: { probe: boolean }) {
  const on = useSkillMeaningOn()
  const judge = useWorkerPresence({
    workerName: 'judge',
    watchFnId: 'ade::skill-meaning-judge-watch',
    enabled: probe,
  })
  const canAsk = judge.present && !judge.loading
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.skillMeaning}
      label="Skills by meaning"
      description="Offers a skill that fits a sentence, without its phrase. The sentences you write go to your judge’s provider while you write, before you send, and it may charge for them. Tab takes an offer."
      meta={
        judge.present || judge.loading
          ? undefined
          : 'Off: the judge worker isn’t running.'
      }
      control={
        <Switch
          aria-label="Skills by meaning"
          checked={on && canAsk}
          disabled={!canAsk}
          onCheckedChange={saveSkillMeaningOn}
        />
      }
    />
  )
}
