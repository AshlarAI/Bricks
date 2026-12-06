// The welcome screen's backdrop: an interactive WebGL2 dot grid that reacts to pointer
// proximity and clicks. Decorative only (hidden from assistive technology, no pointer
// interception), adapting its rest and active colours to the active light or dark theme and
// shaped into an organic hollow around the welcome hero and composer corridor.
import { useEffect, useState } from 'react'
import { cssColorToHex, readThemeToken } from '$lib/theme/resolved-theme'
import { useTheme, type ResolvedTheme } from '$lib/theme/theme'
import DotGrid, { type ClearZone } from './DotGrid'

interface Palette {
  baseColor: string
  activeColor: string
  opacity: number
}

export interface WelcomeFieldProps {
  clearZones?: readonly ClearZone[]
}

const clamp01 = (value: number): number => Math.min(1, Math.max(0, value))

const smootherstep01 = (t: number): number => {
  const x = clamp01(t)
  return x * x * x * (x * (x * 6 - 15) + 10)
}

/**
 * Organic diagonal hollow mask modeled on the original welcome field: leaves the central
 * welcome hero and composer corridor open while shaping undulating dot sweeps on the flanks.
 */
export function welcomeBackdropMask(x: number, y: number, width: number, height: number): number {
  if (width <= 0 || height <= 0) return 0
  const cx = width * 0.5
  const cy = height * 0.45
  const half = Math.hypot(width * 0.5, height * 0.5) || 1
  const r = Math.hypot(x - cx, (y - cy) * 0.68) / half
  const radial = clamp01((r - 0.42) / 0.44)
  if (radial <= 0) return 0
  const gx = x / 13
  const gy = y / 13
  const wind =
    (Math.sin(gx * 0.11 + 0.4) +
      Math.sin(gy * 0.17 + gx * 0.05 + 1.2) +
      Math.sin((gx + gy) * 0.07 - 0.8)) /
    3
  return smootherstep01((radial * (0.78 + 0.42 * wind) - 0.06) / 0.72)
}

function defaultPalette(theme: ResolvedTheme): Palette {
  if (theme === 'dark') {
    return { baseColor: '#3a3446', activeColor: '#ffffff', opacity: 0.9 }
  }
  return { baseColor: '#cfcfd6', activeColor: '#18181b', opacity: 0.65 }
}

function resolvePalette(theme: ResolvedTheme): Palette {
  const fallback = defaultPalette(theme)
  if (theme === 'dark') {
    return {
      baseColor: fallback.baseColor,
      activeColor: cssColorToHex(readThemeToken('--foreground')) ?? fallback.activeColor,
      opacity: fallback.opacity,
    }
  }
  return {
    baseColor: cssColorToHex(readThemeToken('--border-strong')) ?? fallback.baseColor,
    activeColor: cssColorToHex(readThemeToken('--foreground')) ?? fallback.activeColor,
    opacity: fallback.opacity,
  }
}

export function WelcomeField({ clearZones }: WelcomeFieldProps) {
  const { resolved: resolvedTheme } = useTheme()
  const [palette, setPalette] = useState<Palette>(() => defaultPalette(resolvedTheme))

  useEffect(() => {
    setPalette(resolvePalette(resolvedTheme))
  }, [resolvedTheme])

  return (
    <div aria-hidden="true" className="pointer-events-none absolute inset-0">
      <DotGrid
        baseColor={palette.baseColor}
        activeColor={palette.activeColor}
        shape="circle"
        dotSize={5}
        gap={18}
        proximity={140}
        strength={1}
        bounce={0.6}
        tension={0.4}
        returnDuration={0.8}
        shockRadius={320}
        shockStrength={5}
        swell={0.8}
        stretch={0.5}
        glow={0.5}
        fade={0}
        opacity={palette.opacity}
        intro={true}
        clearZones={clearZones}
        clearFeather={28}
        mask={welcomeBackdropMask}
        className="h-full w-full"
      />
    </div>
  )
}

export default WelcomeField
