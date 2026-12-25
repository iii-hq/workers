/**
 * What pressing a control does for good, in one sentence for the person
 * ("Deletes the table and its rows"). `false`: looked at, and harmless.
 */
export type Risky = string | false

/**
 * The sentence, on the element that is pressed. The attribute is the one UI
 * SDK uses, so whoever acts for a person finds it without knowing the console.
 */
export function riskAttribute(risky: Risky | undefined): {
  'data-agent-confirm'?: string
} {
  return risky ? { 'data-agent-confirm': risky } : {}
}
