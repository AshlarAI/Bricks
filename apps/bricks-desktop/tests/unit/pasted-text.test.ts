import { describe, expect, it } from 'vitest'
import {
  PASTE_AS_FILE_THRESHOLD,
  nextPastedFilename,
  shouldAttachPastedText,
  utf8ToBase64,
} from '../../src/lib/features/composer/pastedText'

describe('pastedText', () => {
  it('attaches only when length is strictly greater than 10,000 characters', () => {
    expect(shouldAttachPastedText('a'.repeat(PASTE_AS_FILE_THRESHOLD))).toBe(false)
    expect(shouldAttachPastedText('a'.repeat(PASTE_AS_FILE_THRESHOLD + 1))).toBe(true)
  })

  it('deduplicates pasted.txt filenames case-insensitively', () => {
    expect(nextPastedFilename([])).toBe('pasted.txt')
    expect(nextPastedFilename(['pasted.txt'])).toBe('pasted-2.txt')
    expect(nextPastedFilename(['PASTED.TXT', 'pasted-2.txt'])).toBe('pasted-3.txt')
  })

  it('encodes large UTF-8 text including accented characters and emojis to valid base64', () => {
    const sample = 'Héllo café 🚀\n'.repeat(1200)
    const encoded = utf8ToBase64(sample)
    const decoded = new TextDecoder().decode(Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0)))
    expect(decoded).toBe(sample)
  })
})
