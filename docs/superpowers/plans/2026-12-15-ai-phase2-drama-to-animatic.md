# AI Phase 2: Drama Studio to the Animatic — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Drama Studio stages 1–7: idea or script → story → episodes → cast → reference pictures → shot list → spoken lines → an animatic sequence (stills, voices, captions, markers) that can be watched and fixed before any video spend.

**Architecture:** A new crate `filmcraft-drama` holds the series data (a sidecar folder beside the project), the prompt templates, the stage pipeline and the `drama.*` commands, registered through phase 1's engine hooks. Text comes from a new **Write** tool (`text.complete`) added to `filmcraft-ai`; reference pictures use phase 1's Generate with an output folder; voices use FilmCraft's local narration; the animatic is built only from existing engine commands run through `Session::execute`. The UI is a new dockable **Drama Studio** panel in `crates/ui-egui/src/ai/drama/`.

**Tech Stack:** Rust 2024 (rust-version 1.95), egui 0.37 (storytold fork), craft-ai-integrations at `d94a3593adcff504eaaad9e5aee4c84fd2f07a72`, `filmcraft-ai` (phase 1), `filmcraft-engine` (commands, jobs, narration), serde_json.

**Spec:** `docs/superpowers/specs/2026-12-14-ai-drama-studio-design.md` (§5.1, §5.2 Write tool, §5.4 stages 1–7, §6, §9). Phase 1 plan and its build notes: `docs/superpowers/plans/2026-12-14-ai-phase1-setup-and-generate.md`, `…-ai-phase1-review-notes.md`. Phase 3 (keyframes, clips, finish) gets its own plan.

**Decisions this plan makes (spec §8 leaves them to the builder):**
- **Approvals are the person's.** `drama.approve` refuses agents (all `drama.*` commands run as `Caller::Agent`), with "Approving is yours: press Approve in Drama Studio". The panel's Approve buttons approve as the person. Agents may run any stage whose previous stage is approved. (Spec: "the person approves story, cast and keyframes"; anti-goal: no unattended content farm.)
- **A series needs a saved project** (`drama.new` refuses with "Save the project first"), so its folder never has to move.
- **Write asks for JSON in the prompt text, not through `response_format`**, so local models without structured output work; FilmCraft parses and validates the reply (spec: retry once, then show the raw text).
- **Text is not budgeted** (spec: "Text generation is not capped"), but an agent still needs the person's saved consent for the Write tool's service, exactly as Generate does.
- **Stage 4 reference pictures count toward the per-run image cap** (default 40) as well as the agent budget for agents.
- **Animatic pictures**: the shot's location plate if chosen, else the first character's chosen reference, else a black video item; one sequence marker per shot carrying its action text.

## Global Constraints

- Everything from phase 1's Global Constraints still binds (new crates/folders only, no project-schema change, pinned craft-ai rev, keys only in key stores, no network or real AI folder in tests, `filmcraft-web` gets no AI, Windows works and macOS/Linux build, no `unwrap`/`expect`/`panic` in shipped code of new crates, one cargo process at a time).
- Drama storage: `<project folder>/<project name>.drama/series.json` (`"version": 1`) plus folders `characters/`, `locations/`, `voices/` (and later `keyframes/`, `clips/`) of plain media files. Atomic writes (temp file + rename).
- Drama media goes into a project bin **Drama**, with one sub-bin per episode named `Episode <n>`.
- Series defaults: format `9:16` (sequence 1080×1920), target episode length 90 s (allowed 30–180), cliffhanger on, language `en` (any other language is refused: "Only English voices for now").
- Per-run work cap (editable in the panel, saved in `series.json`): 40 images, 120 s of video.
- Upstream touch points allowed in this phase: `Cargo.toml` (member + dependency), `apps/filmcraft/src/main.rs` and `apps/filmcraft-cli/src/main.rs` (one `filmcraft_drama::install()` line each, wasm-gated), `crates/ui-egui/src/dock.rs` / `panels.rs` / `app/window.rs` (the new `PanelKind::DramaStudio`, a few lines each). Nothing else upstream.
- Prompt templates are written fresh in `crates/drama/prompts/`; nothing is copied from AIDrama Studio or Open-AI-Micro-Drama-Generator (ideas only, already credited in `ATTRIBUTION.md`).
- Re-running the shot list, voices or animatic never changes an existing sequence: the animatic is always a new sequence `<Episode title> v<n>`.

## Review Focus

1. **A model reply that isn't the JSON asked for** (prose, code fences, missing fields, wrong types): retried once; on a second failure the stage ends with an error that includes the raw reply, and nothing in `series.json` changes.
2. **The project is closed or another opened while a drama job runs**: the result is saved into the series it was started for (by its folder path) and never applied to the series of the project now open.
3. **Editing an earlier stage after later ones ran** (e.g. changing the shot list after voices): later stages are marked stale (not approved) and their old results are kept until re-run; existing sequences are untouched.
4. **Awkward dialogue text** (quotes, emoji, an empty line, a 500-character line, a name with `/` or `:`): empty lines get no voice or caption, captions carry the exact text, file names are made safe.
5. **Missing pictures at animatic time** (no plate, no reference chosen): the shot uses the next fallback (reference, then black video) and the animatic still builds.

---

### Task 1: `filmcraft-drama` crate, data model and storage

**Files:**
- Modify: `Cargo.toml` (member `crates/drama`, workspace dependency `filmcraft-drama`, the `selection` list)
- Create: `crates/drama/Cargo.toml`, `crates/drama/src/lib.rs`, `crates/drama/src/model.rs`, `crates/drama/src/store.rs`, `crates/drama/tests/store.rs`

**Interfaces:**
- Produces (in `filmcraft_drama::model`, all `Serialize + Deserialize + Clone + Debug + PartialEq`, `#[serde(default)]` on optional parts):
  - `Series { version: u32, title, logline, style, language, format: String /* "9:16" */, target_seconds: u32, cliffhanger: bool, source: Source, episodes: Vec<Episode>, characters: Vec<Character>, locations: Vec<Location>, props: Vec<Prop>, stages: Vec<StageState>, cap: Cap, lip_sync_friendly: bool /* default true */ }`
  - `Source { idea: String, script: String, outline: String }`
  - `Character { id: String, name, aliases: Vec<String>, intro, relationships: Vec<Relation{to: String, calls: String}>, fixed_look: String, outfits: Vec<Outfit>, voice: Voice }`; `Outfit { name, look, reason, reference: Pick }`; `Voice { voice: String, pitch: String, pace: f32 }`
  - `Location { id, name, description, plate: Pick }`, `Prop { id, name, description }`
  - `Pick { candidates: Vec<PathBuf> /* relative to the .drama folder */, chosen: Option<usize>, history: Vec<Option<usize>> }`
  - `Episode { number: u32, title, summary, hook, text, scenes: Vec<Scene>, sequences: Vec<u64> }`, `Scene { number, title, location: String, shots: Vec<Shot> }`
  - `Shot { number, shot_type, camera, location: String, cast: Vec<ShotCast{character: String, outfit: String, acting: String}>, action, look_notes, lines: Vec<Line>, seconds: f32, continues: bool }`, `Line { speaker: String, text, emotion, voice_file: Option<PathBuf>, voice_seconds: Option<f32> }`
  - `Stage` enum `Story, Episodes, Cast, References, ShotList, Voices, Animatic` (phase 3 adds more; serialise as lowercase names); `StageState { stage: Stage, status: Status /* NotStarted|Running|Ready|Approved|Stale|Failed */, message: String }`; `Cap { images: u32 /*40*/, video_seconds: u32 /*120*/, used_images: u32, used_video_seconds: u32 }`
- Produces (in `filmcraft_drama::store`): `pub fn folder_for(project_file: &Path) -> PathBuf` (`<dir>/<stem>.drama`), `pub fn load(folder: &Path) -> Result<Series, String>`, `pub fn save(folder: &Path, s: &Series) -> Result<(), String>` (creates the sub-folders, atomic write), `pub const VERSION: u32 = 1`, `pub fn safe_name(s: &str) -> String`.

- [ ] **Step 1: Write failing tests** in `tests/store.rs`: `new_series_has_spec_defaults` (`Series::new("T")` → format `"9:16"`, `target_seconds == 90`, `cliffhanger`, language `"en"`, cap 40/120, `lip_sync_friendly`, seven `StageState`s all `NotStarted`); `save_then_load_is_equal` (temp dir; folders `characters`, `locations`, `voices` exist after save); `a_newer_version_is_refused` (`"version": 2` → `Err` containing `"newer FilmCraft"`); `a_crash_mid_save_leaves_the_old_file` (a stray `series.json.tmp` next to a good file → `load` returns the good file); `safe_name_strips_path_characters` (`safe_name("a/b:c*?") == "a_b_c__"`, `safe_name("") == "untitled"`).
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test store`. Expected: FAIL (crate items missing).
- [ ] **Step 3:** Implement the model and store above. `Series::new(title: &str) -> Series`. No dependency on `filmcraft-ai` yet.
- [ ] **Step 4:** Run `cargo test -p filmcraft-drama --test store`. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: series model and sidecar storage`.

### Task 2: The Write tool and text jobs in `filmcraft-ai`

**Files:**
- Modify: `crates/ai/src/tools.rs` (tool `write`), `crates/ai/src/lib.rs` (exports), `crates/ai/src/commands.rs` (`ai.status` lists 4 tools; no new command)
- Create: `crates/ai/src/write.rs`, `crates/ai/tests/write.rs`

**Interfaces:**
- Consumes: phase 1 `AiState`, `saved_ledger`, `current_factory`, `jobs::{new_job, spawn}`, `Caller`.
- Produces:
  - `pub const WRITE: &str = "write"`; `TOOLS` becomes `["generate-image", "generate-video", "animate-picture", "write"]`; `pub fn write_role() -> Result<Role, String>` (label "Write", capability `text.complete`, inputs `[Prompt]`), declared in the shared store the same way `ensure_animate` does.
  - `pub fn write::start(s: &mut Session, prompt: String, caller: Caller) -> Result<u64, String>` — plans the `write` tool, applies the same consent rules as `generate::start` (agents: saved consent only, else "FilmCraft needs your OK in the window before agents can use <service>"), charges no budget, runs on a job thread (label "Writing…", cancellable), collects `Event::TextDelta` text in order, or the `application/json` inline output as text.
  - `pub fn write::take(s: &mut Session, job: u64) -> Option<Result<String, String>>` — the finished text once, then `None`.

- [ ] **Step 1: Write failing tests** in `tests/write.rs` (sandboxed child process with `CRAFT_AI_DIR`, as phase 1 tests do; a fake provider registered through `set_factory_for_tests` that answers `text.complete` with scripted `TextDelta`s): `write_returns_the_text_in_order` (deltas `"Hel"`,`"lo"` → `take` gives `Ok("Hello")`, a second `take` gives `None`); `an_agent_without_consent_is_refused_and_nothing_is_sent` (fake counts calls: 0); `write_charges_no_budget` (budget file unchanged); `a_json_output_is_returned_as_its_text`; `status_lists_four_tools` (`ai.status` has `write`, not ready, "no model is chosen").
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai --test write`. Expected: FAIL.
- [ ] **Step 3:** Implement `write.rs` reusing phase 1's run/cancel pattern (no download, no import, no sidecar); keep finished results in a `HashMap<u64, Result<String,String>>` in `AiState`.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ai`. Expected: all pass (phase 1's 54 plus the new ones).
- [ ] **Step 5:** Commit `filmcraft-ai: the Write tool and text jobs`.

### Task 3: Generate into a chosen folder, and finished-job results

**Files:**
- Modify: `crates/ai/src/generate.rs`, `crates/ai/src/state.rs`; Test: `crates/ai/tests/generate.rs`

**Interfaces:**
- Produces:
  - `GenerateRequest.dir: Option<PathBuf>` (`#[serde(default)]`): when set, results are saved there instead of `output_dir(s)` (created if missing; must be absolute after `with_absolute_paths`).
  - `pub fn generate::finished(s: &mut Session, job: u64) -> Option<Result<Vec<(PathBuf, u64)>, String>>` — once a job has settled: the saved files with their imported item ids, or the error; returned once.

- [ ] **Step 1: Write failing tests**: `a_request_with_dir_saves_there` (fake image provider; file lands in the given temp dir, sidecar beside it, still imported into the asked bin); `finished_reports_files_and_items_once`; `finished_reports_the_error` (fake provider fails → `Some(Err(_))`).
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai --test generate`. Expected: FAIL.
- [ ] **Step 3:** Implement; record outcomes in `settle` (keep the last 64).
- [ ] **Step 4:** Run `cargo test -p filmcraft-ai`. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-ai: generate into a folder and report finished jobs`.

### Task 4: Prompts and reply parsing

**Files:**
- Create: `crates/drama/prompts/{story,episodes,cast,shots,camera,acting}.txt`, `crates/drama/src/prompts.rs`, `crates/drama/tests/prompts.rs`

**Interfaces:**
- Produces: `pub fn prompts::render(name: &str, vars: &[(&str, &str)]) -> Result<String, String>` (templates embedded with `include_str!`; `{{var}}` placeholders; an unknown name or an unfilled placeholder is an error); `pub fn prompts::parse<T: DeserializeOwned>(reply: &str) -> Result<T, String>` (accepts bare JSON or one fenced ```` ```json ```` block or the first `{…}`/`[…]` span; the error includes the first 2000 characters of the reply); reply shapes `StoryReply { title, logline, style, outline }`, `EpisodesReply { episodes: Vec<{title, summary, hook, text}> }`, `CastReply { characters: Vec<…>, locations: Vec<…>, props: Vec<…> }`, `ShotsReply { shots: Vec<…> }`, `CameraReply { shots: Vec<{number, shot_type, camera, look_notes}> }`, `ActingReply { shots: Vec<{number, acting: Vec<{character, notes}>}> }`.

- [ ] **Step 1: Write failing tests**: `render_fills_every_placeholder`; `render_refuses_a_missing_value`; `parse_accepts_fenced_and_bare_json`; `parse_error_shows_the_raw_reply`; `every_template_asks_for_json_and_names_its_shape` (each file contains `JSON` and every field of its reply type); `shots_template_prefers_non_mouth_framings_when_asked` (`render("shots", …"lip_sync_friendly"="yes"…)` contains "over-the-shoulder").
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test prompts`. Expected: FAIL.
- [ ] **Step 3:** Write the six templates fresh (English; ask for balanced episodes ending on a hook; fixed look vs outfits; dialogue with speaker, text, emotion; durations in seconds) and implement `render`/`parse`.
- [ ] **Step 4:** Run the test. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: prompt templates and reply parsing`.

### Task 5: Drama state, stage gates and the basic commands

**Files:**
- Create: `crates/drama/src/state.rs`, `crates/drama/src/commands.rs`, `crates/drama/tests/commands.rs`
- Modify: `crates/drama/src/lib.rs` (`install()`), `apps/filmcraft/src/main.rs`, `apps/filmcraft-cli/src/main.rs` (one wasm-gated line each, after `filmcraft_ai::install()`)

**Interfaces:**
- Produces:
  - `pub fn install()` (Once; `register_extra(commands())`, `register_poller(poll)`); `pub struct DramaState { folder: Option<PathBuf>, series: Option<Series>, epoch: u64, pending: Vec<PendingStage> }` in `Session::extensions`; `pub fn state(s) -> &mut DramaState`; `pub struct PendingStage { job: u64, stage: Stage, folder: PathBuf, attempt: u8 }` (filled from Task 6 on).
  - `pub fn can_run(series: &Series, stage: Stage) -> Result<(), String>` — `Err("Approve <previous stage> first")` unless the stage before it is `Approved` (Story has none). Every stage command calls it first.
  - `pub fn approve(s: &mut Session, stage: Stage, caller: Caller) -> Result<(), String>` — the panel calls it with `Caller::Person`; agents are refused (see Decisions); only a `Ready` stage can be approved.
  - `pub fn mark_changed(series: &mut Series, stage: Stage)` — every later stage that was `Ready`/`Approved` becomes `Stale`.
  - Commands (all unjournaled, params in the spec's style): `drama.new {"title":str,"idea":str?,"script":str?}` (needs a saved project; writes the folder; opens it), `drama.open {}` (loads the folder beside the current project file, if any), `drama.inspect {"part":"series|stages|episode"?,"episode":int?}`, `drama.set {"path":"/json/pointer","value":any}` (edits `series.json` through a JSON pointer; refuses `/version` and `/stages`; calls `mark_changed` for the stage that owns the path), `drama.approve {"stage":name}`.

- [ ] **Step 1: Write failing tests** (sandboxed like phase 1; a saved temp project): `new_refuses_an_unsaved_project`; `new_writes_the_folder_beside_the_project`; `can_run_needs_the_previous_stage_approved` (`can_run(&new_series, Stage::Episodes)` → `Err` naming "Story"; `Ok` for `Stage::Story`; `Ok` for Episodes once Story is `Approved`); `agents_cannot_approve`; `person_approval_opens_the_next_stage`; `set_edits_a_field_and_marks_later_stages_stale`; `set_refuses_version_and_stages`; `opening_another_project_drops_the_open_series` (epoch changes → `drama.inspect` says no series open).
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test commands`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the test, then `cargo test -p filmcraft-cli`. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: series state, stage gates and drama.new/open/inspect/set/approve`.

### Task 6: Stages 1–3 (Story, Episodes, Cast)

**Files:**
- Create: `crates/drama/src/stages/{mod.rs,story.rs,episodes.rs,cast.rs}`, `crates/drama/tests/text_stages.rs`; Modify: `commands.rs`, `lib.rs` (poller)

**Interfaces:**
- Consumes: `filmcraft_ai::write::{start, take}`, `prompts::{render, parse}`, Task 5 gates.
- Produces: commands (each calls `can_run` first) `drama.story {"idea":str?,"script":str?,"wait":bool=false}` (a pasted script is stored as the outline without a model call; an idea goes through `story`), `drama.splitEpisodes {"wait":bool=false}`, `drama.extractCast {"wait":bool=false}`. Each sets its stage `Running`, starts a Write job, and on completion (poller) parses, retries once with the parse error appended to the prompt, then saves the result and sets `Ready` or `Failed` with the message. Results are written to the `PendingStage.folder`'s `series.json`, even if another project is open now.
- Episode split rule (checked after parsing, a failure counts as a bad reply): every episode's `text` is non-empty and episodes together are between 0.5× and 2× of `target_seconds × episodes` at 2.5 words per second; with `cliffhanger` on, every episode but the last has a non-empty `hook`.
- Cast: character ids are `safe_name(name)` made unique; each character gets a default `Voice` (first natural voice if downloaded, else the first built-in voice) and at least one outfit `"default"`.

- [ ] **Step 1: Write failing tests** with a fake `text.complete` provider scripted per prompt name: `a_pasted_script_needs_no_model`; `an_idea_becomes_an_outline`; `a_bad_reply_is_retried_once_then_fails_with_the_raw_text` (two bad replies → `Failed`, message contains the raw text, `series.json` unchanged); `episodes_are_saved_with_hooks`; `cast_ids_are_unique_and_safe` (two "Mia" → `mia`, `mia-2`); `a_result_goes_to_the_series_it_was_started_for` (open another saved project mid-job; the first folder's `series.json` gets the result, the second's has none); `wait_true_returns_the_result`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test text_stages`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the test. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: story, episodes and cast stages`.

### Task 7: Stage 4 (References) and the personal library

**Files:**
- Create: `crates/drama/src/stages/references.rs`, `crates/drama/src/library.rs`, `crates/drama/tests/references.rs`; Modify: `commands.rs`

**Interfaces:**
- Consumes: `GenerateRequest { kind: Picture, prompt, aspect: "9:16" for characters / series format for plates, dir: Some(<folder>/characters/<id> | <folder>/locations), bin: <Drama bin> }`, `generate::start`, `generate::finished`, `Caller`.
- Produces: `drama.references {"what":"all|character|location"="all","id":str?,"candidates":int=2,"wait":bool=false}` — one picture per candidate per outfit (prompt: fixed look + outfit look + series style; plain background, full body) and per location plate; refused before sending anything when `cap.used_images + n > cap.images` ("This run would make <n> pictures; <left> left in this series' cap"); `cap.used_images` grows as work is charged. `drama.pick {"character":str?,"outfit":str?,"location":str?,"candidate":int|null}` sets `chosen`, pushing the old value to `history`; `drama.undoPick {…same keys…}` pops it.
- Library (`<data dir>/Drama Library/library.json` + copied pictures): `drama.library {"action":"list|saveCharacter|saveLocation|use","id":str?}` — `use` copies an entry into the open series with its chosen picture.

- [ ] **Step 1: Write failing tests** (fake image provider): `references_make_candidates_per_outfit_and_plate`; `over_the_cap_nothing_is_sent`; `pick_and_undo_restore_the_previous_choice`; `an_agent_over_budget_is_refused` (phase 1 budget at zero); `library_round_trip_between_two_series`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test references`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the test. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: reference pictures, picks and the library`.

### Task 8: Stage 5 (Shot list)

**Files:**
- Create: `crates/drama/src/stages/shots.rs`, `crates/drama/tests/shots.rs`; Modify: `commands.rs`

**Interfaces:**
- Produces: `drama.shotList {"episode":int,"wait":bool=false}` — three Write passes per episode in order (`shots` → `camera` → `acting`), each result merged into the episode's scenes and shots by shot number; a later pass that names an unknown shot number counts as a bad reply. Every shot's `location` and `cast[].character`/`outfit` must name existing ids (unknown names fail the reply). `seconds` defaults to 3.0 when the model gives none or a value outside 1–15.

- [ ] **Step 1: Write failing tests**: `three_passes_build_the_shot_list`; `an_unknown_character_fails_the_reply`; `camera_pass_for_a_missing_shot_fails`; `lip_sync_friendly_is_passed_to_the_template`; `rerunning_marks_voices_and_animatic_stale`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test shots`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the test. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: shot list stage`.

### Task 9: Stage 6 (Voices)

**Files:**
- Create: `crates/drama/src/stages/voices.rs`, `crates/drama/tests/voices.rs`; Modify: `commands.rs`

**Interfaces:**
- Consumes: engine `tts.preview {"text","voice","pitch","pace","path"}` through `Session::execute` (writes a WAV without changing the project), `tts.voices`, `tts.downloadVoices`, `filmcraft_engine::narration::natural_voices_available()`.
- Produces: `drama.voices {"episode":int,"download":bool=false,"wait":bool=false}` — for each non-empty line, writes `voices/e<ep>-s<scene>-sh<shot>-l<n>.wav` with the speaker's voice and stores `voice_file` and `voice_seconds` (from the WAV header); then each shot's `seconds = max(seconds, sum(voice_seconds) + 0.3 × lines + 0.5)`. Runs as one engine job (progress per line, cancellable; a cancel keeps finished lines). When natural voices are missing the result says so and recommends `download: true` (which runs `tts.downloadVoices` first, 336 MB). Emotion is kept, not spoken.

- [ ] **Step 1: Write failing tests** (built-in voices only; never download): `each_line_gets_a_voice_file_and_length`; `empty_lines_get_no_voice`; `a_long_line_lengthens_its_shot`; `odd_text_makes_safe_files` (quotes, emoji, 500 characters); `missing_natural_voices_are_reported_not_downloaded`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test voices`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the test. Expected: PASS.
- [ ] **Step 5:** Commit `filmcraft-drama: voices stage with local narration`.

### Task 10: Stage 7 (Animatic) and the golden fixture

**Files:**
- Create: `crates/drama/src/stages/animatic.rs`, `crates/drama/tests/animatic.rs`, `crates/drama/tests/fixtures/two_scenes/` (script + scripted model replies)

**Interfaces:**
- Consumes: existing commands through `Session::execute` only: `file.newBin`, `file.import`, `file.newSequence` (1080×1920 for 9:16, 1920×1080 for 16:9, 1080×1080 for 1:1; 30 fps), `file.newBlackVideo`, `timeline.place`, `captions.newTrack`, `captions.add`, `markers.add`. Read each command's parameters with `filmcraft-cli commands <id>` before use.
- Produces: `drama.animatic {"episode":int}` — imports the episode's pictures and voice files into **Drama › Episode <n>**, creates sequence `<Episode title> v<n>` (n = 1 + existing versions), places one picture per shot on V1 for the shot's `seconds` (picture fallback order in Decisions), each line's voice on A1 starting 0.25 s into its shot and following the previous line, one caption per line with the exact text and the voice's times, one marker per shot (name `Shot <scene>.<shot>`, comment = action), and records the sequence id in `episode.sequences`. Never edits an existing sequence.

- [ ] **Step 1: Write failing tests**: `golden_two_scene_animatic` (fixture: two scenes, 5 shots, 6 lines, one empty → assert V1 clip count 5 and order, A1 clip count 5, caption texts and start/end ticks equal the voice times, marker names, sequence size 1080×1920); `rerun_makes_v2_and_keeps_v1` (edit v1 by trimming a clip; rerun; v1 unchanged, v2 exists); `missing_pictures_fall_back` (no plate, no reference → black video item used).
- [ ] **Step 2:** Run `cargo test -p filmcraft-drama --test animatic`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test -p filmcraft-drama`. Expected: PASS (all drama tests).
- [ ] **Step 5:** Commit `filmcraft-drama: animatic assembly and golden fixture`.

### Task 11: The Drama Studio panel

**Files:**
- Create: `crates/ui-egui/src/ai/drama/{mod.rs,stages.rs,cast.rs,shots.rs}`, `crates/ui-egui/tests/it/drama_ui.rs`
- Modify (touch points): `crates/ui-egui/src/dock.rs` (`PanelKind::DramaStudio`, title "Drama Studio", `ALL` grows by one), `crates/ui-egui/src/panels.rs` (dispatch), `crates/ui-egui/src/app/window.rs` (opens beside Project, like other side panels), `crates/ui-egui/src/ai/mod.rs`

**Interfaces:**
- Consumes: Tasks 5–10 functions and commands; phase 1's person-only pattern (`ui.add_enabled_ui(!app.synthetic_pass)` + `release_focus` on agent passes).
- Produces: the panel per the spec sketch: header (series title, episode picker), left stage list with status marks (✓ approved, ● ready, ! stale or failed, … running), right side per stage: Story (idea or script box, outline), Episodes (list with hook), Cast (characters with fixed look, outfits, voice picker + Preview, locations, props; Save to library / Add from library), References (candidate thumbnails, click to choose, Undo), Shot list (editable table: #, type, camera, who, line, seconds), Voices (lines with play buttons; natural-voice download offer), Animatic (Build v<n>, list of versions that opens a sequence). Every paid action shows "<n> pictures; <left> left in this series' cap" before it runs. Approve buttons, field edits and paid actions are person-only.

- [ ] **Step 1: Write failing UI tests** in the style of `ai_generate_ui.rs`: `window_menu_opens_drama_studio`; `no_project_saved_shows_save_first`; `stage_list_shows_status_marks`; `approve_is_disabled_in_agent_passes`; `shot_table_edit_saves_and_marks_later_stages_stale`; `references_show_the_cap_before_making`.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ui-egui --test it drama_`. Expected: FAIL.
- [ ] **Step 3:** Implement; strings through `tl!` like the rest of the UI.
- [ ] **Step 4:** Run `cargo test -p filmcraft-ui-egui --test it drama_` then `… --test it ai_` and `… --lib`. Expected: PASS.
- [ ] **Step 5:** Commit `ui: Drama Studio panel`.

### Task 12: Docs and checks

**Files:**
- Create: `docs/drama.md` (what each stage does, the commands, where files go, approvals are the person's, the caps, English-only voices, what phase 3 adds)
- Modify: `docs/ai.md` (the Write tool; choosing a text model, e.g. a local Ollama model), `docs/ai-live-checks.md` (add: Write with a local model and with a hosted one; one full idea → animatic run), `docs/gaps.md`

- [ ] **Step 1:** Write the docs.
- [ ] **Step 2:** Run `cargo test -p filmcraft-ai`, `cargo test -p filmcraft-drama`, `cargo test -p filmcraft-engine`, `cargo test -p filmcraft-cli`, `cargo test -p filmcraft-ui-egui --test it ai_`, `… drama_`; `cargo clippy -p filmcraft-ai -p filmcraft-drama -p filmcraft-ui-egui --all-targets`; `cargo fmt --check`; `cargo tree -p filmcraft-web --target wasm32-unknown-unknown` shows no `filmcraft-drama`/`filmcraft-ai`/`craft-ai-*`. Expected: all pass.
- [ ] **Step 3:** Run a debug `filmcraft-cli commands drama.` and confirm every command in this plan is listed.
- [ ] **Step 4:** Commit `docs: Drama Studio (phase 2)`.
