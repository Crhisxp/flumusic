---
name: "Flumusic Design System"
description: "Minimalist, dark-mode-first music player system with obsidian grounds, ambient artwork-derived color washes, and dark frosted glass surfaces."
---

## Overview

Flumusic is a minimalist, high-craft Android music player inspired by Apple Music's dark mode. The interface recedes behind the music: deep obsidian grounds (`#0B0B0F`) are washed with soft, ambient motion-blur color extracted from the active album artwork, while controls and sheets float as dark frosted glass with razor-thin translucent borders.

The design prioritizes calm focus, strong typographic contrast, and tactile restraint. Generic gray cards, neon gradients, and cluttered chrome are explicitly avoided.

- **Do:** Keep surfaces dark, translucent, and restrained (`bg-surface/60` with `backdrop-blur` and `1px` `border-on-surface/10`).
- **Do:** Use generous corner radii (`14px` to `22px`) for album art, sheets, and interactive pills.
- **Do:** Pair crisp white primary text with cool slate secondary and muted tones for clear hierarchy.
- **Don't:** Use opaque generic gray cards, bright neon gradients, or decorative badges.

## Colors

The palette is anchored on deep obsidian (`#0B0B0F`) so album artwork and ambient color washes provide the only chromatic warmth. Text uses pure white (`#FFFFFF`) for primary titles and active lyrics, cool silver (`#B3B3BE`) for artist names and secondary metadata, and muted slate (`#71717D`) for subtle attributions and inactive states.

```yaml
colors:
  obsidian: "#0B0B0F"
  surface: "#0B0B0F"
  on-surface: "#FFFFFF"
  surface-container-low: "#14141A"
  on-surface-low: "#FFFFFF"
  surface-container: "#1C1C24"
  on-surface-variant: "#B3B3BE"
  muted: "#71717D"
  primary: "#FFFFFF"
  on-primary: "#0B0B0F"
  secondary: "#B3B3BE"
  on-secondary: "#0B0B0F"
  accent: "#FF375F"
  on-accent: "#222222"
  success: "#30D158"
  warning: "#FFD60A"
  error: "#FF453A"
```

## Typography

A clean sans-serif hierarchy pairs **Red Hat Text** for expressive track titles and large synchronized lyrics with **Instrument Sans** for artist metadata, queue rows, and crisp UI labels. Timestamps and audio quality pills use `tabular-nums` so numbers never jitter during playback.

```yaml
typography:
  display-lg:
    fontFamily: "Red Hat Text"
    fontSize: 34px
    fontWeight: 700
    lineHeight: 40px
    letterSpacing: -0.5px
  display-lg-mobile:
    fontFamily: "Red Hat Text"
    fontSize: 28px
    fontWeight: 700
    lineHeight: 34px
    letterSpacing: -0.4px
  headline-lg:
    fontFamily: "Red Hat Text"
    fontSize: 24px
    fontWeight: 700
    lineHeight: 30px
    letterSpacing: -0.3px
  headline-md:
    fontFamily: "Red Hat Text"
    fontSize: 20px
    fontWeight: 600
    lineHeight: 26px
    letterSpacing: -0.2px
  title-md:
    fontFamily: "Instrument Sans"
    fontSize: 16px
    fontWeight: 600
    lineHeight: 22px
    letterSpacing: -0.1px
  body-md:
    fontFamily: "Instrument Sans"
    fontSize: 15px
    fontWeight: 400
    lineHeight: 22px
    letterSpacing: 0px
  body-sm:
    fontFamily: "Instrument Sans"
    fontSize: 13px
    fontWeight: 500
    lineHeight: 18px
    letterSpacing: 0px
  label-md:
    fontFamily: "Instrument Sans"
    fontSize: 12px
    fontWeight: 600
    lineHeight: 16px
    letterSpacing: 0.2px
  label-sm:
    fontFamily: "Instrument Sans"
    fontSize: 12px
    fontWeight: 500
    lineHeight: 14px
    letterSpacing: 0.3px
```

## Layout & Spacing

Designed for a `390x844` mobile viewport on a `4px` base grid. Outer screen margins are `24px` (`page-margin`) for full-bleed player views, with `16px` (`gutter-md`) internal padding for glassmorphic sheets and track rows.

```yaml
spacing:
  gutter-xs: 4px
  gutter-sm: 8px
  gutter-md: 16px
  gutter-lg: 24px
  gutter-xl: 32px
  section: 48px
  page-margin: 24px
```

## Elevation & Depth

Depth is achieved through **ambient artwork-derived motion blur** layered beneath **dark frosted glass** surfaces (`backdrop-blur-2xl`), separated by `1px` translucent white borders (`border-on-surface/10`). Album artwork floats with a soft, diffused dark shadow rather than hard outlines.

## Shapes

Generous, tactile corner radii anchor the system: `22px` (`xl`) for primary album artwork and bottom-sheet tops, `18px` (`lg`) for pinned track cards, `14px` (`DEFAULT`) for buttons and controls, and `full` for circular transport buttons and quality pills.

```yaml
rounded:
  sm: 8px
  DEFAULT: 14px
  md: 16px
  lg: 18px
  xl: 22px
  full: 9999px
```

## Motion & Micro-interaction

Transitions are fluid and unhurried, echoing vinyl and liquid glass. Interactive taps respond immediately, while lyric lines and bottom sheets decelerate smoothly into place.

```yaml
motion:
  state-change:
    duration: 120ms
    delay: 0ms
    timingFunction: ease-out
  surface-enter:
    duration: 280ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
  surface-exit:
    duration: 180ms
    delay: 0ms
    timingFunction: cubic-bezier(0.3, 0, 1, 1)
```

## Voice & Content Strategy

Copy is minimal, direct, and unembellished. Track titles and artist names appear as released; UI labels use sentence case (`Up Next`, `Playing Next`, `Lyrics by LRCLIB`). Audio metadata uses concise middle-dot separators (`Opus · High`) and `tabular-nums` timestamps (`1:42`, `-2:14`).

## Components

Component implementations live as individual HTML sticker sheet files in
`components/`. Each file contains the canonical, styled HTML components with
`<!-- COMPONENT: name -->` comment markers. Read each file before use.

- **Button** → `@components/button.html` — `button-primary`, `button-icon`, `button-with-icon`
- **List** → `@components/list.html` — `list-single`, `list-two-line`, `list-leading-icon`, `list-trailing-action`, `list-interactive`, `list-interactive-2`
- **Slider** → `@components/slider.html` — `slider-continuous`, `slider-discrete`, `slider-range`
- **Typography** → `@components/typography.html` — `typography-display`, `typography-body`, `typography-label`
