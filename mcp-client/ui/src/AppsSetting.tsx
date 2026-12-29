import { Button, type ExtensionIii, SegmentedControl, SettingsField, SettingsList } from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import {
  type AppChoice,
  type AppServers,
  appsRow,
  CHOICES,
  choiceOf,
  OWN_CHOICES,
  waitsForAYes,
  whyNot,
} from './apps-setting'

/** Whether the server's MCP Apps show in the chat. The harness keeps the choice, so without one that shows apps there
 * is nothing here. */
export function AppsSetting({ iii, server }: { iii: ExtensionIii; server: string }) {
  const [known, setKnown] = useState<AppServers | null>(null)
  const [error, setError] = useState<string>()
  // The last change wins, whatever order the answers come in.
  const turn = useRef(0)

  useEffect(() => {
    const mine = ++turn.current
    iii.call<AppServers>('harness::app::servers', {}).then(
      (now) => mine === turn.current && setKnown(now),
      () => mine === turn.current && setKnown(null),
    )
  }, [iii])

  const row = known && appsRow(known, server)
  if (!known || !row) return null
  const own = { server: row.server, namespace: row.namespace, identity: row.identity }
  const waits = waitsForAYes(known, row)
  const choose = (choice: AppChoice | null, of: { server?: string; namespace?: string; identity?: string }) => {
    const mine = ++turn.current
    const before = known
    setError(undefined)
    setKnown(choiceOf(known, choice, of))
    iii.call<AppServers>('harness::app::choose', { ...of, choice }).then(
      (now) => mine === turn.current && setKnown(now),
      (why) => {
        if (mine !== turn.current) return
        setKnown(before)
        setError(whyNot(why))
        // It may be another server by now: the row says so.
        iii.call<AppServers>('harness::app::servers', {}).then(
          (now) => mine === turn.current && setKnown(now),
          () => {},
        )
      },
    )
  }
  return (
    <section className="mcp-ui-card mcp-ui-form" aria-label="Apps in the chat">
      <div className="mcp-ui-card-head">
        <h3 className="mcp-ui-card-title">Apps in the chat</h3>
      </div>
      <div className="mcp-ui-card-body">
        <SettingsList className="mcp-ui-settings">
          <SettingsField
            label={server}
            description={
              row.changed
                ? `Another server than the one you know stands behind ${server}. ${waits ? "Its apps don't show until you say so." : "Its apps don't show."}`
                : 'Some tools bring an app along. The chat shows a picture of it under the call.'
            }
            error={error}
            layout="stacked"
            renderControl={() => (
              <div className="mcp-ui-apps-choice">
                <SegmentedControl
                  variant="radio"
                  aria-label={`Apps of ${server} in the chat`}
                  value={row.choice ?? 'all'}
                  options={OWN_CHOICES}
                  onChange={(next) => choose(next === 'all' ? null : next, own)}
                />
                {/* "Show" can be the choice already, and pressing it again says nothing. */}
                {waits ? (
                  <Button variant="secondary" size="sm" onClick={() => choose('show', own)}>
                    Show its apps
                  </Button>
                ) : null}
              </div>
            )}
          />
          <SettingsField
            label="All servers"
            description="For every server without a choice of its own."
            layout="stacked"
            renderControl={() => (
              <SegmentedControl
                variant="radio"
                aria-label="Apps of all servers in the chat"
                value={known.all}
                options={CHOICES}
                onChange={(next) => choose(next, {})}
              />
            )}
          />
        </SettingsList>
      </div>
    </section>
  )
}
