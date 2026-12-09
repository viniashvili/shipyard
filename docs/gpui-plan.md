# Plan: port the React UI to GPUI

Goal: native GPUI app, same design and behavior as `web/src` (8.5k lines TSX + styles.css + pages/*.css). Backend `crates/crew` stays. Port 4317 and `~/.agents-orchestrator` are never used in dev/tests (`ORCH_HOME` temp dir + `PORT` spare).

## Deviations (written by A, foundation done; these override section 2)
Crate `crates/shipyard-ui` exists, compiles, all modules/stubs in place (`lib.rs`, `views/mod.rs`, `components/mod.rs` are final: B-E never edit them or `Cargo.toml`).
- **Cargo**: `gpui = "0.3.0"` plus `gpui_platform = "0.3.0"` (0.3 split the backends out; `gpui_platform::application()` replaces `Application::new()`). Feature `runtime_shaders` forwards to `gpui_platform/runtime_shaders` and is **default** (no Metal toolchain here); build with `--no-default-features` once Xcode's `metal` exists. Extra deps: thiserror, chrono. `dirs` not used.
- **Asset path**: `app::Assets` reads `crates/shipyard-ui/assets/` from disk (dev only); B swaps in an embedded source when fonts/icons are bundled. Icon paths are `icons/<lucide-name>.svg` (`IconName::path`). Font families are `"Inter"` and `"JetBrains Mono"` (verify against the bundled files' family names).
- **theme.rs**: `Theme` has more fields than the plan: `dark, bg(ground), window, sidebar, surface(card), surface2(card-hover), field, border(line), border2(line-2), text, text_dim, text_faint, accent, accent_soft, accent_hover, accent_fg, ok/warn/err/info/violet (+ `_fg` variants), st_run/st_bad/st_warn/st_ok/st_done/st_idle, tint_xs/tint_sm/tint/tint_hover, select, sunken/sunken2/sunken3, scroll_thumb, scrim, shadow, switch_off, switch_knob, logo[a,b,c,hull], radius, space, pad_y, pad_x, gap, pad_page, pad_row, pad_btn_y, pad_card, font_ui, font_mono, font_size, reduced_motion`. Helpers: `theme::{hex, rgba, with_alpha, SWATCHES}`, `Theme::agent_color(name)`, `Theme::swatch(accent)`. `Theme: Clone`, read with `Theme::get(cx)`.
- **appearance.rs**: `ThemeMode/Accent/Density/FontSize` are re-exports of `crew::settings` enums (same serde as the API). Extras: `to_json`, `is_dark(Option<WindowAppearance>)`, `impl From<&Settings> for Appearance`, `ACCENTS`. `apply_appearance(&Appearance, &mut App)` reads the OS appearance itself (no "follow OS change" listener yet: B calls it again on `cx.observe_window_appearance`).
- **types.rs**: re-exports crew `Run, RunStatus, Invocation(Status), FollowUp, LogEvent, LogKind, Learned, Project, Layer, Settings, ChatMessage, Proposal(Kind/Status), ToolUse`; `LandingPage = crew::settings::Landing`. `ProjectRow` is flat `{id, name, path, added_at, exists}`. Mirrors: AgentDef, CatalogItem, Library, LibraryGroup, ProjectConfig, Connections, ClaudeTest, LatestRun (flattened Run + title/project_name/project_path), ChatSummary, ChatEvent, ChatHandoff, GeneratedAgent, GenerateResult, ReviseRequest, Lessons, Guide, Briefs, Skill*.
- **api.rs**: `Client::new(port)`/`with_origin`, `origin()`, `ws_url()`; set_enabled(project_id, EnableOp, &[String]), fetch_catalog, fetch_settings, save_settings(Value patch), fetch_connections, test_claude are **methods on Client** (blocking). `fetch`/`call` as planned (`V: 'static`, result dropped if the view is gone). `Msg` as planned (parsed through a private wire enum). `start_live_feed(&Client) -> Receiver<Feed>`, `Feed::{Connected(bool), Msg(Msg)}` (AppState owns the only consumer).
- **state.rs**: `AppState::init(cx)` (needs `Client` global; loads and starts the feed), `AppState::global(cx)`, `set_path`, `set_settings`, `appearance()`, `waiting_count()`, `apply_msg(&Msg)` (pure), extra field `settings_error: Option<String>`. `AppEvent::Msg` fires after runs are upserted.
- **route.rs**: `Route::Crew { run: Option<String> }` (web uses `/crew?run=<id>`); `/projects/:id/chat/:cid` parses to `Route::Chat`, `/projects/:id/chat` and other tabs to `Route::Project` (Team tab is tab `agents`). `Library { tab }` is `Some("skills")` or `None`. `navigate(to, cx)` is `AppState::set_path` via the global.
- **util.rs**: `upsert(&mut Vec<Run>, Run)`, `unfence`, `first_line`, `ago/ago_at`, `duration/duration_at`, `landing_target`, `ui_state::{UiState, load, save, load_from, save_to}`.
- **groups/models/diff**: `by_group`, `layout_library` (+ `Grouped` trait, impl for `AgentDef`, `CatalogItem`), `MODELS`, `resolve_model`, `model_info`, `effort_levels`, `settings_chat_model(&Settings)`/`chat_model_from`, `diff_lines`, `diff_list`.
- **native.rs**: `decide_context_menu(Option<Field>, has_selection)`, `is_blocked_shortcut(&KeyLike, dev)`, `external_href(href, base)`. **settings_layout.rs**: `settings_layout(width) -> SettingsLayout::{Wide, Narrow}`. **no_cost.rs**: test-only guard scanning this crate's sources.
- **components** stub signatures: `Modal::new(title, on_close)` + `ParentElement`, `Overlay::{open_modal(cx, AnyView), close(cx)}` (in `modal.rs`), `Menu/ContextMenu/MenuItem`, `Tabs/RadioSeg/Swatches<T>::new(items, value, on_change)`, `Badge::new(label, Tone)`, `ErrorNote::new(Option)`, `Action::new(on_run)`, `Markdown::new(src)` (+ `markdown::parser`), `toast(cx, ToastInput)`, `DryDock { small }`, `InvocationLog::new(events)`, `Logo::new(size)`, `icons::{icon(name,size), status_icon(status,size)}`, `PaletteView`. `TextInput`/`TextArea` are entities: `new(window, cx)`, builders `placeholder/on_change/on_submit` (`TextArea::rows`), `value()`, `set_value(v, cx)`. `Topbar` is B's, in `app.rs`.
- **views**: each `XView::new(<args>, window, cx)`; args are public fields of the stub (RunCardView{run}, RunView{id}, ProjectView{id,tab,sub}, ChatView{project_id,chat_id}, EditWithAiView{project_id,name}, CrewView{run}, LibraryView{tab}, SettingsView{group}, EditDialogView{agent,project_id}, ...). Rename or extend freely inside your own file; `app.rs` (B) builds them.
- **crew**: `server::start_on_free_port(desktop) -> Result<(Arc<Engine>, u16)>` (only crew change). `shipyard-app` (`src/bin/shipyard-app.rs`) starts it on a tokio runtime and calls `app::run(port)`. `rfd` is invoked from the server thread (DesktopHooks): macOS wants dialogs on the main thread, so route `pick_folder` through GPUI `cx.prompt_for_paths` when wiring the shell (B).
- Gate: `cargo test -p crew -p shipyard-ui`, `cargo check -p shipyard-ui --all-targets`, `cargo clippy -p shipyard-ui -p crew --all-targets -- -D warnings`, `cargo fmt --check -p shipyard-ui`. First build of gpui takes minutes.
- **Shell (B)**:
  - Assets are compiled in: `app::Assets` serves `assets/embedded.rs` (generated by `assets/gen_embedded.py`; rerun after adding an icon, a test checks it). Fonts `Inter.ttf`/`JetBrainsMono.ttf` (latin subset of the fontsource variable fonts, converted from woff2) are registered at startup. Icons are lucide SVGs in `assets/icons`; `IconName` gained the agent icons plus Copy, ExternalLink, Info, Clock, ... and `agent_icon(name)`, `spinner(id, size)`, `status_color(t, status)`, `status_badge_icon(id, status, size, &Theme)` (coloured, spinning when running).
  - Actions and keys (`app.rs`, `bind_keys`): `OpenPalette` (cmd/ctrl-K), `Quit`, `Hide`, `CloseDialog` (Esc inside key context `Modal`), `CloseMenu` (Esc/Tab in `Menu`/`ContextMenu`), `FocusNext/Prev` (Tab). Editor keys live in `components/input.rs` (`bind_keys`, context `Editor`). Do not bind Esc/Tab in a context that sits inside `Modal` without a more specific key context.
  - `Overlay` (modal.rs) now holds `modal` and `context` (right-click menu). Helpers: `confirm_dialog(cx, question, danger, on_confirm)`, `scrim(cx, on_close)` and `card(cx, width, max_h)` for dialogs that draw their own head (the palette). `Modal` focuses itself on first render unless something inside already has focus; Tab is not trapped inside it.
  - `Button::new(id)` / `Button::label(id, text)` (`.icon .primary .kind .small .disabled .on_click`) and `IconButton::new(id, icon, label)` are in `badge.rs` (the web `.btn` / `.icon-btn`). `Action` now also has `.id .kind .confirm .destructive .disabled .small`; its `confirm` opens an in-app dialog and honours "Confirm before destructive actions". `Badge::status("awaiting_approval")`, `Tone::of_status`.
  - `Menu::new(items)` renders the `...` trigger plus popup (`.id` for menus built in a loop, `.trigger(icon)`); `MenuItem` has `icon/danger/disabled` builders, `MenuItem::heading`, `MenuItem::separator`. `ContextMenu::open(cx, items, position)` shows one above the app.
  - `Tabs/RadioSeg/Swatches` accept `.disabled(bool)`; arrows change the selection (focus stays on the clicked segment).
  - Text fields: `TextInput`/`TextArea` have `bare()` (caller draws the frame), `mono()`, `text_size(px)`, `focus(window, cx)`; `TextArea` also `max_rows(n)` (grows from `rows` up to it, then scrolls). `set_value` does not call `on_change`. Fields implement `Focusable`. Selection, undo (Cmd/Ctrl-Z), word/line moves, clipboard, double/triple click, IME and a Cut/Copy/Paste/Select all right-click menu are built in; Enter submits when `on_submit` is set (Shift+Enter newline; `submit_on_mod_enter` flips it).
  - `Topbar::new(title).icon(el).subtitle(text).actions([..]).action(el)` (in `app.rs`) with the hamburger on narrow windows (< 760px) and the logo at the far right; the brand is not in the sidebar (the desktop app hides it). `toast::host(cx)` is mounted by `AppView`; `toast::toast_error(cx, text)` is a shortcut. `Route::Chat` opens `ProjectView::new(id, Some("chat"), Some(chat_id), ..)`.
  - `pick_folder` runs on the UI thread through `cx.prompt_for_paths`; `rfd` is no longer used (cargo warns about the unused dependency: A may drop it from `Cargo.toml`).

## 1. Decisions and crate layout

- **In-process server, HTTP client.** `shipyard-app` calls `crew::server::start(0-port, Some(DesktopHooks))` on a tokio runtime it owns, then talks `http://127.0.0.1:<port>/api` and WebSocket `/ws`. Keeps the web API contract, the CLI `serve` and the engine untouched. `server::start` takes a fixed port today: add `start_on_free_port()` (bind port 0, return `(Arc<Engine>, u16)`); this is the only crew change (owner A). Rejected: calling Engine directly (rewrites every route's validation/serialization into UI code).
- DesktopHooks: `pick_folder` via `rfd` (or GPUI `cx.prompt_for_paths`), `open_url` via `open` crate.
- Client: `ureq` 2 (already in workspace) in `cx.background_executor().spawn`; live feed: `tungstenite` on one std thread, forwards `Msg` through an `async_channel` to a foreground task that updates entities. Reconnect every 1.5 s, like api.ts.
- gpui = "0.3.0"; try feature `runtime_shaders` (no Metal toolchain here). Only `cargo check`/`cargo test` are possible on this machine; UI logic goes into pure functions/state that tests can cover without a window.
- Types: `types.rs` re-exports `crew::types::*` where they derive both Serialize and Deserialize; missing ones (chat, skills, library, settings if absent) are mirrored from `web/src/types.ts` with `#[serde(rename_all="camelCase")]`.
- Fonts: bundle Inter + JetBrains Mono (from node_modules/@fontsource-variable) into `crates/shipyard-ui/assets/fonts`, register via `AssetSource`. Icons: lucide SVGs used by the web UI copied to `assets/icons/*.svg`, drawn with `svg()`. Logo and DryDock as SVG assets.
- Markdown: `pulldown-cmark` rendered to GPUI elements (`components::markdown`).
- Settings the web kept in localStorage (last path, appearance cache) go to `$ORCH_HOME/ui-state.json` via `util::ui_state`.

### Layout of `crates/shipyard-ui` (lib `shipyard_ui` + bin `shipyard-app` in `src/bin/shipyard-app.rs`)
```
src/lib.rs            pub mod declarations only (owner A writes it, once, listing ALL modules below)
src/theme.rs          A   tokens + Appearance + palette(light/dark, accent) -> Theme global
src/types.rs          A   serde mirrors of types.ts
src/api.rs            A   Client, ApiError, Msg, live feed, fetch helpers
src/util.rs groups.rs models.rs diff.rs appearance.rs native.rs settings_layout.rs   A   pure logic ports + tests
src/state.rs          A   AppState entity (projects, runs, settings, connected, last_actions)
src/route.rs          A   Route enum + parse/format (pure)
src/app.rs            B   root view, sidebar, topbar, toasts, window setup, actions/keybindings
src/components/{mod,modal,menu,context_menu,icons,logo,tabs,badge,markdown,toast,drydock,invocation_log,palette}.rs   B
src/views/{board,run_card,run,project,project_defs}.rs        C
src/views/{chat,create_chat,chat_context,chat_compact,edit_with_ai}.rs    D
src/views/{crew,library,library_picker,skills,settings,dialogs,edit_dialog}.rs   E
src/views/mod.rs      A (skeleton: `pub mod` for every view file, each file a stub `pub struct XView; impl Render`)
```
Skeleton step (A) creates every file as a compiling stub so B-E never edit `lib.rs`, `views/mod.rs`, `components/mod.rs` or Cargo.toml. Dependencies are all declared in `Cargo.toml` by A up front (gpui, crew, ureq, tungstenite, tokio, serde, serde_json, async-channel, pulldown-cmark, rfd, open, anyhow, chrono).

## 2. Shared contracts (A defines, everyone consumes; do not change without telling A)

```rust
// theme.rs
pub struct Theme { pub bg: Hsla, pub surface: Hsla, pub surface2: Hsla, pub border: Hsla, pub text: Hsla,
  pub text_dim: Hsla, pub text_faint: Hsla, pub accent: Hsla, pub accent_fg: Hsla, pub ok: Hsla,
  pub warn: Hsla, pub err: Hsla, pub info: Hsla, pub radius: Pixels, pub space: f32 /*density scale*/,
  pub font_ui: SharedString, pub font_mono: SharedString, pub font_size: Pixels }
impl Global for Theme {}
impl Theme { pub fn build(a: &Appearance, system_dark: bool) -> Theme; pub fn get(cx: &App) -> &Theme }
// values copied 1:1 from styles.css :root / [data-theme] / [data-accent] / [data-density] / [data-font-size]
// appearance.rs
pub struct Appearance { pub theme: ThemeMode, pub accent: Accent, pub density: Density, pub font_size: FontSize, pub reduced_motion: bool }
pub fn normalize_appearance(v: &serde_json::Value) -> Appearance;
pub fn apply_appearance(a: &Appearance, cx: &mut App);   // sets Theme global + refreshes windows

// route.rs  (replaces usePath/navigate; path strings stay identical to the web URLs)
pub enum Route { Board, Project{ id: String, tab: Option<String>, sub: Option<String> }, Run{ id: String },
  Crew, Library{ tab: Option<String> }, Settings{ group: Option<String> }, Chat{ project_id: String, chat_id: String } }
impl Route { pub fn parse(path: &str) -> Route; pub fn to_path(&self) -> String }
pub fn navigate(to: &str, cx: &mut App);       // updates AppState.path, emits event
// (Chat routes exist only if Project.tsx maps chats to /projects/:id/chat/:cid: A confirms from Project.tsx)

// api.rs
pub struct ApiError { pub message: String, pub code: Option<String> }
#[derive(Clone)] pub struct Client { base: String }
impl Client {
  pub fn get<T: DeserializeOwned>(&self, route: &str) -> Result<T, ApiError>;          // blocking: call from background_executor
  pub fn send<T: DeserializeOwned>(&self, method: &str, route: &str, body: Option<serde_json::Value>) -> Result<T, ApiError>;
  pub fn text(&self, route: &str) -> Result<String, ApiError>;
}
impl Global for Client {}
pub fn fetch<T, V, F>(cx: &mut Context<V>, route: String, on: F) where T: DeserializeOwned + Send + 'static, F: FnOnce(&mut V, Result<T, ApiError>, &mut Context<V>) + 'static;  // = useFetch
pub fn call<T, V, F>(cx: &mut Context<V>, method: &'static str, route: String, body: Option<Value>, on: F);   // mutations
pub enum Msg { Run(Run), Log{ run_id: String, event: LogEvent }, Chat{ chat_id: String, project_id: String, event: ChatEvent } }
// helpers ported from api.ts: set_enabled, fetch_catalog, fetch_settings, save_settings, fetch_connections, test_claude

// state.rs: one entity, held as Global (`AppState::global(cx) -> Entity<AppState>`)
pub struct AppState { pub path: String, pub projects: Vec<ProjectRow>, pub runs: Vec<Run>, pub settings: Option<Settings>,
  pub connected: bool, pub last_actions: HashMap<String, String> /*invocationId -> text*/, pub nav_open: bool }
pub enum AppEvent { Msg(Msg), PathChanged, ProjectsChanged, SettingsChanged, ConnectedChanged }
impl EventEmitter<AppEvent> for AppState {}
impl AppState { pub fn reload_projects/reload_runs/reload_settings(&mut self, cx); pub fn set_settings(&mut self, s: Settings, cx) }
// views subscribe: `cx.subscribe(&AppState::global(cx), |this, _, ev, cx| ...)` (= useLive); live Msg::Run upserts into runs first (util::upsert).

// components (B). All stateless builders are `RenderOnce` structs with builder methods; keep Rust names = React names.
pub struct Modal { title, wide, footer, children, on_close: Rc<dyn Fn(&mut Window,&mut App)> }  // focus trap + Esc; no window.prompt/confirm
pub struct Menu / ContextMenu { items: Vec<MenuItem{label,icon,danger,on_click}> }
pub struct Tabs<T>, RadioSeg<T>, Swatches<T>, Badge, ErrorNote, Action, DryDock, Logo, Markdown, InvocationLog, Topbar { icon,title,sub,actions }
pub fn icon(name: IconName, size: f32) -> Svg;   pub enum IconName { ... } (lucide set + StatusIcon(status, size))
pub fn toast(cx: &mut App, t: ToastInput);   pub struct ToastInput { text, kind: ToastKind, action: Option<(String, Rc<dyn Fn(&mut App)>)> }
pub fn ago(iso: &str) -> String;  pub fn duration(from: Option<&str>, to: Option<&str>) -> String;   // pure, tested (A)
// Every view is `pub struct XView { .. } impl XView { pub fn new(args, window, cx) -> Self } impl Render`; app.rs builds the view for a Route.
// Dialogs/palette open via `AppState`-independent `cx.global::<Overlay>()`: B defines `pub struct Overlay` with open_modal(AnyView)/close.
```
Ported-logic files (A) mirror the TS exports one-to-one (snake_case): `upsert`, `unfence`, `first_line`; `GROUPS`, `by_group`, `layout_library`; `MODELS`, `resolve_model`, `model_info`, `effort_levels`, `settings_chat_model`; `diff_lines`, `diff_list`; `landing_target` (from App.tsx); settings layout (from settingsLayout.test.ts / web/scripts). Each ported `*.test.ts` becomes a `#[cfg(test)]` module in the same file (groups, models, util, appearance, diff, nativeApp -> `native.rs`: context-menu decision and blocked-shortcut logic that still make sense natively; drop Tauri/browser-only parts, keep cut/copy/paste/select-all menu for text inputs).
Text input: GPUI has no built-in text field. Owner B owns `components/input.rs` (`TextInput` single-line + `TextArea` multi-line entities with `.value()`, `on_change`, placeholder, `on_submit`, IME, clipboard). C, D, E use it; until B lands they use a stub with that signature from A's skeleton.

## 3. Work split and order

0. **A (rust engineer): foundation**, first, alone. Creates the crate, Cargo.toml, all stub files, workspace member, theme/api/types/state/route/util ports with tests, `start_on_free_port`, a minimal `shipyard-app` that opens a window. Gate: `cargo test -p crew -p shipyard-ui` and `cargo check -p shipyard-app`.
1. **B (ui engineer): shell**. `app.rs`, `components/*` incl. input.rs, Palette (Cmd+K), Toast, keybindings (actions: OpenPalette, Quit, Copy/Paste/Cut/SelectAll, Close dialog), window title with waiting count `(n) Shipyard`, landing redirect + last path persistence, status-change toasts. Needs A.
2. **C (ui engineer): runs**. `board, run_card, run, project, project_defs`. Needs A (+ B components; code to the signatures above).
3. **D (ui engineer): chat**. `chat, create_chat, chat_context, chat_compact, edit_with_ai`, SSE-free: uses `Msg::Chat` from state. Needs A.
4. **E (ui engineer): config**. `crew, library, library_picker, skills, settings, dialogs, edit_dialog`. Needs A.
B-E run in parallel after A; each owns only its files. Last: integration pass (one engineer) fixes cross-view compile issues and compares screenshots against the React build (use `git show HEAD:...` build for reference, since web is deleted afterwards).
Per-piece rule: translate class names in styles.css / pages/*.css (e.g. `.side-item`, `.topbar`, `.btn.light`) into GPUI style code with the exact same colors, sizes, radii and paddings; read the CSS for your screens first. Replace Testing Library tests (`*.test.tsx`) with Rust unit tests of the view's pure state logic where possible.

## 4. End-of-migration cleanup (after UI parity)

Delete: `web/`, `package.json`, `package-lock.json`, `node_modules/`, `vite.config.ts`, `vitest.config.ts`, `tsconfig.json`, `src-tauri/`, `scripts/build-app-deps.sh`, `scripts/install-app*.sh` (replace), `.claude` references to npm if any.
Update:
- root `Cargo.toml`: members `crates/crew`, `crates/shipyard-cli`, `crates/shipyard-ui`; drop `src-tauri`.
- `crates/crew`: `paths::web_dist` and the ServeDir/ServeFile fallback in `api/mod.rs` removed (and `tower-http` fs feature); `DesktopHooks` kept. CLI `shipyard serve` keeps serving the API only (no UI); add `shipyard app`/note that GUI is `shipyard-app`. `api-snapshot.sh` stays.
- `scripts/`: new `install-app.sh` (cargo build --release -p shipyard-ui, bundle .app with `cargo-bundle` or hand-made Info.plist + icns from `scripts/app-icon.py`) and `install-app-linux.sh`; icons move from `src-tauri/icons` to `crates/shipyard-ui/assets/icons`.
- `packaging/arch/PKGBUILD` + `shipyard.desktop`: drop nodejs/npm/webkit2gtk deps, build `shipyard-app`; add vulkan/wayland/x11/xcb deps GPUI needs on Linux.
- `.github/workflows/ci.yml`, `release.yml`: remove setup-node/npm/tauri steps; run `cargo test -p crew -p shipyard-ui`, clippy; mac release builds the .app/dmg with the bundling script (needs Xcode Metal toolchain on the runner, drop `runtime_shaders` if available).
- Gate everywhere (this file, ARCHITECTURE.md, CLAUDE/lessons, agent prompts in `library/`): `cargo test -p crew -p shipyard-ui` replaces `npm run typecheck`.
- Docs: `README.md` (build/run/install sections, icon path, Linux deps), `docs/guide.md`, `docs/ARCHITECTURE.md` (workspace list), `SPEC.md`, `DESIGN.md` (tokens now live in `theme.rs`), `handoff.md`. Screenshots regenerated manually.

## 5. Risks
- GPUI 0.3.0 API churn and Metal shader build: cannot launch here; verify with `cargo check` and pure-logic tests; real visual check must happen on a machine with Xcode.
- Text input/IME and scrolling lists (chat log, run log) are the heaviest parts; B owns input early, D/C use `uniform_list`/`list` for long logs.
- Hotspots: `lib.rs`, `views/mod.rs`, `components/mod.rs`, `Cargo.toml`, crew `server.rs`/`api/mod.rs` are A-only until cleanup.
