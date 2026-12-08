# Test report (tester 1): AC-6, AC-8

- AC-6 pass: live PUT /api/settings: haiku -> 200; "gpt" and 5 -> 400 and the stored value stayed haiku; null -> 200 and cleared. vitest Settings.test.tsx covers the control and hint (28 tests pass with ChatModelPicker.test.tsx). `npm run test:layout` reports "Settings layout OK".
- AC-8 pass: live chat API on a scratch project: create with model opus; PATCH haiku -> 200; "bad" and 3 -> 400; GET shows model persisted; PATCH null -> 200 and effectiveModel falls back to sonnet. Create with "zzz" -> 400. Rust tests (model_is_set_cleared_and_persisted, prompt_and_model_come_from_the_system_agent_not_user_files) pass. The scratch project was deleted afterwards.

The preview app's Settings page was gated by onboarding, so I did not inspect it visually.
