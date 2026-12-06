// Stabilizes trailing incomplete Markdown syntax during live streaming so partially received
// inline markers (`**`, `` ` ``) do not flash as raw punctuation before closing. Never used
// for finalized messages, and applied only to the open tail so `MarkdownDocument` incremental
// prefix tracking remains exact.

/**
 * Closes unclosed inline code spans or bold (`**`) markers on the active trailing prose
 * outside fenced code blocks and display math blocks.
 */
export function stabilizeStreamingMarkdown(source: string): string {
  if (!source) return source

  const text = source.replace(/\r\n?/g, '\n')
  const lines = text.split('\n')

  let inFence: string | null = null
  let inMath = false
  let afterClosedBlock = 0
  let offset = 0

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx]!
    const trimmed = line.trim()
    const nextOffset = offset + line.length + (idx < lines.length - 1 ? 1 : 0)

    if (!inMath) {
      const fence = /^(`{3,}|~{3,})/.exec(trimmed)
      if (fence) {
        const marker = fence[1]!
        if (!inFence) {
          inFence = marker
        } else if (marker[0] === inFence[0] && marker.length >= inFence.length && trimmed === marker) {
          inFence = null
          afterClosedBlock = nextOffset
        }
        offset = nextOffset
        continue
      }
    }

    if (!inFence && trimmed === '$$') {
      inMath = !inMath
      if (!inMath) {
        afterClosedBlock = nextOffset
      }
    }
    offset = nextOffset
  }

  if (inFence || inMath) return text

  const lastParagraphBreak = text.lastIndexOf('\n\n')
  const tailStart = Math.max(afterClosedBlock, lastParagraphBreak >= 0 ? lastParagraphBreak + 2 : 0)
  const head = text.slice(0, tailStart)
  let tail = text.slice(tailStart)
  if (!tail) return text

  // Scan inline code spans per CommonMark (exact backtick run length, no backslash escapes
  // inside code spans) and `**` bold parity outside code spans.
  let openCodeLen = 0
  let boldOpen = false
  let i = 0
  while (i < tail.length) {
    if (openCodeLen > 0) {
      if (tail[i] === '`') {
        let run = 0
        while (i + run < tail.length && tail[i + run] === '`') run += 1
        if (run === openCodeLen) {
          openCodeLen = 0
        }
        i += run
        continue
      }
      i += 1
      continue
    }

    if (tail[i] === '\\') {
      i += 2
      continue
    }
    if (tail[i] === '`') {
      let run = 0
      while (i + run < tail.length && tail[i + run] === '`') run += 1
      openCodeLen = run
      i += run
      continue
    }
    if (tail[i] === '*' && tail[i + 1] === '*') {
      boldOpen = !boldOpen
      i += 2
      continue
    }
    i += 1
  }

  if (openCodeLen > 0) {
    tail += '`'.repeat(openCodeLen)
    return head + tail
  }
  if (boldOpen) {
    tail += '**'
  }

  return head + tail
}
