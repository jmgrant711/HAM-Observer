// @vitest-environment jsdom
import { describe, expect, it, beforeEach } from 'vitest'
import {
  DECODE_HIDE_B4_KEY,
  hidesWorkedB4,
  loadHideB4Band,
  loadHideB4Other,
  saveHideB4Band,
  saveHideB4Other,
} from './b4Hide'

beforeEach(() => localStorage.clear())

describe('hidesWorkedB4', () => {
  it('never hides an unworked station', () => {
    expect(hidesWorkedB4(false, false, true, true)).toBe(false)
    expect(hidesWorkedB4(undefined, undefined, true, true)).toBe(false)
  })

  it('hides on-band independently of other-band', () => {
    expect(hidesWorkedB4(true, true, true, false)).toBe(true)
    expect(hidesWorkedB4(true, true, false, true)).toBe(false)
    expect(hidesWorkedB4(true, false, true, false)).toBe(false)
    expect(hidesWorkedB4(true, false, false, true)).toBe(true)
  })

  it('both off shows everything; both on hides every B4', () => {
    expect(hidesWorkedB4(true, true, false, false)).toBe(false)
    expect(hidesWorkedB4(true, false, false, false)).toBe(false)
    expect(hidesWorkedB4(true, true, true, true)).toBe(true)
    expect(hidesWorkedB4(true, false, true, true)).toBe(true)
  })
})

describe('persist + migrate', () => {
  it('defaults both off', () => {
    expect(loadHideB4Band()).toBe(false)
    expect(loadHideB4Other()).toBe(false)
  })

  it('migrates the old all-B4 hide onto both flags', () => {
    localStorage.setItem(DECODE_HIDE_B4_KEY, '1')
    expect(loadHideB4Band()).toBe(true)
    expect(loadHideB4Other()).toBe(true)
  })

  it('an explicit off wins over the legacy all-hide', () => {
    localStorage.setItem(DECODE_HIDE_B4_KEY, '1')
    saveHideB4Band(false)
    expect(loadHideB4Band()).toBe(false)
    expect(loadHideB4Other()).toBe(true)
  })

  it('round-trips independently', () => {
    saveHideB4Band(true)
    saveHideB4Other(false)
    expect(loadHideB4Band()).toBe(true)
    expect(loadHideB4Other()).toBe(false)
  })

  it('migrates the roster Hide-worked checkbox onto both flags', () => {
    localStorage.setItem(
      'sloctop.roster.filters',
      JSON.stringify({ neededOnly: false, hideWorked: true, hideBlocked: false }),
    )
    expect(loadHideB4Band()).toBe(true)
    expect(loadHideB4Other()).toBe(true)
  })

  it('an explicit off wins over the roster Hide-worked fallback', () => {
    localStorage.setItem(
      'sloctop.roster.filters',
      JSON.stringify({ neededOnly: false, hideWorked: true, hideBlocked: false }),
    )
    saveHideB4Band(false)
    expect(loadHideB4Band()).toBe(false)
    expect(loadHideB4Other()).toBe(true)
  })
})
