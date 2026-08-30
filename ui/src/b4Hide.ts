// B4 on-band vs other-band visibility. One pair of flags, shared by Band Activity,
// the Call Roster and the Stations list, so "show this-band B4 / other-band B4 / both"
// cannot disagree across those surfaces.
import { useCallback, useEffect, useState } from 'react'
import { surfaceGet, surfaceSet } from './features/windowScope'

export const DECODE_HIDE_B4_KEY = 'sloctop.decodes.hideB4'
export const DECODE_HIDE_B4_BAND_KEY = 'sloctop.decodes.hideB4Band'
export const DECODE_HIDE_B4_OTHER_KEY = 'sloctop.decodes.hideB4Other'

const EVENT = 'sloctop-b4-hide'

function fromStored(v: string | null): boolean | null {
  if (v === '1') return true
  if (v === '0') return false
  return null
}

/** Roster's old single "Hide worked" flag — same meaning as the old all-B4 hide. */
function loadLegacyRosterHideWorked(): boolean {
  const raw = surfaceGet('sloctop.roster.filters')
  if (!raw) return false
  try {
    const o = JSON.parse(raw) as { hideWorked?: unknown }
    return o.hideWorked === true
  } catch {
    return false
  }
}

/** Legacy all-B4 hide — used only to migrate older sessions onto the two new flags. */
function loadLegacyAll(): boolean {
  return surfaceGet(DECODE_HIDE_B4_KEY) === '1' || loadLegacyRosterHideWorked()
}

export function loadHideB4Band(): boolean {
  return fromStored(surfaceGet(DECODE_HIDE_B4_BAND_KEY)) ?? loadLegacyAll()
}

export function loadHideB4Other(): boolean {
  return fromStored(surfaceGet(DECODE_HIDE_B4_OTHER_KEY)) ?? loadLegacyAll()
}

export function saveHideB4Band(on: boolean): void {
  const other = loadHideB4Other()
  surfaceSet(DECODE_HIDE_B4_BAND_KEY, on ? '1' : '0')
  // Freeze the other flag so a later legacy fallback cannot flip it.
  surfaceSet(DECODE_HIDE_B4_OTHER_KEY, other ? '1' : '0')
  surfaceSet(DECODE_HIDE_B4_KEY, on && other ? '1' : '0')
}

export function saveHideB4Other(on: boolean): void {
  const band = loadHideB4Band()
  surfaceSet(DECODE_HIDE_B4_OTHER_KEY, on ? '1' : '0')
  surfaceSet(DECODE_HIDE_B4_BAND_KEY, band ? '1' : '0')
  surfaceSet(DECODE_HIDE_B4_KEY, on && band ? '1' : '0')
}

/** True when this worked station should be dropped given the two hide flags. */
export function hidesWorkedB4(
  worked: boolean | undefined,
  workedBand: boolean | undefined,
  hideBand: boolean,
  hideOther: boolean,
): boolean {
  if (!worked) return false
  return workedBand ? hideBand : hideOther
}

export function useB4Hide(): {
  hideBand: boolean
  hideOther: boolean
  setHideBand: (on: boolean) => void
  setHideOther: (on: boolean) => void
} {
  const [hideBand, setBand] = useState(loadHideB4Band)
  const [hideOther, setOther] = useState(loadHideB4Other)
  useEffect(() => {
    const on = () => {
      setBand(loadHideB4Band())
      setOther(loadHideB4Other())
    }
    window.addEventListener(EVENT, on)
    return () => window.removeEventListener(EVENT, on)
  }, [])
  const setHideBand = useCallback((on: boolean) => {
    saveHideB4Band(on)
    setBand(on)
    window.dispatchEvent(new Event(EVENT))
  }, [])
  const setHideOther = useCallback((on: boolean) => {
    saveHideB4Other(on)
    setOther(on)
    window.dispatchEvent(new Event(EVENT))
  }, [])
  return { hideBand, hideOther, setHideBand, setHideOther }
}
