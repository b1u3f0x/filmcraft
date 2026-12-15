# AI live checks

The automated tests use fake providers and a scripted localhost server; none reaches a real service.
This table records manual checks with a real key, so it is clear which providers have actually been
tried. Fill in a row after each check.

How to check: Settings › AI Integrations, add the service, choose it for the tool, then Project panel ›
New Item › Generate…. Use 9:16. For video, try one clip from text and one from a start picture. Note the
file in the AI Generated bin, its `.ai.json`, and what the budget showed afterwards for an agent run.

| Provider | Date | Result | Notes |
|---|---|---|---|
| OpenAI | | | |
| BFL (Black Forest Labs) | | | |
| Gemini / Vertex | | | |
| Seedance | | | Phase 1 owner check: one 9:16 clip from text and one from a start picture. Confirm the request fields (`ratio`, `duration`, the first and last frame images) against the live ModelArk docs, and what a cancel of a running task does. |
| ArtCraft Omni | | | |
| Write: local (Ollama or LM Studio) | | | Phase 2 owner check: choose a local instruct model for Write, run Story from an idea and the Shot list for one episode; note whether the replies were JSON first time. |
| Write: hosted (OpenAI-compatible) | | | Same as the local check with a hosted model. |
| Drama Studio end to end | | | One full run from an idea to the animatic of episode 1 (References with a real picture service, 2 candidates); note the pictures used against the series' cap and how long each stage took. |
