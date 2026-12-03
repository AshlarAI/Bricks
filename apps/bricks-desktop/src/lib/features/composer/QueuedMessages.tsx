import { useState } from 'react'
import { ArrowRightIcon, ChevronDownIcon, PencilIcon, Trash2Icon } from 'lucide-react'
import { Badge } from '$lib/components/ui/badge'
import { Button } from '$lib/components/ui/button'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '$lib/components/ui/collapsible'
import { Tooltip, TooltipContent, TooltipTrigger } from '$lib/components/ui/tooltip'
import { t, useLanguage } from '$lib/i18n/i18n'
import type { QueuedMessage } from '$lib/state/conversation'
import { cn } from '$lib/utils'

export interface QueuedMessagesProps {
  messages: readonly QueuedMessage[]
  busy?: boolean
  onSendNow: (message: QueuedMessage) => void
  onEdit: (message: QueuedMessage) => void
  onRemove: (message: QueuedMessage) => void
}

export function QueuedMessages({
  messages,
  busy = false,
  onSendNow,
  onEdit,
  onRemove,
}: QueuedMessagesProps) {
  useLanguage()
  const [open, setOpen] = useState(true)

  if (messages.length === 0) return null

  return (
    <Collapsible
      open={open}
      onOpenChange={setOpen}
      className="mx-1 mb-1.5 rounded-xl border border-border bg-card shadow-xs"
    >
      <div className="flex items-center justify-between gap-2 px-3.5 py-2">
        <CollapsibleTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="h-auto flex-1 justify-between gap-2 px-0 py-0 font-normal hover:bg-transparent"
            aria-label={t('composer.queuedToggle')}
          >
            <span className="flex min-w-0 items-center gap-2">
              <span className="shrink-0 text-xs font-medium text-foreground">
                {t('composer.queuedMessages')}
              </span>
              <Badge
                variant="secondary"
                className="h-4.5 min-w-4.5 rounded-md px-1.5 text-[11px] font-medium tabular-nums"
              >
                {messages.length}
              </Badge>
              <span className="truncate text-xs text-muted-foreground">
                {t('composer.queuedMessagesHint')}
              </span>
            </span>
            <ChevronDownIcon
              className={cn(
                'size-3.5 shrink-0 text-muted-foreground transition-transform duration-150',
                !open && '-rotate-90',
              )}
              aria-hidden="true"
            />
          </Button>
        </CollapsibleTrigger>
      </div>

      <CollapsibleContent>
        <ul
          className="flex flex-col gap-0.5 px-3.5 pb-2.5"
          aria-label={t('composer.queuedMessages')}
        >
          {messages.map((message) => (
            <li
              key={message.id}
              className="flex min-w-0 items-center justify-between gap-2 py-0.5"
            >
              <span
                className="min-w-0 flex-1 truncate text-sm text-foreground"
                title={message.text}
                dir="auto"
              >
                {message.text}
              </span>
              <div className="flex shrink-0 items-center gap-0.5">
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      className="text-muted-foreground hover:text-foreground"
                      aria-label={t('composer.queuedSendNow')}
                      disabled={busy}
                      onClick={() => onSendNow(message)}
                    >
                      <ArrowRightIcon className="size-3.5" aria-hidden="true" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent side="top">{t('composer.queuedSendNow')}</TooltipContent>
                </Tooltip>

                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      className="text-muted-foreground hover:text-foreground"
                      aria-label={t('composer.queuedEdit')}
                      disabled={busy}
                      onClick={() => onEdit(message)}
                    >
                      <PencilIcon className="size-3.5" aria-hidden="true" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent side="top">{t('composer.queuedEdit')}</TooltipContent>
                </Tooltip>

                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      className="text-muted-foreground hover:text-destructive"
                      aria-label={t('composer.queuedRemove')}
                      disabled={busy}
                      onClick={() => onRemove(message)}
                    >
                      <Trash2Icon className="size-3.5" aria-hidden="true" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent side="top">{t('composer.queuedRemove')}</TooltipContent>
                </Tooltip>
              </div>
            </li>
          ))}
        </ul>
      </CollapsibleContent>
    </Collapsible>
  )
}
