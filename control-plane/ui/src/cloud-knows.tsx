import { Button } from '@iii-dev/console-ui'
import { Check, Cloud, ExternalLink } from '@iii-workers/icons'
import type { CloudAnswer, CloudKnows } from './cloud-answer'
import { Age } from './ui'

/** Where the change is, by its shape: a square is this machine, a diamond is on its way, a circle is live. */
function Mark({ a }: { a: CloudAnswer }) {
  const alone = a.shape === 'live'
  const x = alone ? 32 : 18
  return (
    // lint-allow no-inline-svg: the place of a change, drawn; not an icon
    <svg className={`cp-ck-mark is-${a.tone}`} viewBox="0 0 64 28" aria-hidden="true">
      {!alone && <path className="is-track" d={`M${x + 11} 14H50`} />}
      {!alone && <circle className={a.serving ? 'is-serving' : 'is-empty'} cx="54" cy="14" r="5" />}
      {a.shape === 'live' ? (
        <circle className="is-shape" cx={x} cy="14" r="11" />
      ) : a.shape === 'way' ? (
        <rect className="is-shape" x={x - 9} y="5" width="18" height="18" rx="3" transform={`rotate(45 ${x} 14)`} />
      ) : (
        <rect className="is-shape" x={x - 11} y="3" width="22" height="22" rx="5" />
      )}
      {a.sign === 'check' ? (
        <path className="is-sign" d={`M${x - 5} 14.5l3.5 3.5 6.5-7`} />
      ) : a.sign === 'up' ? (
        <path className="is-sign" d={`M${x} 19V9.5m-4 4l4-4 4 4`} />
      ) : a.sign === 'wait' ? (
        <path className="is-sign" d={`M${x - 4} 14h8`} />
      ) : (
        <text x={x} y="14">
          {a.sign}
        </text>
      )}
    </svg>
  )
}

/** "What iii cloud knows": the answer to "is it live?", of the change that was asked, with the sentence for the box. It writes there and never sends. */
export function CloudKnowsCard({ knows, text, onUse }: { knows: CloudKnows; text: string; onUse: ((reply: string) => void) | null }) {
  const several = knows.answers.length > 1
  return (
    <section className={`cp-ck ${knows.asOf ? 'is-old' : ''}`} aria-label="What iii cloud knows">
      <header>
        <Cloud size={16} aria-hidden="true" />
        <span>What iii cloud knows</span>
        {knows.asOf && (
          <span className="cp-ck-old">
            As of <Age at={knows.asOf} /> ago
          </span>
        )}
      </header>
      {knows.answers.map((a) => {
        const used = a.reply != null && text === a.reply
        return (
          <div key={a.id} className="cp-ck-a">
            <Mark a={a} />
            <div className="cp-ck-t">
              {several && <span className="cp-ck-n">{a.name}</span>}
              <b>{a.title}</b>
              {a.change && <span className="cp-ck-c">{a.change}</span>}
              <span>{a.fact}</span>
              {a.steps.length > 0 && (
                <span className="cp-ck-steps" aria-hidden="true">
                  {a.steps.map((step, i) => (
                    <i key={`${i}-${step}`} className={`is-${step}`} />
                  ))}
                </span>
              )}
            </div>
            {((a.reply && onUse) || a.visit) && (
              <div className="cp-ck-b">
                {a.reply && onUse && (
                  <Button size="sm" variant="secondary" disabled={used} onClick={() => onUse(a.reply ?? '')}>
                    {used && <Check size={16} />}
                    {used ? 'In the reply' : 'Use in the reply'}
                  </Button>
                )}
                {a.visit && (
                  <a className="cp-cl-link" href={a.visit} target="_blank" rel="noreferrer" aria-label={`Visit ${a.name}`}>
                    Visit
                    <ExternalLink size={16} />
                  </a>
                )}
              </div>
            )}
          </div>
        )
      })}
    </section>
  )
}
