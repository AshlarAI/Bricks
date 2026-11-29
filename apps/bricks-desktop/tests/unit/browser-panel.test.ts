// @vitest-environment happy-dom
// Unit coverage for the integrated browser panel: DOM occlusion detection,
// BrowserStore state transitions / panel open requests, and TopBar browser toggle.

import { afterEach, describe, expect, it, vi } from 'vitest'
import { renderHtml } from './react-test-utils'
import { hasOccludingOverlay } from '../../src/lib/features/browser/overlayWatcher'
import { BrowserStore } from '../../src/lib/state/browser'
import type { BrowserState } from '../../src/lib/ipc/bindings/BrowserState'
import TopBar from '../../src/lib/layout/TopBar'

function makeRect(left: number, top: number, width: number, height: number): DOMRect {
  return {
    x: left,
    y: top,
    left,
    top,
    width,
    height,
    right: left + width,
    bottom: top + height,
    toJSON: () => ({}),
  }
}

function visible(html: string): string {
  return html.replace(/<!--[^]*?-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim()
}

function icons(html: string): string[] {
  return [...html.matchAll(/<svg[^>]*class="([^"]*)"/g)].flatMap((m) =>
    m[1]
      .split(/\s+/)
      .filter((c) => c.startsWith('lucide-') && c !== 'lucide-icon')
      .map((c) => c.slice('lucide-'.length)),
  )
}

afterEach(() => {
  document.body.innerHTML = ''
})

describe('hasOccludingOverlay', () => {
  it('returns false when no overlay or flag is active', () => {
    const viewport = document.createElement('div')
    document.body.appendChild(viewport)
    expect(hasOccludingOverlay(viewport, false, false)).toBe(false)
  })

  it('returns true when settingsOpen or updateDialogOpen is true', () => {
    const viewport = document.createElement('div')
    document.body.appendChild(viewport)
    expect(hasOccludingOverlay(viewport, true, false)).toBe(true)
    expect(hasOccludingOverlay(viewport, false, true)).toBe(true)
  })

  it('returns true when an open dialog-overlay or alert-dialog-content is present', () => {
    const viewport = document.createElement('div')
    document.body.appendChild(viewport)

    const overlay = document.createElement('div')
    overlay.setAttribute('data-slot', 'dialog-overlay')
    overlay.setAttribute('data-state', 'open')
    document.body.appendChild(overlay)

    expect(hasOccludingOverlay(viewport, false, false)).toBe(true)

    overlay.setAttribute('data-state', 'closed')
    expect(hasOccludingOverlay(viewport, false, false)).toBe(false)

    const alertDialog = document.createElement('div')
    alertDialog.setAttribute('data-slot', 'alert-dialog-content')
    alertDialog.setAttribute('data-state', 'open')
    document.body.appendChild(alertDialog)

    expect(hasOccludingOverlay(viewport, false, false)).toBe(true)
  })

  it('treats a containing sheet as non-occluding and a foreign sheet as occluding', () => {
    const hostSheet = document.createElement('div')
    hostSheet.setAttribute('data-slot', 'sheet-content')
    hostSheet.setAttribute('data-state', 'open')
    const viewport = document.createElement('div')
    hostSheet.appendChild(viewport)
    document.body.appendChild(hostSheet)

    expect(hasOccludingOverlay(viewport, false, false)).toBe(false)

    const foreignSheet = document.createElement('div')
    foreignSheet.setAttribute('data-slot', 'sheet-content')
    foreignSheet.setAttribute('data-state', 'open')
    document.body.appendChild(foreignSheet)

    expect(hasOccludingOverlay(viewport, false, false)).toBe(true)
  })

  it('checks bounding-box intersection for open dropdown menus', () => {
    const viewport = document.createElement('div')
    viewport.getBoundingClientRect = () => makeRect(600, 80, 500, 700)
    document.body.appendChild(viewport)

    const menu = document.createElement('div')
    menu.setAttribute('data-slot', 'dropdown-menu-content')
    menu.setAttribute('data-state', 'open')
    menu.getBoundingClientRect = () => makeRect(40, 40, 200, 180)
    document.body.appendChild(menu)

    expect(hasOccludingOverlay(viewport, false, false)).toBe(false)

    menu.getBoundingClientRect = () => makeRect(550, 100, 200, 180)
    expect(hasOccludingOverlay(viewport, false, false)).toBe(true)

    // Conservative fallback when viewport element is unavailable.
    expect(hasOccludingOverlay(null, false, false)).toBe(true)
  })
})

describe('BrowserStore', () => {
  const sampleState = (overrides: Partial<BrowserState> = {}): BrowserState => ({
    tabs: [
      {
        id: 'tab-1',
        label: 'browser-tab-1',
        url: 'https://example.com',
        title: 'Example',
        loading: false,
        can_go_back: false,
        can_go_forward: false,
        controlled_by_agent: null,
      },
    ],
    active_tab_id: 'tab-1',
    visible: true,
    agent_paused: false,
    panel_requested: false,
    ...overrides,
  })

  it('applies state updates and resolves activeTab', () => {
    const store = new BrowserStore()
    const listener = vi.fn()
    const unsubscribe = store.subscribe(listener)

    store.applyState(sampleState())

    expect(store.state.tabs).toHaveLength(1)
    expect(store.activeTab?.id).toBe('tab-1')
    expect(store.openRequests).toBe(0)
    expect(listener).toHaveBeenCalledTimes(1)

    unsubscribe()
  })

  it('bumps openRequests whenever panel_requested is true', () => {
    const store = new BrowserStore()

    store.applyState(sampleState({ panel_requested: false }))
    expect(store.openRequests).toBe(0)

    store.applyState(sampleState({ panel_requested: true }))
    expect(store.openRequests).toBe(1)

    store.applyState(sampleState({ panel_requested: false }))
    expect(store.openRequests).toBe(1)

    store.applyState(sampleState({ panel_requested: true }))
    expect(store.openRequests).toBe(2)
  })
})

describe('TopBar redesigned right controls', () => {
  it('renders only context, side panel, and conditional fullscreen toggles with zero visible text', () => {
    const html = renderHtml(TopBar, {
      onToggleLeft: () => {},
      onToggleContext: () => {},
      contextPressed: false,
      onToggleSideExpand: () => {},
      sideExpanded: false,
      onToggleRight: () => {},
      rightPressed: true,
    })

    const iconList = icons(html)
    expect(iconList).toContain('file-text')
    expect(iconList).toContain('maximize-2')
    expect(iconList).toContain('panel-right-close')
    expect(iconList).not.toContain('globe')
    expect(html).toContain('aria-pressed="true"')
    expect(visible(html)).toBe('')
  })
})
