const COMMAND = '/browser'
const BROWSER_LABEL = /^\/browser(?=\s|$)/
const DIRECTIVE = 'Call the `Agent` tool immediately with `profile: "browser"` (keeping the inherited model and reasoning effort)'
const WITHOUT_TASK = DIRECTIVE + ' and no specific URL or web task yet, so the Browser Steward spawns ready and asks the user what URL or web action they want.'
const WITH_TASK = DIRECTIVE + ' to carry out this exact web task, inspect its report, and reply concisely:\n\n'

/** Separate the user task from the engine prompt, including previously stored runs. */
export function browserMessageTask(text: string, label?: string): string | null {
  const isBrowserLabel = label !== undefined && BROWSER_LABEL.test(label)
  if (label !== undefined && !isBrowserLabel) return null
  if (text === WITHOUT_TASK) return ''
  if (text.startsWith(WITH_TASK)) return text.slice(WITH_TASK.length)
  return isBrowserLabel ? label.slice(COMMAND.length).trimStart() : null
}

/** The original user-facing command and task, without its engine directive. */
export function displayedUserText(item: { text: string; commandLabel?: string }): string {
  const task = browserMessageTask(item.text, item.commandLabel)
  if (task === null) return item.text
  return task ? `${COMMAND} ${task}` : COMMAND
}
