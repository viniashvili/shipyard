# GPUI design standards

Values come from the original web CSS (`docs/gpui-reference/tokens.md`, "Layout > Dialog"). Code paths are in `crates/shipyard-ui/src`. Rule: no view hard-codes a dialog width, height or padding. It picks a size from `Modal` and the rest is fixed.

## Dialogs (`components/modal.rs`)
Replace `wide: bool` + `tall: bool` with `Modal::size(DialogSize)` and `Modal::tall(bool)`.

| Size | Width | Use |
|---|---|---|
| Sm | 440 | Confirm / discard / delete / single-field prompts |
| Md | 640 (default) | Short forms, add project, install from GitHub, handoff |
| Lg | 920 | Editors (agent edit, skill edit), pickers, file/diff viewers |

- All widths use `max_w_full`. Max height is `min(86vh, 860px)` (`dialog_max_height`).
- `tall(true)` sets a fixed height of that max. **Every edit dialog is `Lg` + `tall`**: agent edit, skill edit, and any later prompt or skill editor. Edit dialogs must share one builder so they cannot drift.
- Dialogs that are not tall size to their content, up to the max.
- Card: radius `radius+3` (10), 1px `border`, shadow 0 24 64 -20. Scrim: px 16, py 24.
- Head: px 20, pt 18, pb 6, title 15px/600, close icon button on the right. Body: px 20, pt 12, pb 20, gap 20, scrolls. Foot: px 20, pt 14, pb 18, gap 10, pinned and never inside the scroll area.
- Nested confirms (discard, delete) are `Sm` and render inline via `layer()`; see Confirm dialog below.
- Footer button order, left to right: [Delete (danger, left-aligned, only on edit)] [field error] spacer [secondary actions] Cancel, then the primary (`Light`) last. Cancel is `Plain`. The primary shows a busy label ("Saving…") and is disabled while busy.

## Confirm dialog
Every confirm uses `ConfirmDialog` (`components/confirm.rs`); never hand-build one from `Modal`. `confirm_dialog()` wraps it for `Action::confirm`.
- Sm, no close X and no rules. Head px 20 pt 18, title 14px/600. Body px 20 pt 6, message 13px `text_dim` (omitted when empty). Foot px 20 pt 20 pb 16, gap 10, **right-aligned**: Cancel (`Plain`), any extra buttons, then the confirm button last.
- Safe confirm is `Light`; destructive confirm is `DangerSolid` (solid `err`, text picked by `readable_on` for 4.5:1 in both themes: white on light, dark on dark). The tinted `Danger` is for in-page buttons only.
- Copy: "Discard changes?" / "Your unsaved edits will be lost." / "Keep editing" + "Discard"; "Delete {name}?" / "This can't be undone." / Cancel + "Delete".
- Nested in an editor: `.nested(true)` (half scrim) drawn through `layer(window, 120, ..)`. Esc and a scrim click cancel without closing the editor.
- Keys: Esc cancels. Enter confirms only for `ConfirmTone::Safe` (key context `Confirm`, action `ConfirmDefault`); Danger never binds Enter. Both buttons are tab stops.

## Editor dialog pattern
Used by the agent editor (`views/edit_dialog.rs` + `library/agent_form.rs`) and the skill editor (`views/skills/skill_dialog.rs`). Small prompts (group name, handoff's single textarea) stay plain `Modal`s. Helpers live in `views/dialogs/editor_layout.rs`; do not copy them.

- **Shell**: `Modal::editor(title, close).flush(true).tag("Skill").actions(..)`. Lg, tall, ruled header and footer, body lays itself out.
- **Header**: name (typed name for a new item, else "New skill/agent"), muted tag, then `header_actions()` holding, in order: outlined `header_button` (Edit with AI / Generate with AI / Edit manually; icon only below 520px body width, `icon_only`), a `Menu` "..." with the secondary actions (delete/hide, danger; omit the menu when there are none), and `close_button(busy, ..)` (inert while saving).
- **Body**: `editor_columns(t, id, left, EditorBody{..})`. Left 300px: stacked fields, compact settings rows (`settings_row`), scrolls on its own. 1px vertical rule. Right: caption, live count (words/chars) and a big editor that fills the height; validation error under it. Below 680px (`stacked`) it becomes one scrolling column with a 320px editor.
- **Footer**: `EditorFooter{..}.render(t)`: hint slot left, optional extra buttons, Cancel (outlined) and Save (primary). Hint comes from `footer_hint`: server error, else "Fix N fields to save" after a save attempt, else "Unsaved changes" only when dirty, else (customize) "Saving creates your own version", else empty. Save shows a busy label and is disabled while busy.
- **States**: loading and load-failed are padded notes inside the flush body (with Retry). Closing a dirty editor asks "Discard changes?" (Sm, inline via `layer()`); delete confirms the same way. The AI/draft mode replaces the body, not the dialog.

## Controls
- Button: py `pad_btn_y` (6), px 12, gap 7, text `font_size-1` (12.5), weight 550, radius 7. Small: py 3, px 9, 12.5px. Icon button 28x28.
- Text input: px 11, py 8, radius 7, border `border2`, 3px accent ring on focus. One line is about 37px (15 line height + 16 pad + 2 border).
- Textarea in a form: default `rows(3)`. Prompt and body editors are `rows(20)`. The "describe it" box (edit with AI, skill generate) is `rows(4)`. Form textareas do not use `max_rows`.
- **Composer** (chat, new chat, run follow-up): one `composer` helper. Card px 14, py 10, radius 7, inner gap 6. Input is `bare()`, text 16px, `rows(1)`, `max_rows(8)`. Wrapper `min_h 44`, `max_h 200`. Footer row below: hint left, send/stop right. Enter sends, Shift+Enter inserts a newline. Max width 920, centred.
- Segmented control and tabs: 28px high (`tabs.rs`), radius 7 outer and 6 inner. Do not make a second tab style.

## Pages
- Topbar: `min_h 58`, px 18, py 10, gap 12, bottom border `border` (`app.rs:865`).
- Page: padding `pad_page` (22), section gap `gap` (16), stack gap 12, row gap 10, `.narrow` max width 900. Chat and run content max 920.
- Toolbar row (library, skills, project): `tool-btn` 28px high, gap 2 inside a `toolbar` group (pad 3, `tint_xs`, 1px border), right-aligned beside the title.
- Cards: pad 16 (`pad_card`), radius 7, 1px `border`. Definition cards: pad 14, `min_h 150`. Board cards: pad 12 14.

## Spacing scale
2, 4, 6, 8, 10, 12, 14, 16, 20, 22, 24 (px). Use gap 6 inside a control, 10 between siblings in a row, 12 or 16 between blocks, and 20 between dialog sections. Do not add 5, 7, 9 or 13 (the exceptions are 7 for the button icon gap and 9 for small buttons, both from the web CSS).

## Deviations to fix
1. `views/edit_dialog.rs:192` agent edit is `tall` only (640 wide). `views/skills.rs:707` skill edit is `wide + tall` (920). Make both Lg + tall. This is the reported bug.
2. `components/modal.rs:26-29,145` only has `wide`/`tall` booleans, so there is no Sm. Add `DialogSize`. `modal.rs:115 card()` duplicates the dialog card at `modal.rs:183-203` and takes a free `width`. Make `Modal::render` use `card()` so there is one definition.
3. Confirms at Md width should be Sm. These are `modal.rs:318` (Are you sure), `edit_dialog.rs:226` and `:267`, `skills.rs:732` and `:783`, `library.rs:1120` and `:1853`, `chat.rs:675` and `run.rs:1594` (Merged).
4. `views/run.rs:1578` file/diff viewer is wide without tall, so its height jumps with content. Make it Lg and tall. `run.rs:1327` (dirty tree) should be Md.
5. `views/run.rs:314-317` follow-up input is the undersized one: `rows(1)` with no `max_rows`, so it never grows. It is not `bare()`, so it draws its own border and padding inside the card at `run.rs:929-940` (a border within a border, about 16px of extra padding), and its text is 15px against the chat's 16px. Change to `.bare().text_size(px(16.0)).rows(1).max_rows(8)`, wrap it in `min_h 44 / max_h 200` like `chat.rs:1828-1834`, and set the card to px 14, py 10, gap 6. Better, extract a shared `composer()` used by `chat.rs:1813`, `create_chat.rs:129,294` and `run.rs:924`.
6. `views/run.rs:939` sets the card text to 15px. The composer is 16px (`chat.rs:1832`, `chat.rs:1108`). Make it 16px.
7. `views/chat.rs:737` the prompt `rows(4)` is the same kind of "describe it" box as `edit_with_ai.rs:252` (`rows(4)`). That is fine. `views/chat_context.rs:469` `rows(18)`, `project.rs:231` `rows(24)` and `library.rs:1309` / `skills.rs:517` `rows(20)` are three different editor heights. Set one `EDITOR_ROWS = 20`.
8. `views/chat.rs:1717` the chat header uses `min_h 36`, while the topbar is 58. Either use the topbar value or document the pane header as a 36px sub-header. Use `app.rs:865` constants rather than literals.
9. Magic numbers repeat (`px(20.0)`, `px(14.0)`, `px(10.0)` paddings in `modal.rs:210-244`, `badge.rs:149-150`, `dialogs.rs:152`). Move them to `theme.rs` as `DIALOG_PAD_X`, `COMPOSER_MIN_H`, `COMPOSER_MAX_H` and similar, and reference those.
10. Check all `Modal::new` callers after the change (`dialogs.rs:675`, `skills.rs:1181`, `library.rs:1062`, `library_picker.rs:231`, `skills.rs:1680`, `edit_with_ai.rs:842`, `chat_context.rs:598`) against the size table. Pickers and the handoff view are Lg, "Add project", "Install from GitHub" and "New group" are Md.

Check: after the change, a test (or snapshot) should assert that the agent edit and skill edit dialogs produce the same width and height. Render with `cargo run -p shipyard-ui --example shot --features snapshot` if Xcode is available.
