# AI setup and Generate

FilmCraft can make a picture or a short video clip from a description, using an AI service the person
has set up with their own account and key, and write text for the Drama Studio (`docs/drama.md`). Spec:
`docs/superpowers/specs/2026-12-14-ai-drama-studio-design.md`. The desktop app only: the web build has no AI.

Nothing is sent until a service is set up and consent is given. In the window that means the person
presses Make; scripts and agents can send only with consent the person saved and within the agent budget.

## Setting up (Settings › AI Integrations)

- **Connections:** add a service (OpenAI, Black Forest Labs, Gemini / Vertex, Seedance (ModelArk), or
  ArtCraft Omni) with the shared Craft AI panel. Keys are kept in the operating system's keychain by
  Craft AI. FilmCraft never writes a key to a project, a preference file or a log.
- **AI tools:** four rows, each with a "Choose…" button to pick the service and model:
  `generate-image` (Generate pictures), `generate-video` (Generate video), `animate-picture`
  (Animate picture: a clip from a start picture, with an optional end picture) and `write` (Write:
  text for the Drama Studio's story, episodes, cast and shot list). A row with no model chosen shows
  why it is not ready.
- **Agent budget:** see below.
- **History:** the Craft AI request history (collapsed by default), with Refresh, Clear and Export (CSV to
  the clipboard).

The same setup is shared with other ArtCraft apps through the Craft AI store. The first time AI is used,
FilmCraft declares the "Animate picture" (id `animate-picture`) and "Write" (id `write`) tools in that shared store, so other
ArtCraft apps that share the store will see it too. Opening Settings › AI Integrations is enough to
trigger this.

The connection list, tool bindings, consent file and history live in the Craft AI folder (the
`CRAFT_AI_DIR` environment variable overrides it).

## Generate

Project panel › New Item › **Generate…** opens the dialog (right-clicking a file in the panel adds
Animate picture for a still, and Regenerate / Make Variations for a generated file; each only opens the
dialog filled in).

- **Picture** or **Clip**.
- **Description** (the prompt).
- **Start from** (clips): none, the current start picture, a selected project picture, or a file. A
  clip with a start picture uses the `animate-picture` tool; a clip without one uses `generate-video`.
  The full path of the picture to be uploaded is shown, and so is the end picture's (a clip regenerated
  from a sidecar may have one). Changing the start picture drops the end picture.
- **Shape** (clips): 16:9, 9:16 (the default) or 1:1. **Length** (clips): 4 to 12 seconds, default 5.
  Both are sent only to FilmCraft's Seedance provider; with any other service the dialog says "set by the
  service" and they are not sent. A picture has no shape setting.
- The model line, the cost estimate when the service gives one (per take, with the number of takes, when
  there are several: Make Variations makes 1 to 4).

**Make** asks for consent the first time for a service (what is sent, to whom, and for how long the
OK lasts: this time only, or until turned off; only the remembered kinds are saved). Progress shows in a
card with Cancel. When the result arrives it is imported into the **AI Generated** bin (made on first use
and reused after).

## Where files go

- Saved project: `<project folder>/AI Generated/`.
- Unsaved project: `<data dir>/AI Generated/` (the FilmCraft data folder, e.g. `%APPDATA%\FilmCraft` on
  Windows), never the current working directory. The result still imports.
- Names are `<first 40 characters of the description> <n>.<ext>`, with characters Windows does not
  allow removed.
- A hosted result that cannot be downloaded (expired link, disk error) imports nothing; the job ends with a
  readable message. The service still counts it as done, so the budget is charged.
- A cancelled job imports nothing and partial files are deleted. A result is written under a `.part`
  name and renamed when complete, so a crash never leaves a half-written file under a media name.
- A result is imported only into the project that was open when the job started. If another project was
  opened (or the project closed) meanwhile, the file and its sidecar stay on disk and the job's message
  says where.
- Start and end pictures must be PNG, JPEG or WebP files (by their contents) of at most 10 MB.

## Sidecar format

Each generated file gets `<file>.ai.json` next to it. The project file format is unchanged.

```json
{
  "version": 1,
  "tool": "generate-video",
  "service": "Seedance",
  "model": "<model id>",
  "prompt": "A red fox in the snow",
  "start": "C:/path/start.png",
  "aspect": "9:16",
  "seconds": 5,
  "created": 1765700000
}
```

`start`, `end`, `aspect` and `seconds` are left out when they do not apply: a picture has none of them, a
clip may have no end picture, and `aspect` and `seconds` are recorded only when they were sent (Seedance).
Another take records `regenerate_of`, the item it was made from. Paths are absolute. `created` is Unix
seconds. The sidecar is what Regenerate and Make Variations read.

## Agents, scripts and the CLI

All commands are in `filmcraft-cli commands ai.` and over MCP. None is recorded in a macro (a replay must
not spend again).

| Command | What it does |
|---|---|
| `ai.status`, `ai.tools` | The four tools: ready or why not, and the model. `ai.tools` adds the capability. |
| `ai.plan` | Checks a request and returns tool, service, model, disclosure, cost estimate, whether consent is needed (from the consent saved now), the work it would count against the budget, and `shapeAndLength` (whether the shape and length would be sent). Sends nothing. |
| `ai.generate` | Starts a job: `kind` (`picture` or `clip`), `prompt`, optional `start`, `end`, `aspect` (default 9:16), `seconds` (default 5), `bin`, `wait`. Returns `{"job"}`. |
| `ai.jobs` | Running and finished AI jobs. |
| `ai.cancel` | Cancels a running AI job. |
| `ai.regenerate` | Makes 1 to 4 more takes of a generated item from its sidecar. |
| `ai.openGenerate` | Opens the Generate dialog filled in (`bin`, `item`, `variations`, `start`). Sends nothing. |

Rules for agents:

- **An agent can propose, not approve.** `ai.openGenerate` opens and fills in the dialog, but only the
  person can press Make and answer the consent prompt. Input arriving through the automation link
  (`ui.click`, `ui.type`, `ui.key`) is ignored by the Generate dialog, the consent prompt and the budget
  controls in Settings.
- **Agent spending needs consent saved by the person, plus budget.** `ai.generate` and `ai.regenerate`
  refuse before anything is sent when consent has not been saved by the person (a "this time only" grant
  never counts) or when the budget is too small (the message says how much is left). With saved consent
  and budget they work without a window too (the CLI, headless MCP). Agents can never grant consent.
- **Budget** (Settings › AI Integrations › Agent budget): a count of pictures and of seconds of video the
  person allows agents and scripts to make. The default is **zero**. It is stored in `ai-budget.json` in the
  FilmCraft data folder. Used amounts show beneath the fields, with Reset and an optional "Reset every day".
  Only the person can change it. Requests from the person's own window are not charged.
- Budget is charged when a request starts, to `ai-budget.json` read fresh under a lock that every
  FilmCraft process shares (the window, the CLI, MCP sessions), so requests at once, in one process or
  several, cannot together exceed it. It is given back only if nothing was sent. A process that ends with a
  job still running leaves it counted; the person's Reset (or the daily reset) clears it.
- The CLI (`exec`, `run`) and a headless MCP session wait for their AI jobs before exiting (up to the
  jobs' own time limit), so results are imported and saved with `--save`.
- **A cancel after the request was sent still counts against the agent budget**, because the provider may
  still bill for it. For Seedance, FilmCraft asks the service to stop the task; a task that is already
  running cannot be stopped and may still be charged (not yet confirmed live; see
  `docs/ai-live-checks.md`). The job then says so.
- **`ai.generate` with `wait: true` blocks the caller until the job finishes** (up to about 16 minutes).
  Use it for the CLI or headless scripts only. An agent driving the open window should start the job
  without `wait` and check `ai.jobs`.

## Seedance

FilmCraft has its own Seedance (ModelArk) provider, derived from the upstream Craft AI adapter (see
`ATTRIBUTION.md` and `crates/ai/NOTICE`). It adds a start picture and an end picture, aspect (16:9, 9:16,
1:1) and length (4 to 12 seconds). The request field names it sends are not yet checked against a live
account; see `docs/ai-live-checks.md`.

## YouTube

Generated realistic video must be disclosed when uploading to YouTube.

## Write (text)

The `write` tool (capability `text.complete`) writes the Drama Studio's text. Any text model the Craft AI
connections offer works, hosted or local:

- **Local:** add an Ollama or LM Studio connection (no key; nothing leaves the computer) and choose a
  model that follows instructions well, for example a recent 7–14B instruct model. Smaller models more
  often answer in prose instead of the JSON asked for; FilmCraft retries once and then shows the answer.
- **Hosted:** an OpenAI-compatible connection with your key.

The Drama Studio asks for JSON in the prompt itself (no structured-output setting), so models without
that setting work too. Writing is never charged to the agent budget; it still needs the person's
consent for the service like any other request.

## Not part of phase 2

A per-call `model` choice for `ai.generate` (the model is the one chosen in AI setup), the Drama Studio's
video stages (phase 3) and any AI in the web build.
