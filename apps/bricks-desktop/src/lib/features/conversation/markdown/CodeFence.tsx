// A top-level code block of a message: its file or language, optional line count and
// collapse toggle for long blocks, wrap, download and copy, and its numbered lines
// highlighted by Shiki. While it streams, only new lines are tokenized.
import { useState } from 'react'
import { ChevronsDownUpIcon, ChevronsUpDownIcon, DownloadIcon, FileCodeIcon, WrapTextIcon } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '$lib/components/ui/button'
import * as CodeBlock from '$lib/components/ui/code-block'
import FileIcon from '$lib/features/file-icons/FileIcon'
import { languageIconId } from '$lib/features/file-icons/resolve'
import { useHighlightedCode } from '$lib/hooks/use-highlighted-code'
import { t, useLanguage } from '$lib/i18n/i18n'
import { errorMessage, saveTextFile } from '$lib/ipc/client'
import { fenceLanguage } from './extensions'
import { knownLanguage } from './render'

export interface CodeFenceProps {
  source: string
  /** The fence's info string: a language, a path, or both (`ts src/a.ts`). */
  lang: string
  complete: boolean
}

/** Above this many lines, show the line count and an expand/collapse toggle. */
const LONG_CODE_LINES = 30

/** File extensions of the languages a saved block is most often in. */
const EXTENSIONS: Record<string, string> = {
  bash: 'sh', c: 'c', cpp: 'cpp', csharp: 'cs', css: 'css', go: 'go', html: 'html',
  java: 'java', javascript: 'js', js: 'js', json: 'json', jsx: 'jsx', kotlin: 'kt',
  python: 'py', py: 'py', ruby: 'rb', rust: 'rs', rs: 'rs', sh: 'sh', shell: 'sh',
  sql: 'sql', svelte: 'svelte', swift: 'swift', toml: 'toml', ts: 'ts', tsx: 'tsx',
  typescript: 'ts', xml: 'xml', yaml: 'yml', yml: 'yml', zsh: 'sh',
}

/** The path a fence names (`ts src/a.ts`, or a path alone), or `null`. */
function fencePath(info: string): string | null {
  const words = info.trim().split(/\s+/).filter(Boolean)
  return words.find((w, i) => (i > 0 || languageIconId(fenceLanguage(w)) === null) && /[./\\]/.test(w)) ?? null
}

export function CodeFence({ source, lang, complete }: CodeFenceProps) {
  useLanguage()
  const [wrap, setWrap] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const language = fenceLanguage(lang)
  const path = fencePath(lang)
  const lines = useHighlightedCode(source, knownLanguage(lang))
  const isLong = lines.length > LONG_CODE_LINES
  const title = path ?? (language || t('conversation.codeLanguageText'))
  const hasIcon = path !== null || languageIconId(language) !== null
  const fileName = path?.split(/[\\/]/).pop() || `code.${EXTENSIONS[language] ?? 'txt'}`

  async function download() {
    try {
      await saveTextFile(fileName, source)
    } catch (error) {
      toast.error(errorMessage(error))
    }
  }

  const icon = hasIcon ? (
    <FileIcon path={path} language={path ? null : language} />
  ) : (
    <FileCodeIcon aria-hidden="true" />
  )

  const toggleLabel = expanded
    ? t('navigation.showLess')
    : t('navigation.showMore')

  return (
    <CodeBlock.Root
      size="sm"
      className="my-3.5 bg-code-bg text-code-foreground"
      aria-busy={!complete}
    >
      <CodeBlock.Header>
        <CodeBlock.Title className="flex items-center gap-1.5 font-mono font-normal text-muted-foreground *:[svg]:me-0">
          {icon}
          <span className="truncate">{title}</span>
          {isLong && (
            <span
              data-slot="code-block-line-count"
              className="shrink-0 font-sans text-xs text-muted-foreground/75 tabular-nums"
            >
              {t('webPreview.lines', { count: lines.length })}
            </span>
          )}
        </CodeBlock.Title>
        <CodeBlock.Actions>
          {isLong && (
            <Button
              aria-label={toggleLabel}
              title={toggleLabel}
              aria-expanded={expanded}
              className="text-muted-foreground"
              onClick={() => setExpanded(!expanded)}
              size="icon-xs"
              variant="ghost"
            >
              {expanded ? (
                <ChevronsDownUpIcon aria-hidden="true" />
              ) : (
                <ChevronsUpDownIcon aria-hidden="true" />
              )}
            </Button>
          )}
          <Button
            aria-label={t('conversation.wrapLines')}
            title={t('conversation.wrapLines')}
            aria-pressed={wrap}
            className="text-muted-foreground aria-pressed:text-foreground"
            onClick={() => setWrap(!wrap)}
            size="icon-xs"
            variant="ghost"
          >
            <WrapTextIcon aria-hidden="true" />
          </Button>
          <Button
            aria-label={t('conversation.downloadCode')}
            title={t('conversation.downloadCode')}
            className="text-muted-foreground"
            onClick={() => void download()}
            disabled={!complete}
            size="icon-xs"
            variant="ghost"
          >
            <DownloadIcon aria-hidden="true" />
          </Button>
          <CodeBlock.CopyButton value={source} size="icon-xs" className="text-muted-foreground" />
        </CodeBlock.Actions>
      </CodeBlock.Header>
      <CodeBlock.Content
        lineNumbers
        wrap={wrap}
        lines={lines}
        className={expanded ? undefined : 'max-h-[26rem]'}
      />
    </CodeBlock.Root>
  )
}

export default CodeFence
