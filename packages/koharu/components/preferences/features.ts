'use client'

// Fork: the switches on Settings' Features page. Each feature is declared by the component it turns
// off, with what it does, where it appears, what off loses and its default; this only keeps the
// user's choices. A choice that only hides something is the window's, in localStorage as the
// Chapter tab's view is. One that changes what Koharu does is `saved` with Koharu's settings, where
// the backend reads it itself, and the window only shows it.

import { create } from 'zustand'

import { remember, remembered } from '../series/api'

export type Feature = {
  readonly key: string
  readonly title: string
  /** What it is: a place it adds to the app, a change to what Send sends, or something it only
   * hides. The page groups by it. */
  readonly does: 'adds' | 'changes' | 'hides'
  /** Where it appears, after the page's "Appears in:". */
  readonly appears: string
  /** What turning it off loses, after the page's "Off:". */
  readonly off: string
  /** Its control where it's used, if it has one, after the page's "Also on". */
  readonly inPlace?: string
  /** Koharu's saved setting the choice is, in place of the window's localStorage. */
  readonly saved?: {
    readonly read: () => Promise<boolean | undefined>
    readonly write: (on: boolean) => Promise<unknown>
  }
  /** Whether it's on until the user switches it: on unless the declaration says otherwise. */
  readonly on: boolean
}

const storageKey = (key: string) => `koharu-fork.feature.${key}`

const useChoices = create<Record<string, boolean>>(() => ({}))

const declared: Feature[] = []

/** Declares a feature that can be switched off on the Features page. */
export function feature(made: Omit<Feature, 'on'> & { on?: boolean }): Feature {
  const feature = { on: true, ...made }
  declared.push(feature)
  if (feature.saved) {
    // Until it's read, and if it can't be, the default shows. Send reads the setting itself.
    if (typeof window !== 'undefined') {
      void Promise.resolve()
        .then(feature.saved.read)
        .then((on) => on !== undefined && useChoices.setState({ [feature.key]: on }))
        .catch(() => undefined)
    }
    return feature
  }
  const stored = remembered(storageKey(feature.key))
  if (stored === 'on' || stored === 'off') useChoices.setState({ [feature.key]: stored === 'on' })
  return feature
}

export function useFeature(feature: Feature): boolean {
  return useChoices((choices) => choices[feature.key] ?? feature.on)
}

/** Keeps the choice. A saved setting shows once Koharu has it, so what reads it next reads the new
 * one; if it can't be saved, the switch stays as it was. */
export async function setFeature(feature: Feature, on: boolean): Promise<void> {
  if (feature.saved) await feature.saved.write(on)
  // Only a choice that differs from the default is kept, so a changed default reaches the user.
  else remember(storageKey(feature.key), on === feature.on ? null : on ? 'on' : 'off')
  useChoices.setState({ [feature.key]: on })
}

const differs = (choices: Record<string, boolean>) =>
  declared.filter((feature) => (choices[feature.key] ?? feature.on) !== feature.on)

/** Whether any feature is switched away from its default. */
export function useChanged(): boolean {
  return useChoices((choices) => differs(choices).length > 0)
}

/** Puts every feature back at its default, the saved ones in Koharu's settings too. */
export async function resetFeatures(): Promise<void> {
  await Promise.all(
    differs(useChoices.getState()).map((feature) => setFeature(feature, feature.on)),
  )
}
