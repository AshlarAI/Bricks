// Integrated browser panel for the right column: tab bar, navigation toolbar,
// agent-control banner, and native child webview viewport.

import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import {
  ArrowLeftIcon,
  ArrowRightIcon,
  BotIcon,
  ExternalLinkIcon,
  GlobeIcon,
  PauseIcon,
  PlayIcon,
  PlusIcon,
  RotateCwIcon,
  XIcon,
} from 'lucide-react'
import { t, useLanguage } from '$lib/i18n/i18n'
import { Badge } from '$lib/components/ui/badge'
import { Button } from '$lib/components/ui/button'
import { Input } from '$lib/components/ui/input'
import { ScrollArea } from '$lib/components/ui/scroll-area'
import { Separator } from '$lib/components/ui/separator'
import { Spinner } from '$lib/components/ui/spinner'
import { Tooltip, TooltipContent, TooltipTrigger } from '$lib/components/ui/tooltip'
import EmptyState from '$lib/layout/EmptyState'
import type { BrowserTabInfo } from '$lib/ipc/client'
import { browser, useBrowser } from '$lib/state/browser'
import { cn } from '$lib/utils'
import BrowserViewport from './BrowserViewport'

function tabDisplayTitle(tab: BrowserTabInfo): string {
  const title = tab.title.trim()
  if (title) return title
  const rawUrl = tab.url.trim()
  if (rawUrl) {
    try {
      const parsed = new URL(rawUrl)
      if (parsed.hostname) return parsed.hostname
    } catch {
      // Keep raw url fallback when not a complete URL.
    }
    return rawUrl
  }
  return t('browser.newTab')
}

const DEFAULT_BROWSER_URL = 'https://www.google.com'

export interface BrowserPanelProps {
  onHome?: () => void
}

export function BrowserPanel({ onHome }: BrowserPanelProps = {}) {
  useLanguage()
  const state = useBrowser((s) => s.state)
  const activeTab = useBrowser((s) => s.activeTab)
  const error = useBrowser((s) => s.error)

  const [draftUrl, setDraftUrl] = useState(activeTab?.url ?? '')
  const inputRef = useRef<HTMLInputElement | null>(null)
  const editingUrlRef = useRef(false)
  const lastTabIdRef = useRef<string | null>(activeTab?.id ?? null)
  const autoOpenedRef = useRef(false)

  useEffect(() => {
    let cancelled = false
    void browser.refresh().then((next) => {
      if (cancelled || autoOpenedRef.current || browser.isCreatingTab) return
      if (next && next.tabs.length === 0) {
        autoOpenedRef.current = true
        void browser.createTab(DEFAULT_BROWSER_URL)
      }
    })
    return () => {
      cancelled = true
    }
  }, [])

  useEffect(() => {
    const nextId = activeTab?.id ?? null
    const nextUrl = activeTab?.url ?? ''
    if (nextId !== lastTabIdRef.current || !editingUrlRef.current) {
      lastTabIdRef.current = nextId
      setDraftUrl(nextUrl)
    }
  }, [activeTab?.id, activeTab?.url])

  const hasTabs = state.tabs.length > 0
  const showAgentBanner = Boolean(activeTab?.controlled_by_agent || state.agent_paused)

  const handleSubmitUrl = (e: FormEvent) => {
    e.preventDefault()
    const target = draftUrl.trim()
    if (!target) return
    editingUrlRef.current = false
    inputRef.current?.blur()
    void browser.navigate(target, activeTab?.id ?? null)
  }

  const handleUrlKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Escape') {
      e.preventDefault()
      editingUrlRef.current = false
      setDraftUrl(activeTab?.url ?? '')
      inputRef.current?.blur()
    }
  }

  return (
    <section aria-label={t('common.browser')} className="flex h-full min-h-0 flex-col bg-background">
      {/* Tab bar */}
      <div className="flex shrink-0 items-center gap-1.5 px-2 py-1.5">
        {onHome && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label={t('sidePanel.backHome')}
                className="shrink-0 rounded-full text-muted-foreground hover:text-foreground"
                onClick={onHome}
              >
                <ArrowLeftIcon aria-hidden="true" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom" sideOffset={6}>
              {t('sidePanel.backHome')}
            </TooltipContent>
          </Tooltip>
        )}
        <ScrollArea className="min-w-0 flex-1" orientation="horizontal">
          <div className="flex items-center gap-1" role="tablist" aria-label={t('browser.tabs')}>
            {state.tabs.map((tab) => {
              const selected = tab.id === activeTab?.id
              const label = tabDisplayTitle(tab)
              return (
                <div
                  key={tab.id}
                  className={cn(
                    'group flex max-w-48 min-w-20 shrink items-center rounded-full border border-transparent text-ui transition-colors',
                    selected
                      ? 'border-border/60 bg-element-selected text-foreground shadow-2xs'
                      : 'text-muted-foreground hover:bg-element-hover',
                  )}
                >
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    role="tab"
                    aria-selected={selected}
                    title={tab.url || label}
                    className="h-7 min-w-0 flex-1 justify-start gap-1.5 rounded-full pr-1.5 pl-2.5 text-xs font-normal hover:bg-transparent focus-visible:-outline-offset-2"
                    onClick={() => void browser.activateTab(tab.id)}
                  >
                    {tab.loading ? (
                      <Spinner className="size-3.5" aria-label={t('browser.loading')} />
                    ) : (
                      <GlobeIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                    )}
                    <span className="min-w-0 flex-1 truncate text-left">{label}</span>
                    {tab.controlled_by_agent && (
                      <BotIcon className="size-3 shrink-0 text-primary" aria-hidden="true" />
                    )}
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    aria-label={t('browser.closeTab', { title: label })}
                    title={t('common.close')}
                    className="mr-1 size-5 shrink-0 rounded-full text-muted-foreground hover:bg-background hover:text-foreground focus-visible:-outline-offset-2"
                    onClick={() => void browser.closeTab(tab.id)}
                  >
                    <XIcon className="size-3" aria-hidden="true" />
                  </Button>
                </div>
              )
            })}
          </div>
        </ScrollArea>

        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              aria-label={t('browser.newTab')}
              className="shrink-0 rounded-full text-muted-foreground hover:text-foreground"
              onClick={() => void browser.createTab(DEFAULT_BROWSER_URL)}
            >
              <PlusIcon aria-hidden="true" />
            </Button>
          </TooltipTrigger>
          <TooltipContent side="bottom" sideOffset={6}>
            {t('browser.newTab')}
          </TooltipContent>
        </Tooltip>
      </div>

      <Separator />

      {/* Navigation bar */}
      {hasTabs && (
        <>
          <div className="flex shrink-0 items-center gap-1 px-1.5 py-1">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={t('browser.back')}
                  disabled={!activeTab?.can_go_back}
                  onClick={() => void browser.back(activeTab?.id ?? null)}
                >
                  <ArrowLeftIcon aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom" sideOffset={6}>
                {t('browser.back')}
              </TooltipContent>
            </Tooltip>

            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={t('browser.forward')}
                  disabled={!activeTab?.can_go_forward}
                  onClick={() => void browser.forward(activeTab?.id ?? null)}
                >
                  <ArrowRightIcon aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom" sideOffset={6}>
                {t('browser.forward')}
              </TooltipContent>
            </Tooltip>

            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={t('browser.reload')}
                  onClick={() => void browser.reload(activeTab?.id ?? null)}
                >
                  <RotateCwIcon aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom" sideOffset={6}>
                {t('browser.reload')}
              </TooltipContent>
            </Tooltip>

            <form className="min-w-0 flex-1" onSubmit={handleSubmitUrl}>
              <Input
                ref={inputRef}
                type="text"
                value={draftUrl}
                onChange={(e) => setDraftUrl(e.target.value)}
                onFocus={() => {
                  editingUrlRef.current = true
                }}
                onBlur={() => {
                  editingUrlRef.current = false
                }}
                onKeyDown={handleUrlKeyDown}
                placeholder={t('browser.urlPlaceholder')}
                aria-label={t('browser.addressBar')}
                className="h-7 rounded-full bg-muted/50 px-3 text-xs"
              />
            </form>

            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={t('browser.openExternal')}
                  disabled={!activeTab?.url}
                  onClick={() => void browser.openExternal(activeTab?.id ?? null)}
                >
                  <ExternalLinkIcon aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom" sideOffset={6}>
                {t('browser.openExternal')}
              </TooltipContent>
            </Tooltip>
          </div>
          <Separator />
        </>
      )}

      {/* Agent-control banner */}
      {showAgentBanner && (
        <>
          <div className="flex shrink-0 items-center justify-between gap-2 bg-muted/40 px-2.5 py-1.5">
            <div className="flex min-w-0 items-center gap-2">
              <Badge variant={state.agent_paused ? 'secondary' : 'default'}>
                <BotIcon aria-hidden="true" />
                <span>{state.agent_paused ? t('browser.agentPaused') : t('browser.controlledByAgent')}</span>
              </Badge>
              {activeTab?.controlled_by_agent && (
                <span className="min-w-0 truncate text-xs text-muted-foreground">
                  {activeTab.controlled_by_agent}
                </span>
              )}
            </div>
            {state.agent_paused ? (
              <Button
                type="button"
                variant="outline"
                size="xs"
                onClick={() => void browser.resumeAgent()}
              >
                <PlayIcon aria-hidden="true" />
                {t('browser.resumeAgent')}
              </Button>
            ) : (
              <Button
                type="button"
                variant="outline"
                size="xs"
                onClick={() => void browser.pauseAgent()}
              >
                <PauseIcon aria-hidden="true" />
                {t('browser.pauseAgent')}
              </Button>
            )}
          </div>
          <Separator />
        </>
      )}

      {error && (
        <p className="shrink-0 border-b border-border/50 px-2.5 py-1 text-xs text-destructive" role="alert">
          {error}
        </p>
      )}

      <BrowserViewport active={hasTabs}>
        {!hasTabs && (
          <div className="grid h-full place-items-center p-4">
            <EmptyState
              icon={GlobeIcon}
              title={t('browser.emptyTitle')}
              description={t('browser.emptyDescription')}
              action={
                <Button type="button" size="sm" onClick={() => void browser.createTab()}>
                  <PlusIcon aria-hidden="true" />
                  {t('browser.newTab')}
                </Button>
              }
            />
          </div>
        )}
      </BrowserViewport>
    </section>
  )
}

export default BrowserPanel
