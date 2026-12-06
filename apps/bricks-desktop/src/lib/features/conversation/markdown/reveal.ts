// Streaming word/character reveal for active Markdown HTML blocks.
// Keeps DOM text complete on first frame and animates only opacity (and li::marker color)
// via a cross-frame adaptive delay schedule, preventing height jumps and scroll jitter.

import { createElement, Fragment, type CSSProperties, type ReactNode } from 'react'

const REVEAL_SKIP_TAGS = new Set(['pre', 'svg', 'math'])
const REVEAL_SKIP_CLASSES = ['katex', 'katex-display', 'math-src', 'math-error', 'code-block']
const REVEAL_VOID_TAGS = new Set([
  'area',
  'base',
  'br',
  'col',
  'embed',
  'hr',
  'img',
  'input',
  'link',
  'meta',
  'param',
  'source',
  'track',
  'wbr',
])

const REVEAL_MAX_INTERVAL_MS = 40
const REVEAL_MIN_LAG_MS = 80
const REVEAL_MAX_LAG_MS = 250
const REVEAL_LAG_UNITS = 6
const REVEAL_LAG_GAP_FACTOR = 1.5
const REVEAL_MIN_SPREAD_MS = 15
const REVEAL_PAUSE_MS = 300
const REVEAL_RATE_ALPHA = 0.3
const REVEAL_MIN_GAP_MS = 10
const REVEAL_FIRST_WINDOW_MS = 30
const REVEAL_MAX_DELTA_CHARS = 600
const REVEAL_COMMITTED_BLOCK_CAP = 16
const REVEAL_TAIL_SLACK_CHARS = 8
const REVEAL_MAX_UNITS_PER_BLOCK = 1800
const REVEAL_OPAQUE_PLACEHOLDER = '\uFFFC'

const REVEAL_WORD_CHAR_RE = /[\p{L}\p{N}]/u
const REVEAL_FALLBACK_WORD_RE = /\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]/gu
const REVEAL_CJK_RE = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u

let cachedWordSegmenter: Intl.Segmenter | null | undefined

function getWordSegmenter(): Intl.Segmenter | null {
  if (cachedWordSegmenter !== undefined) return cachedWordSegmenter
  cachedWordSegmenter =
    typeof Intl !== 'undefined' && typeof Intl.Segmenter === 'function'
      ? new Intl.Segmenter(undefined, { granularity: 'word' })
      : null
  return cachedWordSegmenter
}

/** Splits text into word units for Latin scripts and per-codepoint units for CJK runs. */
export function segmentRevealUnits(text: string): string[] {
  if (text.length === 0) return []
  const segmenter = getWordSegmenter()
  const words = segmenter
    ? Array.from(segmenter.segment(text), ({ segment }) => segment)
    : (text.match(REVEAL_FALLBACK_WORD_RE) ?? [text])
  const units: string[] = []
  for (const word of words) {
    if (REVEAL_CJK_RE.test(word)) units.push(...Array.from(word))
    else units.push(word)
  }
  return units
}

export interface RevealPlan {
  text: string
  now: number
  start: number
  interval: number
  end: number
  count: number
}

export interface StreamingRevealState {
  committed: Map<string, string>
  pending: Map<string, string>
  clock: number
  rate: number | undefined
  gap: number | undefined
  arrival: number
  pendingSchedules: Map<string, RevealPlan>
  incremental: boolean
}

export function createStreamingRevealState(): StreamingRevealState {
  return {
    committed: new Map(),
    pending: new Map(),
    clock: Number.NEGATIVE_INFINITY,
    rate: undefined,
    gap: undefined,
    arrival: Number.NEGATIVE_INFINITY,
    pendingSchedules: new Map(),
    incremental: false,
  }
}

export function resetStreamingRevealState(state: StreamingRevealState): void {
  state.committed.clear()
  state.pending.clear()
  state.clock = Number.NEGATIVE_INFINITY
  state.rate = undefined
  state.gap = undefined
  state.arrival = Number.NEGATIVE_INFINITY
  state.pendingSchedules.clear()
  state.incremental = false
}

/** Only live prefix appends below the backfill threshold animate; session restores and rewrites do not. */
export function isIncrementalRevealSource(previous: string, next: string): boolean {
  return (
    next.length > previous.length &&
    next.length - previous.length <= REVEAL_MAX_DELTA_CHARS &&
    next.startsWith(previous)
  )
}

function commonPrefixLength(left: string, right: string): number {
  const limit = Math.min(left.length, right.length)
  let index = 0
  while (index < limit && left.charCodeAt(index) === right.charCodeAt(index)) index += 1
  return index
}

/**
 * Returns the revealed prefix length if `entry` is a prior version of `text`, or 0 otherwise.
 * Only trailing whitespace or closing punctuation (e.g. from streaming stabilization) may differ.
 */
export function revealPredecessorLength(text: string, entry: string): number {
  const prefix = commonPrefixLength(text, entry)
  if (prefix === 0) return 0
  const tail = entry.slice(prefix)
  return tail.length <= REVEAL_TAIL_SLACK_CHARS && !REVEAL_WORD_CHAR_RE.test(tail) ? prefix : 0
}

export function resolveRevealedLength(
  blockKey: string,
  blockText: string,
  committed: ReadonlyMap<string, string>,
): number {
  const previous = committed.get(blockKey)
  if (!previous) return 0
  return revealPredecessorLength(blockText, previous)
}

/** Commits pending block renders and updates the cross-frame arrival clock after React commit. */
export function commitStreamingReveal(state: StreamingRevealState): void {
  if (state.pendingSchedules.size > 0) {
    let count = 0
    let arrival = Number.NEGATIVE_INFINITY
    for (const planned of state.pendingSchedules.values()) {
      state.clock = Math.max(state.clock, planned.end)
      count += planned.count
      arrival = Math.max(arrival, planned.now)
    }
    state.pendingSchedules.clear()
    const gap = arrival - state.arrival
    if (gap <= REVEAL_PAUSE_MS) {
      const instant = count / Math.max(gap, REVEAL_MIN_GAP_MS)
      state.rate =
        state.rate === undefined
          ? instant
          : state.rate + (instant - state.rate) * REVEAL_RATE_ALPHA
      state.gap = state.gap === undefined ? gap : state.gap + (gap - state.gap) * REVEAL_RATE_ALPHA
    }
    state.arrival = arrival
  }

  if (state.pending.size === 0) return
  for (const [blockKey, text] of state.pending) {
    if (text.length === 0) continue
    state.committed.delete(blockKey)
    state.committed.set(blockKey, text)
    if (state.committed.size > REVEAL_COMMITTED_BLOCK_CAP) {
      const oldest = state.committed.keys().next().value
      if (oldest !== undefined) state.committed.delete(oldest)
    }
  }
  state.pending.clear()
}

function clampRevealMs(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value))
}

/** Schedules staggered reveal delays across frames for newly arrived units in a keyed block. */
export function planRevealSchedule(
  state: StreamingRevealState,
  blockKey: string,
  blockText: string,
  count: number,
  now = performance.now(),
): { now: number; start: number; interval: number } {
  const planned = state.pendingSchedules.get(blockKey)
  if (planned && planned.text === blockText) {
    return { now: planned.now, start: planned.start, interval: planned.interval }
  }

  let clock = state.clock
  for (const [key, entry] of state.pendingSchedules) {
    if (key !== blockKey) clock = Math.max(clock, entry.end)
  }

  const perUnit = state.rate !== undefined ? 1 / state.rate : REVEAL_FIRST_WINDOW_MS / count
  const lag = clampRevealMs(
    Math.max(REVEAL_LAG_UNITS * perUnit, REVEAL_LAG_GAP_FACTOR * (state.gap ?? 0)),
    REVEAL_MIN_LAG_MS,
    REVEAL_MAX_LAG_MS,
  )
  const tail = Math.max(clock, now)
  const ceiling = Math.max(0, now + REVEAL_MAX_LAG_MS - tail)
  const available = Math.min(ceiling, Math.max(now + lag - tail, REVEAL_MIN_SPREAD_MS))
  const interval = Math.min(REVEAL_MAX_INTERVAL_MS, available / count)
  const start = Math.max(now, clock + interval)

  state.pendingSchedules.set(blockKey, {
    text: blockText,
    now,
    start,
    interval,
    end: start + (count - 1) * interval,
    count,
  })
  return { now, start, interval }
}

function shouldSkipElement(el: Element, tagName: string): boolean {
  if (REVEAL_SKIP_TAGS.has(tagName)) return true
  for (const cls of REVEAL_SKIP_CLASSES) {
    if (el.classList.contains(cls)) return true
  }
  return false
}

function isAtomicRevealElement(el: Element, tagName: string): boolean {
  return tagName === 'code' || el.classList.contains('md-image-pill')
}

const ATTR_TO_REACT: Record<string, string> = {
  class: 'className',
  for: 'htmlFor',
  tabindex: 'tabIndex',
  colspan: 'colSpan',
  rowspan: 'rowSpan',
  readonly: 'readOnly',
  maxlength: 'maxLength',
  cellpadding: 'cellPadding',
  cellspacing: 'cellSpacing',
  usemap: 'useMap',
  frameborder: 'frameBorder',
  allowfullscreen: 'allowFullScreen',
  autocomplete: 'autoComplete',
  autofocus: 'autoFocus',
}

function parseStyleString(raw: string): CSSProperties {
  const style: Record<string, string> = {}
  for (const decl of raw.split(';')) {
    const colon = decl.indexOf(':')
    if (colon <= 0) continue
    const prop = decl.slice(0, colon).trim()
    const val = decl.slice(colon + 1).trim()
    if (!prop || !val) continue
    const key = prop.startsWith('--')
      ? prop
      : prop.replace(/-([a-z])/g, (_m, c: string) => c.toUpperCase())
    style[key] = val
  }
  return style as CSSProperties
}

function elementPropsToReact(el: Element): Record<string, unknown> {
  const props: Record<string, unknown> = {}
  for (let i = 0; i < el.attributes.length; i += 1) {
    const attr = el.attributes[i]
    if (!attr) continue
    const name = attr.name.toLowerCase()
    if (name === 'style') {
      props.style = parseStyleString(attr.value)
      continue
    }
    if (name === 'disabled' || name === 'hidden') {
      props[name] = attr.value === '' || attr.value === 'true' || attr.value === name
      continue
    }
    const reactName = ATTR_TO_REACT[name] ?? attr.name
    props[reactName] = attr.value
  }
  return props
}

function mergeStyleProp(
  props: Record<string, unknown>,
  extraVar: string,
  extraVal: string,
): Record<string, unknown> {
  const existing = (props.style as Record<string, string> | undefined) ?? {}
  return {
    ...props,
    style: { ...existing, [extraVar]: extraVal },
  }
}

interface TextSlotMeta {
  start: number
  units: string[]
}

interface ElementSlotMeta {
  kind: 'marker' | 'atomic'
  start: number
}

/**
 * Renders sanitized Markdown HTML into React nodes with per-word reveal spans during streaming.
 * Returns `null` when DOM parsing is unavailable or the block exceeds the reveal unit cap so the
 * caller can cleanly fall back to raw HTML.
 */
export function renderStreamingHtml(
  html: string,
  state: StreamingRevealState,
  blockKey = 'block',
): ReactNode | null {
  if (typeof document === 'undefined' || !html) return null
  const template = document.createElement('template')
  template.innerHTML = html

  const textSlots = new Map<Text, TextSlotMeta>()
  const elementSlots = new Map<Element, ElementSlotMeta>()
  const rawElements = new Set<Element>()
  const blockTexts: string[] = []
  let offset = 0
  let totalUnits = 0

  const collect = (parent: ParentNode) => {
    const children = parent.childNodes
    for (let i = 0; i < children.length; i += 1) {
      const node = children[i]
      if (!node) continue
      if (node.nodeType === Node.TEXT_NODE) {
        const textNode = node as Text
        const value = textNode.nodeValue ?? ''
        if (value.length === 0) continue
        const units = segmentRevealUnits(value)
        totalUnits += units.length
        if (totalUnits > REVEAL_MAX_UNITS_PER_BLOCK) return
        textSlots.set(textNode, { start: offset, units })
        blockTexts.push(value)
        offset += value.length
        continue
      }
      if (node.nodeType !== Node.ELEMENT_NODE) continue
      const el = node as Element
      const tag = el.tagName.toLowerCase()
      if (shouldSkipElement(el, tag)) {
        rawElements.add(el)
        // Use a fixed placeholder so async renders (e.g. .math-src -> .katex) keep offsets stable.
        blockTexts.push(REVEAL_OPAQUE_PLACEHOLDER)
        offset += REVEAL_OPAQUE_PLACEHOLDER.length
        continue
      }
      if (tag === 'li') {
        elementSlots.set(el, { kind: 'marker', start: offset })
      }
      if (isAtomicRevealElement(el, tag)) {
        const text = el.textContent ?? ''
        if (text.length > 0) {
          totalUnits += 1
          if (totalUnits > REVEAL_MAX_UNITS_PER_BLOCK) return
          elementSlots.set(el, { kind: 'atomic', start: offset })
          blockTexts.push(text)
          offset += text.length
        }
        continue
      }
      collect(el)
      if (totalUnits > REVEAL_MAX_UNITS_PER_BLOCK) return
    }
  }

  collect(template.content)
  if (totalUnits > REVEAL_MAX_UNITS_PER_BLOCK) return null

  const blockText = blockTexts.join('')
  state.pending.set(blockKey, blockText)

  const revealed = state.incremental
    ? resolveRevealedLength(blockKey, blockText, state.committed)
    : Number.POSITIVE_INFINITY

  let fresh = 0
  for (const meta of elementSlots.values()) {
    if (meta.start >= revealed) fresh += 1
  }
  for (const meta of textSlots.values()) {
    let cursor = meta.start
    for (const unit of meta.units) {
      if (cursor >= revealed && unit.trim().length > 0) fresh += 1
      cursor += unit.length
    }
  }

  const schedule = fresh > 0 ? planRevealSchedule(state, blockKey, blockText, fresh) : undefined
  let revealIndex = 0
  const nextDelay = (): string => {
    const rawDelay = schedule
      ? schedule.start + revealIndex * schedule.interval - schedule.now
      : 0
    const delay = Math.max(0, rawDelay)
    revealIndex += 1
    return `${delay.toFixed(1)}ms`
  }

  const buildChildren = (parent: ParentNode): ReactNode[] => {
    const out: ReactNode[] = []
    const children = parent.childNodes
    for (let childIndex = 0; childIndex < children.length; childIndex += 1) {
      const node = children[childIndex]
      if (!node) continue
      if (node.nodeType === Node.TEXT_NODE) {
        const textNode = node as Text
        const value = textNode.nodeValue ?? ''
        if (value.length === 0) continue
        const meta = textSlots.get(textNode)
        if (!meta) {
          out.push(value)
          continue
        }
        let cursor = meta.start
        for (let unitIndex = 0; unitIndex < meta.units.length; unitIndex += 1) {
          const unit = meta.units[unitIndex] ?? ''
          if (unit.trim().length === 0) {
            out.push(unit)
          } else if (cursor >= revealed) {
            out.push(
              createElement(
                'span',
                {
                  key: `${childIndex}-${unitIndex}`,
                  'data-bricks-reveal': 'new',
                  style: { '--bricks-reveal-delay': nextDelay() } as CSSProperties,
                },
                unit,
              ),
            )
          } else {
            out.push(
              createElement(
                'span',
                {
                  key: `${childIndex}-${unitIndex}`,
                  'data-bricks-reveal': 'settled',
                },
                unit,
              ),
            )
          }
          cursor += unit.length
        }
        continue
      }
      if (node.nodeType !== Node.ELEMENT_NODE) continue
      const el = node as Element
      const tag = el.tagName.toLowerCase()
      let props = elementPropsToReact(el)
      props.key = `el-${childIndex}`

      if (rawElements.has(el)) {
        props.dangerouslySetInnerHTML = { __html: el.innerHTML }
        out.push(createElement(tag, props))
        continue
      }

      const slot = elementSlots.get(el)
      if (slot?.kind === 'marker') {
        if (slot.start >= revealed) {
          props['data-bricks-reveal-marker'] = 'new'
          props = mergeStyleProp(props, '--bricks-reveal-marker-delay', nextDelay())
        } else {
          props['data-bricks-reveal-marker'] = 'settled'
        }
      } else if (slot?.kind === 'atomic') {
        if (slot.start >= revealed) {
          props['data-bricks-reveal'] = 'new'
          props = mergeStyleProp(props, '--bricks-reveal-delay', nextDelay())
        } else {
          props['data-bricks-reveal'] = 'settled'
        }
        out.push(createElement(tag, props, el.textContent ?? ''))
        continue
      }

      if (REVEAL_VOID_TAGS.has(tag)) {
        out.push(createElement(tag, props))
      } else {
        out.push(createElement(tag, props, ...buildChildren(el)))
      }
    }
    return out
  }

  return createElement(Fragment, null, ...buildChildren(template.content))
}
