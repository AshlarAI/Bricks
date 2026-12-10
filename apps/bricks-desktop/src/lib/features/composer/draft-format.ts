import { normalizeSegments, type ComposerSegment } from './inline-tokens'

export type BlockFormat = 'text' | 'h1' | 'h2' | 'h3' | 'ol' | 'ul'
export type InlineFormat = 'strong' | 'em'
export type DraftFormat = InlineFormat | { block: BlockFormat } | { href: string }

export interface DraftRange {
  start: number
  end: number
}

export interface InlineBounds extends DraftRange {
  contentStart: number
  contentEnd: number
}

export interface ExistingInlineFormat extends InlineBounds {
  kind: InlineFormat | 'link'
}

interface TextEdit extends DraftRange {
  text: string
}

const BLOCK_PREFIX = /^ {0,3}(?:#{1,3}|[-+*]|\d{1,9}[.)])[ \t]+/
const BLOCK_MARKERS = { text: '', h1: '# ', h2: '## ', h3: '### ', ul: '- ' } as const

export function segmentText(segment: ComposerSegment): string {
  if (segment.kind === 'text') return segment.text
  return segment.tokenType === 'command' ? segment.name : ' '
}

function formattingEdits(
  source: string,
  range: DraftRange,
  format: DraftFormat,
  active: InlineBounds | null,
  existing: readonly ExistingInlineFormat[],
): TextEdit[] {
  const { start, end } = range
  if (typeof format === 'object' && 'block' in format) {
    const first = start === 0 ? 0 : source.lastIndexOf('\n', start - 1) + 1
    const last = Math.max(start, end - 1)
    const edits: TextEdit[] = []
    let lineStart = first
    let number = 1
    do {
      const newline = source.indexOf('\n', lineStart)
      const content = source.slice(lineStart, newline === -1 ? source.length : newline)
      const oldPrefix = BLOCK_PREFIX.exec(content)?.[0] ?? ''
      const prefix = format.block === 'ol' ? `${number}. ` : BLOCK_MARKERS[format.block]
      if (prefix !== oldPrefix) edits.push({ start: lineStart, end: lineStart + oldPrefix.length, text: prefix })
      if (newline === -1) break
      lineStart = newline + 1
      number += 1
    } while (lineStart <= last)
    return edits
  }

  if (typeof format === 'object') {
    const href = format.href.replace(/[<>\s]/g, encodeURIComponent)
    const suffix = `](<${href}>)`
    if (active) return [{ start: active.contentEnd, end: active.end, text: suffix }]
    const label = source.slice(start, end)
    if (label.includes('\n')) return []
    const edits = [{ start, end: start, text: '[' }]
    for (const match of label.matchAll(/(?<!\\)[\[\]]/g)) {
      const offset = start + match.index
      edits.push({ start: offset, end: offset, text: '\\' })
    }
    return [...edits, { start: end, end, text: suffix }]
  }

  if (active) {
    const left = source.slice(active.contentStart, start).trimEnd()
    const right = source.slice(end, active.contentEnd).trimStart()
    const prefix = source.slice(active.start, active.contentStart)
    const suffix = source.slice(active.contentEnd, active.end)
    return [
      left ? { start: active.contentStart + left.length, end: active.contentStart + left.length, text: suffix }
        : { start: active.start, end: active.contentStart, text: '' },
      right ? { start: active.contentEnd - right.length, end: active.contentEnd - right.length, text: prefix }
        : { start: active.contentEnd, end: active.end, text: '' },
    ]
  }

  const protectedRanges = existing.flatMap((mark) => mark.kind === format
    ? [{ start: mark.start, end: mark.end }]
    : [{ start: mark.start, end: mark.contentStart }, { start: mark.contentEnd, end: mark.end }])
    .filter((mark) => mark.start < end && mark.end > start)
    .sort((a, b) => a.start - b.start)
  const gaps: DraftRange[] = []
  let cursor = start
  for (const mark of protectedRanges) {
    if (mark.start > cursor) gaps.push({ start: cursor, end: mark.start })
    cursor = Math.max(cursor, mark.end)
  }
  if (cursor < end) gaps.push({ start: cursor, end })

  const marker = format === 'strong' ? '**' : '*'
  return gaps.flatMap(({ start: from, end: to }) => {
    const edits: TextEdit[] = []
    let lineStart = from
    for (const line of source.slice(from, to).split('\n')) {
      const prefixLength = lineStart > from || lineStart === 0 || source[lineStart - 1] === '\n'
        ? (BLOCK_PREFIX.exec(line)?.[0].length ?? 0)
        : 0
      const content = line.slice(prefixLength)
      const first = lineStart + prefixLength + content.length - content.trimStart().length
      const last = lineStart + prefixLength + content.trimEnd().length
      if (first < last) {
        edits.push({ start: first, end: first, text: marker }, { start: last, end: last, text: marker })
      }
      lineStart += line.length + 1
    }
    return edits
  })
}

export function formatDraft(
  segments: readonly ComposerSegment[],
  range: DraftRange,
  format: DraftFormat,
  active: InlineBounds | null,
  existing: readonly ExistingInlineFormat[] = [],
) {
  const source = segments.map(segmentText).join('')
  const edits = formattingEdits(source, range, format, active, existing)
  if (edits.length === 0) return null

  function slice(from: number, to: number): ComposerSegment[] {
    const result: ComposerSegment[] = []
    let offset = 0
    for (const segment of segments) {
      const text = segmentText(segment)
      const start = Math.max(0, from - offset)
      const end = Math.min(text.length, to - offset)
      if (start < end) {
        result.push(start === 0 && end === text.length ? segment : { kind: 'text', text: text.slice(start, end) })
      }
      offset += text.length
      if (offset >= to) break
    }
    return result
  }

  const next: ComposerSegment[] = []
  let offset = 0
  for (const edit of edits) {
    next.push(...slice(offset, edit.start))
    if (edit.text) next.push({ kind: 'text', text: edit.text })
    offset = edit.end
  }
  next.push(...slice(offset, source.length))

  function mapOffset(position: number, afterInsertion: boolean): number {
    let delta = 0
    for (const edit of edits) {
      if (position < edit.start || (position === edit.start && edit.start === edit.end && !afterInsertion)) break
      if (position < edit.end) return edit.start + delta + (afterInsertion ? edit.text.length : 0)
      delta += edit.text.length - (edit.end - edit.start)
    }
    return position + delta
  }

  return { segments: normalizeSegments(next), start: mapOffset(range.start, true), end: mapOffset(range.end, false) }
}
