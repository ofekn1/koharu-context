'use client'

// Fork: the fork's extras the user can turn off. Each is declared beside the component it turns
// off; this page only lays them out, grouped by what they are, since a switch that changes a paid
// Send isn't one that hides a panel, and neither is one that adds a place to the app.

import { lineCrop } from '@/components/chapter/BlockCrop'
import { steppingBar } from '@/components/chapter/Stepping'
import { whosWho } from '@/components/chapter/TagFields'
import { gallery } from '@/components/gallery/GalleryPreferences'
import { PreferencePage, PreferenceSection } from '@/components/preferences/PreferenceFields'
import { Button } from '@koharu/ui/components/button'
import { Switch } from '@koharu/ui/components/switch'

import { resetFeatures, setFeature, useChanged, useFeature, type Feature } from './features'

const features: readonly Feature[] = [gallery, whosWho, lineCrop, steppingBar]

const GROUPS: { does: Feature['does']; title: string }[] = [
  { does: 'adds', title: 'Adds a place to the app' },
  { does: 'changes', title: 'Changes what Send sends' },
  { does: 'hides', title: 'Only hides' },
]

export function FeaturePreferences() {
  const changed = useChanged()
  return (
    <PreferencePage
      title='Features'
      description="The fork's extras. Each starts off, and a choice stays after a restart."
    >
      <Button
        variant='outline'
        size='sm'
        className='h-8 justify-self-end text-[12px]'
        disabled={!changed}
        title='Puts every switch here back as it started'
        onClick={() => void resetFeatures().catch(() => undefined)}
      >
        Reset to defaults
      </Button>
      {GROUPS.map((group) => {
        const listed = features.filter((feature) => feature.does === group.does)
        return (
          listed.length > 0 && (
            <PreferenceSection key={group.does} title={group.title}>
              {listed.map((feature) => (
                <FeatureRow key={feature.key} feature={feature} />
              ))}
            </PreferenceSection>
          )
        )
      })}
    </PreferencePage>
  )
}

function FeatureRow({ feature }: { feature: Feature }) {
  const on = useFeature(feature)
  return (
    <div className='grid gap-1 py-3.5 text-[11px] leading-4 text-muted-foreground'>
      <div className='flex items-center justify-between gap-6'>
        <p className='text-[12px] font-medium text-foreground'>{feature.title}</p>
        <Switch
          aria-label={feature.title}
          checked={on}
          // A setting that can't be saved says so in `call`'s toast, and the switch stays.
          onCheckedChange={(checked) => void setFeature(feature, checked).catch(() => undefined)}
        />
      </div>
      <p>
        <span className='text-foreground'>Appears in:</span> {feature.appears}
      </p>
      <p>
        <span className='text-foreground'>Off:</span> {feature.off}
      </p>
      {feature.saved && <p>Saved in Koharu&apos;s settings, for every series.</p>}
      {feature.inPlace && (
        <p>
          <span className='text-foreground'>Also on</span> {feature.inPlace}
        </p>
      )}
    </div>
  )
}
