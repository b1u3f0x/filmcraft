# AI in FilmCraft: AI setup, Generate, and Drama Studio

**Date:** 2026-12-14 · **Status:** design, reviewed (builder check done), awaiting approval · **Fork:** b1u3f0x/filmcraft (tracks storytold/filmcraft)

## 1. Intent

The owner edits videos for YouTube and other platforms (Shorts, TikTok, Reels) in FilmCraft and
wants FilmCraft to do what AI short-drama tools do: turn an idea or a script into a finished
vertical drama episode, with consistent characters, voices and subtitles, while every result stays
editable on a real timeline. Generic AI generation (pictures and clips into a bin) is wanted too,
both on its own and as the base the drama pipeline is built on.

Three features, built in this order, each usable on its own:

1. **AI setup**: one place to connect AI services and local models and to choose which one does
   each AI tool.
2. **Generate into a bin**: make a picture or a clip from a description (optionally starting from a
   picture) and get it in the Project panel as ordinary media.
3. **Drama Studio**: idea or script → episodes → cast and locations → shot list → voices →
   keyframes → clips → an assembled, captioned vertical sequence ready to export.

Ideas are borrowed (not code) from two open-source drama generators, credited in §9:
AIDrama Studio (EvoLinkAI/ai-short-drama, Apache-2.0) and Open-AI-Micro-Drama-Generator
(Anil-matcha, no licence file).

## 2. Goals, non-goals, anti-goals

**Goals**
- One AI setup shared with the other Craft apps (the craft-ai shared store), so a key entered once
  works everywhere.
- Every AI action is also a FilmCraft command, so the CLI, scripts and agents over
  `filmcraft-cli mcp` can drive all of it, including a whole drama episode.
- Drama output is a normal FilmCraft sequence: clips, voice clips, caption track, music, markers.
  Regenerating one shot replaces that clip in place and keeps the rest of the edit.
- Nothing paid runs without the person seeing what is sent where, and roughly what it costs.
- Stays easy to update from the official FilmCraft (it moves by thousands of commits a month).

**Non-goals (this design)**
- Lip sync. No provider in the repos offers it; it is a later phase (§7).
- Silence removal and auto-reframe for general YouTube editing: later phase.
- Training or hosting models; a web/cloud version; the browser build (`filmcraft-web`) gets no AI.
- Uploading to YouTube/TikTok from FilmCraft.

**Anti-goals (would be a failure even if it works)**
- A one-button "content farm": YouTube is tightening monetisation for repetitive AI channels, so the
  studio favours authored, varied episodes (the person approves story, cast and keyframes) over
  unattended mass production.
- Spending money by surprise: no paid generation without an explicit go, ever.
- Locking data in: drama files are plain JSON and plain media files the person can open elsewhere.
- Making the fork hard to update: no edits scattered through upstream files.

## 3. Constraints

- **Fork hygiene.** New code lives in new crates and new folders. Edits to existing upstream files
  are limited to a short, listed set of touch points (§5.1). The project file schema is **not**
  changed (upstream bumps `schema_version` often; a private bump would collide), so drama data and
  generation metadata live in sidecar files.
- **craft-ai-integrations** is consumed as a pinned git dependency, never forked. Anything it lacks
  is added on the FilmCraft side through its extension points (`ProviderFactory::register`,
  `Role` registration).
- **egui 0.37.** FilmCraft and `craft-ai-egui` both use egui 0.37 through storytold forks at
  different commits; FilmCraft's `[patch]` wins. If `craft-ai-egui` fails to build against
  FilmCraft's egui commit, FilmCraft draws the AI setup with its own widgets over `craft-ai-client`
  instead (the client has no UI dependency).
- **Two `craft-ai-core` copies exist** (craft-libs and craft-ai-integrations). FilmCraft uses only
  the craft-ai-integrations one and must not also pull craft-libs' `craft-ai-core`.
- **Pinned commit** *(designer's call)*: FilmCraft already pulls `craft-ai-agents` from
  craft-ai-integrations at `d94a359` (through craft-libs' `craft-control`). Pin every craft-ai crate
  to that same commit so there is one copy and one store format; move to a newer commit only if a
  needed API is missing, and then move all craft-ai pins together. The store is shared with any
  other Craft apps installed on the machine; none is required.
- **Untested providers.** Hosted adapters are tested only against scripted servers; the first real
  run of each is a manual check by the owner with their own key.
- **Platform.** Windows is the owner's platform and must work; macOS/Linux must still build.
- **Costs** belong to the person's own accounts (BYO keys). Local models and FilmCraft's local
  narration voices are free.

## 4. Approaches considered

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | Build into FilmCraft, isolated in new crates and a few touch points; everything also exposed as commands | Best experience, one app, editable timeline. Small merge conflicts at touch points when syncing upstream; may need re-aligning if upstream later adds its own craft-ai hookup |
| B | Separate companion app that generates and then drives FilmCraft over its command channel | FilmCraft untouched, painless updates; but two windows, and features 1–2 aren't really in FilmCraft |
| C | No app code: a Claude skill plus scripts driving FilmCraft over MCP | Fastest to try, but only works while Claude runs; not a FilmCraft feature |

The owner chose **A**.

## 5. Design

### 5.1 Code layout and touch points

New crates (workspace members):

- `crates/ai` → **`filmcraft-ai`**: builds the `AiClient` (shared store, OS keychain via
  `craft-ai-native`), registers FilmCraft's tools and FilmCraft-side providers, runs jobs, downloads
  results durably (`craft-ai-media`), imports them, and provides the `ai.*` commands.
- `crates/drama` → **`filmcraft-drama`**: the drama data model, sidecar storage, prompt templates,
  the stage pipeline and the `drama.*` commands. Depends on `filmcraft-ai` and the engine.
- `crates/ui-egui/src/ai/` (new folder): the AI setup section, the Generate dialog and the Drama
  Studio panel.

Touch points in existing upstream files (keep each to a few lines):

1. Workspace `Cargo.toml`: members, the craft-ai git dependencies, any extra `[patch]` lines.
2. Engine hooks *(designer's call, after the builder check)*. The command registry is a static
   list inside `filmcraft-engine`, and `filmcraft-drama` depends on the engine, so the engine
   cannot call into it. Add three small, generic hooks to the engine instead: a way for other
   crates to register extra commands at start-up, an extension slot on `Session` for the AI client
   and drama state, and a generic job kind whose result is JSON. The desktop app and
   `filmcraft-cli` register the AI and drama commands at start-up; `filmcraft-web` does not. These
   hooks are written so they could be offered upstream.
3. Settings › AI Integrations page (`panels/settings.rs`, `agents_page`): one call that draws the
   AI setup section below the existing agents section.
4. Project panel: "Generate…" in the New Item menu and the panel's context menu.
5. Window menu: "Drama Studio" (opens the panel; dockable like other panels).

### 5.2 Feature 1: AI setup

Lives under **Settings › AI Integrations**, below "Let AI agents use this window".

- **Connections**: add, test and remove services (OpenAI or any OpenAI-compatible endpoint such as
  a local Ollama or LM Studio; Black Forest Labs; Google Gemini/Vertex; BytePlus Seedance; ArtCraft
  Omni; local ComfyUI; built-in local engines). Keys go to the Windows Credential Manager (macOS
  Keychain, Secret Service on Linux) through `craft-ai-native`; never into project or settings files.
- **Tools**: a list of FilmCraft's AI tools, each with the model chosen for it (the shared model
  picker refuses models that can't do the job). Unconfigured tools say what they need.
- **History**: recent AI jobs (tool, service, time, status, cost where known).

FilmCraft's tools (catalogue ids where they exist; new ones registered by FilmCraft):

| Tool | Capability | Inputs | Used by |
|---|---|---|---|
| Generate image | `image.generate` | prompt | Generate, Drama (reference sheets) |
| Edit image with references | `image.edit` | prompt + 1..n reference pictures | Drama (keyframes) |
| Generate video | `video.generate` | prompt | Generate |
| Animate picture (new) | `video.generate` | prompt + start picture (+ optional end picture) | Generate, Drama |
| Write (new) | `text.complete` | prompt | Drama (story, shot list) |

**Gap to fill:** the shipped Seedance and FLUX video adapters are text-to-video only. FilmCraft
registers its own provider for "Animate picture" (Seedance image-to-video, first frame and optional
last frame) through `ProviderFactory::register`, passing the craft-ai conformance checks. Other
image-to-video services can be added the same way or as a declarative adapter file later.

**Who may start paid work** (owner's decision, 2026-12-14): the person sets an **agent budget**
in Settings › AI Integrations (a number of images and seconds of video, e.g. 20 images and 60 s;
default zero, so agents spend nothing until the person sets one). Commands started from the
window by the person run after the usual confirm. Commands from scripts or agents (CLI, MCP,
including headless sessions) may spend only within the remaining agent budget; a request that
would go over it is refused with a message saying how much budget is left, and nothing is sent.
The budget is used up as work completes and is reset by the person (a "Reset budget" button and
an optional daily reset). Consent to send data to a service is still given only by the person, in
the window; an agent cannot grant it, and a tool with no consent yet is refused for agents.

Consent uses the shared ledger: the first time a tool sends data to a service, the person sees
what is sent (prompt text, which pictures), where, and that it may cost money, and agrees once per
service and kind of data.

### 5.3 Feature 2: Generate into a bin

Project panel ▸ New Item ▸ **Generate…** (also right-click an image item ▸ **Animate…**).

```
┌ Generate ───────────────────────────────────────────┐
│ ( ) Picture  (•) Clip                               │
│ Description  [ A rainy neon street at night, slow ] │
│              [ dolly forward, cinematic          ]  │
│ Start from   [ none ▾ ]  (project picture or file)  │
│ Shape        [ 9:16 ▾ ]   Length [ 5 s ▾ ]          │
│ Model        Seedance (BytePlus) · your key         │
│ Estimated    about $0.40           [Cancel] [Make]  │
└─────────────────────────────────────────────────────┘
```

- Runs as a background job in FilmCraft's existing job system (progress, cancel), so the UI never
  blocks. Several can run at once.
- Results are downloaded immediately (hosted URLs expire) into `<project folder>/AI Generated/`
  (or the data folder for an unsaved project), imported into a bin named **AI Generated**, and get
  a sidecar `<file>.ai.json` recording tool, service, model, prompt, inputs, seed and time.
- Right-click a generated item ▸ **Regenerate** / **Make variations** reuses its sidecar.
- Commands: `ai.status`, `ai.tools`, `ai.generate {kind, prompt, start?, end?, aspect, seconds, model?, wait}`,
  `ai.jobs`, `ai.cancel {job}`.

### 5.4 Feature 3: Drama Studio

**Data model** (borrowing AIDrama Studio's structure, simplified):

- **Series**: title, logline, style notes (look, era, genre), language, format (9:16 by default),
  target episode length (30–180 s), cliffhanger on/off.
- **Characters**: name, aliases, one-line intro and relationships (who calls whom what), *fixed
  look* (face, hair, build, age; never changes) and *outfits* (named looks with a reason, e.g.
  "wedding"; from Micro-Drama's static/dynamic split and AIDrama's appearances), a chosen reference
  sheet per outfit, and a voice (FilmCraft narration voice, pitch, pace).
- **Locations** (name, description, chosen reference plate) and **props** (name, description).
- **Episodes** → **scenes** → **shots**. A shot has: number, shot type, camera move, location,
  characters with outfit, action, acting notes per character, composition/lighting/palette notes,
  dialogue lines (speaker, text, emotion), duration, keyframe (candidates + chosen + history for
  undo), clip, and "continues into next shot" (use this shot's last frame as the next first frame).
- **Library**: characters, locations and voices can be saved to a personal library (data folder) and
  reused across series (AIDrama's global assets).

**Storage**: `<project folder>/<project name>.drama/series.json` plus `characters/`, `locations/`,
`keyframes/`, `clips/`, `voices/` folders of plain media files. No project-schema change. Drama
media is imported into a **Drama** bin with one sub-bin per episode.

**Stages.** Each stage is a command, saves its result before moving on, can be re-run on its own,
and ends at an approval point; nothing paid starts until the person approves the stage before it.

| # | Stage | What happens | Borrowed / improved |
|---|---|---|---|
| 1 | Story | Paste a script or story, or type an idea and the Write tool drafts a story outline | Both tools offer idea and script paths |
| 2 | Episodes | Long text is split into balanced episodes at natural breaks, each ending on a hook | AIDrama episode split |
| 3 | Cast | Characters (fixed look, outfits, voice suggestion), locations and props are extracted; person edits and confirms | AIDrama confirm flag; Micro-Drama static/dynamic |
| 4 | References | Reference sheets per character outfit and plates per location, several candidates, pick one, undo | AIDrama candidates + history |
| 5 | Shot list | Per scene: shots with type, camera, action, dialogue + emotion, duration; then cinematography notes and acting notes in follow-up passes | AIDrama storyboard plan + cinematographer + acting director |
| 6 | Voices | Each dialogue line is spoken with the character's local narration voice; line lengths set shot durations | Free and local; timing from audio, not guesses |

**Voices** (owner's decision, 2026-12-14): phase 2 uses FilmCraft's local narration voices only.
They are US English and take no emotion, so a series' language is English for now and a line's
emotion is kept in the data (for captions, acting notes and a later voice service) but not spoken.
The Voices stage offers the one-time natural-voice download (`tts.downloadVoices`, 336 MB) when
it is missing, and recommends it over the built-in robotic voices. An expressive hosted voice
service (`audio.generate`, other languages, emotion) is a later phase.
| 7 | Animatic | Assemble now with still keyframes (or placeholders), voices and captions so the episode can be watched and fixed before any video spend | **New**: neither tool has this |
| 8 | Keyframes | First frame per shot from *all* characters' references in the shot plus the location plate (Edit image with references); candidates; approve | Micro-Drama used only the first character's reference |
| 9 | Clips | Approved keyframes are animated (Animate picture); "continues" shots use first+last frame | AIDrama first/last-frame mode |
| 10 | Finish | Clips replace stills in the sequence; dialogue captions styled from a caption preset; music bed with ducking; scene markers; end card; export with the YouTube Shorts / TikTok / Reels preset | Uses existing FilmCraft commands |

**Assembly** uses existing commands only (sequence creation at 1080×1920, `timeline.*`,
`captions.*` with exact script text so no transcription is needed, `essentialSound.generateDucking`,
`graphics.*` for the end card, `file.exportMedia` presets). Regenerating a shot swaps the media of
that shot's clip, keeping trims, effects and captions.

**Until lip sync exists** the shot-list prompt favours framings where a speaking mouth is not the
focus (over-the-shoulder, reaction shots, profile, wide) for dialogue. *(Designer's call; easy to
turn off.)*

**Cost control** *(designer's call, after the builder check)*: craft-ai can only price some
providers per result (not by token, not video by the second), so the cap counts **work**, not
dollars: a per-run limit on the number of images and on seconds of generated video (defaults 40
images and 120 s of video, editable in the panel). Before stages 8 and 9 the panel shows how many
images and seconds will be made, plus a dollar estimate when the provider gives one and "price
unknown" when it doesn't. A run stops at the cap. Text generation (story, shot list) is not capped.

**Re-running a stage after hand edits** *(designer's call)*: re-running the shot list, voices or
animatic never changes an edited sequence. It builds a new sequence named
`<Episode> v<n>` and leaves the old one untouched. Only "Regenerate shot" changes the
current sequence, by swapping that one clip's media in place.

**UI sketch** (Window ▸ Drama Studio, dockable):

```
┌ Drama Studio ── "Second Chances" · Ep 1 of 8 ───────────────────────┐
│ 1 Story     ✓ │  Shot list: Scene 2 "The Lobby"                     │
│ 2 Episodes  ✓ │  #  Type    Camera  Who            Line          s  │
│ 3 Cast      ✓ │  4  Medium  Static  Mia (office)   "You came."  2.1 │
│ 4 References✓ │  5  OTS     Push-in Leo (office)   "I had to."  1.8 │
│ 5 Shot list ● │  6  Close   Static  Mia            (silent)     2.5 │
│ 6 Voices      │  [Edit] [Regenerate list] [Approve ▸ Voices]         │
│ 7 Animatic    │                                                      │
│ 8 Keyframes   │  Keyframe preview / candidates appear here per shot  │
│ 9 Clips       │                                                      │
│10 Finish      │                                       Est. cost: $0  │
└──────────────────────────────────────────────────────────────────────┘
```

**Commands**: `drama.new`, `drama.open`, `drama.inspect`, `drama.story`, `drama.splitEpisodes`,
`drama.extractCast`, `drama.references`, `drama.shotList`, `drama.voices`, `drama.animatic`,
`drama.keyframes`, `drama.clips`, `drama.finish`, `drama.approve {stage}`, `drama.set` (edit any
field), `drama.regenerate {shot, what}`. All take `wait` like other job commands, so an agent can
run an episode end to end while the person approves at each gate.

**Prompts** are text templates shipped in `crates/drama/prompts/`, written fresh for this project
(the reference projects' prompt files are not copied). Model output is requested as JSON and
validated; a malformed answer is retried once, then shown as an error with the raw text.

## 6. Testing

- Unit and engine-command tests in the style of `narration_tests.rs`, using fake providers (scripted
  results) for every AI call. No paid or network calls in automated tests.
- craft-ai conformance checks for the FilmCraft-side Animate picture provider.
- A golden drama fixture: a two-scene script → shot list (fake model) → animatic sequence; assert
  tracks, clip order, caption text and timings.
- Manual live checks by the owner, once per provider, with their own keys; findings recorded in
  `docs/ai-live-checks.md`.

## 7. Phases

1. **AI setup + Generate** (features 1–2, including the Animate picture provider).
2. **Drama Studio to the animatic** (stages 1–7): useful with zero video spend.
3. **Keyframes, clips, finish** (stages 8–10).
4. **Later**: lip sync via a hosted service, expressive and multilingual voices via a hosted
   service, silence removal, auto-reframe, caption translation.

## 8. Left to the builder

Exact crate APIs and module split; job-system integration details; prompt wording; JSON schemas for
sidecars (versioned, documented); default models per tool; how cost estimates are shown when a
provider gives none; panel layout details within the sketch; test fixture content.

## 9. Credits and licences

- craft-ai-integrations, craft-libs: MIT OR Apache-2.0 (dependencies).
- AIDrama Studio (Apache-2.0) and Open-AI-Micro-Drama-Generator (no licence file): **ideas only**
  (pipeline stages, data structure, approval flow). No code or prompt text is copied. Credit both in
  `ATTRIBUTION.md`.
- YouTube: generated realistic video must be disclosed when uploading; the Finish stage reminds the
  person.
