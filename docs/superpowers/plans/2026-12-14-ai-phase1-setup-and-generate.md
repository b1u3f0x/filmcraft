# AI Phase 1: AI Setup and Generate — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Connect FilmCraft to the shared Craft AI layer (AI setup in Settings › AI Integrations) and add "Generate…" (picture or clip, optionally from a start picture) that lands results in an **AI Generated** bin, with an agent budget for scripted/agent use.

**Architecture:** A new crate `filmcraft-ai` wraps `craft-ai-client`'s `AppTools` with FilmCraft's own provider factory (a FilmCraft-side Seedance adapter that adds image-to-video, aspect and length), a budget, sidecar metadata and the `ai.*` commands. Three small generic hooks in `filmcraft-engine` let it register commands, keep state on the `Session` and poll jobs. UI lives in a new `crates/ui-egui/src/ai/` folder with one-line hooks into the settings page, the Project panel's New Item menu and the app frame.

**Tech Stack:** Rust 2024 (rust-version 1.95), egui 0.37 (storytold fork), craft-ai-integrations at `d94a3593adcff504eaaad9e5aee4c84fd2f07a72` (`craft-ai-client`, `craft-ai-core`, `craft-ai-features`, `craft-ai-media`, `craft-ai-egui`), serde_json, FilmCraft's engine command/job system.

**Spec:** `docs/superpowers/specs/2026-12-14-ai-drama-studio-design.md` (§5.1–5.3, §6). Phases 2–3 (Drama Studio) get their own plans after this lands.

**Deviation from spec:** `ai.generate` has no per-call `model` parameter; the model is the one chosen for the tool in AI setup (craft-ai's rule that a choice never silently falls back elsewhere makes a per-call override awkward). Can be added later through `AiClient::bind`.

## Global Constraints

- New code lives in new crates/folders; edits to upstream files are limited to the touch points named in each task (spec §3, §5.1).
- **No project-file schema change.** Generation metadata goes in sidecar files `<file>.ai.json`.
- Every craft-ai crate is pinned to `rev = "d94a3593adcff504eaaad9e5aee4c84fd2f07a72"` (the commit already in `Cargo.lock`); never mix with craft-libs' `craft-ai-core`.
- App id for craft-ai: `"filmcraft"`.
- Tool ids: `generate-image` (catalogue), `generate-video` (catalogue), `animate-picture` (new: `video.generate`, inputs `Source` + `Prompt`, optional second `Source` as end frame).
- Agent budget: person-set count of images and seconds of video; **default zero**; scripts/agents/CLI/MCP may spend only within it; agents can never grant consent.
- Keys only via the craft-ai key stores (OS keychain); never written to project, prefs or logs.
- Automated tests never touch the network or the real AI folder: set `CRAFT_AI_DIR` to a temp dir and use fake providers or a localhost scripted server.
- `filmcraft-web` (wasm) must still build and gets no AI.
- Windows must work; macOS/Linux must still build. Lints: workspace lints; no `unwrap`/`expect`/`panic` in shipped code of new crates.
- Builds are slow: run targeted `cargo test -p <crate>`; one cargo process at a time.

## Review Focus

1. **Unsaved project** (no project file yet): results go to `<data dir>/AI Generated/`, never the current working directory, and still import.
2. **A hosted result that can't be downloaded** (expired link, disk error): no broken item is imported; the job ends with a readable message and the budget is still charged (the work was done).
3. **Agent request with no consent on file, or over budget, or headless**: refused before anything is sent, budget unchanged, message says what is missing (consent, or how much budget is left).
4. **Two agent requests at once** near the budget limit: together they can't exceed it (reserve at start, release on failure/cancel before submit).
5. **Cancel mid-job**: nothing half-written is imported; partial download files are deleted.

---

### Task 1: Dependencies and a compiling `filmcraft-ai` crate

**Files:**
- Modify: `Cargo.toml` (workspace members, `[workspace.dependencies]`, `selection` list on line ~213 if it lists members)
- Create: `crates/ai/Cargo.toml`, `crates/ai/src/lib.rs`
- Modify: `crates/ui-egui/Cargo.toml` (add `craft-ai-egui`, `craft-ai-client`, `craft-ai-core`, `filmcraft-ai`, all `optional`/target-gated so the wasm build excludes them)

**Interfaces:**
- Produces: crate `filmcraft-ai` (path `crates/ai`), lib name `filmcraft_ai`, re-exporting `craft_ai_core` as `filmcraft_ai::core`.

- [ ] **Step 1:** Add workspace deps `craft-ai-client`, `craft-ai-core`, `craft-ai-features`, `craft-ai-media`, `craft-ai-egui` (`git = "https://github.com/storytold/craft-ai-integrations"`, the pinned rev). Create `filmcraft-ai` depending on the first four plus `filmcraft-engine`, `serde`, `serde_json`, `tempfile` (dev). Gate the crate's use in `ui-egui` behind `cfg(not(target_arch = "wasm32"))`.
- [ ] **Step 2:** Run `cargo check -p filmcraft-ai -p filmcraft-ui-egui`. Expected: success. If `craft-ai-egui` fails against FilmCraft's egui commit, remove it, note it in `crates/ai/README.md`, and Task 7 draws its own widgets over `craft-ai-client` (spec §3 fallback).
- [ ] **Step 3:** Run `cargo tree -p filmcraft-ai -i craft-ai-core` and confirm exactly one `craft-ai-core` (from craft-ai-integrations at the pinned rev). Run `cargo check -p filmcraft-web --target wasm32-unknown-unknown` (or the repo's web check from `docs/web.md`). Expected: both succeed.
- [ ] **Step 4:** Commit `Add filmcraft-ai crate and craft-ai dependencies`.

### Task 2: Engine hooks (extra commands, session extensions, pollers, public job helpers)

**Files:**
- Modify: `crates/engine/src/commands.rs` (registry), `crates/engine/src/lib.rs` (`Session` field, `poll_persistence`, `pub mod jobs`), `crates/engine/src/narration.rs` (move `new_job`/`spawn`/`finish`/`JobResult` to `jobs.rs`, keep `use crate::jobs::*`)
- Create: `crates/engine/src/jobs.rs`, `crates/engine/src/extension_tests.rs`

**Interfaces:**
- Produces:
  - `pub fn commands::register_extra(specs: Vec<CommandSpec>) -> Result<(), &'static str>` — must be called before the first `command_specs()`; extras are appended after `build()`; a duplicate id with a built-in returns `Err("duplicate command id")`; calling after initialisation returns `Err("command registry already built")`.
  - `pub struct Extensions` (type map `HashMap<TypeId, Box<dyn Any + Send>>`) as `Session::extensions`, with `get<T: 'static>(&self) -> Option<&T>`, `get_mut<T>(&mut self) -> Option<&mut T>`, `get_or_insert_with<T: Send + 'static>(&mut self, f: impl FnOnce() -> T) -> &mut T`.
  - `pub fn register_poller(f: fn(&mut Session))` — pollers run at the end of `Session::poll_persistence` (which both the UI frame and headless `execute` already call).
  - `pub mod jobs { pub fn new_job(s: &mut Session, label: String) -> Job; pub fn spawn(s: &mut Session, job: Job, wait: bool, name: &str, run: impl FnOnce() + Send + 'static) -> Result<u64>; pub fn finish(prog: &Progress, res: &JobResult, r: Result<String, String>, t0: Instant); pub type JobResult }` — same bodies as today's narration helpers.

- [ ] **Step 1: Write failing tests** in `extension_tests.rs`: `extra_command_runs_through_execute` (register `test.ext.echo` returning its params; `Session::default().execute("test.ext.echo", json!({"a":1}))` returns `{"a":1}`; run in its own test binary or guard with a `Once` since the registry is global), `extensions_store_typed_state` (`get_or_insert_with(|| 5u32)` then `get::<u32>() == Some(&5)`), `poller_runs_on_poll_persistence` (a poller that bumps a counter in extensions; after `poll_persistence()` the counter is 1).
- [ ] **Step 2:** Run `cargo test -p filmcraft-engine extension_tests`. Expected: FAIL (items missing).
- [ ] **Step 3:** Implement the hooks above. Keep the diff to `commands.rs`/`lib.rs` small (a static `OnceLock<Mutex<Vec<CommandSpec>>>` for extras read inside `command_specs`; a static poller list).
- [ ] **Step 4:** Run `cargo test -p filmcraft-engine extension_tests` then `cargo test -p filmcraft-engine narration`. Expected: PASS both (narration unchanged).
- [ ] **Step 5:** Commit `engine: generic hooks for extra commands, session extensions and pollers`.

### Task 3: `AiState`, FilmCraft tools and `ai.status` / `ai.tools`

**Files:**
- Create: `crates/ai/src/state.rs`, `crates/ai/src/tools.rs`, `crates/ai/src/commands.rs`; tests in `crates/ai/tests/status.rs`
- Modify: `apps/filmcraft/src/main.rs`, `apps/filmcraft-cli/src/main.rs` (one line each: `filmcraft_ai::install();` at the top of `main`, behind `cfg(not(target_arch = "wasm32"))`)

**Interfaces:**
- Consumes: Task 2 hooks.
- Produces:
  - `pub fn install()` — registers `commands()` via `register_extra` and `poll` via `register_poller`; idempotent.
  - `pub struct AiState { pub tools: AppTools, pub ledger: ConsentLedger, pub budget: Budget /* Task 5 */, pub pending: Vec<PendingJob> /* Task 6 */, pub open_generate: Option<Option<u64>> /* bin; set by ai.openGenerate, read by the UI */ }` obtained with `pub fn state(s: &mut Session) -> &mut AiState` (lazy via `extensions.get_or_insert_with`).
  - `pub fn factory() -> ProviderFactory` — `ProviderFactory::standard()` then `register("seedance", …)` with Task 4's provider.
  - `pub const TOOLS: [&str; 3] = ["generate-image", "generate-video", "animate-picture"];` and `pub fn animate_role() -> Role` (id `animate-picture`, label `"Animate picture"`, capability `video.generate`, inputs `[Source, Prompt]`), registered once with the client's `ToolDesk::register_tool`.
  - Commands: `ai.status {}` → `{"tools":[{"id","label","ready":bool,"reason":str?,"model":str?}]}`; `ai.tools {}` → same list plus `capability`.

- [ ] **Step 1: Write failing tests** (each sets `CRAFT_AI_DIR` to a `tempfile::TempDir`): `status_lists_three_tools_unavailable_without_setup` (all three ids present, `ready == false`, `reason` non-empty); `animate_picture_role_is_registered_once` (calling `state()` twice leaves one custom tool `animate-picture` in `AppTools::report()`).
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai --test status`. Expected: FAIL.
- [ ] **Step 3:** Implement `install`, `AiState`, `state`, `factory`, `animate_role`, the two commands. `AppTools::with_client(AiClient::standard(AppId::new("filmcraft")?)?.with_factory(factory()))`; ledger from `client.consent_file()` (`load_or_empty`). If the client can't be built, `ai.status` reports every tool unavailable with that reason (FilmCraft must start without AI).
- [ ] **Step 4:** Run `cargo test -p filmcraft-ai --test status`. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-ai: AI state, FilmCraft tools, ai.status`.

### Task 4: FilmCraft Seedance provider (text- and image-to-video, aspect, length)

**Files:**
- Create: `crates/ai/src/seedance.rs`, `crates/ai/tests/seedance.rs`
- Modify: `crates/ai/NOTICE` (new) crediting the craft-ai Seedance adapter it is derived from (MIT OR Apache-2.0)

**Interfaces:**
- Produces: `pub struct FilmcraftSeedance` implementing `craft_ai_core::Provider`; `pub fn build(conn: &Connection, key: Option<SecretString>) -> Result<Arc<dyn Provider>, AiError>` (registered as `"seedance"` in Task 3's `factory()`).
- Model: same id as upstream `dreamina-seedance-2-0-260128`, label `"Seedance 2.0"`; capability `video.generate` accepting `Prompt` (1, required), `Source` (0..=2: first frame, then last frame).
- Params accepted: `aspect` ∈ `"16:9" | "9:16" | "1:1"` → body `"ratio"`; `seconds` ∈ 4..=12 integer → body `"duration"`. Unknown params → `Unsupported` before sending.
- Body: `{"model":…, "content":[{"type":"text","text":prompt}, {"type":"image_url","image_url":{"url":"data:<mime>;base64,…"},"role":"first_frame"}, (… "role":"last_frame")], "ratio":…, "duration":…}` posted to `/contents/generations/tasks`; polling identical to the upstream adapter. **Verify the field names against current BytePlus ModelArk docs before the live check; adjust here only.**

- [ ] **Step 1: Write failing tests** against a localhost scripted server (`std::net::TcpListener` on `127.0.0.1:0` answering canned JSON; record request bodies): `text_only_sends_ratio_and_duration` (asserts body `ratio == "9:16"`, `duration == 5`, one content item); `start_picture_becomes_first_frame` (one `image_url` item with `role == "first_frame"` and a `data:image/png;base64,` url); `end_picture_becomes_last_frame`; `unknown_param_is_refused_before_sending` (server receives nothing, `ErrorKind::Unsupported`); plus craft-ai conformance `run_lifecycle`, `run_cancel`, `run_unknown_job`, `run_rejects`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai --test seedance`. Expected: FAIL.
- [ ] **Step 3:** Implement, starting from the upstream adapter's `submit`/`poll`/HTTP code.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ai --test seedance`. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-ai: Seedance image-to-video with aspect and length`.

### Task 5: Agent budget

**Files:**
- Create: `crates/ai/src/budget.rs`, `crates/ai/tests/budget.rs`

**Interfaces:**
- Produces:
  - `pub enum Caller { Person, Agent }`
  - `pub struct Work { pub images: u32, pub video_seconds: u32 }`
  - `pub struct Budget { pub images: u32, pub video_seconds: u32, pub used_images: u32, pub used_video_seconds: u32, pub reserved: Work, pub daily_reset: bool, pub last_reset_day: i64 }` (serde), file `<data dir>/ai-budget.json`; `Default` is all zero.
  - `Budget::load(path: &Path) -> Budget` (missing/corrupt → default), `save(&self, path) -> io::Result<()>` (atomic write).
  - `reserve(&mut self, caller: Caller, w: Work, today: i64) -> Result<Reservation, String>` — `Person` always succeeds and records nothing; `Agent` applies the daily reset when `daily_reset && today > last_reset_day`, then fails if `used + reserved + w` exceeds either limit, with the message `"over the AI budget for agents: {n} pictures and {s} s of video left (set it in Settings › AI Integrations)"`.
  - `pub struct Reservation(pub Work)` (returned by `reserve`; a `Person` reservation holds zero work).
  - `commit(&mut self, r: Reservation)` (moves reserved → used), `release(&mut self, r: Reservation)` (drops it), `reset(&mut self, today: i64)`.
  - `pub fn work_for(tool: &str, seconds: Option<u32>) -> Work` — `generate-image` → 1 image; video tools → `seconds.unwrap_or(5)` video seconds.

- [ ] **Step 1: Write failing tests:** `default_budget_refuses_agents` (zero budget, `Agent` reserve of 1 image → Err containing `"0 pictures and 0 s of video left"`); `person_is_never_limited`; `reservations_count_against_the_limit` (limit 1 image: first reserve OK, second Err until the first is released); `commit_moves_to_used`; `daily_reset_clears_used_on_a_new_day`; `corrupt_file_loads_default`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai --test budget`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ai --test budget`. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-ai: agent budget`.

### Task 6: Generate jobs, import into the AI Generated bin, sidecars, `ai.*` commands

**Files:**
- Create: `crates/ai/src/generate.rs`, `crates/ai/src/sidecar.rs`, `crates/ai/tests/generate.rs` (uses a fake provider registered under a test service name through a test-only `factory_with(extra)` hook)

**Interfaces:**
- Consumes: Tasks 2–5.
- Produces:
  - `pub enum Kind { Picture, Clip }`; `pub struct GenerateRequest { pub kind: Kind, pub prompt: String, pub start: Option<PathBuf>, pub end: Option<PathBuf>, pub aspect: String /* "16:9"|"9:16"|"1:1" */, pub seconds: Option<u32>, pub bin: Option<u64>, pub regenerate_of: Option<u64> }`
  - `pub struct PendingJob { pub job: u64, pub request: GenerateRequest, pub tool: String, pub reservation: Reservation, pub outputs: Arc<Mutex<Option<Result<Vec<PathBuf>, String>>>> }` — kept in `AiState::pending` until `poll` imports it.
  - Tool choice: `Picture` → `generate-image`; `Clip` with `start` → `animate-picture`; `Clip` without → `generate-video`.
  - `pub fn plan(s: &mut Session, req: &GenerateRequest) -> Result<PlanView, String>` where `PlanView { pub tool: String, pub service: String, pub model: String, pub disclosure: Disclosure, pub estimate: Option<CostEstimate>, pub needs_consent: bool, pub work: Work }` (sends nothing).
  - `pub fn start(s: &mut Session, req: GenerateRequest, caller: Caller, ledger_for_job: Option<ConsentLedger>) -> Result<u64 /* engine job id */, String>`: `Agent` requires consent already in the saved ledger (else `"FilmCraft needs your OK in the window before agents can use {service}"`) and a budget reservation; `Person` passes the ledger returned by the consent prompt. Runs `AppTools::run_for(plan, ledger, 15 min)` on an engine job thread (`jobs::spawn`, label `"Generating picture"`/`"Generating clip"`).
  - Output folder: `<project dir>/AI Generated/` when the project has a path, else `<data dir>/AI Generated/`; files named `<first 40 chars of prompt, filename-safe> <n>.<ext>`; hosted links copied with `craft_ai_media::PersistingProvider` into that folder; a partial file is deleted on failure/cancel.
  - `pub fn poll(s: &mut Session)` (the registered poller): for each finished job, imports outputs with `s.execute("file.import", {"paths":[…], "bin": <AI Generated bin id>})` (creating bin **AI Generated** under the root with `file.newBin` when missing, or using `req.bin`), writes the sidecar, commits or releases the budget reservation, and records `{job, items:[…]}` for `ai.jobs`.
  - Sidecar `<file>.ai.json`: `{"version":1,"tool","service","model","prompt","start":path?,"end":path?,"aspect","seconds":n?,"created":unix_seconds}`; `pub fn read_sidecar(media: &Path) -> Option<Sidecar>`.
  - Commands (all `Caller::Agent`): `ai.generate {"kind":"picture|clip","prompt":str,"start":path?,"end":path?,"aspect":"16:9|9:16|1:1"?="9:16","seconds":4..12?=5,"bin":binId?,"wait":bool=false}` → `{"job":id}` (with `wait`, `{"job","items":[id]}`); `ai.plan {same}` → PlanView as JSON; `ai.jobs {}`; `ai.cancel {"job":id}`; `ai.regenerate {"item":id,"variations":1..4?=1}` (reads the item's sidecar); `ai.openGenerate {"bin":binId?}` sets `AiState::open_generate` (no AI call, used by the menu).

- [ ] **Step 1: Write failing tests** (fake provider returns a 1×1 PNG or a tiny MP4 fixture; `CRAFT_AI_DIR` temp; project saved to a temp dir): `person_generate_imports_into_ai_generated_bin` (bin exists, one item, file under `<tmp>/AI Generated/`); `sidecar_records_prompt_and_tool`; `unsaved_project_writes_to_data_dir_not_cwd` (set data dir override to temp; cwd unchanged) — Review Focus 1; `failed_download_imports_nothing_and_charges_budget` — RF 2; `agent_without_consent_is_refused_and_nothing_sent` (fake provider's submit counter stays 0; budget unchanged) — RF 3; `agent_over_budget_is_refused_with_amount_left`; `two_agent_jobs_cannot_exceed_budget` (limit 1 image; two `ai.generate` back-to-back → second refused) — RF 4; `cancel_imports_nothing_and_removes_partial_file` — RF 5; `regenerate_reuses_sidecar_prompt`; `clip_with_start_uses_animate_picture`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai --test generate`. Expected: FAIL.
- [ ] **Step 3:** Implement `generate.rs`, `sidecar.rs`, the commands.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ai`. Expected: PASS (all filmcraft-ai tests).
- [ ] **Step 5:** Run `filmcraft-cli commands ai.` against a debug build. Expected: the seven `ai.*` commands listed.
- [ ] **Step 6:** Commit `filmcraft-ai: Generate jobs, AI Generated bin, sidecars and ai.* commands`.

### Task 7: AI setup section in Settings › AI Integrations

**Files:**
- Create: `crates/ui-egui/src/ai/mod.rs`, `crates/ui-egui/src/ai/setup.rs`; test `crates/ui-egui/tests/it/ai_setup_ui.rs` (follow `tests/it/settings_ui.rs`)
- Modify: `crates/ui-egui/src/panels/settings.rs` — in the desktop `agents_page` (line ~924), after the existing agent controls, one call `changed |= crate::ai::setup::show(self, ui);`; `crates/ui-egui/src/lib.rs` (`mod ai;`)

**Interfaces:**
- Consumes: `filmcraft_ai::{state, Budget, TOOLS}`; `craft_ai_egui::{ConnectionPanel, model_picker, history_view}`.
- Produces: `pub(crate) fn show(page: &mut SettingsPage, ui: &mut Ui) -> bool`.
- Layout, top to bottom under a heading **"AI services"**: connections (`ConnectionPanel`), then **"AI tools"** (one row per id in `TOOLS`: label, chosen model or the `RoleStatus` reason, a "Choose…" button opening `model_picker` for that role), then **"Agent budget"** (two number fields "Pictures" and "Seconds of video", "Used: X pictures, Y s", a "Reset budget" button, a "Reset every day" checkbox; changes saved to `ai-budget.json` immediately), then **"History"** (collapsed `history_view`). Automation keys: `settings.ai.connections`, `settings.ai.tool.<id>`, `settings.ai.budget.images`, `settings.ai.budget.videoSeconds`, `settings.ai.budget.reset`.

- [ ] **Step 1: Write failing UI tests:** `ai_section_lists_three_tools` (keys `settings.ai.tool.generate-image`, `…generate-video`, `…animate-picture` present on the AI Integrations page); `budget_fields_save_to_file` (set Pictures to 20 via the automation key; `Budget::load` reads 20); `budget_defaults_to_zero`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ui-egui --test it ai_setup_ui`. Expected: FAIL.
- [ ] **Step 3:** Implement. Use the theme's colours (no hard-coded colours), FilmCraft's `tl!` for new strings.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ui-egui --test it ai_setup_ui` and `… settings_ui`. Expected: PASS both.
- [ ] **Step 5:** Commit `ui: AI setup in Settings › AI Integrations`.

### Task 8: Generate dialog, menu entries, consent and progress

**Files:**
- Create: `crates/ui-egui/src/ai/generate.rs`; test `crates/ui-egui/tests/it/ai_generate_ui.rs`
- Modify: `crates/ui-egui/src/panels/project.rs` — append `("Generate…", "ai.openGenerate")` to `NEW_ITEMS`; `crates/ui-egui/src/panels/project_views.rs` — for an item that has a sidecar add context rows **Regenerate** (`ai.regenerate`), **Make Variations** (`ai.regenerate` with `variations: 4`), and for any still image item **Animate…** (`ai.openGenerate` + prefilled start); `crates/ui-egui/src/app.rs` — one call per frame `crate::ai::frame(self, ctx);`

**Interfaces:**
- Consumes: Task 6 `plan`/`start`/`GenerateRequest`/`PlanView`; `craft_ai_egui::{consent_prompt_with_terms, job_progress}`.
- Produces: `pub(crate) fn frame(app: &mut FilmcraftApp, ctx: &egui::Context)` — opens the dialog when `AiState::open_generate` is set, draws it, the consent prompt and progress.
- Dialog fields exactly as the spec's sketch (§5.3): Picture/Clip, Description, Start from (none / selected project image / file…), Shape (16:9, 9:16 default, 1:1), Length (4–12 s, clips only), model line from `PlanView`, estimate line (`cost_text` or nothing when `None`), **Cancel** / **Make**. **Make** calls `plan`; if `needs_consent`, shows the consent prompt with the four terms, saving the ledger only when `term.remembers()`; then `start(…, Caller::Person, Some(ledger))`. Unavailable tools show the `RoleStatus` reason and a "Set up AI…" button that opens Settings › AI Integrations.

- [ ] **Step 1: Write failing UI tests** (fake provider via `CRAFT_AI_DIR` store + test factory): `new_item_menu_has_generate`; `generate_dialog_defaults_to_9_16`; `make_with_consent_imports_item` (agree "this time"; after polling, the **AI Generated** bin has one item); `this_time_consent_is_not_saved` (consent file unchanged); `unavailable_tool_shows_reason_and_setup_button`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ui-egui --test it ai_generate_ui`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ui-egui --test it ai_generate_ui`. Expected: PASS.
- [ ] **Step 5:** Commit `ui: Generate dialog, Regenerate/Animate menu entries`.

### Task 9: Docs, attribution, full check and live-check guide

**Files:**
- Create: `docs/ai.md` (what the AI setup and Generate do, agent budget, where files go, sidecar format), `docs/ai-live-checks.md` (table: provider, date, result, notes; one empty row per provider: OpenAI, BFL, Gemini/Vertex, Seedance, ArtCraft Omni)
- Modify: `ATTRIBUTION.md` (craft-ai-integrations; the Seedance adapter derivation; idea credits to AIDrama Studio and Open-AI-Micro-Drama-Generator per spec §9), `docs/gaps.md` G12 "Have:" line (Generate picture/clip via BYO keys)

- [ ] **Step 1:** Write the docs above.
- [ ] **Step 2:** Run `cargo test -p filmcraft-engine -p filmcraft-ai -p filmcraft-ui-egui` and `cargo clippy -p filmcraft-ai --all-targets -- -D warnings`. Expected: PASS, no warnings.
- [ ] **Step 3:** Build release (`cargo build --release -p filmcraft -p filmcraft-cli`) and launch with `tools/Start-FilmCraft.ps1`. Through `filmcraft-cli mcp`, run `ai.status` and confirm three tools are listed. Take a screenshot of Settings › AI Integrations with `ui_screenshot`.
- [ ] **Step 4:** Commit `docs: AI setup and Generate`.
- [ ] **Step 5 (owner, manual):** with their own Seedance key, generate one 9:16 clip from text and one from a start picture; record results in `docs/ai-live-checks.md`.
