// @vitest-environment happy-dom
import { act, createRef } from 'react'
import { afterEach, describe, expect, it } from 'vitest'
import { InlineComposerEditor, type InlineComposerHandle } from '../../src/lib/features/composer/InlineComposerEditor'
import { t } from '../../src/lib/i18n/i18n'
import { clipboardMarkdown } from '../../src/lib/features/composer/markdown-editing'
import { formatDraft } from '../../src/lib/features/composer/draft-format'
import type { ComposerSegment } from '../../src/lib/features/composer/inline-tokens'
import { mountReact } from './react-test-utils'

describe('Markdown in the composer', () => {
  let cleanup: (() => void) | undefined
  afterEach(() => {
    cleanup?.()
    cleanup = undefined
  })

  function setup() {
    const target = document.createElement('div')
    document.body.append(target)
    let source: ComposerSegment[] = []
    const ref = createRef<InlineComposerHandle>()
    const { unmount } = mountReact(InlineComposerEditor, {
      target,
      props: {
        ref,
        segments: [],
        placeholder: 'Message',
        ariaLabel: 'Message',
        onSegmentsChange(segments) { source = segments },
      },
    })
    cleanup = () => { unmount(); target.remove() }
    const editor = target.querySelector('[contenteditable="true"]') as HTMLElement
    return { editor, source: () => source, ref }
  }

  function type(editor: HTMLElement, value: string) {
    editor.focus()
    const text = document.createTextNode(value)
    editor.replaceChildren(text)
    window.getSelection()!.collapse(text, text.length)
    editor.dispatchEvent(new Event('input', { bubbles: true }))
  }

  it('projects formatting as editable DOM and keeps the original syntax in the draft', async () => {
    const { editor, source, ref } = setup()
    const value = '# Plan\n\n**Urgent** et *utile*\n- Choix\n3. Étape\n[Site](https://example.com)'
    await act(async () => type(editor, value))

    expect(editor.querySelector('strong')?.textContent).toBe('Urgent')
    expect(editor.querySelector('em')?.textContent).toBe('utile')
    expect(editor.querySelector('[data-draft-markdown] .text-lg')?.textContent).toBe('Plan')
    expect(Array.from(editor.querySelectorAll<HTMLElement>('[data-list-marker]')).map((item) => item.dataset.listMarker))
      .toEqual(['•', '3.'])
    expect(editor.querySelector('[title="https://example.com"]')?.textContent).toBe('Site')
    expect(source()).toEqual([{ kind: 'text', text: value }])
    expect(ref.current?.getSelectionRange().textBeforeCaret).toBe('Plan\n\nUrgent et utile\nChoix\nÉtape\nSite')
  })

  it('keeps an unmatched bold delimiter literal and appends regular text outside a complete mark', async () => {
    const { editor, source } = setup()
    await act(async () => type(editor, '**mot*$'))
    expect(editor.querySelector('strong, em')).toBeNull()
    expect(editor.textContent).toBe('**mot*$')

    await act(async () => type(editor, '**mot**'))
    await act(async () => {
      const label = editor.querySelector('strong')!.firstChild as Text
      window.getSelection()!.collapse(label, label.length)
      const input = new InputEvent('beforeinput', { bubbles: true, cancelable: true, inputType: 'insertText', data: ' suite' })
      expect(editor.dispatchEvent(input)).toBe(false)
    })
    expect(editor.querySelector('strong')?.textContent).toBe('mot')
    expect(source()).toEqual([{ kind: 'text', text: '**mot** suite' }])
  })

  it('toggles bold from the selection toolbar and preserves the selected text', async () => {
    const { editor, source } = setup()
    await act(async () => {
      type(editor, 'Un passage simple')
      const range = document.createRange()
      range.setStart(editor.firstChild!, 3)
      range.setEnd(editor.firstChild!, 10)
      const selection = window.getSelection()!
      selection.removeAllRanges()
      selection.addRange(range)
      document.dispatchEvent(new Event('selectionchange'))
    })
    const bold = () => document.querySelector<HTMLButtonElement>(`[data-composer-formatting] button[aria-label="${t('composer.formatBold')}"]`)!
    await act(async () => bold().click())
    expect(window.getSelection()?.toString()).toBe('passage')
    expect(bold().getAttribute('aria-pressed')).toBe('true')
    expect(source()).toEqual([{ kind: 'text', text: 'Un **passage** simple' }])

    await act(async () => {
      editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', metaKey: true, bubbles: true }))
    })
    expect(source()).toEqual([{ kind: 'text', text: 'Un passage simple' }])
    await act(async () => {
      editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', metaKey: true, shiftKey: true, bubbles: true }))
    })
    expect(source()).toEqual([{ kind: 'text', text: 'Un **passage** simple' }])
    await act(async () => bold().click())
    expect(window.getSelection()?.toString()).toBe('passage')
    expect(source()).toEqual([{ kind: 'text', text: 'Un passage simple' }])
  })

  it('applies bold to a mixed selection without exposing existing markers', async () => {
    const { editor, source } = setup()
    await act(async () => type(editor, '**alpha** beta'))
    await act(async () => {
      const range = document.createRange()
      range.setStart(editor.querySelector('strong')!.firstChild!, 3)
      range.setEnd(editor.lastChild!, 5)
      const selection = window.getSelection()!
      selection.removeAllRanges()
      selection.addRange(range)
      editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', metaKey: true, bubbles: true }))
    })
    expect(source()).toEqual([{ kind: 'text', text: '**alpha** **beta**' }])
    expect(Array.from(editor.querySelectorAll('strong'), (element) => element.textContent)).toEqual(['alpha', 'beta'])
  })

  it('keeps literal brackets visible in a formatted link label', async () => {
    const { editor, source } = setup()
    const text = 'Doc [v2]'
    const draft = formatDraft([{ kind: 'text', text }], { start: 0, end: text.length }, { href: 'https://example.com' }, null)
    const marked = '[Doc \\[v2\\]](<https://example.com>)'
    expect(draft?.segments).toEqual([{ kind: 'text', text: marked }])
    await act(async () => type(editor, marked))
    const link = editor.querySelector('[title="https://example.com"]')
    const label = link?.cloneNode(true) as HTMLElement
    for (const syntax of label.querySelectorAll('[data-markdown-syntax]')) syntax.remove()
    expect(label.textContent).toBe(text)
    expect(source()).toEqual([{ kind: 'text', text: marked }])
  })

  it('still identifies a slash query and inserts its token after formatted text', async () => {
    const { editor, source, ref } = setup()
    await act(async () => type(editor, '**Use** /mod'))
    expect(ref.current?.getSelectionRange().textBeforeCaret).toBe('Use /mod')
    await act(async () => ref.current?.replaceBackwardWithToken(4, 'command', 'model'))

    expect(editor.querySelector('strong')?.textContent).toBe('Use')
    expect(editor.querySelector('[data-token-name="model"]')).not.toBeNull()
    expect(source()).toEqual([
      { kind: 'text', text: '**Use** ' },
      { kind: 'token', tokenType: 'command', name: 'model' },
      { kind: 'text', text: ' ' },
    ])
  })

  it('serializes supported clipboard formatting without injecting HTML', async () => {
    const html = '<h2>Plan</h2><p><strong>Priorité</strong> <em>haute</em> <a href="https://example.com">guide</a></p>' +
      '<ul><li>Préparer</li><li>Relire</li></ul><ol start="3"><li>Envoyer</li></ol><script>x()</script>'
    const markdown = '## Plan\n**Priorité** *haute* [guide](<https://example.com>)\n- Préparer\n- Relire\n3. Envoyer'

    expect(clipboardMarkdown(html)).toBe(markdown)
    expect(clipboardMarkdown('<p>Simple</p>')).toBeNull()

    const { editor, source } = setup()
    const clipboardData = new DataTransfer()
    clipboardData.setData('text/html', html)
    clipboardData.setData('text/plain', 'Plan Priorité haute guide Préparer Relire Envoyer')
    await act(async () => {
      editor.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))
    })

    expect(source()).toEqual([{ kind: 'text', text: markdown }])
    expect(editor.querySelector('script')).toBeNull()
    expect(editor.querySelector('strong')?.textContent).toBe('Priorité')
  })
})
