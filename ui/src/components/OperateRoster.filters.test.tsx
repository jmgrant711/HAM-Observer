// @vitest-environment jsdom
//
// The Call Roster's filter checkboxes come back from storage on mount, and ticking one
// writes it. The operator's complaint was that "Needed only" was unticked again after every
// restart, so the load-bearing assertion is the FIRST render of a fresh component: both the
// checkbox and the rows it governs must reflect what was stored.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { render, screen, fireEvent, cleanup } from '@testing-library/react'
import { OperateRoster } from './OperateRoster'
import { ROSTER_FILTER_KEY, loadRosterFilters } from '../operateFilters'
import { loadHideB4Band, loadHideB4Other } from '../b4Hide'
import type { NeedTag, Station } from '../types'

vi.mock('../api', () => ({
  getDeclination: vi.fn(() => Promise.resolve(0)),
  openQrzPage: vi.fn(),
}))

const SLOT = 100

function station(call: string, over: Partial<Station> = {}): Station {
  return {
    call,
    grid: 'EN52',
    snr: -10,
    lastHeardSlot: SLOT,
    heardCount: 1,
    presence: 'heard' as Station['presence'],
    worked: false,
    ...over,
  }
}

// PLAIN is neither needed nor worked. NEEDED carries a need tag. OTHERB4 is worked on
// another band (hollow B4). BANDB4 is worked on this band (solid B4b). NEEDEDB4 is
// this-band B4 AND still needed — the roster keeps those so a still-needed B4 is not
// dropped by the hide.
const STATIONS = [
  station('PLAIN1'),
  station('NEEDED1'),
  station('OTHERB4', { worked: true, workedBand: false }),
  station('BANDB4', { worked: true, workedBand: true }),
  station('NEEDEDB4', { worked: true, workedBand: true }),
]
const NEEDS = new Map<string, NeedTag>([
  ['NEEDED1', 'NewEntity'],
  ['NEEDEDB4', 'NewEntity'],
])

function mount() {
  return render(
    <OperateRoster
      stations={STATIONS}
      myGrid="EN52"
      currentSlot={SLOT}
      needByCall={NEEDS}
      selectedCall={null}
      onSelect={() => {}}
      onCall={() => {}}
    />,
  )
}

const neededBox = () => screen.getByRole('checkbox', { name: /^Needed only$/ }) as HTMLInputElement
const hideB4Box = () => screen.getByRole('checkbox', { name: /^Hide B4$/ }) as HTMLInputElement
const hideB4bBox = () => screen.getByRole('checkbox', { name: /^Hide B4b$/ }) as HTMLInputElement

beforeEach(() => localStorage.clear())
afterEach(cleanup)

describe('Call Roster filters initialize from storage', () => {
  it('starts with hides off and every station shown when nothing is stored', () => {
    mount()
    expect(neededBox().checked).toBe(false)
    expect(hideB4Box().checked).toBe(false)
    expect(hideB4bBox().checked).toBe(false)
    expect(screen.queryByText('PLAIN1')).not.toBeNull()
    expect(screen.queryByText('NEEDED1')).not.toBeNull()
    expect(screen.queryByText('OTHERB4')).not.toBeNull()
    expect(screen.queryByText('BANDB4')).not.toBeNull()
  })

  it('comes up with Needed-only ticked AND applied', () => {
    localStorage.setItem(ROSTER_FILTER_KEY, JSON.stringify({ neededOnly: true, hideWorked: false, hideBlocked: false }))
    mount()
    expect(neededBox().checked).toBe(true)
    expect(screen.queryByText('NEEDED1')).not.toBeNull()
    expect(screen.queryByText('NEEDEDB4')).not.toBeNull()
    expect(screen.queryByText('PLAIN1')).toBeNull()
    expect(screen.queryByText('OTHERB4')).toBeNull()
    expect(screen.queryByText('BANDB4')).toBeNull()
  })

  it('migrates the old Hide-worked flag onto both B4 hides', () => {
    localStorage.setItem(ROSTER_FILTER_KEY, JSON.stringify({ neededOnly: false, hideWorked: true, hideBlocked: false }))
    mount()
    expect(hideB4Box().checked).toBe(true)
    expect(hideB4bBox().checked).toBe(true)
    expect(screen.queryByText('OTHERB4')).toBeNull()
    expect(screen.queryByText('BANDB4')).toBeNull()
    expect(screen.queryByText('PLAIN1')).not.toBeNull()
    // Still-needed this-band B4 stays — the roster's existing rescue.
    expect(screen.queryByText('NEEDEDB4')).not.toBeNull()
  })

  it('ignores a corrupt stored value and shows everything', () => {
    localStorage.setItem(ROSTER_FILTER_KEY, '{"neededOnly":tr')
    mount()
    expect(neededBox().checked).toBe(false)
    expect(hideB4Box().checked).toBe(false)
    expect(hideB4bBox().checked).toBe(false)
    expect(screen.queryByText('PLAIN1')).not.toBeNull()
  })
})

describe('Call Roster B4 this-band vs other-band hide independently', () => {
  it('Hide B4 drops other-band and leaves this-band B4b', () => {
    mount()
    fireEvent.click(hideB4Box())
    expect(screen.queryByText('OTHERB4')).toBeNull()
    expect(screen.queryByText('BANDB4')).not.toBeNull()
    expect(screen.queryByText('PLAIN1')).not.toBeNull()
    expect(loadHideB4Other()).toBe(true)
    expect(loadHideB4Band()).toBe(false)
  })

  it('Hide B4b drops this-band and leaves other-band B4', () => {
    mount()
    fireEvent.click(hideB4bBox())
    expect(screen.queryByText('BANDB4')).toBeNull()
    expect(screen.queryByText('OTHERB4')).not.toBeNull()
    expect(screen.queryByText('PLAIN1')).not.toBeNull()
    expect(loadHideB4Band()).toBe(true)
    expect(loadHideB4Other()).toBe(false)
  })

  it('both on hides every unneeded B4; both persist across remount', () => {
    mount()
    fireEvent.click(hideB4Box())
    fireEvent.click(hideB4bBox())
    expect(screen.queryByText('OTHERB4')).toBeNull()
    expect(screen.queryByText('BANDB4')).toBeNull()
    expect(screen.queryByText('NEEDEDB4')).not.toBeNull()
    cleanup()
    mount()
    expect(hideB4Box().checked).toBe(true)
    expect(hideB4bBox().checked).toBe(true)
    expect(screen.queryByText('OTHERB4')).toBeNull()
    expect(screen.queryByText('BANDB4')).toBeNull()
  })
})

describe('Call Roster filters are written when ticked', () => {
  it('persists Needed-only without disturbing the B4 hides', () => {
    mount()
    fireEvent.click(hideB4Box())
    fireEvent.click(neededBox())
    expect(loadRosterFilters()).toEqual({ neededOnly: true, hideWorked: false, hideBlocked: false })
    expect(loadHideB4Other()).toBe(true)
    expect(loadHideB4Band()).toBe(false)
  })

  it('unticking a B4 hide persists the OFF state too', () => {
    mount()
    fireEvent.click(hideB4Box())
    expect(loadHideB4Other()).toBe(true)
    fireEvent.click(hideB4Box())
    expect(loadHideB4Other()).toBe(false)
  })

  it('Needed-only survives a remount — the whole point of the change', () => {
    mount()
    fireEvent.click(neededBox())
    cleanup()
    mount() // a fresh component, as after a restart
    expect(neededBox().checked).toBe(true)
    expect(screen.queryByText('PLAIN1')).toBeNull()
  })
})
