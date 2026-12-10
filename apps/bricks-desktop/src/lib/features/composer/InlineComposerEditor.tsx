import {
  createElement,
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
} from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { SparklesIcon } from 'lucide-react'
import { commandIcon } from '$lib/features/commands/command-visuals'
import { cn } from '$lib/utils'
import {
  normalizeSegments,
  readSegmentsFromElement,
  type ComposerSegment,
  type InlineTokenKind,
} from './inline-tokens'
import { appendDraftMarkdown, clipboardMarkdown, MARKDOWN_OBJECT, pruneEmptyMarkdown } from './markdown-editing'
import { formatDraft, segmentText, type BlockFormat, type DraftFormat, type DraftRange, type InlineBounds } from './draft-format'
import { FormattingToolbar, type FormattingSelection } from './FormattingToolbar'

export interface InlineComposerHandle {
  focus: () => void
  getSelectionRange: () => { start: number; end: number; textBeforeCaret: string }
  setCaretToEnd: () => void
  setCaretOffset: (offset: number) => void
  replaceBackwardWithToken: (deleteChars: number, tokenType: InlineTokenKind, name: string) => void
  insertTokenAtCaret: (tokenType: InlineTokenKind, name: string) => void
  replaceBackwardWithText: (deleteChars: number, replacement: string) => void
}

export interface InlineComposerEditorProps {
  segments: readonly ComposerSegment[]
  disabled?: boolean
  readOnly?: boolean
  placeholder: string
  ariaLabel: string
  ariaAutocomplete?: 'list' | 'none' | 'inline' | 'both'
  ariaHaspopup?: 'listbox' | 'menu' | 'dialog' | 'true' | 'false'
  ariaExpanded?: boolean
  ariaControls?: string
  ariaActivedescendant?: string
  className?: string
  onSegmentsChange: (segments: ComposerSegment[], caretInfo: { start: number; end: number; textBeforeCaret: string }) => void
  onCaretMove?: (caretInfo: { start: number; end: number; textBeforeCaret: string }) => void
  onKeyDown?: (e: KeyboardEvent<HTMLDivElement>) => void
  onPasteTextOrImage?: (e: ClipboardEvent<HTMLDivElement>) => boolean
}

function createIconElement(kind: InlineTokenKind, name: string): Element {
  const Icon = kind === 'skill' ? SparklesIcon : commandIcon(kind === 'browser' ? 'browser' : name)
  const markup = renderToStaticMarkup(
    createElement(Icon, {
      className: cn(
        'me-1 inline text-muted-foreground',
        kind === 'command' ? 'size-[0.95em] align-[-0.15em]' : 'size-[1em] align-[-0.125em]',
      ),
    }),
  )
  const tpl = document.createElement('template')
  tpl.innerHTML = markup
  const icon = tpl.content.firstElementChild ?? document.createElement('span')
  icon.setAttribute('aria-hidden', 'true')
  if (kind === 'command') {
    icon.setAttribute('data-command-icon', '')
    icon.setAttribute('contenteditable', 'false')
    icon.classList.add('pointer-events-none', 'select-none')
  }
  return icon
}

function createTokenElement(kind: InlineTokenKind, name: string): HTMLSpanElement {
  const span = document.createElement('span')
  const isCommand = kind === 'command'
  if (!isCommand) span.contentEditable = 'false'
  span.dataset.inlineToken = kind
  span.dataset.tokenName = name
  span.dir = 'auto'
  span.className = isCommand
    ? 'inline cursor-text font-semibold text-foreground select-text'
    : 'inline-block max-w-full align-baseline font-semibold text-foreground select-none'
  span.append(createIconElement(kind, name))
  if (isCommand) {
    span.append(document.createTextNode(name))
  } else {
    const label = document.createElement('span')
    label.textContent = name
    span.append(label)
  }
  return span
}

function reconcileCommandLabels(root: HTMLElement) {
  for (const token of root.querySelectorAll<HTMLElement>('[data-inline-token="command"]')) {
    const name = token.dataset.tokenName
    const icons = Array.from(token.querySelectorAll(':scope > [data-command-icon]'))
    if (name && token.textContent === name) {
      // Backspace can delete the decorative SVG, and undo can bring it back.
      if (icons.length === 0) token.prepend(createIconElement('command', name))
      for (const duplicate of icons.slice(1)) duplicate.remove()
      continue
    }

    // Editing the displayed name turns the command into ordinary draft text.
    for (const icon of icons) icon.remove()
    token.removeAttribute('data-inline-token')
    token.removeAttribute('data-token-name')
    token.removeAttribute('class')
    token.removeAttribute('dir')
  }
}

function isAtomicToken(node: Node): boolean {
  return node instanceof HTMLElement && Boolean(node.dataset.inlineToken) && node.dataset.inlineToken !== 'command'
}

function isMarkdownSyntax(node: Node): boolean {
  return node instanceof HTMLElement && node.hasAttribute('data-markdown-syntax')
}

function measureSelection(root: HTMLElement, markdownSource = false, explicitRange?: Range): { start: number; end: number; textBeforeCaret: string } {
  const sel = window.getSelection()
  const range = explicitRange ?? (sel?.rangeCount ? sel.getRangeAt(0) : null)
  if (!range || !root.contains(range.startContainer) || !root.contains(range.endContainer)) {
    const fullText = readSegmentsFromElement(root).map(segmentText).join('')
    return { start: fullText.length, end: fullText.length, textBeforeCaret: fullText }
  }

  function offsetUpTo(targetNode: Node, targetOffset: number): { offset: number; text: string } {
    let out = ''
    let done = false

    function walk(node: Node) {
      if (done) return
      if (isMarkdownSyntax(node)) {
        if (markdownSource) out += node.textContent ?? ''
        if (node.contains(targetNode)) done = true
        return
      }
      if (node === targetNode) {
        if (node.nodeType === Node.TEXT_NODE) {
          out += (node.nodeValue ?? '').slice(0, targetOffset)
          done = true
          return
        }
        const limit = Math.min(targetOffset, node.childNodes.length)
        for (let i = 0; i < limit && !done; i++) {
          walkAll(node.childNodes[i])
        }
        done = true
        return
      }
      if (node.nodeType === Node.TEXT_NODE) {
        out += node.nodeValue ?? ''
        return
      }
      if (isAtomicToken(node)) {
        out += ' '
        return
      }
      if (node instanceof HTMLElement && node.tagName === 'BR') {
        out += '\n'
        return
      }
      for (const child of node.childNodes) {
        if (done) break
        walk(child)
      }
    }

    function walkAll(node: Node) {
      if (isMarkdownSyntax(node)) {
        if (markdownSource) out += node.textContent ?? ''
        return
      }
      if (node.nodeType === Node.TEXT_NODE) {
        out += node.nodeValue ?? ''
        return
      }
      if (isAtomicToken(node)) {
        out += ' '
        return
      }
      if (node instanceof HTMLElement && node.tagName === 'BR') {
        out += '\n'
        return
      }
      for (const child of node.childNodes) {
        walkAll(child)
      }
    }

    walk(root)
    return { offset: out.length, text: out }
  }

  const startRes = offsetUpTo(range.startContainer, range.startOffset)
  const endRes = range.collapsed
    ? startRes
    : offsetUpTo(range.endContainer, range.endOffset)
  return { start: startRes.offset, end: endRes.offset, textBeforeCaret: startRes.text }
}

function caretAtLinearOffset(root: HTMLElement, targetOffset: number, markdownSource = false): Range {
  let remaining = Math.max(0, targetOffset)
  const range = document.createRange()

  function place(node: Node): boolean {
    if (isMarkdownSyntax(node)) {
      if (!markdownSource) return false
      const length = node.textContent?.length ?? 0
      if (remaining <= length) {
        const wrapper = node.parentElement
        if (wrapper?.hasAttribute('data-markdown-inline') && node === wrapper.lastChild) {
          range.setStartAfter(wrapper)
        } else {
          range.setStartAfter(node)
        }
        range.collapse(true)
        return true
      }
      remaining -= length
      return false
    }
    if (node.nodeType === Node.TEXT_NODE) {
      const len = (node.nodeValue ?? '').length
      if (remaining <= len) {
        range.setStart(node, remaining)
        range.collapse(true)
        return true
      }
      remaining -= len
      return false
    }
    if (isAtomicToken(node)) {
      if (remaining <= 1) {
        if (remaining === 0) range.setStartBefore(node)
        else range.setStartAfter(node)
        range.collapse(true)
        return true
      }
      remaining -= 1
      return false
    }
    if (node instanceof HTMLElement && node.tagName === 'BR') {
      if (remaining <= 1) {
        range.setStartAfter(node)
        range.collapse(true)
        return true
      }
      remaining -= 1
      return false
    }
    for (const child of node.childNodes) {
      if (place(child)) return true
    }
    return false
  }

  if (!place(root)) {
    range.selectNodeContents(root)
    range.collapse(false)
  }
  return range
}

function selectRange(range: Range) {
  const selection = window.getSelection()
  selection?.removeAllRanges()
  selection?.addRange(range)
}

function setDomCaretAtLinearOffset(root: HTMLElement, offset: number, markdownSource = false) {
  selectRange(caretAtLinearOffset(root, offset, markdownSource))
}

function elementAt(node: Node): Element | null {
  return node instanceof Element ? node : node.parentElement
}

function inlineMark(node: Node, kind: 'strong' | 'em' | 'link'): HTMLElement | null {
  const selector = kind === 'link' ? '[data-markdown-content][title]' : `${kind}[data-markdown-content]`
  const element = elementAt(node)
  return element?.closest<HTMLElement>(selector)
    ?? element?.closest('[data-markdown-inline]')?.querySelector<HTMLElement>(`:scope > ${selector}`)
    ?? null
}

function commonMark(range: Range, kind: 'strong' | 'em' | 'link') {
  const mark = inlineMark(range.startContainer, kind)
  return mark === inlineMark(range.endContainer, kind) ? mark : null
}

function markBounds(root: HTMLElement, mark: HTMLElement): InlineBounds {
  const range = document.createRange()
  range.selectNode(mark.parentElement!)
  const whole = measureSelection(root, true, range)
  range.selectNodeContents(mark)
  const content = measureSelection(root, true, range)
  return { start: whole.start, end: whole.end, contentStart: content.start, contentEnd: content.end }
}

interface FormatSnapshot extends DraftRange {
  segments: ComposerSegment[]
}

interface FormatChange {
  before: FormatSnapshot
  after: FormatSnapshot
}

/** Leave a completed inline style before appending text at its trailing edge. */
function movePastInlineEnd(root: HTMLElement, range: Range): boolean {
  if (!range.collapsed) return false
  const point = range.startContainer
  let boundary: ChildNode | undefined = point.childNodes[range.startOffset - 1]
  if (!(boundary instanceof HTMLElement && boundary.hasAttribute('data-markdown-inline'))) boundary = undefined
  let wrapper = elementAt(point)?.closest<HTMLElement>('[data-markdown-inline]') ?? null
  while (wrapper && root.contains(wrapper)) {
    const content = wrapper.querySelector(':scope > [data-markdown-content]')
    if (!content) break
    const remainder = range.cloneRange()
    remainder.setEndAfter(content)
    const tail = remainder.cloneContents()
    for (const syntax of tail.querySelectorAll('[data-markdown-syntax]')) syntax.remove()
    if (tail.textContent) break
    boundary = wrapper
    wrapper = wrapper.parentElement?.closest('[data-markdown-inline]') ?? null
  }
  if (!boundary) return false
  range.setStartAfter(boundary)
  range.collapse(true)
  return true
}

function segmentMarkup(segments: readonly ComposerSegment[]): HTMLElement {
  const markup = document.createElement('div')
  const commands = segments.filter((segment) => segment.kind === 'token')
  if (commands.length > 0 && !segments.some((segment) => segment.kind === 'text' && segment.text.includes(MARKDOWN_OBJECT))) {
    // Let formatting span an inline token without treating its visible name as Markdown.
    let tokenIndex = 0
    const source = segments.map((segment) => segment.kind === 'text' ? segment.text : MARKDOWN_OBJECT).join('')
    appendDraftMarkdown(markup, source, true, (parent, text) => {
      for (const [index, rawText] of text.split(MARKDOWN_OBJECT).entries()) {
        if (index > 0) {
          const token = commands[tokenIndex++]
          parent.append(createTokenElement(token.tokenType, token.name))
        }
        parent.append(document.createTextNode(rawText))
      }
    })
    return markup
  }

  let startsLine = true
  for (const seg of segments) {
    if (seg.kind === 'text') {
      appendDraftMarkdown(markup, seg.text, startsLine)
      startsLine = seg.text.endsWith('\n')
    } else {
      markup.append(createTokenElement(seg.tokenType, seg.name))
      startsLine = false
    }
  }
  return markup
}

function renderSegmentsIntoElement(root: HTMLElement, segments: readonly ComposerSegment[]) {
  root.replaceChildren(...segmentMarkup(segments).childNodes)
}

function segmentsEqual(a: readonly ComposerSegment[], b: readonly ComposerSegment[]): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) {
    const sa = a[i]
    const sb = b[i]
    if (sa.kind !== sb.kind) return false
    if (sa.kind === 'text' && sb.kind === 'text' && sa.text !== sb.text) return false
    if (
      sa.kind === 'token' &&
      sb.kind === 'token' &&
      (sa.tokenType !== sb.tokenType || sa.name !== sb.name)
    ) {
      return false
    }
  }
  return true
}

export const InlineComposerEditor = forwardRef<InlineComposerHandle, InlineComposerEditorProps>(
  function InlineComposerEditor(
    {
      segments,
      disabled = false,
      readOnly = false,
      placeholder,
      ariaLabel,
      ariaAutocomplete,
      ariaHaspopup,
      ariaExpanded,
      ariaControls,
      ariaActivedescendant,
      className,
      onSegmentsChange,
      onCaretMove,
      onKeyDown,
      onPasteTextOrImage,
    },
    ref,
  ) {
    const rootRef = useRef<HTMLDivElement | null>(null)
    const lastSegmentsRef = useRef<ComposerSegment[]>([])
    const formatHistory = useRef<{ undo: FormatChange[]; redo: FormatChange[] }>({ undo: [], redo: [] })
    const toolbarEngaged = useRef(false)
    const [formatting, setFormatting] = useState<FormattingSelection | null>(null)

    const updateFormatting = useCallback(() => {
      if (disabled || readOnly || ariaExpanded) {
        setFormatting(null)
        return
      }
      if (toolbarEngaged.current) return
      const root = rootRef.current
      const selection = window.getSelection()
      const range = selection?.rangeCount ? selection.getRangeAt(0) : null
      if (!root || !range || range.collapsed || !root.contains(range.startContainer) || !root.contains(range.endContainer)) {
        setFormatting(null)
        return
      }
      const editorBounds = root.getBoundingClientRect()
      const selectionBounds = range.getBoundingClientRect?.()
      const bounds = selectionBounds?.height ? selectionBounds : editorBounds
      if (bounds.bottom < editorBounds.top || bounds.top > editorBounds.bottom) {
        setFormatting(null)
        return
      }
      const center = bounds.left + bounds.width / 2
      const margin = Math.min(148, window.innerWidth / 2)
      const below = bounds.top < 56
      const block = elementAt(range.startContainer)?.closest<HTMLElement>('[data-markdown-block]')?.dataset.markdownBlock
      setFormatting({
        range: range.cloneRange(),
        x: Math.max(margin, Math.min(window.innerWidth - margin, center)),
        y: below ? bounds.bottom + 5 : bounds.top - 5,
        below,
        block: (block as BlockFormat | undefined) ?? 'text',
        bold: commonMark(range, 'strong') !== null,
        italic: commonMark(range, 'em') !== null,
        href: commonMark(range, 'link')?.title ?? '',
        linkable: !range.toString().includes('\n'),
      })
    }, [ariaExpanded, disabled, readOnly])

    useEffect(() => {
      document.addEventListener('selectionchange', updateFormatting)
      window.addEventListener('resize', updateFormatting)
      window.addEventListener('scroll', updateFormatting, true)
      updateFormatting()
      return () => {
        document.removeEventListener('selectionchange', updateFormatting)
        window.removeEventListener('resize', updateFormatting)
        window.removeEventListener('scroll', updateFormatting, true)
      }
    }, [updateFormatting])

    useEffect(() => {
      const root = rootRef.current
      if (!root) return
      const normalized = normalizeSegments(segments)
      if (segmentsEqual(normalized, lastSegmentsRef.current)) return
      const wasFocused = document.activeElement === root
      formatHistory.current = { undo: [], redo: [] }
      renderSegmentsIntoElement(root, normalized)
      lastSegmentsRef.current = normalized
      if (wasFocused) {
        setDomCaretAtLinearOffset(
          root,
          normalized.reduce((acc, s) => acc + segmentText(s).length, 0),
          true,
        )
      }
    }, [segments])

    const emitFromDom = useCallback((projectMarkdown = true) => {
      const root = rootRef.current
      if (!root) return
      reconcileCommandLabels(root)
      pruneEmptyMarkdown(root)
      const next = readSegmentsFromElement(root)
      const selector = '[data-draft-markdown]'
      const hasMarkup = root.querySelector(selector)
      const hasSyntax = next.some((seg) => seg.kind === 'text' && /[*_\[]|(?:^|\n) {0,3}(?:[#\-+]|\d+[.)])/.test(seg.text))
      if (projectMarkdown && (hasMarkup || hasSyntax)) {
        const markup = segmentMarkup(next)
        if ((hasMarkup || markup.querySelector(selector)) && root.innerHTML !== markup.innerHTML) {
          const caret = measureSelection(root, true).start
          root.replaceChildren(...markup.childNodes)
          setDomCaretAtLinearOffset(root, caret, true)
        }
      }
      lastSegmentsRef.current = next
      const caret = measureSelection(root)
      onSegmentsChange(next, caret)
    }, [onSegmentsChange])

    const insertNodeDeletingBackward = useCallback(
      (deleteChars: number, insertNodes: () => Node[]) => {
        const root = rootRef.current
        if (!root) return
        root.focus()
        const sel = window.getSelection()
        let inserted = false

        if (sel && sel.rangeCount > 0) {
          const range = sel.getRangeAt(0)
          if (root.contains(range.startContainer) && root.contains(range.endContainer)) {
            if (deleteChars === 0 || (range.startContainer.nodeType === Node.TEXT_NODE && range.startOffset >= deleteChars)) {
              if (deleteChars > 0) range.setStart(range.startContainer, range.startOffset - deleteChars)
              else movePastInlineEnd(root, range)
              range.deleteContents()
              const nodes = insertNodes()
              let lastNode: Node | null = null
              for (const n of nodes) {
                range.insertNode(n)
                range.setStartAfter(n)
                range.collapse(true)
                lastNode = n
              }
              if (lastNode) {
                range.setStartAfter(lastNode)
                range.collapse(true)
                sel.removeAllRanges()
                sel.addRange(range)
              }
              inserted = true
            }
          }
        }

        if (!inserted) {
          // Fallback (e.g. `+` menu click when unfocused, or unit-test DOM without selection range).
          const current = readSegmentsFromElement(root)
          const rawText = current.map((s) => (s.kind === 'text' ? s.text : '\0')).join('')
          if (deleteChars > 0 && current.length > 0) {
            const last = current[current.length - 1]
            if (last.kind === 'text' && last.text.length >= deleteChars) {
              last.text = last.text.slice(0, last.text.length - deleteChars)
            }
          }
          renderSegmentsIntoElement(root, normalizeSegments(current))
          const nodes = insertNodes()
          const lastCur = root.lastChild
          const needsLeadingSpace =
            lastCur &&
            ((lastCur.nodeType === Node.TEXT_NODE && !/\s$/.test(lastCur.nodeValue ?? '')) ||
              (lastCur instanceof HTMLElement && Boolean(lastCur.dataset.inlineToken)))
          if (needsLeadingSpace && deleteChars === 0 && rawText.length > 0) {
            root.append(document.createTextNode(' '))
          }
          for (const n of nodes) root.append(n)
          const range = document.createRange()
          range.selectNodeContents(root)
          range.collapse(false)
          sel?.removeAllRanges()
          sel?.addRange(range)
        }

        formatHistory.current.redo = []
        emitFromDom()
      },
      [emitFromDom],
    )

    useEffect(() => {
      const root = rootRef.current
      if (!root) return
      const beforeInput = (event: InputEvent) => {
        if (event.isComposing || event.inputType !== 'insertText' || !event.data) return
        const selection = window.getSelection()
        const range = selection?.rangeCount ? selection.getRangeAt(0) : null
        if (!range || !root.contains(range.startContainer) || !movePastInlineEnd(root, range)) return
        if (!event.cancelable) return
        event.preventDefault()
        const text = event.data
        insertNodeDeletingBackward(0, () => [document.createTextNode(text)])
      }
      root.addEventListener('beforeinput', beforeInput)
      return () => root.removeEventListener('beforeinput', beforeInput)
    }, [insertNodeDeletingBackward])

    function showFormattedDraft(root: HTMLElement, draft: FormatSnapshot) {
      toolbarEngaged.current = false
      root.focus()
      renderSegmentsIntoElement(root, draft.segments)
      const updatedRange = caretAtLinearOffset(root, draft.start, true)
      const end = caretAtLinearOffset(root, draft.end, true)
      updatedRange.setEnd(end.startContainer, end.startOffset)
      selectRange(updatedRange)
      lastSegmentsRef.current = draft.segments
      onSegmentsChange(draft.segments, measureSelection(root))
      updateFormatting()
    }

    function applyFormatting(format: DraftFormat, range: Range) {
      const root = rootRef.current
      if (!root || !root.contains(range.startContainer) || !root.contains(range.endContainer)) return
      const markKind = typeof format === 'string' ? format : 'href' in format ? 'link' : null
      const mark = markKind && commonMark(range, markKind)
      const active = mark ? markBounds(root, mark) : null
      const existing = typeof format === 'string' && !active
        ? Array.from(root.querySelectorAll<HTMLElement>('[data-markdown-inline] > [data-markdown-content]'), (element) => {
            const tag = element.tagName
            const kind = tag === 'STRONG' ? 'strong' : tag === 'EM' ? 'em' : 'link'
            return { kind, ...markBounds(root, element) } as const
          })
        : []
      const before = { ...measureSelection(root, true, range), segments: readSegmentsFromElement(root) }
      const after = formatDraft(before.segments, before, format, active, existing)
      if (!after) {
        toolbarEngaged.current = false
        root.focus()
        selectRange(range)
        updateFormatting()
        return
      }
      const history = formatHistory.current
      history.undo.push({ before, after })
      if (history.undo.length > 30) history.undo.shift()
      history.redo = []
      showFormattedDraft(root, after)
    }

    function restoreFormatChange(redo: boolean): boolean {
      const root = rootRef.current
      const history = formatHistory.current
      const stack = redo ? history.redo : history.undo
      const change = stack.at(-1)
      if (!root || !change || !segmentsEqual(readSegmentsFromElement(root), (redo ? change.before : change.after).segments)) {
        return false
      }
      stack.pop()
      const other = redo ? history.undo : history.redo
      other.push(change)
      showFormattedDraft(root, redo ? change.after : change.before)
      return true
    }

    function returnToSelection() {
      const root = rootRef.current
      const range = formatting?.range
      toolbarEngaged.current = false
      if (!root || !range || !root.contains(range.startContainer) || !root.contains(range.endContainer)) return
      root.focus()
      selectRange(range)
      updateFormatting()
    }

    useImperativeHandle(
      ref,
      () => ({
        focus: () => {
          rootRef.current?.focus()
        },
        getSelectionRange: () => {
          const root = rootRef.current
          if (!root) return { start: 0, end: 0, textBeforeCaret: '' }
          return measureSelection(root)
        },
        setCaretToEnd: () => {
          const root = rootRef.current
          if (!root) return
          const sel = window.getSelection()
          if (!sel) return
          const range = document.createRange()
          range.selectNodeContents(root)
          range.collapse(false)
          sel.removeAllRanges()
          sel.addRange(range)
        },
        setCaretOffset: (offset: number) => {
          const root = rootRef.current
          if (!root) return
          setDomCaretAtLinearOffset(root, offset)
        },
        replaceBackwardWithToken: (deleteChars, tokenType, name) => {
          insertNodeDeletingBackward(deleteChars, () => [
            createTokenElement(tokenType, name),
            document.createTextNode(' '),
          ])
        },
        insertTokenAtCaret: (tokenType, name) => {
          insertNodeDeletingBackward(0, () => [
            createTokenElement(tokenType, name),
            document.createTextNode(' '),
          ])
        },
        replaceBackwardWithText: (deleteChars, replacement) => {
          insertNodeDeletingBackward(deleteChars, () => [document.createTextNode(replacement)])
        },
      }),
      [insertNodeDeletingBackward],
    )

    function handlePaste(e: ClipboardEvent<HTMLDivElement>) {
      if (onPasteTextOrImage?.(e)) return
      const clipboard = e.clipboardData
      if (!clipboard) return
      const text = clipboardMarkdown(clipboard.getData('text/html')) ?? clipboard.getData('text/plain')
      e.preventDefault()
      if (text) insertNodeDeletingBackward(0, () => [document.createTextNode(text)])
    }

    function handleKeyDown(e: KeyboardEvent<HTMLDivElement>) {
      const key = e.key.toLowerCase()
      const shortcut = !disabled && !readOnly && !ariaExpanded
        && !e.nativeEvent.isComposing && (e.metaKey || e.ctrlKey) && !e.altKey
      if (shortcut && (key === 'z' || key === 'y') && restoreFormatChange(key === 'y' || e.shiftKey)) {
        e.preventDefault()
        return
      }
      if (shortcut && !e.shiftKey && (key === 'b' || key === 'i')) {
        e.preventDefault()
        const selection = window.getSelection()
        const range = selection?.rangeCount ? selection.getRangeAt(0) : null
        if (range && !range.collapsed) applyFormatting(key === 'b' ? 'strong' : 'em', range)
        return
      }
      onKeyDown?.(e)
      if (e.defaultPrevented) return
      if (e.key === 'Enter' && e.shiftKey && !e.altKey) {
        e.preventDefault()
        insertNodeDeletingBackward(0, () => [document.createTextNode('\n')])
      }
    }

    return (
      <>
        <div
          ref={rootRef}
          role="combobox"
          contentEditable={disabled || readOnly ? false : 'true'}
          suppressContentEditableWarning
          aria-multiline="true"
          aria-disabled={disabled || undefined}
          aria-readonly={readOnly || undefined}
          aria-label={ariaLabel}
          aria-autocomplete={ariaAutocomplete}
          aria-haspopup={ariaHaspopup}
          aria-expanded={ariaExpanded}
          aria-controls={ariaControls}
          aria-activedescendant={ariaActivedescendant}
          data-placeholder={placeholder}
          data-empty={segments.length === 0 ? 'true' : undefined}
          dir="auto"
          tabIndex={disabled ? -1 : 0}
          onInput={(event) => {
            const input = event.nativeEvent as InputEvent
            if (input.inputType !== 'historyUndo' && input.inputType !== 'historyRedo') formatHistory.current.redo = []
            emitFromDom(!input.isComposing)
          }}
          onCompositionStart={() => {
            const root = rootRef.current
            const selection = window.getSelection()
            const range = selection?.rangeCount ? selection.getRangeAt(0) : null
            if (root && range && root.contains(range.startContainer)) movePastInlineEnd(root, range)
          }}
          onCompositionEnd={() => emitFromDom()}
          onKeyUp={() => {
            const root = rootRef.current
            if (root) onCaretMove?.(measureSelection(root))
          }}
          onClick={() => {
            const root = rootRef.current
            if (root) onCaretMove?.(measureSelection(root))
          }}
          onPaste={handlePaste}
          onKeyDown={handleKeyDown}
          className={cn(
            'relative max-h-[200px] min-h-11 w-full overflow-y-auto py-3 pl-4 text-ui leading-5 whitespace-pre-wrap break-words text-start text-foreground focus:outline-none',
            'data-[empty=true]:before:pointer-events-none data-[empty=true]:before:absolute data-[empty=true]:before:inset-x-0 data-[empty=true]:before:top-3 data-[empty=true]:before:truncate data-[empty=true]:before:px-[inherit] data-[empty=true]:before:text-muted-foreground data-[empty=true]:before:content-[attr(data-placeholder)]',
            disabled && 'pointer-events-none opacity-50',
            className,
          )}
        />
        {formatting && !ariaExpanded && !disabled && !readOnly && (
          <FormattingToolbar
            selection={formatting}
            onApply={(format) => applyFormatting(format, formatting.range)}
            onInteract={(active) => { toolbarEngaged.current = active }}
            onReturn={returnToSelection}
          />
        )}
      </>
    )
  },
)
