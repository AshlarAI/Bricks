// Converts large plain-text pastes (> 10,000 characters) into `pasted.txt` file attachments
// so the composer stays responsive and the model receives the text as a file block.

export const PASTE_AS_FILE_THRESHOLD = 10_000

/** True when pasted plain text should be attached as a `.txt` file instead of inserted inline. */
export function shouldAttachPastedText(text: string): boolean {
  return text.length > PASTE_AS_FILE_THRESHOLD
}

/** Returns `pasted.txt`, or `pasted-2.txt`, `pasted-3.txt`, ... when already present in the draft. */
export function nextPastedFilename(existingNames: Iterable<string>): string {
  const taken = new Set<string>()
  for (const name of existingNames) {
    taken.add(name.toLowerCase())
  }
  if (!taken.has('pasted.txt')) return 'pasted.txt'
  for (let i = 2; i < 10_000; i++) {
    const candidate = `pasted-${i}.txt`
    if (!taken.has(candidate)) return candidate
  }
  return `pasted-${Date.now()}.txt`
}

/** Encodes a UTF-8 string to base64 safely without call-stack limits on large inputs. */
export function utf8ToBase64(text: string): string {
  const bytes = new TextEncoder().encode(text)
  const chunkSize = 0x8000
  let binary = ''
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize)
    binary += String.fromCharCode(...slice)
  }
  return btoa(binary)
}
