import { createRoot } from 'react-dom/client'
import { ComposerPendingUserInputPanel } from '../src/components/chat/questions/ComposerPendingUserInputPanel'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'

const root = createRoot(document.getElementById('root') as HTMLElement)

/** Draws the panel; the spec says how long the question is, and how many answers it has. */
Object.assign(window, {
  showQuestion: (lines: number, options: number) =>
    root.render(
      <TooltipProvider>
        <ComposerPendingUserInputPanel
          key={`${lines}:${options}`}
          pendingUserInputs={[
            {
              requestId: 'q1',
              dismissible: true,
              notes: ['Asks before it goes on.'],
              questions: [
                {
                  id: '0',
                  header: 'Orchard',
                  question: Array.from(
                    { length: lines },
                    (_, line) => `Line ${line + 1} of the question.`,
                  ).join('\n\n'),
                  multiSelect: false,
                  options: Array.from({ length: options }, (_, option) => ({
                    label: `Tree ${option + 1}`,
                    value: `Tree ${option + 1}`,
                    description: 'One that grows by the gate',
                  })),
                },
              ],
            },
          ]}
          chatRef={{ current: document.body }}
          respondingRequestIds={[]}
          answers={{}}
          questionIndex={0}
          onToggleOption={() => false}
          onAdvance={() => {}}
          onDismiss={() => {}}
        />
      </TooltipProvider>,
    ),
})
