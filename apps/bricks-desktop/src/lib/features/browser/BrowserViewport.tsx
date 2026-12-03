// Native child browser viewport anchor. Tracks logical CSS bounds and DOM
// occlusion so the backend positions and hides the native child webview cleanly.

import { useEffect, useRef, useState, type ReactNode } from 'react'
import { t, useLanguage } from '$lib/i18n/i18n'
import type { BrowserBounds } from '$lib/ipc/client'
import { browser } from '$lib/state/browser'
import { useUi } from '$lib/state/ui'
import { hasOccludingOverlay, watchOccludingOverlays } from './overlayWatcher'

const MIN_VIEWPORT_SIZE = 10

function hasInertAncestor(el: HTMLElement | null): boolean {
  let current: HTMLElement | null = el
  while (current) {
    if (current.inert || current.hasAttribute('inert')) return true
    current = current.parentElement
  }
  return false
}

function sameBounds(a: BrowserBounds | null, b: BrowserBounds): boolean {
  return a !== null && a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height
}

export interface BrowserViewportProps {
  /** Whether there is an active browser tab to display in the native viewport. */
  active: boolean
  children?: ReactNode
}

export function BrowserViewport({ active, children }: BrowserViewportProps) {
  useLanguage()
  const settingsOpen = useUi((s) => s.settingsOpen)
  const updateDialogOpen = useUi((s) => s.updateDialogOpen)

  const containerRef = useRef<HTMLDivElement | null>(null)
  const activeRef = useRef(active)
  activeRef.current = active
  const flagsRef = useRef({ settingsOpen, updateDialogOpen })
  flagsRef.current = { settingsOpen, updateDialogOpen }

  const lastBoundsRef = useRef<BrowserBounds | null>(null)
  const lastVisibleRef = useRef<boolean | null>(null)
  const [occluded, setOccluded] = useState(false)

  useEffect(() => {
    const el = containerRef.current
    if (!el) return

    let rafId = 0

    const sync = () => {
      const rect = el.getBoundingClientRect()
      const bounds: BrowserBounds = {
        x: Math.round(rect.x),
        y: Math.round(rect.y),
        width: Math.round(rect.width),
        height: Math.round(rect.height),
      }
      const validBounds =
        bounds.width >= MIN_VIEWPORT_SIZE &&
        bounds.height >= MIN_VIEWPORT_SIZE &&
        !hasInertAncestor(el)

      const isOccluded = hasOccludingOverlay(
        el,
        flagsRef.current.settingsOpen,
        flagsRef.current.updateDialogOpen,
      )
      setOccluded(isOccluded)

      const shouldBeVisible = activeRef.current && validBounds && !isOccluded

      if (validBounds && !sameBounds(lastBoundsRef.current, bounds)) {
        lastBoundsRef.current = bounds
        void browser.setBounds(bounds)
      }

      if (lastVisibleRef.current !== shouldBeVisible) {
        lastVisibleRef.current = shouldBeVisible
        void browser.setVisible(shouldBeVisible)
      }
    }

    const scheduleSync = () => {
      if (rafId) return
      rafId = requestAnimationFrame(() => {
        rafId = 0
        sync()
      })
    }

    sync()

    const resizeObserver = new ResizeObserver(() => scheduleSync())
    resizeObserver.observe(el)
    if (document.documentElement) {
      resizeObserver.observe(document.documentElement)
    }

    const stopOverlays = watchOccludingOverlays(
      el,
      () => scheduleSync(),
      () => flagsRef.current,
    )

    // Watch ancestor `inert` toggles (for example when AppShell collapses the right panel inline).
    const inertObserver = new MutationObserver(() => scheduleSync())
    if (document.body) {
      inertObserver.observe(document.body, {
        subtree: true,
        attributes: true,
        attributeFilter: ['inert', 'data-animating'],
      })
    }

    window.addEventListener('resize', scheduleSync, { passive: true })
    window.addEventListener('scroll', scheduleSync, { capture: true, passive: true })
    window.addEventListener('transitionend', scheduleSync, { passive: true })
    window.addEventListener('animationend', scheduleSync, { capture: true, passive: true })

    // SheetContent slides in with a 500ms keyframe animation; re-sync after it settles
    // in case animationend is skipped (for example under reduced motion).
    const settleTimer = window.setTimeout(sync, 550)

    return () => {
      if (rafId) cancelAnimationFrame(rafId)
      window.clearTimeout(settleTimer)
      resizeObserver.disconnect()
      stopOverlays()
      inertObserver.disconnect()
      window.removeEventListener('resize', scheduleSync)
      window.removeEventListener('scroll', scheduleSync, { capture: true })
      window.removeEventListener('transitionend', scheduleSync)
      window.removeEventListener('animationend', scheduleSync, { capture: true })
    }
  }, [])

  // Re-evaluate immediately when active or UI dialog flags change.
  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    const rect = el.getBoundingClientRect()
    const bounds: BrowserBounds = {
      x: Math.round(rect.x),
      y: Math.round(rect.y),
      width: Math.round(rect.width),
      height: Math.round(rect.height),
    }
    const validBounds =
      bounds.width >= MIN_VIEWPORT_SIZE &&
      bounds.height >= MIN_VIEWPORT_SIZE &&
      !hasInertAncestor(el)
    const isOccluded = hasOccludingOverlay(el, settingsOpen, updateDialogOpen)
    setOccluded(isOccluded)

    const shouldBeVisible = active && validBounds && !isOccluded
    if (validBounds && !sameBounds(lastBoundsRef.current, bounds)) {
      lastBoundsRef.current = bounds
      void browser.setBounds(bounds)
    }
    if (lastVisibleRef.current !== shouldBeVisible) {
      lastVisibleRef.current = shouldBeVisible
      void browser.setVisible(shouldBeVisible)
    }
  }, [active, settingsOpen, updateDialogOpen])

  // Always hide the native child webview on unmount.
  useEffect(() => {
    return () => {
      lastVisibleRef.current = false
      void browser.setVisible(false)
    }
  }, [])

  return (
    <div ref={containerRef} data-testid="browser-viewport" className="relative min-h-0 w-full flex-1 bg-background">
      {children}
      {active && occluded && (
        <div className="absolute inset-0 grid place-items-center bg-background/80 p-4 text-center">
          <p className="text-xs text-muted-foreground">{t('browser.occludedHint')}</p>
        </div>
      )}
    </div>
  )
}

export default BrowserViewport
