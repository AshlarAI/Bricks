import { Lexer, type Token, type Tokens } from 'marked'
import { isOpenableUrl } from '../links'

export type MessageInline =
  | { kind: 'text' | 'literal'; text: string }
  | { kind: 'escaped'; text: string; prefix: string }
  | { kind: 'strong' | 'em'; prefix: string; suffix: string; children: MessageInline[] }
  | { kind: 'link'; prefix: string; suffix: string; href: string; children: MessageInline[] }

export interface MessageLine {
  kind: 'text' | 'h1' | 'h2' | 'h3' | 'ul' | 'ol'
  prefix: string
  suffix: string
  parts: MessageInline[]
}

function inlineToken(token: Token): MessageInline {
  if (token.type === 'escape') {
    const { raw, text } = token as Tokens.Escape
    return { kind: 'escaped', text, prefix: raw.slice(0, -text.length) }
  }
  if (token.type === 'strong' || token.type === 'em') {
    const { type, raw, tokens } = token as Tokens.Strong | Tokens.Em
    const width = type === 'strong' ? 2 : 1
    return {
      kind: type,
      prefix: raw.slice(0, width),
      suffix: raw.slice(-width),
      children: tokens.map(inlineToken),
    }
  }
  if (token.type === 'link') {
    const { raw, href } = token as Tokens.Link
    const label = /^\[((?:\\.|[^\]\\]|\](?!\())*)\]\(/s.exec(raw)?.[1]
    if (label !== undefined && isOpenableUrl(href)) {
      return { kind: 'link', prefix: '[', suffix: raw.slice(label.length + 1), href, children: inlineParts(label) }
    }
    return { kind: 'literal', text: raw }
  }
  return { kind: token.type === 'codespan' || token.type === 'html' ? 'literal' : 'text', text: token.raw }
}

function inlineParts(text: string): MessageInline[] {
  if (!/[*_\x60[<\\]/.test(text)) return [{ kind: 'text', text }]
  const tokens = Lexer.lexInline(text, { gfm: false })
  return tokens.map((token, index) => {
    // Keep an incomplete bold delimiter literal while the user is still typing.
    const previous = tokens[index - 1]
    if (token.type === 'em' && previous?.type === 'text' && previous.raw.endsWith(token.raw[0])) {
      return { kind: 'literal', text: token.raw }
    }
    return inlineToken(token)
  })
}

function messageLine(line: string): MessageLine {
  const heading = /^( {0,3}(#{1,3})[ \t]+)(\S.*)$/.exec(line)
  if (heading) {
    const [, prefix, marks, text] = heading
    const suffix = /[ \t]+#+[ \t]*$/.exec(text)?.[0] ?? ''
    return {
      kind: marks.length === 1 ? 'h1' : marks.length === 2 ? 'h2' : 'h3',
      prefix,
      suffix,
      parts: inlineParts(suffix ? text.slice(0, -suffix.length) : text),
    }
  }
  const item = /^( {0,3}([-+*]|\d{1,9}[.)])[ \t]+)(\S.*)$/.exec(line)
  if (item) {
    const [, prefix, marker, text] = item
    return { kind: /^\d/.test(marker) ? 'ol' : 'ul', prefix, suffix: '', parts: inlineParts(text) }
  }
  return { kind: 'text', prefix: '', suffix: '', parts: inlineParts(line) }
}

/** Markdown formatting supported by the composer. Code and HTML remain literal text. */
export function messageFormat(source: string, startsLine = true): MessageLine[] {
  let fence: string | null = null
  return source.split('\n').map((line, index) => {
    if (index === 0 && !startsLine) return { kind: 'text', prefix: '', suffix: '', parts: inlineParts(line) }
    const marker = /^ {0,3}(\x60{3,}|~{3,})(.*)$/.exec(line)
    if (fence !== null || marker) {
      if (fence === null) fence = marker![1]
      else if (marker && marker[1].startsWith(fence) && marker[2].trim() === '') fence = null
      return { kind: 'text', prefix: '', suffix: '', parts: [{ kind: 'literal', text: line }] }
    }
    return messageLine(line)
  })
}
