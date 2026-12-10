import { isOpenableUrl } from '$lib/features/conversation/links'
import { messageFormat, type MessageInline } from '$lib/features/conversation/markdown/message-format'

export const MARKDOWN_OBJECT = '\uFFFC'

type AppendText = (parent: HTMLElement, text: string) => void

function appendSyntax(parent: HTMLElement, text: string) {
  if (!text) return
  const syntax = document.createElement('span')
  syntax.dataset.markdownSyntax = ''
  syntax.className = 'hidden'
  syntax.setAttribute('aria-hidden', 'true')
  syntax.contentEditable = 'false'
  syntax.textContent = text
  parent.append(syntax)
}

function appendInline(parent: HTMLElement, parts: readonly MessageInline[], appendText: AppendText) {
  for (const part of parts) {
    if ('text' in part) {
      if (part.kind === 'escaped') appendSyntax(parent, part.prefix)
      appendText(parent, part.text)
      continue
    }
    if (part.kind === 'link' && part.suffix.includes(MARKDOWN_OBJECT)) {
      // An inline command is editable text, even when placed inside a link destination.
      appendText(parent, part.prefix)
      appendInline(parent, part.children, appendText)
      appendText(parent, part.suffix)
      continue
    }
    const wrapper = document.createElement('span')
    wrapper.dataset.draftMarkdown = ''
    wrapper.dataset.markdownInline = ''
    const content = document.createElement(part.kind === 'link' ? 'span' : part.kind)
    content.dataset.markdownContent = ''
    if (part.kind === 'strong') content.className = 'font-semibold'
    if (part.kind === 'link') {
      content.className = 'text-foreground underline decoration-muted-foreground underline-offset-2'
      content.title = part.href
    }
    appendSyntax(wrapper, part.prefix)
    appendInline(content, part.children, appendText)
    wrapper.append(content)
    appendSyntax(wrapper, part.suffix)
    parent.append(wrapper)
  }
}

const HEADINGS = {
  h1: 'text-lg leading-6 font-semibold',
  h2: 'text-base leading-6 font-semibold',
  h3: 'text-sm leading-5 font-semibold',
}

/** Editable Markdown projection. Hidden markers keep the stored text and caret offsets exact. */
export function appendDraftMarkdown(
  parent: HTMLElement,
  source: string,
  startsLine: boolean,
  appendText: AppendText = (target, text) => target.append(document.createTextNode(text)),
) {
  for (const [index, line] of messageFormat(source, startsLine).entries()) {
    if (index > 0) parent.append(document.createTextNode('\n'))
    if (line.kind === 'text') {
      appendInline(parent, line.parts, appendText)
      continue
    }
    const wrapper = document.createElement('span')
    wrapper.dataset.draftMarkdown = ''
    const content = document.createElement('span')
    content.dataset.markdownContent = ''
    content.dataset.markdownBlock = line.kind
    if (line.kind === 'ul' || line.kind === 'ol') {
      content.dataset.listMarker = line.kind === 'ul' ? '•' : line.prefix.trim()
      content.className = 'ps-2 before:pe-2 before:text-muted-foreground before:content-[attr(data-list-marker)]'
    } else {
      content.className = HEADINGS[line.kind]
    }
    appendSyntax(wrapper, line.prefix)
    appendInline(content, line.parts, appendText)
    wrapper.append(content)
    appendSyntax(wrapper, line.suffix)
    parent.append(wrapper)
  }
}

export function pruneEmptyMarkdown(root: HTMLElement) {
  for (const content of root.querySelectorAll<HTMLElement>('[data-markdown-content]')) {
    if (content.textContent && !/^\u200B*$/.test(content.textContent)) continue
    if (content.querySelector('[data-inline-token]')) continue
    for (const syntax of content.parentElement?.querySelectorAll(':scope > [data-markdown-syntax]') ?? []) {
      syntax.remove()
    }
  }
}

/** Copies only the formatting understood by the editor from a detached clipboard fragment. */
export function clipboardMarkdown(html: string): string | null {
  if (!html) return null
  const clipboard = document.createElement('template')
  clipboard.innerHTML = html
  let formatted = false

  function textOf(node: Node): string {
    if (node.nodeType === Node.TEXT_NODE) return (node.nodeValue ?? '').replaceAll('\u00a0', ' ')
    if (!(node instanceof HTMLElement)) return ''

    if (['SCRIPT', 'STYLE', 'NOSCRIPT', 'HEAD', 'IFRAME'].includes(node.tagName)) return ''
    if (node.tagName === 'BR') return '\n'
    if (node.tagName === 'UL' || node.tagName === 'OL') {
      const first = node instanceof HTMLOListElement ? node.start : 1
      formatted = true
      return Array.from(node.children)
        .filter((child) => child.tagName === 'LI')
        .map((item, index) => {
          const marker = node.tagName === 'OL' ? `${first + index}.` : '-'
          return marker + ' ' + Array.from(item.childNodes, textOf).join('').trim()
        })
        .join('\n') + '\n'
    }

    const text = Array.from(node.childNodes, textOf).join('')
    const blockTags = ['P', 'DIV', 'SECTION', 'ARTICLE', 'LI', 'BLOCKQUOTE']
    if (/^H[1-3]$/.test(node.tagName) && text.trim()) {
      formatted = true
      return '#'.repeat(Number(node.tagName[1])) + ' ' + text.trim() + '\n'
    }

    let result = text
    if (text.trim()) {
      const bold = /^(B|STRONG)$/.test(node.tagName) || node.style.fontWeight === 'bold' || Number(node.style.fontWeight) >= 600
      const italic = /^(I|EM)$/.test(node.tagName) || node.style.fontStyle === 'italic'
      if (bold || italic) {
        const forms = (bold ? '**' : '') + (italic ? '*' : '')
        result = text.replace(/^(\s*)(.*?)(\s*)$/s, (_, before: string, value: string, after: string) =>
          before + forms + value + forms + after,
        )
        formatted = true
      }
      const href = node.tagName === 'A' ? node.getAttribute('href') : null
      if (href && isOpenableUrl(href)) {
        const label = result.replace(/(?<!\\)([\[\]])/g, '\\$1')
        result = `[${label}](<${href.replace(/[<>\s]/g, encodeURIComponent)}>)`
        formatted = true
      }
    }
    return result + (blockTags.includes(node.tagName) ? '\n' : '')
  }

  const source = Array.from(clipboard.content.childNodes, textOf).join('').replace(/\n$/, '')
  return formatted && source.trim() ? source : null
}
