import { describe, expect, it, vi } from 'vitest'
import { blockDropNavigation, shouldBlockDropNavigation } from '../../src/lib/layout/drop'

function dragEvent(
  types: string[],
  options: { filesCount?: number; target?: EventTarget | null } = {},
) {
  const preventDefault = vi.fn()
  const files = { length: options.filesCount ?? 0 } as unknown as FileList
  const event = {
    dataTransfer: { types, files },
    target: options.target ?? null,
    preventDefault,
  } as unknown as DragEvent
  return { event, preventDefault }
}

describe('shouldBlockDropNavigation', () => {
  it('blocks file drops anywhere in the window', () => {
    expect(shouldBlockDropNavigation(dragEvent(['Files']).event)).toBe(true)
    expect(shouldBlockDropNavigation(dragEvent([], { filesCount: 1 }).event)).toBe(true)
  })

  it('blocks uri-list drops outside text inputs', () => {
    expect(shouldBlockDropNavigation(dragEvent(['text/uri-list']).event)).toBe(true)
  })

  it('allows plain text drags without files', () => {
    expect(shouldBlockDropNavigation(dragEvent(['text/plain']).event)).toBe(false)
  })
})

describe('blockDropNavigation', () => {
  it('calls preventDefault for file drops and skips plain text drags', () => {
    const fileDrop = dragEvent(['Files'])
    blockDropNavigation(fileDrop.event)
    expect(fileDrop.preventDefault).toHaveBeenCalledTimes(1)

    const textDrag = dragEvent(['text/plain'])
    blockDropNavigation(textDrag.event)
    expect(textDrag.preventDefault).not.toHaveBeenCalled()
  })
})
