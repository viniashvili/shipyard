# Shipyard UI tokens (spec for the Rust theme module)

Source of truth: `web/src/styles.css` (980+ lines, all tokens in `:root`, light/accent overrides further down), `web/src/pages/settings.css`, `web/src/pages/chatContext.css`, `web/src/appearance.ts`, `web/src/icons.tsx`, `web/src/Logo.tsx`.
Appearance is set as attributes on `<html>`: `data-theme` (light|dark; `system` resolves via prefers-color-scheme, default dark if unknown), `data-accent`, `data-density`, `data-font-size`, `data-reduced-motion`. Defaults: theme system, accent silver, density comfortable, font medium, reduced motion false. Cache key `localStorage['shipyard.appearance']`.
Dark is the base (`:root`); `html[data-theme='light']` overrides. Only values that differ in light are listed under Light.

## Fonts
- `--font`: Inter Variable (then system sans). `--mono`: JetBrains Mono Variable (then ui-monospace, Menlo). `--display` = `--font`.
- Body: `--fs-base`/1.5, letter-spacing -0.006em, antialiased. Headings weight 600, letter-spacing -0.01em.
- `--fs-base` by font setting: small 12.5px, medium 13.5px (default), large 15px.
- h1 14px, h2 14px, h3 13.5px (`--fs-base`-independent). `code`/`.mono` 12px mono, ls 0, bg `--tint`, pad 1px 5px, radius 6px.
- Sizes in use: 11px badge/legend/kbd; 11.5px meta/log/code-block; 12px small/hint-ish/section label; 12.5px hint/field/meta-line/seg/tool-btn; 13px menu/call/side-sub; 13.5px base/card title/markdown; 14px brand/def-card-name/center node; 15px dialog head/composer/palette input/bubble(+0.5); 16px def-title/empty h2/crew-title; 17px markdown h1; 22px create hero h2; chat thread text 15.5px, markdown `base+1.5`, composer 16px.
- Weights: 400 body; 450 count; 500 seg/tool-btn small; 550 btn, badge, labels, pick-name, run-meta b, side values; 600 headings, col-head, tcard-title, dialog-head, count-pill; 620 def-title; 650 brand.
- Uppercase labels: `.side-section`, `.card > h2`, `.badge`, `.def-group-title`: 11-12px, 600 (badge 550), letter-spacing 0.06em.
- `.btn` letter-spacing 0.02em, size `base - 1px` (12.5px at medium).

## Colors: dark (base `:root`)
Surfaces: ground #0b0b0c; window #101011; sidebar #080809; card #171718; card-hover #202022; field rgba(200,200,205,.05).
Lines: --line rgba(200,200,205,.14); --line-2 rgba(200,200,205,.26). `--line-rgb`/`--ink-rgb` = 200,200,205.
Text: --text #ececed; --text-2 #b2b2b6; --text-3 #a1a1a8.
Tints (ink at alpha): --tint-xs .03; --tint-sm .05; --tint .07; --tint-hover .12; --select .30 (text selection).
Sunken (black): --sunken .35 (log bg); --sunken-2 .30 (code/pre); --sunken-3 .18.
Misc: --scroll-thumb rgba(200,200,205,.18); --scrim rgba(4,4,5,.7); --shadow rgba(0,0,0,.5); --switch-off rgba(255,255,255,.14); --switch-knob #ececef.
Status/semantic: --run #4fd1e8 (= --blue); --red #ff5470; --amber #ffd84a; --green #45d27c; --violet #a78bfa.
Foreground variants (log/diff/note text): --run-fg #8fe3f2; --amber-fg #ffe27a; --red-fg #ff9aaa; --green-fg #7be3a4; --violet-fg #c4b5fd.
Muted status set (board/run badges): --st-run #6aa9b8; --st-bad #d17a86; --st-warn #c4a45a; --st-ok #6bb08a; --st-done #a496d4; --st-idle = --text-3.
Logo: --logo-a #d4d4d8; --logo-b #4fd1e8; --logo-c #45d27c; --logo-hull #ececed.
Agent colors: lead #f5b740; pm #f472b6; designer #c084fc; architect #5ea3ff; backend #ff8a5c; frontend #38d1c6; engineer #a3e635; tester #45d27c; reviewer #fbbf24; fallback f1 #5ea3ff, f2 #f472b6, f3 #45d27c, f4 #f5b740, f5 #a78bfa, f6 #38d1c6, f7 #ff8a5c.
Swatches (settings accent picker, same both themes): silver #c7cad1, blue #3b82f6, violet #8b5cf6, green #22b45e, orange #f08a24, rose #f0507a.
Chevron (select): 12px lucide chevron-down, stroke 2, stroke color = --text-2 (#b2b2b6 dark, #46464d light), at right 10px center.
Page background (body): ground + radial(900x600 at 8% -10%, rgba(150,150,165,.09), transparent 65%) + radial(800x560 at 100% 105%, rgba(120,125,140,.08), transparent 65%) + linear 180deg #121214 -> ground; fixed.

## Accents (`--accent`, `--accent-soft`, `--accent-hover`, `--on-accent`)
Dark (`--on-accent` #0b0b0c for all; soft = accent at .16 alpha):
- silver (default) #c7cad1 / hover #e1e3e8
- blue #6ea8ff / #9cc3ff
- violet #a78bfa / #c4b5fd
- green #45d27c / #7be3a4
- orange #ff9f4a / #ffbd80
- rose #ff7a9c / #ffa3ba
Light (`--on-accent` #ffffff; soft = accent at .12 alpha):
- silver #565b66 / hover #3f434c
- blue #1f5fd6 / #174fb3
- violet #6d3fd9 / #5a2fc0
- green #137a3e / #0f6633
- orange #b84a00 / #9c3d00
- rose #c71f55 / #a8143f

## Colors: light (`html[data-theme='light']` overrides)
ground #f4f4f6; window #fafafb; sidebar #eeeef1; card #ffffff; card-hover #f0f0f3; field rgba(20,20,25,.04); line rgba(20,20,25,.12); line-2 rgba(20,20,25,.22); ink/line rgb 20,20,25 (tints use same alphas as dark).
text #17171a; text-2 #46464d; text-3 #5c5c66.
run #00657a; red #c4153a; amber #8a5a00; green #12703a; violet #6d44d6. (--blue = --run)
sunken .06; sunken-2 .05; sunken-3 .03 (ink 20,20,25); select rgba(20,20,25,.2); scroll-thumb .22; scrim rgba(20,20,25,.4); shadow rgba(20,20,25,.22); switch-off rgba(20,20,25,.2); switch-knob #ffffff.
fg: run-fg #00576a; amber-fg #6e4800; red-fg #a50f30; green-fg #0d5e30; violet-fg #5a32c0.
st: run #1d6272; bad #a5384e; warn #77561a; ok #2b6a48; done #5f47ad; idle = text-3.
logo: a #46464d; b #00657a; c #12703a; hull #17171a.
agents: lead #8a5a00; pm #b0246f; designer #7e32c4; architect #1f5fd6; backend #b8430f; frontend #0b7a72; engineer #4d7a0a; tester #12703a; reviewer #8f5f00; f1 #1f5fd6; f2 #b0246f; f3 #12703a; f4 #8a5a00; f5 #6d44d6; f6 #0b7a72; f7 #b8430f.
Body bg: radial(900x600 at 8% -10%, rgba(120,130,160,.12)), radial(800x560 at 100% 105%, rgba(120,130,160,.10)), linear #f8f8fa -> ground.

## Density / glass
- Comfortable: --pad-y 6; --pad-x 10; --gap 16; --pad-page 22; --pad-row 11; --pad-btn-y 6; --pad-card 16 (px).
- Compact: 4; 8; 12; 17; 8; 4; 12.
- Glass (where backdrop-filter works; else opaque tokens): --glass-win 82%, --glass-side 72%, --glass-card 80%, --glass-task 86%. Window bg = window mixed to that % over transparent; sidebar blur 8px; card/block blur 8px; tcard blur 6px; dialog = card at max(80%,94%) blur 12px; overlay blur 3px; lib cards (`.split.lib > .card`, `.def-card`, `.lessons-group`) card at 55% (+blur 12px on def-card/lib).
- Desktop (Tauri, `html.desktop`): body transparent; window inset 0, no border/radius/shadow, bg rgba(16,16,19,.6) (light rgba(250,250,252,.6)); sidebar bg rgba(0,0,0,.22) (light rgba(255,255,255,.35)), top padding 34px; brand hidden in sidebar, logo shown at far right of topbar (margin-left 6px); overlay rgba(0,0,0,.35) (light rgba(20,20,25,.25)); topbar+sidebar are window drag regions, controls no-drag; topbar user-select none. Native-app: chrome user-select none, cursor default; chat/log/diff/inputs selectable.

## Radii, borders, shadows
- --radius 7px (buttons, inputs, cards, chips, tcard, nodes). Small = radius-1 = 6px (code, badge, seg inner, scrollbar thumb, disclose). Dialog = radius+3 = 10px. Window 8px. Pills/switch/count-pill 999px; dots/swatches 50%. Skill rows radius-2 = 5px. tool-btn 7px; tooltip/menu-item/native-menu button 6px; native-menu 8px.
- Borders 1px solid --line (surfaces) or --line-2 (controls, window, tcard, block). Dashed --line-2 for empty/new placeholders. Active rail: `inset 2px 0 0 var(--accent)`. Column head top rule: `inset 0 2px 0 var(--col)`. Call rows: left 3px, done green@55%, running --amber, failed/cancelled red@55%, default --line. Built-card left 3px --green.
- Surface shadow (card, block, tcard): `0 8px 24px -14px var(--shadow), inset 0 1px 0 rgba(ink,.05)`.
- Window: `0 24px 64px -28px var(--shadow)`; window inset 22px from viewport (0 on desktop/mobile). Dialog: `0 24px 64px -20px var(--shadow)`. Menu: `0 12px 32px var(--shadow)`. Toast: `0 12px 32px -12px var(--shadow)`. Tooltip: `0 0 0 1px var(--line-2), 0 8px 22px var(--shadow)`. Native menu: `0 8px 24px rgba(0,0,0,.35)`. Crew node: surface shadow. Sidebar open (mobile): `20px 0 60px var(--shadow)`. chat-new: `0 4px 16px` shadow@80%.
- Focus: `:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px }` (tool-btn offset 1px; list rows offset -2px; swatch offset 3px). Inputs: no outline, border --accent + `0 0 3px... ` = `box-shadow 0 0 0 3px var(--accent-soft)`.
- Selection bg --select. Scrollbar 10px, thumb --scroll-thumb, radius 6px, 3px transparent border (padding-box clip), transparent track.

## Layout
- Window grid: sidebar 248px | main (1fr). Sidebar: pad 14 10 10, gap 4, bg --sidebar, right border --line. Topbar: min-height 58px, pad 10 18, gap 12, bottom border --line. Settings topbar fixed 58px.
- Page: pad --pad-page, gap --gap; `.page.narrow` max 900 centered. Stack gap 12; row gap 10. grid-2 gap 14.
- Board: 4 columns `repeat(4, minmax(240px,1fr))`, col borders --line; col-head pad 13 16 12, label 13px/600, count 12px tabular; col-body pad 12 gap 10; tcard pad 12 14 gap 8, title 13.5/600 clamp 2 lines, meta 11.5px.
- Convo/timeline: max 920, pad 26 24 80, gap 18 (timeline 14). Bubble max 78%, pad 12 18. Log lines grid 64px 110px 1fr gap 10, mono 11.5px; log max-height 320 (tall 560).
- Library: split 290px | 1fr gap 14; narrow split 200px; def-grid `repeat(auto-fill, minmax(240px,1fr))` gap 12; def-card pad 14 min-height 150 gap 6. Lessons grid min 340px.
- Chat: shell 260px list | pane; list item grid 18px 1fr auto; thread-inner max 920 pad 20 24 12 gap 18; composer max 920 pad 8 24 16, card pad 10 14 radius 7.
- Crew stage: aspect 16/9, min-height 440, margin 40 110; node width 210 (center 240), pad 9 11 (center 12 14), gap 10, bg --card (center --card-hover).
- Settings: grid 200px nav | 720px body, col gap 44, pad 32 24 0; nav pad-right 22, border-right --line-2; tab pad 8 12; body gap 32; section pad 28 gap 24; row grid 140px | 1fr gap 16/20. Layout is fixed-px, independent of density/font. Mobile (<=760): single column.
- Dialog: width min(640px,100%), wide 920, compact 440, tall height min(86vh,860px); head pad 18 20 6, body pad 12 20 20 gap 20, foot pad 14 20 18 gap 10; soft group bg --tint-xs pad 14 16 radius 7, legend 11.5/600 --text-2. Overlay z 50, pad 24 16; toasts bottom-left 16px z 60; menus z 30; native menu z 10000.
- Breakpoints: 900 (crew, defs split to one column), 760 (sidebar becomes 270px drawer, window inset 0), 720 (pick-grid 1 col, min 36px tap), 700, 640, 560, 480.

## Components: states
- `.btn`: bg --tint, border --line-2, pad `--pad-btn-y` 12, gap 7, weight 550. hover bg --tint-hover. disabled opacity .45, not-allowed. `.light` (primary): bg/border --accent, text --on-accent; hover --accent-hover. `.ghost`: transparent, text --text-2; hover bg --tint, text --text. `.danger`: text --red-fg, border red@40%, bg red@8%; hover solid --red, border --red, text #fff. `.small`: pad 3 9, 12.5px.
- `.icon-btn` 28x28 radius 7, color --text-2; hover bg --tint-hover, color --text; transition bg/color .15s ease. Row action buttons: opacity 0 until row hover/focus (always shown when hover:none).
- `.tool-btn` 28px high, pad 0 9, radius 7, 12.5/550, --text-2; hover bg --tint-hover; `.hot` text --text bg --tint; in `.toolbar` (pad 3, bg --tint-xs, inset 1px --line, gap 2). Tooltip via data-tip: below, right-aligned, 11.5px, bg --card-hover.
- Inputs/select/textarea: bg --field, border --line-2, radius 7, pad 8 11, font base; focus border --accent + 3px --accent-soft ring; invalid border --red; placeholder --text-3; select pad-right 28 + chevron; checkbox accent-color --accent. `.code` textarea mono 12px lh 1.6.
- `.side-item`: pad `--pad-y --pad-x`, gap 9, radius 7, color --text-2, icon --text-3; hover bg --tint-sm, text --text; active bg --accent-soft + 2px accent rail, icon --accent; sub-item pad-left 28, 13px. `.side-search` bg --tint-sm, border --line, pad 7 10; hover --tint-hover; kbd 11px --text-3. `.side-section` 12px uppercase --text-3 pad 14 10 4.
- `.pick` (list rows): pad 8 10, radius 7; hover --tint-sm; active --accent-soft + rail. `.pick-card` bg --field border --line; hover --tint-sm; selected --accent-soft + rail; added bg --tint-xs.
- `.tcard`: bg card@86%, border --line-2; hover bg --card-hover (@86%), border rgba(line-rgb,.4); transition background/border .12s.
- `.def-card`: border --line, bg card@55%; hover border --line-2, bg card-hover@70%, translateY(-1px); transition border/background/transform .15s ease; `.new` dashed, centered row.
- `.chip`: pad 3 9, 12px, bg --tint-sm, border --line-2, radius 7; hover bg --tint-hover text --text; `.on` bg --tint-hover border --text-3.
- `.seg`: pad 3 gap 2 bg --tint-xs border --line radius 7; button pad 4 12, 12.5/500 --text-2, radius 6; hover --text; active bg --accent-soft + inset 1px --accent (inside soft dialogs/create: bg --tint-hover, no ring).
- `.badge`: 11px/550 uppercase ls .06em, pad 1 7, radius 6, border --line-2, text --text-2. Tones (`.tone-*`, `.badge.st` with `--st`): text = tone color, border = color@45%, bg = color@12% (`tone-info`: --run, border 35%, bg 6%). Tones: ok --st-ok, run --st-run, warn --st-warn, bad --st-bad, accent --st-done, muted --text-3. Text-color helpers `.c-blue/red/amber/green/violet/muted` -> st-run/bad/warn/ok/done/idle.
- `.note` pad 10 12 radius 7 13px border 1px: bad (red 8% bg, 30% border, --red-fg), warn (amber, --amber-fg), info (run 8%/25%, --run-fg).
- `.block`: bg card, border --line-2; `.needs` border warn@70% + 135deg hatched head (warn@10% 8px stripes); `.bad` border bad@60%. Head pad 12 16 border-bottom --line; body pad 14 16.
- `.log` bg --sunken, mono 11.5px; kinds: tool --run-fg, info --amber-fg, error --red-fg, result --green-fg; time --text-3.
- Diff lines: add bg green@14% text --green-fg; del red@14% --red-fg; same --text-3; hunk --text-3.
- Switch: 34x20 pill, bg --switch-off, border --line-2; knob 14px --switch-knob at 2px; checked bg --accent, knob translateX(14px); transition .15s; disabled .5.
- `.menu` (dropdown): abs top calc(100%+4px) right 0, min 190, pad 4, bg --card, border --line-2, radius 7; item pad 6 10 13px radius 6, hover/focus bg --tint-hover; danger text --red-fg; disabled --text-3; sep 1px --line margin 4 2; heading 11.5px hint. Keys: Up/Down/Home/End/Esc/Tab(closes).
- `.native-menu` (context menu, fixed): min 160, pad 4, bg --sunken (fallback #222), border --line, radius 8; item pad 5 10 radius 6; hover/focus bg --accent text #fff; disabled .4; Up/Down wrap, Esc closes, Tab swallowed.
- Palette: input row pad 12 16, input 15px borderless, bottom border --line; list max 50vh pad 6; item pad 8 10 gap 10 radius 7; active bg --accent-soft + rail; group label 11.5px --text-3 pad 8 10 4.
- Toast: bg --card, border --line-2 (bad: --red + --red-fg), pad 8 10 8 14, 13px.
- Context meter (chatContext.css): bar 36x4 radius 2 bg --line-2, fill --green (warn --amber, crit --red + weight 600); divider rules 1px --line-2; text 12.5px --text-3.
- Skeleton: 14px bar radius 4 bg --tint, opacity pulse to .45, 1.2s ease-in-out infinite. Swatch 28px circle, `.on` ring `0 0 0 2px window, 0 0 0 4px --text`. Caret 7px wide block blink 1s steps(2). Crew line: --line-2 1px; done green@35%; failed red@45%; working --run 1.5px dashed 4 5 flowing 1s linear; node working border run@60%, failed red@50%, stopped children .6 opacity.

## Motion
Transitions: icon-btn/tool-btn bg+color .15s ease; tcard .12s; def-card .15s ease; chevron rotate .15s ease (open = 90deg); switch .15s; mobile drawers .2s transform; crew line stroke .3s, node border/opacity .2s.
Animations: overlay fade .12s; dialog pop .14s ease-out (translateY 6px, scale .99, fade); spin 1s linear infinite; skeleton 1.2s; crew-flow 1s linear; caret 1s steps(2).
Reduced motion (`data-reduced-motion=true` or media query): durations 0.001ms, iteration 1, no hover lift.

## Icons
- Library: lucide-react (stroke icons, 24 viewBox, default stroke 2). Agent icons strokeWidth 2.2; size 13 (md box 22px) / 16 (lg box 28px; def-head 34px); status icons 15px, strokeWidth 2.2. Icon box bg = agent color at 13% over transparent, color = agent color, radius 7.
- Mapping lives in `web/src/icons.tsx`: orchestrator Crown; product-manager ClipboardList; designer Palette; architect Network; backend-engineer Server; frontend-engineer Monitor; engineer Wrench; tester FlaskConical; reviewer ScanEye; devops-engineer Container; ux-writer PenLine; security-reviewer ShieldCheck; tech-lead Compass; engineering-manager CalendarCheck; ceo Building2; cto Cpu; cfo Landmark; cmo Megaphone; copywriter PenTool; seo-specialist SearchCheck; growth-marketer TrendingUp; unknown = Bot with color from hash of name over f1..f7.
- Status: running/queued LoaderCircle (blue, spinning); awaiting_approval/interrupted PauseCircle (amber); done/completed CircleCheck (green); failed CircleX (red); cancelled CircleSlash (muted); pending CircleDot (muted).
- Run state labels: queued/running "Working" (blue, column working); awaiting_approval "Has a question" (amber, needs); failed "Failed" (red, needs); interrupted "Interrupted" (amber, needs); completed "Ready to merge" (green, ready) or merged "Merged" (violet, done); cancelled "Cancelled" (muted, done).
- UI icons used elsewhere (all lucide): ArrowDown, ArrowLeft, ArrowUp, ArrowUpRight, AlertTriangle, BookOpen, Check, ChevronDown, ChevronRight, Download, FileText, Folder, FolderInput, FolderOpen, FolderPlus, FolderOpen, GraduationCap, LayoutGrid, Library, Loader2, Menu, MessageSquare, Minimize2, Monitor, Moon, MoreHorizontal, Orbit, Palette, Pencil, Play, Plus, RefreshCw, Rocket, Search, Settings, Sparkles, Square, Sun, Target, Trash2, X, Zap. Path data: take from `node_modules/lucide-react/dist/esm/icons/<kebab-name>.js` (or the lucide.dev SVGs).
- Logo (`web/src/Logo.tsx`): pixel ship on a 12x12 grid, shape-rendering crispEdges, each run is `[x, y, width, fill]` of 1-cell-tall rects; fills `hull|a|b|c` map to `--logo-hull|a|b|c`. Size snaps to multiples of 12 (min 12; default 24; topbar logo). Runs: (5,0,1,hull)(6,0,1,c) (4,1,1,a)(5,1,1,hull)(6,1,1,b) (3,2,2,a)(5,2,1,hull)(6,2,2,b) (2,3,3,a)(5,3,1,hull)(6,3,3,b) (1,4,4,a)(5,4,1,hull)(6,4,4,b) (0,5,5,a)(5,5,1,hull)(6,5,5,b) (5,6,1,hull)(5,7,1,hull) (0,8,12,hull)(1,9,10,hull)(2,10,8,hull).
- Dry-dock empty-state illustration: inline SVG in the board/empty components (220x120, sm 72x40, stroke currentColor --text-3, accent parts --accent). Grep `dry-dock` in `web/src`.

## Keyboard shortcuts / key handling
- Cmd/Ctrl+K: open/toggle command palette (App.tsx). Shown as "⌘K" in sidebar search.
- Palette: Up/Down move selection, Enter choose, Esc close.
- Modal (components.tsx): Esc closes; focus handled in Modal.
- Dropdown menu: Up/Down/Home/End navigate, Esc close, Tab closes. Context menu: Up/Down wrap, Esc, Tab blocked.
- Chat and Run composers: Enter sends, Shift+Enter newline (ignored during IME composition, keyCode 229).
- EditWithAi textarea: Cmd/Ctrl+Enter generates.
- Chat list rename input: Enter commits, Esc cancels. Chat list item / library card / board card / crew card: Enter (and Space on chat/library cards) opens when the row itself is focused.
- Tabs/segments (components.tsx): Left/Right/Up/Down arrows move between tabs. Library picker: Esc clears the query first. Context-threshold input: Enter commits, Esc reverts. Add-project path input: Enter submits.
