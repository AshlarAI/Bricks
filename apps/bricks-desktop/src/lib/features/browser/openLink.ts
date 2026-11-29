// Routes external links either to the integrated Bricks Browser or the system browser
// according to the user's Browser settings.
import { openUrl } from '@tauri-apps/api/opener'
import { app } from '$lib/state/app'

export async function openExternalLink(url: string): Promise<void> {
  const target = app.prefs.browser?.open_links_in ?? 'bricks_browser'
  if (target === 'bricks_browser' && /^https?:\/\//i.test(url)) {
    await app.openSidePanelBrowser(url)
    return
  }
  await openUrl(url)
}
