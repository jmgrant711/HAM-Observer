import { describe, expect, it } from 'vitest'
import { labelsFromDecodes } from './waterfallCallsigns'
import type { DecodeRow } from './types'

function row(over: Partial<DecodeRow> & { from: string; freqHz: number }): DecodeRow {
  return {
    utc: '000000',
    snr: -10,
    dt: 0.1,
    message: `${over.from} CQ`,
    isCq: true,
    directedToMe: false,
    mine: false,
    worked: false,
    ...over,
  } as DecodeRow
}

describe('labelsFromDecodes', () => {
  it('drops rows with no from-call', () => {
    expect(labelsFromDecodes([row({ from: '', freqHz: 1500 })])).toEqual([])
  })

  it('keeps the latest call per 25 Hz bin', () => {
    const labels = labelsFromDecodes([
      row({ from: 'K1ABC', freqHz: 1500 }),
      row({ from: 'W1AW', freqHz: 1510 }),
      row({ from: 'N0DEF', freqHz: 2000 }),
    ])
    const byHz = Object.fromEntries(labels.map((l) => [l.freqHz, l.call]))
    expect(byHz[1500]).toBe('W1AW')
    expect(byHz[2000]).toBe('N0DEF')
  })
})
