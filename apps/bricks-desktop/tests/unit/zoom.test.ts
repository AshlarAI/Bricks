import { describe, expect, it, vi } from 'vitest'
import { blockZoomKeydown, blockZoomWheel, isZoomShortcut } from '../../src/lib/layout/zoom'

type Key = Pick<KeyboardEvent, 'key' | 'code' | 'metaKey' | 'ctrlKey' | 'altKey'>

function press(overrides: Partial<Key> & Pick<Key, 'key'>): Key {
  return { code: '', metaKey: false, ctrlKey: false, altKey: false, ...overrides }
}

function keydown(overrides: Partial<Key> & Pick<Key, 'key'>) {
  const preventDefault = vi.fn()
  const event = { ...press(overrides), preventDefault } as unknown as KeyboardEvent
  return { event, preventDefault }
}

function wheel(overrides: Partial<Pick<WheelEvent, 'ctrlKey' | 'metaKey' | 'deltaY'>>) {
  const preventDefault = vi.fn()
  const event = { ctrlKey: false, metaKey: false, deltaY: -10, ...overrides, preventDefault } as unknown as WheelEvent
  return { event, preventDefault }
}

describe('isZoomShortcut', () => {
  it('detects Cmd/Ctrl with +, =, -, _, 0 and numpad equivalents', () => {
    for (const overrides of [
      { key: '+', metaKey: true },
      { key: '=', metaKey: true },
      { key: '-', metaKey: true },
      { key: '_', metaKey: true },
      { key: '0', metaKey: true },
      { key: '+', ctrlKey: true },
      { key: '-', ctrlKey: true },
      { key: '0', ctrlKey: true },
      { key: '', code: 'Equal', ctrlKey: true },
      { key: '', code: 'Minus', metaKey: true },
      { key: '', code: 'Digit0', metaKey: true },
      { key: '', code: 'NumpadAdd', ctrlKey: true },
      { key: '', code: 'NumpadSubtract', ctrlKey: true },
      { key: '', code: 'Numpad0', ctrlKey: true },
    ]) {
      expect(isZoomShortcut(press(overrides)), JSON.stringify(overrides)).toBe(true)
    }
  })

  it('ignores bare keys, Alt combinations, and unrelated shortcuts', () => {
    for (const overrides of [
      { key: '+' },
      { key: '-' },
      { key: '0' },
      { key: '+', metaKey: true, altKey: true },
      { key: '-', ctrlKey: true, altKey: true },
      { key: 'c', metaKey: true },
      { key: 'k', ctrlKey: true },
    ]) {
      expect(isZoomShortcut(press(overrides)), JSON.stringify(overrides)).toBe(false)
    }
  })
})

describe('blockZoomKeydown', () => {
  it('prevents default for zoom shortcuts only', () => {
    const blocked = keydown({ key: '=', metaKey: true })
    blockZoomKeydown(blocked.event)
    expect(blocked.preventDefault).toHaveBeenCalledTimes(1)

    const allowed = keydown({ key: 'k', metaKey: true })
    blockZoomKeydown(allowed.event)
    expect(allowed.preventDefault).not.toHaveBeenCalled()
  })
})

describe('blockZoomWheel', () => {
  it('prevents default for ctrlKey (pinch / Ctrl+wheel) and metaKey wheel events', () => {
    const pinch = wheel({ ctrlKey: true })
    blockZoomWheel(pinch.event)
    expect(pinch.preventDefault).toHaveBeenCalledTimes(1)

    const cmdWheel = wheel({ metaKey: true })
    blockZoomWheel(cmdWheel.event)
    expect(cmdWheel.preventDefault).toHaveBeenCalledTimes(1)
  })

  it('allows normal scrolling without ctrlKey or metaKey', () => {
    const normal = wheel({})
    blockZoomWheel(normal.event)
    expect(normal.preventDefault).not.toHaveBeenCalled()
  })
})
