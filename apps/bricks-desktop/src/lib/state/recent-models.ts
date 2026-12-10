import type { UsageRow } from '$lib/ipc/client'
import type { ModelChoice } from '$lib/ipc/engine'

const STORAGE_KEY = 'bricks.recent-models'

function readLastUsedTimes(): Map<string, number> {
  try {
    const raw = globalThis.localStorage?.getItem(STORAGE_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : null
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      return new Map(Object.entries(parsed).filter((entry): entry is [string, number] =>
        typeof entry[1] === 'number' && Number.isFinite(entry[1]) && entry[1] > 0,
      ))
    }
  } catch {
    // A missing or unreadable cache does not affect the model catalogue.
  }
  return new Map()
}

export class RecentModels {
  readonly #lastUsedAt = readLastUsedTimes()

  #remember(selection: string, at: number): boolean {
    if (!Number.isFinite(at) || at <= (this.#lastUsedAt.get(selection) ?? 0)) return false
    this.#lastUsedAt.set(selection, at)
    return true
  }

  /** Historical usage only identifies the local day. Live runs keep precise times. */
  restoreUsage(rows: readonly Pick<UsageRow, 'provider' | 'model' | 'date' | 'requests'>[]) {
    for (const row of rows) {
      if (row.requests > 0 && row.provider && row.model) {
        this.#remember(`${row.provider}/${row.model}`, Date.parse(`${row.date}T00:00:00`))
      }
    }
  }

  recordRun(selection: string, at: number): boolean {
    if (!this.#remember(selection, at)) return false
    try {
      globalThis.localStorage?.setItem(STORAGE_KEY, JSON.stringify(Object.fromEntries(this.#lastUsedAt)))
    } catch {
      // The order still works for the life of this window.
    }
    return true
  }

  choices(catalog: readonly ModelChoice[]): ModelChoice[] {
    return catalog
      .map((model) => ({ model, at: this.#lastUsedAt.get(model.selection) ?? 0 }))
      .filter(({ at }) => at > 0)
      .sort((a, b) => b.at - a.at)
      .slice(0, 3)
      .map(({ model }) => model)
  }
}
