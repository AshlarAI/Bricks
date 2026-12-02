// The desktop UI is a fixed-scale application shell: pinch-to-zoom, Ctrl/Cmd+wheel,
// and keyboard zoom shortcuts must never scale the webview. Pure helpers are unit-tested
// in tests/unit/zoom.test.ts.

const ZOOM_KEYS = new Set(['+', '=', '-', '_', '0'])
const ZOOM_CODES = new Set(['Equal', 'Minus', 'Digit0', 'NumpadAdd', 'NumpadSubtract', 'Numpad0'])

/** Cmd/Ctrl with +, =, -, _, 0 or numpad zoom keys (without Alt). */
export function isZoomShortcut(
  e: Pick<KeyboardEvent, 'key' | 'code' | 'metaKey' | 'ctrlKey' | 'altKey'>,
): boolean {
  if (!(e.metaKey || e.ctrlKey) || e.altKey) return false
  return ZOOM_KEYS.has(e.key) || ZOOM_CODES.has(e.code)
}

/** Blocks keyboard zoom shortcuts. */
export function blockZoomKeydown(e: KeyboardEvent): void {
  if (isZoomShortcut(e)) e.preventDefault()
}

/** Blocks Ctrl/Cmd+wheel and trackpad pinch-to-zoom (which Chromium dispatches as ctrlKey wheel). */
export function blockZoomWheel(e: WheelEvent): void {
  if (e.ctrlKey || e.metaKey) e.preventDefault()
}

/** Blocks Safari/WebKit gesture zoom events if ever dispatched. */
export function blockZoomGesture(e: Event): void {
  e.preventDefault()
}

/** Installs global listeners that prevent zooming the application shell. */
export function installZoomBlocker(): () => void {
  window.addEventListener('wheel', blockZoomWheel, { passive: false, capture: true })
  window.addEventListener('keydown', blockZoomKeydown, { capture: true })
  window.addEventListener('gesturestart', blockZoomGesture, { passive: false, capture: true })
  window.addEventListener('gesturechange', blockZoomGesture, { passive: false, capture: true })
  window.addEventListener('gestureend', blockZoomGesture, { passive: false, capture: true })
  return () => {
    window.removeEventListener('wheel', blockZoomWheel, { capture: true })
    window.removeEventListener('keydown', blockZoomKeydown, { capture: true })
    window.removeEventListener('gesturestart', blockZoomGesture, { capture: true })
    window.removeEventListener('gesturechange', blockZoomGesture, { capture: true })
    window.removeEventListener('gestureend', blockZoomGesture, { capture: true })
  }
}
