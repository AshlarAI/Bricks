// Chromium-style omnibox resolution for the integrated browser address bar:
// URLs and loopback addresses navigate directly; everything else searches Google.

const GOOGLE_SEARCH_BASE = 'https://www.google.com/search?q='

const KNOWN_SCHEMES = new Set([
  'http',
  'https',
  'about',
  'file',
  'ftp',
  'javascript',
  'data',
  'blob',
  'mailto',
  'chrome',
  'tauri',
  'view-source',
])

function isIpv4(host: string): boolean {
  const parts = host.split('.')
  if (parts.length !== 4) return false
  return parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255)
}

function isDomainHost(host: string): boolean {
  if (!host || host.startsWith('.') || host.endsWith('.') || host.includes('..')) return false
  const labels = host.split('.')
  if (labels.length < 2) return false
  const tld = labels[labels.length - 1]
  if (!/^([a-z]{2,}|xn--[a-z0-9-]+)$/i.test(tld)) return false
  return labels.every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label))
}

function isLoopbackHost(host: string): boolean {
  const lower = host.toLowerCase()
  return lower === 'localhost' || lower === '127.0.0.1' || lower.endsWith('.localhost')
}

function splitHostPort(authority: string): { host: string; port: string } | null {
  const idx = authority.lastIndexOf(':')
  if (idx <= 0) return null
  const host = authority.slice(0, idx)
  const port = authority.slice(idx + 1)
  if (!/^\d{1,5}$/.test(port)) return null
  const portNum = Number(port)
  if (portNum < 1 || portNum > 65535) return null
  if (isLoopbackHost(host) || isIpv4(host) || isDomainHost(host)) {
    return { host, port }
  }
  return null
}

/**
 * Resolves omnibox input into a navigation URL.
 *
 * - Explicit URLs (`https://...`, `http://...`, `about:blank`, known schemes) are kept as-is
 *   so backend security checks still apply.
 * - Bare loopback hosts (`localhost`, `127.0.0.1`, `[::1]`) default to `http://`.
 * - Bare domains (`example.com`, `docs.rs/tokio`) default to `https://`.
 * - Search queries (words, phrases, search operators like `site:github.com`) navigate to Google Search.
 */
export function resolveOmniboxInput(raw: string): string {
  const trimmed = raw.trim()
  if (!trimmed) return ''

  // Any whitespace means a search query, never a URL.
  if (/\s/.test(trimmed)) {
    return `${GOOGLE_SEARCH_BASE}${encodeURIComponent(trimmed)}`
  }

  // Explicit `scheme://...`
  if (trimmed.includes('://')) {
    return trimmed
  }

  // Known non-slash schemes (`about:blank`, `javascript:...`, `data:...`, `file:...`, etc.)
  const schemeMatch = /^([a-z][a-z0-9+.-]*):/i.exec(trimmed)
  if (schemeMatch && KNOWN_SCHEMES.has(schemeMatch[1].toLowerCase())) {
    return trimmed
  }

  // IPv6 literal (`[::1]`, `[::1]:5173/path`)
  if (trimmed.startsWith('[')) {
    if (/^\[[0-9a-f:]+\](?::\d{1,5})?(?:[/?#].*)?$/i.test(trimmed)) {
      return `http://${trimmed}`
    }
    return `${GOOGLE_SEARCH_BASE}${encodeURIComponent(trimmed)}`
  }

  const authority = trimmed.split(/[/?#]/, 1)[0]

  if (isLoopbackHost(authority) || isIpv4(authority)) {
    return `http://${trimmed}`
  }

  const hostPort = splitHostPort(authority)
  if (hostPort) {
    const scheme = isLoopbackHost(hostPort.host) || isIpv4(hostPort.host) ? 'http' : 'https'
    return `${scheme}://${trimmed}`
  }

  if (isDomainHost(authority)) {
    return `https://${trimmed}`
  }

  return `${GOOGLE_SEARCH_BASE}${encodeURIComponent(trimmed)}`
}
