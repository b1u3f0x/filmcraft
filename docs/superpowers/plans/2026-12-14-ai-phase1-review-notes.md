# AI phase 1 — build notes (rulings and deferred minor issues)

Copied from the build ledger when phase 1 finished (2026-12-15). Every `Ruling:` is a decision made during the build; every `minor (deferred)` is a small issue a reviewer found and left for later.

## Rulings
- Ruling: work in place on a branch, not a separate worktree — a fresh worktree needs a full rebuild (~30-40 min release, ~7 min check); in-place reuses target/ — cost if wrong: none beyond shared checkout.
- Ruling: T3 defines AiState with `tools`, `ledger`, `open_generate` only; T5 adds `budget: Budget` (loaded from `<data dir>/ai-budget.json`); T6 adds `pending: Vec<PendingJob>` — plan lists the final shape; adding fields in the owning task avoids forward references — cost if wrong: trivial.
- Ruling: T3's `factory()` returns `ProviderFactory::standard()`; T4 adds the `register("seedance", build)` line — cost if wrong: trivial.
- Ruling: T3 exposes `pub fn set_factory_for_tests(f: impl Fn() -> ProviderFactory + Send + Sync + 'static)` (doc-hidden, used before first `state()`), so T6/T8 tests can inject a fake provider; production uses `factory()` — cost if wrong: small API churn.
- Ruling: tests that set `CRAFT_AI_DIR` or touch global registries must be serialized (a shared `static Mutex` per test binary) — env vars are process-global.
- Ruling: T6 adds doc-hidden set_data_dir_for_tests(PathBuf) used by budget_path() and the unsaved-project AI Generated folder — RF1 test needs a data-dir override and set_var is forbidden — cost if wrong: small API churn
- Ruling: accept AiClient::start/Job::wait instead of AppTools::run_for — run_for drops notices and can't distinguish sent/not-sent, both required by spec (no surprise spending) — cost if wrong: must re-check consent/plan gates are not bypassed (reviewer asked)
- Ruling: accept generate.rs at 609 lines — marginal — cost: none
- Ruling: Auth/Quota/RateLimited send errors are released — the service refused and did no work, so nothing billable was performed; matches 'no surprise spending' — cost if wrong: an agent could retry a few extra times within budget
- Ruling: T8 Generate dialog, consent prompt and Make are person-only (same add_enabled_ui + release_focus pattern as setup.rs) — UI path runs as Caller::Person with no budget, and agents can never grant consent — cost if wrong: none
- Ruling: wasm compile check replaced by cargo tree --target wasm32-unknown-unknown assertion that filmcraft-web has no filmcraft-ai/craft-ai crates — wasm32 target not installed and installing toolchains wasn't asked for — cost if wrong: a wasm compile break surfaces in upstream CI

## Deferred minor issues
- Task 2: minor (deferred): register_extra calls build() on every invocation
- Task 2: minor (deferred): get_or_insert_with uses unreachable panic under allow(clippy::panic); prefer safe fallback
- Task 2: minor (deferred): pollers run before persistence early-return, not literally at end (defensible)
- Task 2: minor (deferred): cargo fmt / clippy not run on engine changes; report wrongly claimed stabilizer.rs repointed
- Task 3: minor (deferred): tests/status.rs child branch should assert CRAFT_AI_DIR set before body (inherited FILMCRAFT_AI_TEST_CHILD could hit real AI folder) — carried to T4+ as rule for new tests
- Task 3: minor (deferred): tools.rs second AiClient for ToolDesk needs comment (AiClient not Clone)
- Task 3: minor (deferred): craft-ai-native should be a workspace dependency
- Task 3: minor (deferred): tools.rs fallback _ arm maps unknown id to Animate picture
- Task 3: minor (deferred): document that first state() declares animate-picture in the shared AI store (T9 docs)
- Task 4: minor (deferred): seedance support status becomes Untested after register (treated as Supported upstream); optional declare_support
- Task 4: minor (deferred): factory timeouts ignored by seedance build (matters only for probing factory)
- Task 4: minor (deferred): refuse non-image/* Source and cap per-picture size (~10 MiB) before sending
- Task 4: minor (deferred): file: handles refused — T6 must send pictures inline
- Task 4: minor (deferred): no test that factory() builds FilmcraftSeedance for 'seedance'
- Task 5: minor (deferred): Reservation(pub Work) forgeable — make private
- Task 5: minor (deferred): fixed tmp name, no sync_all in save
- Task 5: minor (deferred): work_for charges any non-image tool as video — document
- Task 5: minor (deferred): status tests read real ai-budget.json
- Task 6: minor (deferred): ai.regenerate variations>1 can start partial takes when budget runs out — make all-or-nothing [recommended]
- Task 6: minor (deferred): inline_picture trusts extension, reads whole file before size check — magic bytes + metadata size cap [recommended]
- Task 6: minor (deferred): relative start/end paths resolved vs cwd and stored relative in sidecar
- Task 6: minor (deferred): ai.plan needs_consent uses session ledger, not saved ledger [recommended]
- Task 6: minor (deferred): file: handle in output folder assumed media-layer copy — could move/delete earlier file
- Task 6: minor (deferred): ai.generate wait:true blocks GUI thread up to 16 min via agent link — refuse wait when window attached or document CLI-only
- Task 6: minor (deferred): prompt filename keeps bidi control chars
- Task 6: minor (deferred): no test that consent file unchanged after agent run; rename branch untested
- Task 7: minor (deferred): sizing pass under different id can mis-measure when History expanded — visual check
- Task 7: minor (deferred): mem::take of SetupUi loses state on panic
- Task 7: minor (deferred): tool_label maps unknown id to Animate picture
- Task 7: minor (deferred): History Export copies prompts CSV to clipboard, triggerable by control input
- Task 7: minor (deferred): control_input_cannot_fill_or_save_a_connection Save step likely vacuous (empty key invalid anyway) — use valid custom endpoint+key
- Task 7: minor (deferred): person-opened combo popups stay enabled for control input (preset combo, history filters)
- Task 7: minor (deferred): release_focus geometric match may drop focus of overlapping widgets in other layers
- Task 7: minor (deferred): budget message misleading when person's unconfirmed digits dropped
- Task 8: minor (deferred): variations estimate shows one take only
- Task 8: minor (deferred): regenerate keeps hidden end frame
- Task 8: minor (deferred): Animate offered for tif/exr/psd etc. — unify with START_PICTURES
- Task 8: minor (deferred): blank row in progress card
- Task 8: minor (deferred): Description label read twice by accessibility
- Task 8: minor (deferred): no test that Make Variations x4 makes 4 jobs with one consent
- Task 8: minor (deferred): end picture from sidecar sent but not shown; Start from Selected keeps old end
- Task 8: minor (deferred): agent openGenerate dropped silently while dialog open (agent not told)
- Task 8: minor (deferred): drawn guard doc overstates; first-pass test not discriminating
- Task 9: minor (deferred): AI tools rows run label and reason together ('Generate pictures no model is chosen for ...') — add separator/mute reason; budget section below fold
- Task 9: minor (deferred): ai.openGenerate doc row omits newItem; idea-credit rows cite spec path not project URL
- Final: minor (deferred): plain live mcp falling back to headless doesn't wait for AI jobs (results not imported; budget safe); docs/ai.md:127 should say so
- Final: minor (deferred): same-day Reset can over-refund a later not-sent release — use a reset counter
- Final: minor (deferred): stale-lock break race between two waiters after a holder died >30 s
- Final: minor (deferred): budget lock can block GUI thread up to 10 s if another process holds it
- Final: minor (deferred): exec ai.generate wait:false blocks up to ~16 min after printing {job} (documented)
- Final: minor (deferred): picture request from agent records unsent start/end in sidecar
