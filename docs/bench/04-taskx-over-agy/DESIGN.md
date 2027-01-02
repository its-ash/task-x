# Nova Studio Design System

## Identity & Register
- **Kind:** 5-page Digital Agency Website (Home, About, Services, Portfolio, Contact)
- **Register:** Brand (Experience + Persuade)
- **Personality:** Architectural Precision & Editorial Clarity
- **Audience:** Founders, product leaders, design directors, and engineering leads

## Color Palette (OKLCH, Light & Dark via `light-dark()`)
- **Canvas:** Light `oklch(0.985 0.004 85)` / Dark `oklch(0.145 0.008 255)`
- **Surface:** Light `oklch(0.996 0.002 85)` / Dark `oklch(0.185 0.009 255)`
- **Surface Muted:** Light `oklch(0.955 0.006 85)` / Dark `oklch(0.225 0.010 255)`
- **Surface Elevated:** Light `oklch(1.0 0 0)` / Dark `oklch(0.255 0.011 255)`
- **Ink Primary:** Light `oklch(0.19 0.012 255)` / Dark `oklch(0.95 0.005 85)`
- **Ink Secondary:** Light `oklch(0.42 0.012 255)` / Dark `oklch(0.76 0.008 255)`
- **Ink Tertiary:** Light `oklch(0.50 0.010 255)` / Dark `oklch(0.66 0.008 255)`
- **Accent (Signal Vermilion):** Light `oklch(0.52 0.19 30)` / Dark `oklch(0.68 0.17 34)`
- **Accent Strong (Hover):** Light `oklch(0.45 0.19 30)` / Dark `oklch(0.74 0.16 34)`
- **On-Accent Ink:** Light `oklch(0.985 0.004 85)` / Dark `oklch(0.145 0.008 255)`

## Typography
- **Sans:** `"Plus Jakarta Sans", "Avenir Next", "SF Pro Display", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`
- **Mono:** `"JetBrains Mono", "SF Mono", ui-monospace, SFMono-Regular, Menlo, monospace`
- **Scale (`rem` only):** `0.75rem` (12px), `0.875rem` (14px), `1rem` (16px), `1.125rem` (18px), `1.25rem` (20px), `1.5rem` (24px), `1.875rem` (30px), `2.25rem` (36px), `3rem` (48px), `3.75rem` (60px)
- **Weights:** `400`/`500` regular, `600`/`700` emphasis (max 2 weights per element context)
- **Numbers:** `font-variant-numeric: tabular-nums` on all prices, timelines, counts, and metrics

## Spacing, Grid & Shape
- **Spacing Ladder:** 4, 8, 12, 16, 24, 32, 48, 64, 96, 128 px
- **Container:** `max-width: 80rem` (1280px), responsive margins (16px mobile, 24px tablet, 48px desktop)
- **Border Radius:** Concentric scale (`--radius-sm: 0.375rem`, `--radius-md: 0.75rem`, `--radius-lg: 1rem`, `--radius-pill: 9999px`)
- **Motion:** `--ease-out: cubic-bezier(0.23, 1, 0.32, 1)`, durations 150ms to 260ms, GPU-only (`transform`, `opacity`, `clip-path`), reduced-motion crossfade fallback.
