import type { ReactNode } from 'react'
import { t, useLanguage } from '$lib/i18n/i18n'
import {
  FileTextIcon,
  MaximizeIcon,
  MinimizeIcon,
  MoveLeftIcon,
  MoveRightIcon,
  PanelLeftCloseIcon,
  PanelLeftOpenIcon,
  PanelRightCloseIcon,
  PanelRightOpenIcon,
} from 'lucide-react'
import { Button } from '$lib/components/ui/button'
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '$lib/components/ui/tooltip'
import PanelToggle from './PanelToggle'
import { TOP_BAR } from './constants'
import type { IconComponent } from './types'
import { cn } from '$lib/utils'

export interface TopBarProps {
  /** Where you are: the conversation and its project, left-aligned after the navigation. Truncated when long. */
  title?: ReactNode
  /** After the history arrows: the search of conversations. */
  search?: ReactNode
  /** History of the conversations visited. The arrows show only when onBack is set. */
  onBack?: () => void
  onForward?: () => void
  canGoBack?: boolean
  canGoForward?: boolean
  /** Right slot: extra actions, rendered before the right-side controls. */
  actions?: ReactNode
  /** Overflow menu rendered at the left of the right-side control group (PlusMenu). */
  trailing?: ReactNode
  /** Global side-panel tab strip rendered in the top bar when the right pane is open. */
  rightTabs?: ReactNode
  /** Live inline pixel width of the right pane so `trailing` and `Context` align over the chat column. */
  rightPaneWidth?: number
  /** Visibility of the left panel. Its toggle sits at the top left, shown only when onToggleLeft is set. */
  leftPressed?: boolean
  onToggleLeft?: () => void
  /** Visibility of the context / immediate info view. Shown only when onToggleContext is set. */
  contextPressed?: boolean
  onToggleContext?: () => void
  /** Expanded fullscreen state for the active side panel view. Shown only when onToggleSideExpand is set. */
  sideExpanded?: boolean
  onToggleSideExpand?: () => void
  /** Visibility of the right side panel. Shown only when onToggleRight is set. */
  rightPressed?: boolean
  onToggleRight?: () => void
  /** Leaves room on the left for the macOS window buttons drawn over the bar. */
  systemButtons?: boolean
  /** Custom window controls (minimize, maximize, close) rendered at the far right on Windows. */
  windowControls?: ReactNode
  className?: string
}

function HistoryArrow({
  label,
  icon: Icon,
  enabled,
  onClick,
}: {
  label: string
  icon: IconComponent
  enabled: boolean
  onClick?: () => void
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          className="text-muted-foreground"
          aria-label={label}
          disabled={!enabled}
          onClick={onClick}
        >
          <Icon aria-hidden="true" />
        </Button>
      </TooltipTrigger>
      <TooltipContent side="bottom" sideOffset={6}>
        {label}
      </TooltipContent>
    </Tooltip>
  )
}

export function TopBar({
  title,
  search,
  onBack,
  onForward,
  canGoBack = false,
  canGoForward = false,
  actions,
  trailing,
  rightTabs,
  rightPaneWidth = 0,
  leftPressed = false,
  onToggleLeft,
  contextPressed = false,
  onToggleContext,
  sideExpanded = false,
  onToggleSideExpand,
  rightPressed = false,
  onToggleRight,
  systemButtons = false,
  windowControls,
  className,
}: TopBarProps) {
  useLanguage()

  if (!sideExpanded) {
    // Reserve space for Windows WindowControls outside the right-pane tab wrapper so
    // narrow right panes never crush SidePanelTabBar, while wide panes stay inside 100vw.
    const hasWindowControls = Boolean(windowControls)
    const rightGroupWidth =
      rightTabs && rightPaneWidth > 0
        ? hasWindowControls
          ? `min(${Math.max(180, rightPaneWidth - 104)}px, calc(100vw - 440px))`
          : `min(${Math.max(180, rightPaneWidth)}px, calc(100vw - 380px))`
        : undefined

    return (
      <header
        data-tauri-drag-region
        className={cn('flex shrink-0 items-center gap-2 overflow-hidden bg-sidebar pr-2 pl-3', className)}
        style={{
          height: `${TOP_BAR.height}px`,
          paddingLeft: systemButtons ? `${TOP_BAR.macSystemButtons}px` : undefined,
        }}
      >
        <div data-tauri-drag-region className="flex shrink-0 items-center gap-0.5">
          {onToggleLeft && (
            <PanelToggle
              ariaLabel={t('layout.leftPanel')}
              tooltipShow={t('layout.showTheLeftPanel')}
              tooltipHide={t('layout.hideTheLeftPanel')}
              pressed={leftPressed}
              icon={leftPressed ? PanelLeftCloseIcon : PanelLeftOpenIcon}
              onclick={onToggleLeft}
            />
          )}
          {onBack && (
            <TooltipProvider delayDuration={400}>
              <HistoryArrow label={t('common.previous')} icon={MoveLeftIcon} enabled={canGoBack} onClick={onBack} />
              <HistoryArrow label={t('common.next')} icon={MoveRightIcon} enabled={canGoForward} onClick={onForward} />
              {search}
            </TooltipProvider>
          )}
        </div>

        <div data-tauri-drag-region className="ml-3 flex min-w-0 flex-1 items-center">
          {title}
        </div>

        {/* Right controls: PlusMenu, Context toggle, global side-panel tabs, Maximize/Minimize, and side panel toggle. */}
        <div data-tauri-drag-region role="group" aria-label={t('layout.view')} className="flex shrink-0 items-center gap-1">
          {actions}
          {trailing}
          {onToggleContext && (
            <PanelToggle
              ariaLabel={contextPressed ? t('layout.hideContext') : t('layout.showContext')}
              tooltipShow={t('layout.showContext')}
              tooltipHide={t('layout.hideContext')}
              pressed={contextPressed}
              icon={FileTextIcon}
              onclick={onToggleContext}
            />
          )}
          <div
            data-tauri-drag-region
            className={cn(
              'flex min-w-0 items-center gap-1',
              rightTabs && rightPaneWidth > 0 && 'shrink justify-between pl-2',
              rightTabs && rightPaneWidth === 0 && 'max-w-[min(45vw,calc(100vw-380px))] shrink pl-2',
              !rightTabs && 'shrink-0',
            )}
            style={rightGroupWidth ? { width: rightGroupWidth } : undefined}
          >
            {rightTabs}
            <div data-tauri-drag-region className="flex shrink-0 items-center gap-1">
              {onToggleSideExpand && (
                <PanelToggle
                  ariaLabel={t('layout.expandSidePanel')}
                  tooltipShow={t('layout.expandSidePanel')}
                  tooltipHide={t('layout.restoreSidePanel')}
                  pressed={false}
                  icon={MaximizeIcon}
                  onclick={onToggleSideExpand}
                />
              )}
              {onToggleRight && (
                <PanelToggle
                  ariaLabel={rightPressed ? t('layout.hideSidePanel') : t('layout.showSidePanel')}
                  tooltipShow={t('layout.showSidePanel')}
                  tooltipHide={t('layout.hideSidePanel')}
                  pressed={rightPressed}
                  icon={rightPressed ? PanelRightCloseIcon : PanelRightOpenIcon}
                  onclick={onToggleRight}
                />
              )}
            </div>
          </div>
          {windowControls}
        </div>
      </header>
    )
  }

  return (
    <header
      data-tauri-drag-region
      className={cn('flex shrink-0 items-center gap-2 overflow-hidden bg-sidebar pr-2 pl-3', className)}
      style={{
        height: `${TOP_BAR.height}px`,
        paddingLeft: systemButtons ? `${TOP_BAR.macSystemButtons}px` : undefined,
      }}
    >
      <div data-tauri-drag-region className="flex shrink-0 items-center gap-0.5">
        {onToggleLeft && (
          <PanelToggle
            ariaLabel={t('layout.leftPanel')}
            tooltipShow={t('layout.showTheLeftPanel')}
            tooltipHide={t('layout.hideTheLeftPanel')}
            pressed={leftPressed}
            icon={leftPressed ? PanelLeftCloseIcon : PanelLeftOpenIcon}
            onclick={onToggleLeft}
          />
        )}
      </div>

      <div data-tauri-drag-region className="flex min-w-0 flex-1 items-center justify-between gap-2">
        {rightTabs}
        <div data-tauri-drag-region role="group" aria-label={t('layout.view')} className="ml-auto flex shrink-0 items-center gap-1">
          {onToggleSideExpand && (
            <PanelToggle
              ariaLabel={t('layout.restoreSidePanel')}
              tooltipShow={t('layout.expandSidePanel')}
              tooltipHide={t('layout.restoreSidePanel')}
              pressed={true}
              icon={MinimizeIcon}
              onclick={onToggleSideExpand}
            />
          )}
          {onToggleRight && (
            <PanelToggle
              ariaLabel={rightPressed ? t('layout.hideSidePanel') : t('layout.showSidePanel')}
              tooltipShow={t('layout.showSidePanel')}
              tooltipHide={t('layout.hideSidePanel')}
              pressed={rightPressed}
              icon={rightPressed ? PanelRightCloseIcon : PanelRightOpenIcon}
              onclick={onToggleRight}
            />
          )}
          {windowControls}
        </div>
      </div>
    </header>
  )
}

export default TopBar
