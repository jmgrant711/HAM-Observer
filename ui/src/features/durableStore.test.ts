// @vitest-environment jsdom
// The durable store (#28): operator data must survive what `localStorage` does not.
//
// Two things are worth testing here and they are different in kind:
//   - the CLASSIFICATION (which keys are durable) — a list, checked against the other list that
//     classifies the same keys, so the two cannot drift apart silently;
//   - the BEHAVIOUR (migration, read precedence, write-through) — where the failure that matters
//     is silent data loss, so each case is paired with the state that must NOT happen.
import { describe, it, expect, beforeEach, vi, afterEach } from 'vitest'
import {
  loadDurable,
  durableGet,
  durableSet,
  durableRemove,
  flushDurable,
  __resetDurableForTest,
} from './durableStore'

const mockLoad = vi.fn<() => Promise<Record<string, string>>>()
const mockSave = vi.fn<(s: Record<string, string>) => Promise<boolean>>()
vi.mock('../api', () => ({
  uiStateLoad: () => mockLoad(),
  uiStateSave: (s: Record<string, string>) => mockSave(s),
}))

beforeEach(() => {
  __resetDurableForTest()
  window.localStorage.clear()
  mockLoad.mockReset().mockResolvedValue({})
  mockSave.mockReset().mockResolvedValue(true)
})
afterEach(() => __resetDurableForTest())

describe('migration off localStorage', () => {
  it('adopts a key that exists only in localStorage', async () => {
    window.localStorage.setItem('sloctop.watchlist', '["G0ABC"]')
    await loadDurable()
    expect(durableGet('sloctop.watchlist')).toBe('["G0ABC"]')
    // The migration flush is debounced, so drive it rather than race the timer.
    await flushDurable()
    expect(mockSave).toHaveBeenCalled()
    expect(mockSave.mock.calls[0][0]['sloctop.watchlist']).toBe('["G0ABC"]')
  })

  it('does NOT resurrect a key the operator deleted', async () => {
    // The failure this prevents: treating an empty store as "not migrated yet" would re-adopt
    // from localStorage on every launch, so a deleted watchlist would keep coming back. The
    // test is absence FROM THE STORE, not emptiness OF the store.
    window.localStorage.setItem('sloctop.watchlist', '["STALE"]')
    mockLoad.mockResolvedValue({ 'sloctop.watchlist': '[]' })
    await loadDurable()
    expect(durableGet('sloctop.watchlist')).toBe('[]')
  })

  it('leaves the localStorage copy in place as a rollback', async () => {
    window.localStorage.setItem('sloctop.profiles', '["home"]')
    await loadDurable()
    expect(window.localStorage.getItem('sloctop.profiles')).toBe('["home"]')
  })

  it('migrates nothing when there is nothing to migrate', async () => {
    await loadDurable()
    expect(mockSave, 'an empty first run must not write a file').not.toHaveBeenCalled()
  })
})

describe('reads and writes', () => {
  it('prefers the durable copy over localStorage', async () => {
    window.localStorage.setItem('sloctop.navOrder', 'OLD')
    mockLoad.mockResolvedValue({ 'sloctop.navOrder': 'NEW' })
    await loadDurable()
    expect(durableGet('sloctop.navOrder')).toBe('NEW')
  })

  it('writes through to BOTH stores', async () => {
    await loadDurable()
    durableSet('sloctop.watchlist', '["M7XYZ"]')
    // localStorage is updated synchronously so it never becomes the stale copy...
    expect(window.localStorage.getItem('sloctop.watchlist')).toBe('["M7XYZ"]')
    // ...and the durable flush carries the same value.
    await flushDurable()
    expect(mockSave.mock.calls[mockSave.mock.calls.length - 1][0]['sloctop.watchlist']).toBe('["M7XYZ"]')
  })

  it('a delete sticks in both stores', async () => {
    mockLoad.mockResolvedValue({ 'sloctop.watchlist': '["G0ABC"]' })
    await loadDurable()
    durableRemove('sloctop.watchlist')
    expect(durableGet('sloctop.watchlist')).toBeNull()
    await flushDurable()
    expect('sloctop.watchlist' in mockSave.mock.calls[mockSave.mock.calls.length - 1][0]).toBe(false)
  })

  it('falls back to localStorage when the bridge is not there', async () => {
    // A test, a plain browser, or a bridge that failed. This must degrade to exactly the
    // pre-#28 behaviour rather than losing the read.
    mockLoad.mockRejectedValue(new Error('no bridge'))
    window.localStorage.setItem('sloctop.watchlist', '["FALLBACK"]')
    await loadDurable()
    expect(durableGet('sloctop.watchlist')).toBe('["FALLBACK"]')
  })

  it('a failed flush does not lose the value', async () => {
    mockSave.mockRejectedValue(new Error('disk full'))
    await loadDurable()
    durableSet('sloctop.watchlist', '["KEPT"]')
    await expect(flushDurable()).resolves.toBe(false)
    expect(window.localStorage.getItem('sloctop.watchlist')).toBe('["KEPT"]')
  })
})
