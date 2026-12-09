// Root: wires the shell, the global state and the feature entry points.
// Owner: orchestrator.
import { useCallback, useEffect, useRef, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { toast } from 'sonner'
import { t, useLanguage } from '$lib/i18n/i18n'
import { Toaster } from '$lib/components/ui/sonner'
import { TooltipProvider } from '$lib/components/ui/tooltip'
import { Button } from '$lib/components/ui/button'
import AppShell from '$lib/layout/AppShell'
import TopBar from '$lib/layout/TopBar'
import WindowControls from '$lib/layout/WindowControls'
import EmptyState from '$lib/layout/EmptyState'
import StartSplash from '$lib/layout/StartSplash'
import { LAYOUT_DEFAULTS, LAYOUT_LIMITS } from '$lib/layout/constants'
import type { ShellLayout } from '$lib/layout/types'
import { blockReload } from '$lib/layout/reload'
import { installDropNavigationBlocker } from '$lib/layout/drop'
import { installZoomBlocker } from '$lib/layout/zoom'
import { initTheme, setTheme, theme, useTheme } from '$lib/theme/theme'
import { appIconShow, errorMessage, keepAwakeSet } from '$lib/ipc/client'
import { keepAwakeWanted } from '$lib/state/keepAwake'
import { app, useApp } from '$lib/state/app'
import { useConversation } from '$lib/state/conversation'
import { useBrowser } from '$lib/state/browser'
import { useReader } from '$lib/state/reader'
import { conversationHistory, useConversationHistory } from '$lib/state/history'
import { ui, useUi } from '$lib/state/ui'
import NavigationPanel from '$lib/features/navigation/NavigationPanel'
import ConversationView from '$lib/features/conversation/ConversationView'
import ConversationTitle from '$lib/features/conversation/ConversationTitle'
import Composer from '$lib/features/composer/Composer'
import PermissionChoice from '$lib/features/permissions/PermissionChoice'
import ContextPanel from '$lib/features/context/ContextPanel'
import PlusMenu from '$lib/features/context/PlusMenu'
import AgentBranch from '$lib/features/agents/AgentBranch'
import ChangesPanel from '$lib/features/changes/ChangesPanel'
import ReaderPanel from '$lib/features/reader/ReaderPanel'
import BrowserPanel from '$lib/features/browser/BrowserPanel'
import SidePanelHome from '$lib/features/sidepanel/SidePanelHome'
import SidePanelTabBar from '$lib/features/sidepanel/SidePanelTabBar'
import SideQuestionPanel from '$lib/features/sidepanel/SideQuestionPanel'
import SubagentSidePanel from '$lib/features/sidepanel/SubagentSidePanel'
import SearchDialog from '$lib/features/navigation/SearchDialog'
import TerminalPanel from '$lib/features/terminal/TerminalPanel'
import SettingsPage from '$lib/features/settings/SettingsPage'
import UpdateDialog from '$lib/features/updates/UpdateDialog'
import FolderMissingDialog from '$lib/features/navigation/FolderMissingDialog'
import QuitDialog from '$lib/features/commands/QuitDialog'
import InspectorHost from '$lib/features/commands/InspectorHost'
import WelcomeView from '$lib/features/conversation/welcome/WelcomeView'
import { prefillDraft } from '$lib/features/conversation/welcome/starters'

/** Follows the window's full-screen state; a no-op outside Tauri. */
function watchFullscreen(onChange: (fullscreen: boolean) => void): Promise<() => void> {
  try {
    const appWindow = getCurrentWindow()
    let disposed = false
    let timers: number[] = []

    const clearTimers = () => {
      for (const id of timers) window.clearTimeout(id)
      timers = []
    }

    const sync = () => {
      appWindow.isFullscreen().then(
        (value) => {
          if (!disposed) onChange(value)
        },
        () => {},
      )
    }

    // macOS finishes its native fullscreen exit/enter animation (~0.5s) after
    // the last resize frame, so `isFullscreen()` can still report the previous
    // state during `onResized`. Re-check shortly after resize/focus changes.
    const scheduleSync = () => {
      if (disposed) return
      sync()
      clearTimers()
      for (const delay of [150, 450, 900]) {
        timers.push(window.setTimeout(sync, delay))
      }
    }

    scheduleSync()
    window.addEventListener('resize', scheduleSync)
    document.addEventListener('visibilitychange', scheduleSync)

    return Promise.all([
      appWindow.onResized(scheduleSync).catch(() => () => {}),
      appWindow.onFocusChanged(scheduleSync).catch(() => () => {}),
    ]).then(([unlistenResize, unlistenFocus]) => () => {
      disposed = true
      clearTimers()
      window.removeEventListener('resize', scheduleSync)
      document.removeEventListener('visibilitychange', scheduleSync)
      unlistenResize()
      unlistenFocus()
    })
  } catch {
    return Promise.resolve(() => {})
  }
}

export function App() {
  useLanguage()
  const { resolved: resolvedTheme } = useTheme()

  const ready = useApp((s) => s.ready)
  const startError = useApp((s) => s.startError)
  const platform = useApp((s) => s.info?.platform)
  const appIcon = useApp((s) => s.prefs.app_icon)
  const keepAwakePref = useApp((s) => s.prefs.keep_awake)
  const hasActiveRuns = useApp((s) => s.hasActiveRuns)
  const currentSessionId = useApp((s) => s.currentSessionId)
  const current = useApp((s) => s.current)
  const currentProject = useApp((s) => s.currentProject)
  const hasProviders = useApp((s) => s.hasProviders)
  const rightView = useApp((s) => s.rightView)
  const lastError = useApp((s) => s.lastError)
  const quitPrompt = useApp((s) => s.quitPrompt)

  const currentKeepAwake = useConversation(current, (c) => c.keepAwake) ?? false
  const currentRunning = useConversation(current, (c) => c.running) ?? false
  const currentAgentId = useUi((s) => s.agentId)
  const settingsOpen = useUi((s) => s.settingsOpen)
  const updateDialogOpen = useUi((s) => s.updateDialogOpen)
  const branchAgent = useConversation(current, (c) =>
    currentAgentId ? (c.agents.get(currentAgentId) ?? null) : null,
  ) ?? null

  const openRequests = useReader((s) => s.openRequests)
  const browserOpenRequests = useBrowser((s) => s.openRequests)
  const canGoBack = useConversationHistory((s) => s.canGoBack)
  const canGoForward = useConversationHistory((s) => s.canGoForward)

  const [leftOpen, setLeftOpen] = useState(true)
  const [rightOpen, setRightOpen] = useState(true)
  const [rightOverlayOpen, setRightOverlayOpen] = useState(false)
  const [rightExpanded, setRightExpanded] = useState(false)
  const [leftWidth, setLeftWidth] = useState<number>(LAYOUT_DEFAULTS.leftWidth)
  const [rightWidth, setRightWidth] = useState<number>(LAYOUT_DEFAULTS.rightWidth)
  // macOS draws its window buttons over the top bar, except in full screen.
  const [fullscreen, setFullscreen] = useState(false)
  // Focus inside the composer pauses the welcome's typed line.
  const [composerFocused, setComposerFocused] = useState(false)
  const systemButtons = platform === 'macos' && !fullscreen
  const winControls = platform === 'windows' ? <WindowControls /> : undefined

  // Production reload shortcut blocker.
  useEffect(() => {
    if (!import.meta.env.PROD) return
    window.addEventListener('keydown', blockReload)
    return () => window.removeEventListener('keydown', blockReload)
  }, [])

  // Disable webview zooming (pinch-to-zoom, Ctrl/Cmd+wheel, and zoom shortcuts).
  useEffect(() => installZoomBlocker(), [])

  useEffect(() => installDropNavigationBlocker(), [])

  // Startup lifecycle.
  const revealedRef = useRef(false)
  const revealWindow = useCallback(() => {
    if (revealedRef.current) return
    revealedRef.current = true
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        try {
          void getCurrentWindow().show().catch(() => {})
        } catch {
          // No-op outside Tauri.
        }
      })
    })
  }, [])

  useEffect(() => {
    const disposeTheme = initTheme(theme.mode)
    const unlistenResize = watchFullscreen(setFullscreen)
    const fallbackTimer = window.setTimeout(revealWindow, 500)
    void app.init().then(() => {
      const p = app.prefs
      setTheme(p.theme)
      setLeftOpen(p.left_open)
      setRightOpen(p.right_open)
      setLeftWidth(p.left_width)
      setRightWidth(p.right_width)
    })
    return () => {
      window.clearTimeout(fallbackTimer)
      disposeTheme()
      void unlistenResize.then((unlisten) => unlisten())
      void app.dispose()
    }
  }, [revealWindow])

  useEffect(() => {
    if (ready) revealWindow()
  }, [ready, revealWindow])

  // Every conversation shown is a stop of the history.
  useEffect(() => {
    conversationHistory.visit(currentSessionId)
  }, [currentSessionId])

  // The Dock icon: the chosen one, or the one of the mode on screen.
  useEffect(() => {
    if (!ready) return
    const dark = appIcon === 'dark' || (appIcon === 'aligned' && resolvedTheme === 'dark')
    appIconShow(dark).catch(() => {})
  }, [ready, appIcon, resolvedTheme])

  // Close sub-agent branch when switching conversations.
  const branchSessionRef = useRef<string | null>(null)
  useEffect(() => {
    const id = current?.sessionId ?? null
    if (id !== branchSessionRef.current) {
      branchSessionRef.current = id
      ui.closeAgent()
    }
  }, [current])

  // The computer stays awake while the preference or a running conversation asks for it.
  const keptAwakeRef = useRef(false)
  useEffect(() => {
    if (!ready) return
    const wanted = keepAwakeWanted(keepAwakePref, app.conversations.values())
    if (wanted === keptAwakeRef.current) return
    keptAwakeRef.current = wanted
    keepAwakeSet(wanted).catch((e) => {
      keptAwakeRef.current = !wanted
      toast.error(errorMessage(e))
    })
  }, [ready, keepAwakePref, hasActiveRuns, currentKeepAwake, currentRunning])

  useEffect(() => {
    if (lastError) toast.error(lastError.message)
  }, [lastError])

  // Reveal the side panel automatically whenever an active view is selected.
  const isActiveSideView =
    rightView === 'changes' ||
    rightView === 'reader' ||
    rightView === 'terminal' ||
    rightView === 'browser' ||
    rightView === 'side-question' ||
    rightView === 'subagent'

  const openRightPanel = useCallback(() => {
    setRightOpen(true)
    setRightOverlayOpen(true)
  }, [])

  const hideRightPanel = useCallback(() => {
    setRightExpanded(false)
    setRightOpen(false)
    setRightOverlayOpen(false)
  }, [])

  useEffect(() => {
    if (isActiveSideView) openRightPanel()
  }, [rightView, isActiveSideView, openRightPanel])

  // Exit fullscreen when the side panel closes or returns to home/context.
  useEffect(() => {
    if (!rightOpen || !isActiveSideView) {
      setRightExpanded(false)
    }
  }, [rightOpen, isActiveSideView])

  // Opening a file (from a summary or an edit) shows the reader.
  useEffect(() => {
    if (openRequests > 0) {
      app.setRightView('reader')
      openRightPanel()
    }
  }, [openRequests, openRightPanel])

  // Agent browser automation requests automatically reveal the Browser view.
  useEffect(() => {
    if (browserOpenRequests > 0) {
      app.setRightView('browser')
      openRightPanel()
    }
  }, [browserOpenRequests, openRightPanel])

  const onLayoutChange = useCallback((l: ShellLayout) => {
    app.setPrefs({
      left_open: l.leftOpen,
      right_open: l.rightOpen,
      terminal_open: false,
      left_width: Math.round(l.leftWidth),
      right_width: Math.round(l.rightWidth),
      terminal_ratio: l.terminalRatio,
    })
  }, [])

  /** A suggestion of the welcome screen fills the composer; a draft it replaces can be given back. */
  const pickStarter = useCallback((text: string) => {
    const project = app.currentProject
    if (!project) return
    const draft = app.draftFor(project.id)
    const previous = prefillDraft(draft, text)
    app.setProjectDraft(project.id, { text: draft.text })
    app.bumpComposerFocus()
    if (previous !== null) {
      toast(t('welcome.draftReplaced'), {
        action: {
          label: t('welcome.undo'),
          onClick: () => app.setProjectDraft(project.id, { text: previous }),
        },
      })
    }
  }, [])

  const goSideHome = useCallback(() => {
    setRightExpanded(false)
    app.setRightView('home')
  }, [])

  const toggleSideExpand = useCallback(() => {
    setRightExpanded((v) => {
      const next = !v
      if (next) {
        setRightOpen(true)
      } else {
        setRightOverlayOpen(true)
      }
      return next
    })
  }, [])

  return (
    <TooltipProvider>
      {!ready ? (
        <StartSplash onReady={revealWindow} />
      ) : startError ? (
        <div className="flex h-screen flex-col bg-sidebar">
          {platform === 'windows' && (
            <div data-tauri-drag-region className="flex h-10 shrink-0 items-center justify-end pr-2">
              <WindowControls divider={false} />
            </div>
          )}
          <div className="grid flex-1 place-items-center p-6">
            <EmptyState title={t('app.bricksCouldNotStart')} description={startError} />
          </div>
        </div>
      ) : (
        /* Under the settings page the workspace stays mounted, out of reach. */
        <div className="contents" inert={settingsOpen}>
          <AppShell
            leftOpen={leftOpen}
            onLeftOpenChange={setLeftOpen}
            rightOpen={rightOpen}
            onRightOpenChange={setRightOpen}
            rightOverlayOpen={rightOverlayOpen}
            onRightOverlayOpenChange={setRightOverlayOpen}
            rightExpanded={rightExpanded}
            rightDivider={rightView !== 'context'}
            leftWidth={leftWidth}
            onLeftWidthChange={setLeftWidth}
            rightWidth={rightWidth}
            onRightWidthChange={setRightWidth}
            rightMaxWidth={LAYOUT_LIMITS.rightMax}
            onLayoutChange={onLayoutChange}
            topbar={(controls) => (
              <TopBar
                leftPressed={controls.leftPressed}
                onToggleLeft={controls.onToggleLeft}
                systemButtons={systemButtons}
                windowControls={winControls}
                onBack={() => void conversationHistory.back()}
                onForward={() => void conversationHistory.forward()}
                canGoBack={canGoBack}
                canGoForward={canGoForward}
                contextPressed={controls.rightPressed && rightView === 'context'}
                onToggleContext={() => {
                  if (controls.rightPressed && app.rightView === 'context') {
                    setRightExpanded(false)
                    setRightOverlayOpen(false)
                    controls.onToggleRight?.()
                  } else {
                    app.setRightView('context')
                    setRightExpanded(false)
                    if (!controls.rightPressed) controls.onToggleRight?.()
                  }
                }}
                sideExpanded={rightExpanded}
                onToggleSideExpand={controls.rightPressed && isActiveSideView ? toggleSideExpand : undefined}
                rightPressed={controls.rightPressed && rightView !== 'context'}
                onToggleRight={() => {
                  if (controls.rightPressed && app.rightView !== 'context') {
                    setRightExpanded(false)
                    setRightOverlayOpen(false)
                    controls.onToggleRight?.()
                  } else {
                    if (app.rightView === 'context') {
                      app.setRightView(app.lastSidePanelView ?? 'home')
                    }
                    if (!controls.rightPressed) controls.onToggleRight?.()
                  }
                }}
                search={<SearchDialog />}
                title={<ConversationTitle conversation={current} />}
                trailing={<PlusMenu />}
                rightTabs={
                  controls.rightPressed && rightView !== 'context' ? (
                    <SidePanelTabBar onNewTab={goSideHome} />
                  ) : undefined
                }
                rightPaneWidth={controls.rightPressed && rightView !== 'context' ? controls.rightPaneWidth : 0}
              />
            )}
            left={<NavigationPanel />}
            center={
              <>
                {current && branchAgent && (
                  <div className="flex h-full min-h-0 flex-col">
                    <AgentBranch key={branchAgent.id} conversation={current} agent={branchAgent} />
                  </div>
                )}
                {/* Kept mounted under a branch: the conversation, its scroll and its draft wait for the way back. */}
                <div className={`flex h-full min-h-0 flex-col ${branchAgent ? 'hidden' : ''}`}>
                  <div className="min-h-0 flex-1">
                    {current ? (
                      <ConversationView key={current.sessionId} conversation={current} />
                    ) : !hasProviders ? (
                      <div className="grid h-full place-items-center p-6">
                        <EmptyState
                          title={t('app.noProviderConfigured')}
                          action={
                            <Button variant="ghost" size="sm" onClick={() => ui.openSettings()}>
                              {t('app.openSettings')}
                            </Button>
                          }
                        />
                      </div>
                    ) : currentProject ? (
                      <WelcomeView onPick={pickStarter} paused={composerFocused} />
                    ) : null}
                  </div>
                  <PermissionChoice conversation={current} />
                  <div
                    className="contents"
                    onFocus={() => setComposerFocused(true)}
                    onBlur={(e) => setComposerFocused(e.currentTarget.contains(e.relatedTarget as Node | null))}
                  >
                    <Composer conversation={current} />
                  </div>
                </div>
              </>
            }
            right={
              rightView === 'context' ? (
                <ContextPanel />
              ) : rightView === 'changes' ? (
                <ChangesPanel onHome={goSideHome} />
              ) : rightView === 'reader' ? (
                <ReaderPanel conversation={current} onHome={goSideHome} />
              ) : rightView === 'terminal' ? (
                <TerminalPanel onHide={hideRightPanel} onHome={goSideHome} />
              ) : rightView === 'browser' ? (
                <BrowserPanel onHome={goSideHome} />
              ) : rightView === 'side-question' ? (
                <SideQuestionPanel onHome={goSideHome} />
              ) : rightView === 'subagent' ? (
                <SubagentSidePanel onHome={goSideHome} />
              ) : (
                <SidePanelHome />
              )
            }
          />
        </div>
      )}
      {/* Reachable whatever the state of the app, a failed start included. */}
      {settingsOpen && <SettingsPage systemButtons={systemButtons} />}
      <UpdateDialog open={updateDialogOpen} onOpenChange={(open) => ui.setUpdateDialogOpen(open)} />
      <FolderMissingDialog />
      <QuitDialog prompt={quitPrompt} onClose={() => app.clearQuitPrompt()} />
      <InspectorHost />
      <Toaster richColors />
    </TooltipProvider>
  )
}

export default App
