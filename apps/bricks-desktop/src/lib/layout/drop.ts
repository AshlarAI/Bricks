// The desktop shell uses native Tauri drag-and-drop events (`onDragDropEvent`) to
// attach dropped files. Uncancelled DOM `dragover`/`drop` events would otherwise
// let CEF/Chromium navigate the main webview to `file://...` (replacing the UI
// with a fullscreen image/file viewer). Pure helpers are unit-tested in tests/unit/drop.test.ts.

/** True when a DOM drag/drop carries files or an external URI dropped outside text inputs. */
export function shouldBlockDropNavigation(e: Pick<DragEvent, 'dataTransfer' | 'target'>): boolean {
  const dt = e.dataTransfer
  if (!dt) return false
  if ((dt.files?.length ?? 0) > 0) return true
  const types = Array.from(dt.types ?? [])
  if (types.includes('Files')) return true
  const editable =
    typeof HTMLTextAreaElement !== 'undefined' && e.target instanceof HTMLTextAreaElement
    || typeof HTMLInputElement !== 'undefined' && e.target instanceof HTMLInputElement
  return !editable && types.includes('text/uri-list')
}

/** Prevents Chromium/CEF from navigating the webview to dropped files or URLs. */
export function blockDropNavigation(e: DragEvent): void {
  if (shouldBlockDropNavigation(e)) e.preventDefault()
}

/** Installs global capture listeners so dropped files never navigate the main webview. */
export function installDropNavigationBlocker(): () => void {
  window.addEventListener('dragover', blockDropNavigation, { capture: true })
  window.addEventListener('drop', blockDropNavigation, { capture: true })
  return () => {
    window.removeEventListener('dragover', blockDropNavigation, { capture: true })
    window.removeEventListener('drop', blockDropNavigation, { capture: true })
  }
}
