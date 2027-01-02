# Nova Studio Design System

## Direction
- **Register:** Brand (Persuade + Experience)
- **Personality:** Boldness and Clarity with Swiss editorial precision
- **Palette (OKLCH, `color-scheme: light dark`, `light-dark()`)**
  - Neutral system: Cool architectural stone-slate (`C: 0.004-0.014`, `H: 250`)
  - Single accent: International Vermilion (`oklch(0.56 0.19 28)` light / `oklch(0.66 0.175 28)` dark)
  - Three ink tiers: Primary, Secondary, Tertiary (all WCAG 2.2 AA verified in light and dark)
- **Typography**
  - Display & Body: Geometric humanist sans stack (`"Avenir Next", "SF Pro Display", "Segoe UI", system-ui, sans-serif`)
  - Technical / Indices / Prices: Monospace stack (`"SF Mono", ui-monospace, "Cascadia Code", Menlo, monospace`) with `tabular-nums`
  - Weights: `400/500` regular, `600/700` emphasis only
  - Units: `rem` and `px` only (zero `em` font-sizes)
- **Spacing & Radius**
  - 4/8px ladder (`4, 8, 12, 16, 24, 32, 48, 64, 96, 128`)
  - Concentric radii: `6px` small, `12px` medium, `16px` large, `9999px` pill
- **Motion**
  - Purposeful state/spatial transitions (`transform`, `opacity`, `clip-path` only; `<300ms` UI ceiling; `--ease-out`)
  - Native `@view-transition`, `<dialog>`, `<details name>`, and `prefers-reduced-motion` crossfade support
