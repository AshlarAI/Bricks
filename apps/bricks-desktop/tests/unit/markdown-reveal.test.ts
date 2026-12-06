// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from 'vitest'
import { flushReact, mountReact, type MountedComponent } from './react-test-utils'
import MarkdownView, { type MarkdownViewProps } from '../../src/lib/features/conversation/markdown/MarkdownView'
import {
  commitStreamingReveal,
  createStreamingRevealState,
  isIncrementalRevealSource,
  planRevealSchedule,
  renderStreamingHtml,
  resolveRevealedLength,
  revealPredecessorLength,
  segmentRevealUnits,
} from '../../src/lib/features/conversation/markdown/reveal'

let app: MountedComponent<MarkdownViewProps> | null = null
let target: HTMLDivElement | null = null

afterEach(() => {
  app?.unmount()
  app = null
  target?.remove()
  target = null
  document.body.innerHTML = ''
})

describe('segmentRevealUnits', () => {
  it('keeps Latin words intact, splits CJK per char, and returns empty array for empty string', () => {
    expect(segmentRevealUnits('')).toEqual([])
    expect(segmentRevealUnits('Hello world!')).toEqual(['Hello', ' ', 'world', '!'])
    expect(segmentRevealUnits('你好世界')).toEqual(['你', '好', '世', '界'])
    expect(segmentRevealUnits('Hi你好')).toEqual(['Hi', '你', '好'])
  })
})

describe('isIncrementalRevealSource', () => {
  it('accepts prefix appends up to 600 chars and rejects rewrites or backfills', () => {
    expect(isIncrementalRevealSource('Hello', 'Hello world')).toBe(true)
    expect(isIncrementalRevealSource('Hello', 'Hello')).toBe(false)
    expect(isIncrementalRevealSource('Hello', 'World')).toBe(false)
    expect(isIncrementalRevealSource('', 'a'.repeat(601))).toBe(false)
    expect(isIncrementalRevealSource('', 'a'.repeat(600))).toBe(true)
  })
})

describe('revealPredecessorLength and keyed resolution', () => {
  it('recognizes trailing whitespace/punctuation stabilization and isolates blocks by key', () => {
    expect(revealPredecessorLength('Hello world!', 'Hello ')).toBe(6)
    expect(revealPredecessorLength('Hello **bold** text', 'Hello **bold**')).toBe(14)
    expect(revealPredecessorLength('Step 2: test', 'Step 1: init')).toBe(0)

    const committed = new Map<string, string>([
      ['b0', 'Summary'],
      ['b20', 'Step 1'],
    ])
    expect(resolveRevealedLength('b0', 'Summary of changes', committed)).toBe(7)
    expect(resolveRevealedLength('b100', 'Summary of changes', committed)).toBe(0)
    expect(resolveRevealedLength('b200', 'Step 1 details', committed)).toBe(0)
  })
})

describe('planRevealSchedule and commitStreamingReveal', () => {
  it('chains distinct blockKeys without prefix or identical-text collisions', () => {
    const state = createStreamingRevealState()
    const first = planRevealSchedule(state, 'b0', 'Yes.', 1, 1000)
    const duplicateSameBlock = planRevealSchedule(state, 'b0', 'Yes.', 1, 1005)
    expect(duplicateSameBlock.start).toBe(first.start)
    expect(duplicateSameBlock.now).toBe(first.now)

    const secondIdentical = planRevealSchedule(state, 'b10', 'Yes.', 1, 1005)
    expect(secondIdentical.start).toBeGreaterThanOrEqual(first.start)

    const prefixSibling = planRevealSchedule(state, 'b20', 'Yes. And more', 3, 1005)
    expect(prefixSibling.start).toBeGreaterThanOrEqual(secondIdentical.start)
    expect(state.pendingSchedules.has('b0')).toBe(true)
    expect(state.pendingSchedules.has('b10')).toBe(true)
    expect(state.pendingSchedules.has('b20')).toBe(true)

    state.pending.set('b0', 'Yes.')
    state.pending.set('b10', 'Yes.')
    state.pending.set('b20', 'Yes. And more')
    commitStreamingReveal(state)
    expect(state.committed.get('b20')).toBe('Yes. And more')
  })

  it('keeps placeholder offsets invariant when math-src transitions to katex', () => {
    const state = createStreamingRevealState()
    state.incremental = true
    renderStreamingHtml('<p>Value <span class="math-src">$x$</span> end</p>', state, 'b0')
    commitStreamingReveal(state)

    const after = renderStreamingHtml(
      '<p>Value <span class="katex"><math>x</math><span>x</span></span> end now</p>',
      state,
      'b0',
    )
    expect(after).not.toBeNull()
    expect(state.pending.get('b0')).toBe('Value \uFFFC end now')
  })
})

describe('MarkdownView streaming word reveal', () => {
  it('staggers new words with preserved DOM nodes, tolerates non-source rerenders, and cleans up on end', () => {
    target = document.createElement('div')
    document.body.appendChild(target)

    app = mountReact(MarkdownView, {
      target,
      props: { source: 'Hello', streaming: true, idPrefix: 'rev-1' },
    })

    const initialSpans = [...target.querySelectorAll<HTMLElement>('[data-bricks-reveal]')]
    expect(initialSpans.map((el) => [el.textContent, el.getAttribute('data-bricks-reveal')])).toEqual([
      ['Hello', 'new'],
    ])
    const firstSpan = initialSpans[0]!

    // Unrelated prop updates while source stays identical must not strip 'new' spans.
    flushReact(() => {
      app!.rerender({ source: 'Hello', streaming: true, idPrefix: 'rev-1', className: 'text-base' })
    })
    expect(target.querySelector('[data-bricks-reveal="new"]')).toBe(firstSpan)

    flushReact(() => {
      app!.rerender({ source: 'Hello world', streaming: true, idPrefix: 'rev-1', className: 'text-base' })
    })

    const secondSpans = [...target.querySelectorAll<HTMLElement>('[data-bricks-reveal]')]
    expect(secondSpans.map((el) => [el.textContent, el.getAttribute('data-bricks-reveal')])).toEqual([
      ['Hello', 'settled'],
      ['world', 'new'],
    ])
    expect(secondSpans[0]).toBe(firstSpan)
    expect(secondSpans[1]!.style.getPropertyValue('--bricks-reveal-delay')).toMatch(/ms$/)

    flushReact(() => {
      app!.rerender({ source: 'Hello world', streaming: false, idPrefix: 'rev-1', className: 'text-base' })
    })

    expect(target.querySelectorAll('[data-bricks-reveal]')).toHaveLength(0)
    expect(target.textContent?.trim()).toBe('Hello world')
  })

  it('reveals list markers and inline code atomically and handles html-to-code block transitions', () => {
    target = document.createElement('div')
    document.body.appendChild(target)

    app = mountReact(MarkdownView, {
      target,
      props: { source: '- Check `foo`', streaming: true, idPrefix: 'rev-2' },
    })

    const li = target.querySelector('li')!
    expect(li.getAttribute('data-bricks-reveal-marker')).toBe('new')

    const code = target.querySelector('code')!
    expect(code.getAttribute('data-bricks-reveal')).toBe('new')
    expect(code.querySelectorAll('[data-bricks-reveal]')).toHaveLength(0)

    // Switch to a different message starting with an opening backtick run -> code fence on same b0 key.
    flushReact(() => {
      app!.rerender({ source: '``', streaming: true, idPrefix: 'rev-2b' })
    })
    flushReact(() => {
      app!.rerender({ source: '```ts\nconst x = 1', streaming: true, idPrefix: 'rev-2b' })
    })
    expect(target.querySelector('[data-slot="code-block"]')).not.toBeNull()
  })

  it('marks large initial backfills as settled without animating', () => {
    target = document.createElement('div')
    document.body.appendChild(target)

    app = mountReact(MarkdownView, {
      target,
      props: { source: 'word '.repeat(130), streaming: true, idPrefix: 'rev-3' },
    })

    expect(target.querySelectorAll('[data-bricks-reveal="new"]')).toHaveLength(0)
    expect(target.querySelectorAll('[data-bricks-reveal="settled"]').length).toBeGreaterThan(100)
  })
})
