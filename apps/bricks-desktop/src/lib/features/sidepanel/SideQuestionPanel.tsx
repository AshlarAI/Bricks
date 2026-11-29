// Side question conversation view inside the right-hand side panel.
import { useState, type FormEvent, type KeyboardEvent } from 'react'
import {
  ArrowLeftIcon,
  ArrowUpIcon,
  MessageSquarePlusIcon,
  PlusIcon,
  SquareIcon,
  Trash2Icon,
} from 'lucide-react'
import { Button } from '$lib/components/ui/button'
import { Textarea } from '$lib/components/ui/textarea'
import ConversationView from '$lib/features/conversation/ConversationView'
import { t, useLanguage } from '$lib/i18n/i18n'
import EmptyState from '$lib/layout/EmptyState'
import { app, useApp } from '$lib/state/app'
import { useConversation } from '$lib/state/conversation'

export interface SideQuestionPanelProps {
  onHome?: () => void
}

export function SideQuestionPanel({ onHome }: SideQuestionPanelProps) {
  useLanguage()
  const store = useApp()
  const sideQuestionId = store.activeSideQuestionId
  const conv = sideQuestionId ? store.conversations.get(sideQuestionId) ?? null : null
  const liveConv = useConversation(conv)

  const [draft, setDraft] = useState('')
  const [sending, setSending] = useState(false)
  const [sendError, setSendError] = useState<string | null>(null)

  const running = liveConv?.running ?? false
  const title = liveConv?.title?.trim() || t('sidePanel.sideQuestion')

  async function submit() {
    const text = draft.trim()
    if (!text || sending || running) return
    setSending(true)
    setSendError(null)
    try {
      if (sideQuestionId) {
        const refusal = await app.command(sideQuestionId, {
          type: 'submit',
          prompt: { blocks: [{ kind: 'text', text }] },
        })
        if (refusal) {
          setSendError(refusal)
          return
        }
        setDraft('')
      } else {
        const created = await app.createSideQuestion(text)
        if (created) setDraft('')
      }
    } finally {
      setSending(false)
    }
  }

  function handleSubmit(event: FormEvent) {
    event.preventDefault()
    void submit()
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void submit()
    }
  }

  return (
    <section aria-label={t('sidePanel.sideQuestion')} className="flex h-full min-h-0 flex-col bg-background">
      <div className="flex h-9 shrink-0 items-center gap-1 border-b border-border px-1.5">
        {onHome && (
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label={t('sidePanel.backHome')}
            title={t('sidePanel.backHome')}
            onClick={onHome}
          >
            <ArrowLeftIcon aria-hidden="true" />
          </Button>
        )}
        <MessageSquarePlusIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate text-ui font-medium" title={title}>
          {title}
        </span>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label={t('sidePanel.newSideQuestion')}
          title={t('sidePanel.newSideQuestion')}
          onClick={() => void app.createSideQuestion()}
        >
          <PlusIcon aria-hidden="true" />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label={t('sidePanel.deleteSideQuestion')}
          title={t('sidePanel.deleteSideQuestion')}
          disabled={!sideQuestionId}
          onClick={() => {
            if (sideQuestionId) void app.deleteSideQuestion(sideQuestionId)
          }}
        >
          <Trash2Icon aria-hidden="true" />
        </Button>
      </div>

      <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {liveConv && liveConv.items.length > 0 ? (
          <ConversationView conversation={liveConv} />
        ) : (
          <div className="grid h-full place-items-center p-4">
            <EmptyState
              icon={MessageSquarePlusIcon}
              title={t('sidePanel.sideQuestionEmpty')}
              description={t('sidePanel.sideQuestionHint')}
            />
          </div>
        )}
      </div>

      <form onSubmit={handleSubmit} className="shrink-0 border-t border-border p-2.5">
        <div className="relative flex items-end gap-1.5">
          <Textarea
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder={t('sidePanel.sideQuestionPlaceholder')}
            aria-label={t('sidePanel.sideQuestionPlaceholder')}
            dir="auto"
            rows={2}
            className="max-h-32 min-h-10 resize-none pr-10 text-ui"
          />
          {running ? (
            <Button
              type="button"
              variant="secondary"
              size="icon-xs"
              aria-label={t('common.stop')}
              title={t('common.stop')}
              className="absolute right-2 bottom-2"
              onClick={() => {
                if (sideQuestionId) void app.command(sideQuestionId, { type: 'cancel' })
              }}
            >
              <SquareIcon aria-hidden="true" />
            </Button>
          ) : (
            <Button
              type="submit"
              size="icon-xs"
              aria-label={t('common.send')}
              title={t('common.send')}
              disabled={!draft.trim() || sending}
              className="absolute right-2 bottom-2"
            >
              <ArrowUpIcon aria-hidden="true" />
            </Button>
          )}
        </div>
        {sendError && (
          <p role="alert" className="mt-1.5 text-xs break-words text-destructive">
            {sendError}
          </p>
        )}
      </form>
    </section>
  )
}

export default SideQuestionPanel
