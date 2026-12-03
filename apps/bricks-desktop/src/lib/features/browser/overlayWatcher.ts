// DOM occlusion detection for the native child browser viewport.
// Native child webviews sit above HTML content, so any modal, foreign sheet,
// or overlapping floating menu/popover requires temporarily hiding the native view.

const MODAL_SELECTORS = [
  '[data-slot="dialog-overlay"][data-state="open"]',
  '[data-slot="alert-dialog-overlay"][data-state="open"]',
  '[data-slot="dialog-content"][data-state="open"]',
  '[data-slot="alert-dialog-content"][data-state="open"]',
].join(', ')

const SHEET_SELECTOR = '[data-slot="sheet-content"][data-state="open"]'

const FLOATING_SELECTORS = [
  '[data-slot="dropdown-menu-content"][data-state="open"]',
  '[data-slot="dropdown-menu-sub-content"][data-state="open"]',
  '[data-slot="popover-content"][data-state="open"]',
  '[data-slot="select-content"][data-state="open"]',
  '[data-slot="hover-card-content"][data-state="open"]',
  '[data-slot="tooltip-content"][data-state="open"]',
  '[data-slot="tooltip-content"][data-state="delayed-open"]',
  '[data-slot="tooltip-content"][data-state="instant-open"]',
  '[data-sonner-toast]',
  '[role="menu"][data-state="open"]',
  '[role="listbox"][data-state="open"]',
].join(', ')

function hasValidRect(rect: DOMRect | null | undefined): rect is DOMRect {
  return Boolean(rect && rect.width > 0 && rect.height > 0)
}

function rectsIntersect(a: DOMRect, b: DOMRect): boolean {
  return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

export function hasOccludingOverlay(
  viewportEl: HTMLElement | null,
  settingsOpen: boolean,
  updateDialogOpen: boolean,
): boolean {
  if (settingsOpen || updateDialogOpen) return true
  if (typeof document === 'undefined') return false

  if (document.querySelector(MODAL_SELECTORS) !== null) {
    return true
  }

  const sheets = document.querySelectorAll<HTMLElement>(SHEET_SELECTOR)
  for (const sheet of sheets) {
    if (!viewportEl || !sheet.contains(viewportEl)) {
      return true
    }
  }

  const floating = document.querySelectorAll<HTMLElement>(FLOATING_SELECTORS)
  if (floating.length === 0) return false

  const viewportRect = viewportEl ? viewportEl.getBoundingClientRect() : null
  if (!hasValidRect(viewportRect)) {
    return true
  }

  for (const el of floating) {
    const rect = el.getBoundingClientRect()
    if (!hasValidRect(rect) || rectsIntersect(viewportRect, rect)) {
      return true
    }
  }

  return false
}

export interface OverlayFlags {
  settingsOpen: boolean
  updateDialogOpen: boolean
}

export function watchOccludingOverlays(
  viewportEl: HTMLElement,
  onChange: (occluded: boolean) => void,
  getFlags: () => OverlayFlags,
): () => void {
  if (typeof document === 'undefined' || !document.body) {
    return () => {}
  }

  let last: boolean | null = null
  let rafId = 0

  const evaluate = () => {
    const flags = getFlags()
    const next = hasOccludingOverlay(viewportEl, flags.settingsOpen, flags.updateDialogOpen)
    if (next !== last) {
      last = next
      onChange(next)
    }
  }

  const scheduleEvaluate = () => {
    evaluate()
    if (typeof requestAnimationFrame === 'function') {
      if (rafId) cancelAnimationFrame(rafId)
      rafId = requestAnimationFrame(() => {
        rafId = 0
        evaluate()
      })
    }
  }

  evaluate()

  const observer = new MutationObserver(() => {
    scheduleEvaluate()
  })

  observer.observe(document.body, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['data-state', 'class', 'style'],
  })

  return () => {
    observer.disconnect()
    if (rafId && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(rafId)
    }
  }
}
