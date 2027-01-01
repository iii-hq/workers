import { useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import {
  PanelDialogContent,
  PanelDialogDescription,
  PanelDialogHeader,
  PanelDialogTitle,
} from '@/components/ui/FormDialog'
import { getDefaultBackend } from '@/lib/backend'
import { followEngineName } from '@/lib/engine-name'
import {
  bootEngineId,
  forgetEngineStorage,
  takeWaitingEngine,
} from '@/lib/engine-storage'
import {
  cancelSwitch,
  confirmSwitch,
  ENGINE_RELOAD_STUCK_MS,
  finishSwitch,
  getSwitchState,
  stayAfterSwitch,
  switchEngine,
  useEngineSwitch,
} from '@/lib/engine-switch'
import {
  type EngineChoice,
  engineChoices,
  HOME_ENGINE_ID,
  removeSavedEngine,
  setEngineTrust,
  shownAddress,
  takeArriving,
} from '@/lib/engines'
import { getIiiClient } from '@/lib/iii-client'
import { getWorkerPagesOff } from '@/lib/ui-slots'
import { AddEngineDialog } from './AddEngineDialog'
import { EngineList, openEnginesPage, useEngineChoices } from './EngineList'
import { EngineOverlayCard } from './EngineOverlayCard'
import { engineUi, useEngineUi } from './engine-ui'
import { RemoveEngineDialog } from './RemoveEngineDialog'

/** Read once per page: the engine a switch reloaded this page onto. */
const arrivingName = typeof window === 'undefined' ? null : takeArriving()
/** The longest "Connecting to …" covers a page that can't connect. */
const ARRIVING_MAX_MS = 10_000

let homeAddress: Promise<string | undefined> | null = null

/**
 * The home engine's address, as the ADE worker reports it on `/runtime`
 * (fetched again only after a failure).
 */
function fetchHomeAddress(): Promise<string | undefined> {
  if (!homeAddress) {
    homeAddress = fetch(new URL('./runtime', window.location.href), {
      cache: 'no-store',
    })
      .then((r) => (r.ok ? r.json() : {}))
      .then((v: { engine_url?: unknown }) =>
        typeof v.engine_url === 'string' && v.engine_url
          ? v.engine_url
          : undefined,
      )
      .catch(() => {
        homeAddress = null
        return undefined
      })
  }
  return homeAddress
}

export function useHomeAddress(enabled = true): string | undefined {
  const [address, setAddress] = useState<string>()
  useEffect(() => {
    if (!enabled) return
    let live = true
    void fetchHomeAddress().then((a) => {
      if (live) setAddress(a)
    })
    return () => {
      live = false
    }
  }, [enabled])
  return address
}

/**
 * Take an engine out of the list. The one this tab is on moves the tab home.
 * `false` when the browser refused to keep the change.
 */
export function forgetEngine(
  engine: EngineChoice,
  choices: readonly EngineChoice[],
): boolean {
  if (engine.id === bootEngineId()) {
    // Kept until the move home succeeds: a failed check leaves this tab on
    // the engine, still in the list.
    const home = choices.find((c) => c.id === HOME_ENGINE_ID)
    if (home) void switchEngine(home, { removing: engine.id })
    return true
  }
  if (!removeSavedEngine(engine.id)) return false
  forgetEngineStorage(engine.id)
  return true
}

/**
 * Everything the engine switcher opens over the page, in one place: the
 * engines dialog (the list outside the header), the add form, the remove and
 * trust confirmations, and the overlay a switch shows. Mounted once by each
 * shell.
 */
export function EngineHost({
  enabled = getDefaultBackend().id === 'real',
}: {
  enabled?: boolean
}) {
  const ui = useEngineUi()
  const home = useHomeAddress(enabled)
  const choices = useEngineChoices(home)
  const currentId = bootEngineId()
  useEffect(
    () => (enabled ? followEngineName(currentId) : undefined),
    [enabled, currentId],
  )
  if (!enabled) return null

  const remove = ui.remove
  const removingCurrent = remove?.id === currentId
  return (
    <>
      <Dialog
        open={ui.list}
        onOpenChange={(open) =>
          open ? engineUi.openList() : engineUi.closeList()
        }
      >
        <PanelDialogContent
          data-engines-dialog
          className="w-[min(26rem,calc(100vw-2rem))] [--dialog-max-width:26rem]"
        >
          <PanelDialogHeader>
            <PanelDialogTitle>Engines</PanelDialogTitle>
            <PanelDialogDescription>
              Each engine keeps its own chats, projects and traces.
            </PanelDialogDescription>
          </PanelDialogHeader>
          <div className="max-h-[min(28rem,60dvh)] overflow-y-auto p-2">
            <EngineList
              touch
              choices={choices}
              currentId={currentId}
              onSwitch={(choice) => {
                engineUi.closeList()
                void switchEngine(choice)
              }}
              onRemove={engineUi.askRemove}
              onTrust={engineUi.askTrust}
              onAdd={engineUi.openAdd}
              onManage={() => {
                engineUi.closeList()
                openEnginesPage()
              }}
            />
          </div>
        </PanelDialogContent>
      </Dialog>
      <AddEngineDialog
        open={ui.add}
        onOpenChange={(open) =>
          open ? engineUi.openAdd() : engineUi.closeAdd()
        }
      />
      <RemoveEngineDialog
        engine={remove}
        current={removingCurrent}
        onClose={engineUi.closeRemove}
        onRemoved={(engine) => forgetEngine(engine, choices)}
      />
      <TrustEngineDialog
        engine={ui.trust}
        current={ui.trust?.id === currentId}
      />
      <OpenEngineQuestion />
      <EngineSwitchOverlay />
    </>
  )
}

/** What a question is about: the address says it, also where a name doesn't. */
function AddressInFull({ engine }: { engine: EngineChoice | null }) {
  return (
    <span
      dir="ltr"
      className="my-3 block text-lg font-medium text-foreground wrap-anywhere"
    >
      {engine?.saved ? shownAddress(engine.saved) : null}
    </span>
  )
}

/** The question before an engine is opened at an address for the first time. */
function OpenEngineQuestion() {
  const state = useEngineSwitch()
  const target = state.phase === 'asking' ? state.target : null
  // Stays readable while the dialog closes.
  const [shown, setShown] = useState(target)
  if (target && target !== shown) setShown(target)

  // This tab was on an engine that got another address: it waits on home.
  useEffect(() => {
    const id = takeWaitingEngine()
    const choice = engineChoices().find((c) => c.id === id)
    if (choice) void switchEngine(choice)
  }, [])

  return (
    <ConfirmDialog
      open={target !== null}
      onOpenChange={(open) => {
        const now = getSwitchState()
        // A yes has moved on by the time the dialog closes, or asks again
        // about an address that changed under the question.
        if (!open && now.phase === 'asking' && now.target === target) {
          cancelSwitch()
        }
      }}
      title={`Open ${shown?.name ?? 'this engine'}?`}
      description={
        <>
          <AddressInFull engine={shown} />
          This tab moves to the engine at this address. Continue only if you
          trust it.
        </>
      }
      confirmLabel="Open"
      onConfirm={confirmSwitch}
    />
  )
}

/**
 * What "Trust this engine" means, before it is turned on or off. Confirming
 * here is the only thing that changes it.
 */
function TrustEngineDialog({
  engine,
  current,
}: {
  engine: EngineChoice | null
  /** This tab is on the engine: it reloads to load or drop its pages. */
  current: boolean
}) {
  const trusted = engine?.saved?.trusted === true
  const tabs = current
    ? 'This tab reloads.'
    : trusted
      ? 'Tabs already open on it keep its pages until you reload them.'
      : 'Tabs already open on it load its pages once you reload them.'
  return (
    <ConfirmDialog
      open={engine !== null}
      onOpenChange={(open) => {
        if (!open) engineUi.closeTrust()
      }}
      // As this browser names it.
      title={`${trusted ? 'Stop trusting' : 'Trust'} ${engine?.saved?.name ?? 'this engine'}?`}
      description={
        <>
          <AddressInFull engine={engine} />
          {trusted
            ? `This console stops loading its worker pages. ${tabs}`
            : `Its worker pages will run inside this console. They can act on this computer’s engine, and read the addresses and access tokens of the other engines saved here. Turn this on only if you trust every worker on that engine. ${tabs}`}
        </>
      }
      confirmLabel={trusted ? 'Stop trusting' : 'Trust engine'}
      tone={trusted ? 'default' : 'danger'}
      onConfirm={async () => {
        if (!engine) return
        if (!setEngineTrust(engine.id, !trusted)) {
          throw new Error(
            'Not saved: this engine was removed in another tab, or the browser refused to store the choice.',
          )
        }
        if (!current) return
        window.location.reload()
        // Still here a while later: the reload was refused or is stuck.
        await new Promise((done) => setTimeout(done, ENGINE_RELOAD_STUCK_MS))
        throw new Error(
          `Saved, but this tab didn’t reload. Until it does, ${getWorkerPagesOff() ? 'its pages stay off here' : 'its pages keep running here'}.`,
        )
      }}
    />
  )
}

/**
 * A switch, as the window shows it: checking the engine, connected (the
 * page reloads), or why it failed. After the reload, "Connecting to …"
 * covers the boot until the new engine answers.
 */
function EngineSwitchOverlay() {
  const state = useEngineSwitch()
  const arriving = useArriving()

  // The question is a dialog of its own, and nothing may cover it.
  if (state.phase === 'asking') return null
  if (state.phase === 'checking') {
    return (
      <EngineOverlayCard
        overlay="switching"
        activity="thinking"
        title={`Switching to ${state.target.name}`}
        detail={
          state.carry
            ? 'Taking your message along.'
            : `Connecting to ${state.target.address}.`
        }
      >
        {state.carry ? (
          <Button type="button" variant="secondary" onClick={cancelSwitch}>
            Stay here
          </Button>
        ) : null}
      </EngineOverlayCard>
    )
  }
  if (state.phase === 'starting') {
    return (
      <EngineOverlayCard
        overlay="starting"
        activity="thinking"
        title={`Starting ${state.target.name}`}
        detail="iii Cloud is starting the computer. This takes about a minute."
      >
        <Button type="button" variant="secondary" onClick={cancelSwitch}>
          Stop waiting
        </Button>
      </EngineOverlayCard>
    )
  }
  if (state.phase === 'connected') {
    return (
      <EngineOverlayCard
        overlay="switched"
        activity="finished"
        title={`Connected to ${state.target.name}`}
        detail={
          state.stuck
            ? 'The page didn’t reload. Reload it to finish, or stay on this engine.'
            : 'Loading its chats and projects.'
        }
      >
        {state.stuck ? (
          <>
            <Button type="button" variant="secondary" onClick={stayAfterSwitch}>
              Stay here
            </Button>
            <Button type="button" onClick={finishSwitch}>
              Reload
            </Button>
          </>
        ) : null}
      </EngineOverlayCard>
    )
  }
  if (state.phase === 'failed') {
    const target = state.target
    return (
      <EngineOverlayCard
        overlay="switch-failed"
        activity="error"
        urgent
        title={`Couldn’t switch to ${target.name}`}
        detail={state.message}
      >
        <Button type="button" variant="secondary" onClick={cancelSwitch}>
          Stay here
        </Button>
        {state.gone ? (
          <Button
            type="button"
            variant="destructive"
            onClick={() => {
              cancelSwitch()
              if (removeSavedEngine(target.id)) forgetEngineStorage(target.id)
            }}
          >
            Remove from list
          </Button>
        ) : (
          <Button
            type="button"
            onClick={() => {
              const start = state.startable === true
              const { removing, carry } = state
              cancelSwitch()
              void switchEngine(target, { start, removing, carry })
            }}
          >
            {state.startable ? 'Start and switch' : 'Try again'}
          </Button>
        )}
      </EngineOverlayCard>
    )
  }
  if (arriving) {
    return (
      <EngineOverlayCard
        overlay="arriving"
        activity="thinking"
        title={`Connecting to ${arriving}`}
        detail="Loading its chats and projects."
      />
    )
  }
  return null
}

/** The name of the engine this page was switched onto, until it answers. */
function useArriving(): string | null {
  const [name, setName] = useState(arrivingName)
  useEffect(() => {
    if (!name) return
    let off: (() => void) | undefined
    let live = true
    const done = () => {
      if (live) setName(null)
    }
    const timer = window.setTimeout(done, ARRIVING_MAX_MS)
    void getIiiClient()
      .then((client) => {
        if (!live) return
        off = client.addConnectionStateListener((state) => {
          if (state === 'connected') done()
        })
      })
      // A failed boot is ConnectionNotice's to say.
      .catch(done)
    return () => {
      live = false
      window.clearTimeout(timer)
      off?.()
    }
  }, [name])
  return name
}
