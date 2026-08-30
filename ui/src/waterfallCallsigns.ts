import { useCallback, useEffect, useState } from 'react'
import type { DecodeRow } from './types'

/** Waterfall callsign overlay: hover a trace, always paint, or off. */
export type WaterfallCallsigns = 'off' | 'hover' | 'always'

const KEY = 'sloctop.waterfall.callsigns'

export function loadWaterfallCallsigns(): WaterfallCallsigns {
  try {
    const v = localStorage.getItem(KEY)
    if (v === 'off' || v === 'hover' || v === 'always') return v
  } catch {
    /* storage blocked */
  }
  return 'hover'
}

export function saveWaterfallCallsigns(mode: WaterfallCallsigns): void {
  try {
    localStorage.setItem(KEY, mode)
  } catch {
    /* storage blocked — still applies this session via React state */
  }
}

const EVENT = 'sloctop-waterfall-callsigns'

/** Appearance setting: live in Settings and on every waterfall in the same session. */
export function useWaterfallCallsigns(): [WaterfallCallsigns, (m: WaterfallCallsigns) => void] {
  const [mode, setMode] = useState<WaterfallCallsigns>(loadWaterfallCallsigns)
  useEffect(() => {
    const on = () => setMode(loadWaterfallCallsigns())
    window.addEventListener(EVENT, on)
    return () => window.removeEventListener(EVENT, on)
  }, [])
  const set = useCallback((m: WaterfallCallsigns) => {
    saveWaterfallCallsigns(m)
    setMode(m)
    window.dispatchEvent(new Event(EVENT))
  }, [])
  return [mode, set]
}

export interface WaterfallLabel {
  call: string
  freqHz: number
}

/** Latest callsign per ~25 Hz bin so overlapping traces don't paint a stack. */
export function labelsFromDecodes(decodes: DecodeRow[] | null | undefined): WaterfallLabel[] {
  const map = new Map<number, string>()
  for (const d of decodes ?? []) {
    const call = (d.from ?? '').trim()
    if (!call) continue
    const bin = Math.round(d.freqHz / 25) * 25
    map.set(bin, call)
  }
  return [...map.entries()].map(([freqHz, call]) => ({ call, freqHz }))
}
