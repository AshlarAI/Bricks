// @vitest-environment happy-dom
import { describe, expect, it, vi } from 'vitest'
import { MarkdownDocument } from '../../src/lib/features/conversation/markdown/document'
import { stabilizeStreamingMarkdown } from '../../src/lib/features/conversation/markdown/streaming'

vi.mock('../../src/lib/features/conversation/markdown/sanitize', () => ({
  sanitizeMarkdown: (html: string) => html,
}))

describe('stabilizeStreamingMarkdown', () => {
  it('closes trailing unclosed inline code backticks and bold markers', () => {
    expect(stabilizeStreamingMarkdown('Check `src/main.rs')).toBe('Check `src/main.rs`')
    expect(stabilizeStreamingMarkdown('This is **important')).toBe('This is **important**')
  })

  it('handles multi-backtick spans and treats backslashes literally inside inline code', () => {
    expect(stabilizeStreamingMarkdown('Use ``a`b`` here')).toBe('Use ``a`b`` here')
    expect(stabilizeStreamingMarkdown('Path `\\` in **bold')).toBe('Path `\\` in **bold**')
    expect(stabilizeStreamingMarkdown('Pattern `**` and **done**')).toBe('Pattern `**` and **done**')
    expect(stabilizeStreamingMarkdown('Escaped \\`tick')).toBe('Escaped \\`tick')
  })

  it('ignores closed fenced/math blocks followed by a single newline', () => {
    const afterFence = '```ts\nconst s = "`"\n```\nHello **world'
    expect(stabilizeStreamingMarkdown(afterFence)).toBe('```ts\nconst s = "`"\n```\nHello **world**')
    const afterMath = '$$\nx = `a`\n$$\nAnd `code'
    expect(stabilizeStreamingMarkdown(afterMath)).toBe('$$\nx = `a`\n$$\nAnd `code`')
  })

  it('handles CRLF and trailing spaces on closing fences without misclassifying open state', () => {
    const open = '```ts  \r\nconst x = `open'
    expect(stabilizeStreamingMarkdown(open)).toBe('```ts  \nconst x = `open')
    const closed = '```ts\r\nconst x = 1\r\n```  \r\nNext **part'
    expect(stabilizeStreamingMarkdown(closed)).toBe('```ts\nconst x = 1\n```  \nNext **part**')
  })

  it('leaves open fenced code blocks and display math blocks untouched', () => {
    expect(stabilizeStreamingMarkdown('```ts\nconst x = `open')).toBe('```ts\nconst x = `open')
    expect(stabilizeStreamingMarkdown('$$\n\\frac{a}{b')).toBe('$$\n\\frac{a}{b')
  })
})

describe('MarkdownDocument incremental streaming with tail stabilization', () => {
  it('keeps incremental tail lexing across open inline markers and reconciles at final', () => {
    const doc = new MarkdownDocument({ idPrefix: 'st' })
    const first = doc.update('First paragraph.\n\nSecond paragraph.\n\nThird **wo', false, true)
    expect(first.some((b) => b.kind === 'html' && b.html.includes('<strong>wo</strong>'))).toBe(true)

    const second = doc.update('First paragraph.\n\nSecond paragraph.\n\nThird **worl', false, true)
    expect(doc.stats.fullLex).toBe(false)
    expect(second.some((b) => b.kind === 'html' && b.html.includes('<strong>worl</strong>'))).toBe(true)

    const done = doc.update('First paragraph.\n\nSecond paragraph.\n\nThird **world**', true, false)
    expect(done.some((b) => b.kind === 'html' && b.html.includes('<strong>world</strong>'))).toBe(true)
  })
})
