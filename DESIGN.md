---
name: Shipyard
description: Dark graphite workbench for supervising a crew of AI agents; calm, dense, modern and minimalist.
colors:
  ground: "#0b0b0c"
  window: "#101011"
  sidebar: "#080809"
  card: "#171718"
  card-hover: "#202022"
  text: "#ececed"
  text-2: "#b2b2b6"
  text-3: "#a1a1a8"
  accent: "#c7cad1"
  accent-hover: "#e1e3e8"
  on-accent: "#0b0b0c"
  run: "#4fd1e8"
  green: "#45d27c"
  amber: "#ffd84a"
  red: "#ff5470"
  violet: "#a78bfa"
  light-ground: "#f4f4f6"
  light-window: "#fafafb"
  light-sidebar: "#eeeef1"
  light-card: "#ffffff"
  light-text: "#17171a"
  light-text-2: "#46464d"
  light-text-3: "#5c5c66"
typography:
  body:
    fontFamily: "Inter Variable, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "13.5px"
    fontWeight: 400
    lineHeight: 1.5
    letterSpacing: "-0.006em"
  headline:
    fontFamily: "Inter Variable, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "14px"
    fontWeight: 600
    letterSpacing: "-0.01em"
  title:
    fontFamily: "Inter Variable, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "13.5px"
    fontWeight: 600
    letterSpacing: "-0.01em"
  label:
    fontFamily: "Inter Variable, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "11px"
    fontWeight: 550
    letterSpacing: "0.06em"
  mono:
    fontFamily: "JetBrains Mono Variable, ui-monospace, SFMono-Regular, Menlo, monospace"
    fontSize: "12px"
    letterSpacing: "0"
rounded:
  radius: "7px"
  inner: "6px"
  window: "8px"
  pill: "999px"
spacing:
  pad-y: "6px"
  pad-x: "10px"
  gap: "16px"
  pad-page: "22px"
  pad-row: "11px"
  pad-card: "16px"
components:
  button:
    backgroundColor: "rgba(200, 200, 205, 0.07)"
    textColor: "{colors.text}"
    rounded: "{rounded.radius}"
    padding: "6px 12px"
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    rounded: "{rounded.radius}"
    padding: "6px 12px"
  button-primary-hover:
    backgroundColor: "{colors.accent-hover}"
  button-small:
    padding: "3px 9px"
  input:
    backgroundColor: "rgba(200, 200, 205, 0.05)"
    textColor: "{colors.text}"
    rounded: "{rounded.radius}"
    padding: "8px 11px"
  card:
    backgroundColor: "{colors.card}"
    rounded: "{rounded.radius}"
    padding: "16px"
  badge:
    textColor: "{colors.text-2}"
    rounded: "{rounded.inner}"
    padding: "1px 7px"
  dialog:
    backgroundColor: "{colors.card}"
    rounded: "{rounded.radius}"
---

> Tokens (colours, radius, spacing, fonts) now live in `crates/shipyard-ui/src/theme.rs`; names below keep the original CSS variable names (`--card`, `--line`, ...).

# Design System: Shipyard

## Overview

**Creative North Star: "The Quiet Slipway"**

Shipyard looks like a calm graphite workbench: a near-black ground, neutral gray surfaces and one silver accent. It is a long-session tool for watching agents work for minutes to hours, so it stays dense and low-contrast in structure and lets status do the talking. The atmosphere is modern and minimalist, and that is a fixed commitment: this document describes the look as it is and proposes no change to it. The nautical theme lives in the name, "crew" and the pixel-art ship logo, not in decoration.

Surfaces are translucent gray over a dark gradient ground, separated by hairline borders rather than heavy shadows. Colour is rare and meaningful: silver for interaction, cyan for running, green for done, amber for needs-you, red for failed. Light and dark themes share one token set.

**Key Characteristics:**
- Graphite ground, neutral gray surfaces, silver accent (user-selectable accent: silver, blue, violet, green, orange, rose).
- Hairline borders (`rgba(200, 200, 205, 0.14)` and `0.26`) do the separating; shadows are soft and large.
- Compact: 13.5px base text, 6px/10px control padding, 16px gaps.
- Status colours carry meaning and are always paired with an icon or text label.
- Contrast is measured: WCAG AA throughout, with a visible focus ring.

## Colors

A restrained graphite palette with one silver accent and four status hues that differ in hue from each other and from the accent.

### Primary
- **Silver** (#c7cad1): the accent. Active nav item, primary button fill, focus ring, selected segment, checkbox. Hover is **Bright Silver** (#e1e3e8). Text on it is **Ink Black** (#0b0b0c). Alternative accents: blue #6ea8ff, violet #a78bfa, green #45d27c, orange #ff9f4a, rose #ff7a9c (light theme: #565b66, #1f5fd6, #6d3fd9, #137a3e, #b84a00, #c71f55, with white text).

### Secondary (status)
- **Run Cyan** (#4fd1e8): running work, the animated slipway segment, ship logo accent.
- **Done Green** (#45d27c, `--green`): passed and completed.
- **Attention Amber** (#ffd84a): a run that needs you (a question from the orchestrator).
- **Failure Red** (#ff5470): failed and destructive.
- **Violet** (#a78bfa): secondary signal. Each status has a lighter `-fg` variant for log and diff text (e.g. #8fe3f2, #7be3a4, #ffe27a, #ff9aaa).

### Neutral
- **Ground** (#0b0b0c): page background, with two faint radial glows and a #121214 top gradient.
- **Window** (#101011): main panel. **Sidebar** (#080809): darkest surface.
- **Card** (#171718) and **Card Hover** (#202022): content surfaces.
- **Text** (#ececed), **Text 2** (#b2b2b6), **Text 3** (#a1a1a8): primary, secondary, muted.
- **Lines**: `rgba(200, 200, 205, 0.14)` default, `0.26` strong. Field fill `0.05`.
- **Light theme**: ground #f4f4f6, window #fafafb, sidebar #eeeef1, card #ffffff, text #17171a / #46464d / #5c5c66.
- **Agent colours** (`--ag-*`): one hue per role (lead #f5b740, pm #f472b6, designer #c084fc, architect #5ea3ff, backend #ff8a5c, frontend #38d1c6, engineer #a3e635, integrator #a78bfa, tester #45d27c, reviewer #fbbf24), used only for agent icons.

### Named Rules
**The Meaningful Colour Rule.** Hue means status. Do not use cyan, green, amber or red decoratively.

**The Contrast Floor Rule.** Text and meaningful icons stay at or above 4.5:1; the focus ring at or above 3:1. Documented dark figures: text 13.7, text-2 7.7, text-3 6.3, accent as text 11.0, on-accent on accent 13.3, run 9.0, green 8.3, amber 11.7, red 5.2, focus ring 10.9+. Light theme: text 15.4, text-2 8.0, text-3 5.7, run 5.7, green 5.3, amber 5.1, red 5.1, focus ring 4.9+. Lines are non-text decoration and intentionally subtle.

## Typography

**Display Font:** Inter Variable (same family as body), with -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif
**Body Font:** Inter Variable, same fallbacks
**Label/Mono Font:** JetBrains Mono Variable, with ui-monospace, SFMono-Regular, Menlo, monospace

**Character:** One neutral sans for everything, tight tracking, small sizes; mono for code, paths, logs and pipeline segment names.

### Hierarchy
- **Headline** (600, 14px, -0.01em): page and topbar titles (h1, h2).
- **Title** (600, 13.5px): h3, card headings.
- **Body** (400, 13.5px base, 1.5, -0.006em): everything else; chat text is 14px.
- **Label** (550-600, 11-12px, 0.06em, uppercase): badges, section headings in the sidebar and cards.
- **Mono** (12px, 0 tracking; code blocks line-height 1.6): code, branches, logs, pipeline names.

### Named Rules
**The Small And Even Rule.** Hierarchy comes from weight, case and colour, not large sizes. Nothing on a work surface is display-sized.

## Layout

A fixed floating window inset 22px from the viewport, with a 248px sidebar and a fluid main column (topbar min-height 58px). Pages use 22px padding and 16px gaps; narrow pages cap at 900px, the chat thread at 920px. The Board is a four-column grid (min 240px each). Under 760px the window goes full-bleed, the sidebar becomes an off-canvas drawer (270px), grids collapse to one column, and the pipeline strip wraps. In the desktop app the sidebar is translucent and the topbar is a drag region. Density is compact by default.

## Elevation & Depth

A hybrid: tonal layering plus soft glass. Surfaces are translucent gray (about 72-88% opaque) with `backdrop-filter` blur (6-12px) where supported, falling back to the opaque tokens. Depth is mostly hairline borders and a faint top highlight.

### Shadow Vocabulary
- **Window** (`0 24px 64px -28px var(--shadow)`): the floating shell.
- **Card / block / task card** (`0 8px 24px -14px var(--shadow), inset 0 1px 0 rgba(200, 200, 205, 0.05)`): content surfaces.
- **Dialog** (`0 24px 64px -20px var(--shadow), inset 0 1px 0 rgba(200, 200, 205, 0.06)`): modal and palette.
- **Field focus** (`0 0 0 3px var(--accent-soft)`): input glow.

### Named Rules
**The Hairline First Rule.** Separate with a 1px border before reaching for a shadow.

## Shapes

Gently rounded: 7px (`--radius`) on buttons, inputs, cards, dialogs and nav items; 6px on badges, code chips and scrollbar thumbs; 8px on the window; full circle for 7px status dots; 999px on switches. The one distinctive form is the pipeline "hull" strip: segments clipped to a pointed arrow (10px point) with a 1px border.

## Components

### Buttons
- **Shape:** 7px radius, 1px border `rgba(200, 200, 205, 0.26)`, padding 6px 12px, label 12.5px at 550 weight with 0.02em tracking.
- **Default:** faint gray tint fill (7%); hover raises to 12%.
- **Primary (`light`):** silver fill with ink text; hover Bright Silver.
- **Ghost:** transparent until hover; for back, cancel-like and dismiss actions. **Danger:** red outline on a faint red tint, solid red on hover; every delete or remove uses it. **Small:** 3px 9px, 12.5px. Disabled: 45% opacity.
- **Icon button:** 28px square, 7px radius, muted until hover (`icon-btn`, or `tool-btn icon` inside a toolbar).
- **No bare text actions.** An action is a button with one of the classes above. Plain coloured text is only for links inside a sentence.
- **Show more / fold:** always the `disclose` pattern: a chevron (`<Chev />`) then a 13px, 550-weight label; the chevron turns when open. `<details>` summaries use the same look. No typed arrows (▸ ← →) in place of icons.
- **Message composers** (chat, new agent, run follow-up): one card with the textarea and, at the bottom right, a primary Send button with the up-arrow icon. Enter sends, Shift+Enter adds a line.
- **Inputs:** one field style everywhere, dialogs included.

### Chips (badges, segmented control)
- **Badge:** 11px uppercase, 550 weight, 0.06em tracking, 1px 7px padding, 6px radius, 1px border, tinted by status.
- **Segmented control:** 3px padded track with 1px border; active item has the soft accent fill and a 1px accent inset ring.

### Cards / Containers
- **Corner Style:** 7px. **Background:** Card (#171718), translucent with blur. **Border:** 1px `--line`. **Padding:** 16px. Card headings are 12px uppercase. Task cards (`tcard`) use the strong line and a 0.12s background/border hover transition.

### Inputs / Fields
- **Style:** 7px radius, 1px strong line, 5% field fill, padding 8px 11px, 13.5px text; selects use a custom chevron and 28px right padding.
- **Focus:** border becomes accent and a 3px soft-accent glow appears. Error: red border and red text. Switches are 34x20px with a 14px knob.

### Navigation
- Sidebar items: 13.5px, 6px 10px padding, 7px radius, muted text and icons. Hover is a light tint; active has the soft accent fill, full-strength text and a 2px accent inset bar on the left. Section labels are 12px uppercase. A search button shows the ⌘K hint (`kbd`, 11px).

### Hull strip (signature)
- Arrow-shaped pipeline segments: done green tint, running cyan hatch animating (1.2s), awaiting amber hatch, failed red tint, optional dashed border, skipped 70% opacity.

### Dialog and command palette
- Centred 640px (wide 920px), 7px radius, uppercase 0.04em header, 18px side padding, footer on a sunken tint. Scrim with 3px blur; fade 0.12s then pop 0.14s.

### Focus and keyboard
- Every interactive element shows `:focus-visible` as a 2px accent outline with 2px offset; fields use the border-and-glow treatment instead. Palette rows highlight with the active style so the whole app is operable by keyboard.

### Motion
- Short, functional: 0.12-0.2s transitions, a spinner, a blinking caret and the hull animation. `prefers-reduced-motion` disables them.

## Do's and Don'ts

### Do:
- **Do** use the existing tokens (`--accent`, `--card`, `--line`, `--radius` 7px) rather than new literals.
- **Do** pair every status colour with an icon or text label.
- **Do** keep the modern, minimalist atmosphere: graphite surfaces, hairlines, small type.
- **Do** keep text and icons at 4.5:1 or better in both themes and keep the focus ring visible.
- **Do** keep the nautical voice in copy and the pixel-art ship logo.

### Don't:
- **Don't** change the current look: no new palette, display type, heavy shadows or ornament.
- **Don't** use colour as the only carrier of status.
- **Don't** add large or decorative type to work surfaces.
- **Don't** remove or suppress focus outlines.
