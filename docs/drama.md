# Drama Studio

Drama Studio turns an idea or a script into a short vertical drama series, one stage at a time, and
ends each episode as an **animatic**: an editable sequence of still pictures, local voices and
captions you can watch and fix before spending anything on video. This is phase 2 of the AI work
(spec: `docs/superpowers/specs/2026-12-14-ai-drama-studio-design.md`). Phase 3 adds keyframes,
video clips and the finish. Desktop only: the web build has no AI.

Open it from **Window › Drama Studio**. The project must be saved first: a series lives in a folder
beside the project file.

## The stages

The left column lists the stages with a mark: ✓ approved, ● ready to approve, ! out of date or
failed, … running, ○ not started. A stage can run only after the stage before it is approved.
Every result can be edited in the panel; editing one stage marks the later stages that already ran
as out of date, and keeps their results until they run again. An out-of-date stage can be approved
again as it is, or run again. Running Episodes or Cast again keeps what later stages made for the
episodes, characters, outfits and locations it finds again (shot lists, animatic versions, chosen
voices and pictures). Choosing a different reference picture only puts the Animatic out of date. A
stage left running when FilmCraft closed shows as failed the next time the series opens; run it again.

| Stage | What it does | Uses |
|---|---|---|
| 1 Story | A pasted script is used as it is. An idea becomes an outline, logline and style notes. | Write (text model); nothing for a script |
| 2 Episodes | Splits the story into episodes of about the target length (90 s by default, about 2.5 spoken words a second). With cliffhangers on, every episode but the last ends on a hook. | Write |
| 3 Cast | Characters (a fixed look plus named outfits, relationships, a voice), locations and props, each with a short file-safe id. | Write |
| 4 References | Candidate pictures for every outfit (full body, plain background) and every location plate. You pick one per outfit and plate; Undo goes back. | Generate pictures |
| 5 Shot list | Per episode, three passes: scenes and shots (who, where, action, lines, length), then the camera (shot type, move, look), then acting notes. Unknown characters, outfits or locations are refused. | Write |
| 6 Voices | Speaks every line with the speaker's local voice and makes each shot long enough for its lines. Emotion is kept on the line, not spoken. | Local narration (no service) |
| 7 Animatic | Builds a new sequence `<episode title> v<n>`: one picture per shot on V1, the voices on A1, a caption per line, a marker per shot. | Nothing new is sent |

A model answer that is not the JSON asked for is retried once, saying what was wrong; a second bad
answer fails the stage with the model's answer shown, and nothing in the series changes (the Shot
list keeps its first pass, scenes and shots, when the camera or acting pass fails). A run that is
refused before anything is sent (no consent, no budget, over the cap) leaves the stage as it was. A stage's
result is always saved into the series it was started for, even if another project was opened
meanwhile.

### The animatic

- **Pictures:** the shot's location plate (the chosen one), else the chosen reference of the first
  character in the shot, else black video. The animatic always builds.
- **Times** sit on 30 fps frames: each shot lasts its length, the first line starts 8 frames
  (about 0.25 s) into its shot and each next line follows after a short gap.
- **Sizes:** 9:16 → 1080×1920, 16:9 → 1920×1080, 1:1 → 1080×1080.
- The episode's lines must have voices first (Voices for that episode).
- Every build is a new sequence; an earlier version you edited is never changed. The panel lists the
  versions; clicking one opens it.
- Media goes into the project bin **Drama › Episode <n>**; reference pictures go into **Drama**.

## Approval, consent and money

- **Approving is yours.** Only the person's click in the panel approves a stage. `drama.approve` from
  a script or agent is always refused, and the panel ignores input that comes through the automation
  link (`ui.click`, `ui.type`, `ui.key`): its buttons and fields are disabled in those passes.
- A run that sends to a service asks for your OK first when the OK on file does not cover it, with
  the same prompt as Generate. "This time only" covers that run and is not kept.
- **The series' cap** (`cap` in `series.json`): 40 pictures and 120 s of video by default. The References
  view shows the cap, the count used and Reset the count; only the person changes them (`drama.set`
  refuses `/cap`). A References run shows how many pictures it makes and how many the cap has left; a
  run that would pass the cap sends nothing.
- **Agents** spend only with consent the person saved and within the agent budget (`docs/ai.md`);
  the whole run is checked against the budget first. Each picture is still charged as it is sent, so
  another FilmCraft spending the same budget at that moment can leave a run part-sent ("Only N
  pictures were sent").
- Writing (stages 1, 2, 3 and 5) is not charged to the agent budget; pictures are.

## Voices

The voices are FilmCraft's own narration voices. The built-in ones need no download. The natural
voices (Kokoro-82M, 336 MB) must be downloaded once: the Voices stage says so. With "Download the
natural voices" ticked, Run starts the download as a job (progress and Cancel in Jobs); run Voices again
when it has finished. A script passes `download: true`, which downloads first and then speaks. Lines
are spoken one at a time on the window's thread, so with natural voices the window can pause briefly
for each long line. Builds without natural voices say they cannot use them. **English
only for now:** a series in another language is refused ("Only English voices for now").

## Where files go

Beside `Show.fcproj` is `Show.drama/`:

- `series.json`: the whole series (stages, episodes, cast, shots, picks, the cap). Saved atomically;
  a FilmCraft that finds a newer version refuses to open it rather than lose data.
- `characters/<id>/`: reference pictures (with their `.ai.json` sidecars).
- `locations/`: location plates.
- `voices/e<episode>-s<scene>-sh<shot>-l<line>.wav`: one file per spoken line.

Paths inside `series.json` are relative to the folder, so the project and its `.drama` folder can move
together.

The **personal library** keeps characters and locations for other series: `Save to Library` in the
Cast view copies the character with its chosen pictures to `<FilmCraft data folder>/Drama Library/`;
`Add from Library` copies it into the open series under its own id.

## Commands

All are in `filmcraft-cli commands drama.` and over MCP; none is recorded in a macro.

| Command | What it does |
|---|---|
| `drama.new {"title","idea"?,"script"?}` | A new series beside the saved project. |
| `drama.open {}` | Opens the series beside the current project. |
| `drama.inspect {"part":"series|stages|episode","episode"?}` | Reads the series. |
| `drama.set {"path":"/json/pointer","value"}` | Edits one field (later stages go out of date). The version and stage states are FilmCraft's. |
| `drama.approve {"stage"}` | Always refused: approving is the person's. |
| `drama.story {"idea"?,"script"?,"style"?,"wait"?}` | Stage 1. |
| `drama.splitEpisodes {"wait"?}` | Stage 2. |
| `drama.extractCast {"wait"?}` | Stage 3. |
| `drama.references {"what":"all|character|location","id"?,"candidates"=2,"wait"?}` | Stage 4 (1 to 4 candidates). |
| `drama.pick {"character","outfit" | "location","candidate":n|null}`, `drama.undoPick {…}` | Choose a reference picture, or go back. |
| `drama.library {"action":"list|saveCharacter|saveLocation|use","id"?}` | The personal library. |
| `drama.shotList {"episode","wait"?}` | Stage 5. |
| `drama.voices {"episode","download"?,"wait"?}` | Stage 6 (an engine job: progress per line, Cancel keeps the lines made). |
| `drama.animatic {"episode"}` | Stage 7; returns the new sequence. |

A stage command without `wait` returns at once with the stage running; `drama.inspect {"part":"stages"}`
shows when it is ready.

## Not part of phase 2

Keyframes per shot, video clips, lip sync, music and the finished cut (phase 3); other languages;
picture thumbnails in the References view (the candidates are listed by file name and are in the
Drama bin to look at).
