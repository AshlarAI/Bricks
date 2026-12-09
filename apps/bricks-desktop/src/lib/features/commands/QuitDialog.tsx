// Confirmation when quitting or closing while runs or open terminals are active:
// lists any conversations with a run in progress and notes open terminals, then
// closes the application through the native command.
import { t, useLanguage } from '$lib/i18n/i18n'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '$lib/components/ui/alert-dialog'
import { appQuit } from '$lib/ipc/client'
import { app, type QuitPrompt } from '$lib/state/app'

export interface QuitDialogProps {
  /** Active runs and/or open terminals blocking quit; `null` when closed. */
  prompt: QuitPrompt | null
  onClose: () => void
}

export function QuitDialog({ prompt, onClose }: QuitDialogProps) {
  useLanguage()

  const runs = prompt?.runs ?? []
  const activeTerminals = prompt?.activeTerminals ?? 0
  const updating = prompt?.updating ?? false

  const description = updating
    ? t('commands.anUpdateIsInstalling')
    : runs.length > 0 && activeTerminals > 0
      ? t('commands.aGenerationAndTerminalsAreOpen', { count: activeTerminals })
      : runs.length > 0
        ? t('commands.aGenerationIsRunningInThese')
        : activeTerminals > 0
          ? t('commands.activeTerminalsAreOpen', { count: activeTerminals })
          : ''

  async function quit() {
    try {
      await appQuit()
    } catch (e) {
      app.fail(e)
      onClose()
    }
  }

  return (
    <AlertDialog
      open={prompt !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t('commands.quitBricks')}</AlertDialogTitle>
          {description && <AlertDialogDescription>{description}</AlertDialogDescription>}
        </AlertDialogHeader>
        {runs.length > 0 && (
          <ul className="list-disc pl-5 text-sm">
            {runs.map((title, i) => (
              <li key={i}>{title || t('composer.untitledConversation')}</li>
            ))}
          </ul>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel>{t('commands.stay')}</AlertDialogCancel>
          {!updating && (
            <AlertDialogAction onClick={() => void quit()}>{t('commands.quit')}</AlertDialogAction>
          )}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

export default QuitDialog
