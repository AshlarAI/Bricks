// A discreet column of grains at the left of the conversation: one per message sent, the one
// being read darker. A grain scrolls to its message; hovered or focused, it shows a card with
// the message, the start of its answer, its place and its time. Only the loaded messages have
// a grain.
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { dateTimeFormat, t, useLanguage } from '$lib/i18n/i18n'
import { cn } from '$lib/utils'

export interface Mark {
  /** The message's key, also its `data-turn` in the list. */
  key: string
  /** The start of the message, for the grain's name. */
  label: string
  /** The answer's text (empty while it runs, or when there is none). */
  answer: string
  /** When the message was sent, in milliseconds. */
  at: number | null
  /** Its place among all the messages sent in the conversation (from 1), and their number. */
  place: number
  total: number
}

export interface MessageRailProps {
  marks: Mark[]
  scroller: HTMLElement | null
  onJumpToTurn?: (key: string) => void
}

/** The answer as plain text: Markdown's marks go, every other character stays. */
function plain(text: string): string {
  return text
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/(\*\*|__)(?=\S)([\s\S]*?\S)\1/g, '$2')
    .replace(/(^|[^\w*])\*(?=\S)([^*\n]*?\S)\*(?![\w*])/g, '$1$2')
    .replace(/(^|[^\w])_(?=\S)([^_\n]*?\S)_(?!\w)/g, '$1$2')
    .replace(/^[ \t]*(?:#{1,6}[ \t]+|>[ \t]?|[-*+][ \t]+|\d+[.)][ \t]+)/gm, '')
    .replace(/\s+/g, ' ')
    .trim()
}

export function MessageRail({ marks, scroller, onJumpToTurn }: MessageRailProps) {
  const language = useLanguage()
  const [active, setActive] = useState<string | null>(null)
  const [hovered, setHovered] = useState<{ key: string; left: number; top: number } | null>(null)

  const marksRef = useRef(marks)
  marksRef.current = marks
  const cancelAlignRef = useRef<(() => void) | null>(null)

  const turnOf = useCallback(
    (key: string): HTMLElement | null => {
      return scroller?.querySelector<HTMLElement>(`[data-turn="${CSS.escape(key)}"]`) ?? null
    },
    [scroller],
  )

  /** The message being read: the last rendered one whose top is above the upper third of the view. */
  const measure = useCallback(() => {
    const el = scroller
    const currentMarks = marksRef.current
    if (!el || el.clientHeight === 0 || el.clientWidth === 0 || currentMarks.length === 0) return
    const line = el.getBoundingClientRect().top + el.clientHeight * 0.35
    let current: string | null = null
    let firstRendered: string | null = null
    for (const mark of currentMarks) {
      const turn = turnOf(mark.key)
      if (!turn) continue
      if (firstRendered === null) firstRendered = mark.key
      if (turn.getBoundingClientRect().top <= line) current = mark.key
    }
    // At the very bottom, the last message is the one read.
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 4) {
      current = currentMarks.at(-1)?.key ?? current
    }
    setActive(current ?? firstRendered ?? currentMarks[0].key)
  }, [scroller, turnOf])

  useEffect(() => {
    const el = scroller
    if (!el) return
    let frame = 0
    const scheduleMeasure = () => {
      if (frame) return
      frame = requestAnimationFrame(() => {
        frame = 0
        measure()
      })
    }
    el.addEventListener('scroll', scheduleMeasure, { passive: true })
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(scheduleMeasure) : null
    ro?.observe(el)
    return () => {
      el.removeEventListener('scroll', scheduleMeasure)
      ro?.disconnect()
      cancelAnimationFrame(frame)
      cancelAlignRef.current?.()
      cancelAlignRef.current = null
    }
  }, [scroller, measure])

  useEffect(() => {
    measure()
  }, [scroller, marks.length, measure])

  function go(key: string) {
    cancelAlignRef.current?.()
    cancelAlignRef.current = null
    const turn = turnOf(key)
    if (!turn) {
      if (onJumpToTurn) {
        onJumpToTurn(key)
        setActive(key)
      }
      return
    }
    if (!scroller) return
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    // Only the timeline scrolls: `scrollIntoView` would also scroll the clipped panels around it.
    const margin = parseFloat(getComputedStyle(turn).scrollMarginTop) || 0
    const top =
      turn.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop - margin
    let cancelled = false
    let rafId = 0
    let timer: ReturnType<typeof setTimeout> | undefined
    const cancel = () => {
      cancelled = true
      cancelAnimationFrame(rafId)
      clearTimeout(timer)
      scroller.removeEventListener('scrollend', onScrollEnd)
      scroller.removeEventListener('wheel', cancel)
      scroller.removeEventListener('touchstart', cancel)
      if (cancelAlignRef.current === cancel) cancelAlignRef.current = null
    }
    const settle = (remaining: number) => {
      if (cancelled) return
      rafId = requestAnimationFrame(() => {
        if (cancelled || scroller.clientHeight === 0 || scroller.clientWidth === 0) {
          cancel()
          return
        }
        const currentTurn = turnOf(key)
        if (!currentTurn) {
          cancel()
          return
        }
        const currentMargin = parseFloat(getComputedStyle(currentTurn).scrollMarginTop) || 0
        const delta =
          currentTurn.getBoundingClientRect().top - scroller.getBoundingClientRect().top - currentMargin
        if (Math.abs(delta) > 2 && remaining > 0) {
          scroller.scrollTop += delta
          settle(remaining - 1)
        } else {
          cancel()
        }
      })
    }
    const onScrollEnd = () => {
      clearTimeout(timer)
      scroller.removeEventListener('scrollend', onScrollEnd)
      settle(4)
    }
    cancelAlignRef.current = cancel
    scroller.addEventListener('wheel', cancel, { passive: true })
    scroller.addEventListener('touchstart', cancel, { passive: true })
    if (reduced) {
      scroller.scrollTo({ top, behavior: 'auto' })
      settle(4)
    } else {
      scroller.addEventListener('scrollend', onScrollEnd, { once: true })
      timer = setTimeout(onScrollEnd, 550)
      scroller.scrollTo({ top, behavior: 'smooth' })
    }
    setActive(key)
  }

  function positionCard(button: HTMLButtonElement, key: string) {
    const rect = button.getBoundingClientRect()
    const cardEl = button.querySelector<HTMLElement>(':scope > span[aria-hidden="true"]')
    const cardHeight = cardEl?.getBoundingClientRect().height || 120
    const pad = 8
    const centerY = rect.top + rect.height / 2
    const maxTop = Math.max(pad, window.innerHeight - cardHeight - pad)
    const top = Math.min(Math.max(pad, centerY - cardHeight / 2), maxTop)
    setHovered({ key, left: rect.right + 4, top })
  }

  function clearCard(key: string) {
    setHovered((curr) => (curr?.key === key ? null : curr))
  }

  /** One tab stop for the whole rail: the arrows move between grains, Enter goes. */
  function onKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    const next =
      event.key === 'ArrowDown'
        ? index + 1
        : event.key === 'ArrowUp'
          ? index - 1
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? marks.length - 1
              : null
    if (next === null) return
    event.preventDefault()
    const target = marks[Math.max(0, Math.min(marks.length - 1, next))]
    setActive(target.key)
    const nav = event.currentTarget.parentElement
    nav?.querySelector<HTMLElement>(`[data-mark="${CSS.escape(target.key)}"]`)?.focus()
  }

  const focusable = active ?? marks.at(-1)?.key ?? null
  const when = useMemo(() => dateTimeFormat({ dateStyle: 'long', timeStyle: 'short' }), [language])

  function position(mark: Mark): string {
    return t('conversation.railPosition', { index: mark.place, total: mark.total })
  }

  if (marks.length <= 1) return null

  return (
    <div className="pointer-events-none absolute inset-y-0 left-1 z-10 hidden items-center @[54rem]:flex">
      <nav
        aria-label={t('conversation.messageRail')}
        onScroll={() => setHovered(null)}
        className="scrollbar-none pointer-events-auto flex max-h-[70%] flex-col items-center overflow-y-auto py-1"
      >
        {marks.map((mark, index) => (
          <button
            key={mark.key}
            type="button"
            data-mark={mark.key}
            tabIndex={focusable === mark.key ? 0 : -1}
            className="group relative flex h-3.5 min-h-2.5 w-7 shrink-0 items-center justify-center focus-visible:outline-none"
            aria-label={`${mark.label} · ${position(mark)}`}
            aria-current={active === mark.key ? 'true' : undefined}
            onClick={() => go(mark.key)}
            onMouseEnter={(event) => positionCard(event.currentTarget, mark.key)}
            onMouseLeave={() => clearCard(mark.key)}
            onFocus={(event) => positionCard(event.currentTarget, mark.key)}
            onBlur={() => clearCard(mark.key)}
            onKeyDown={(event) => onKeyDown(event, index)}
          >
            <span
              className={cn(
                'h-1.5 w-3 rounded-full transition-[background-color,transform] duration-150 group-hover:scale-125 group-focus-visible:ring-2 group-focus-visible:ring-ring',
                active === mark.key ? 'bg-foreground/55' : 'bg-muted-foreground/25 group-hover:bg-muted-foreground/60',
              )}
            />
            <span
              aria-hidden="true"
              style={hovered?.key === mark.key ? { left: hovered.left, top: hovered.top } : undefined}
              className="pointer-events-none invisible fixed z-30 flex w-72 flex-col gap-1.5 rounded-2xl border border-border-subtle bg-popover px-4 py-3 text-left text-popover-foreground opacity-0 shadow-float transition-opacity duration-100 group-hover:visible group-hover:opacity-100 group-focus-visible:visible group-focus-visible:opacity-100"
            >
              <span className="truncate text-ui font-medium">{mark.label}</span>
              {mark.answer && <span className="line-clamp-3 text-compact text-muted-foreground">{plain(mark.answer)}</span>}
              <span className="mt-0.5 flex items-center justify-between gap-3 text-caption text-muted-foreground tabular-nums">
                <span>{position(mark)}</span>
                {mark.at && <span className="truncate">{when.format(new Date(mark.at))}</span>}
              </span>
            </span>
          </button>
        ))}
      </nav>
    </div>
  )
}

export default MessageRail
