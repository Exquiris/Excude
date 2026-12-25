# Game development contract

- Develop original games and assets. Do not copy proprietary games or assets.
- Preserve a platform-independent, authoritative Rust simulation core. Browser client sends commands and consumes events/snapshots; it must not duplicate economic or gameplay rules.
- Design for a browser-first client using TypeScript, Svelte and Babylon.js with WebGPU/WebGL where supported, Rust/WASM workers when justified, and versioned local saves. A future native client may use Bevy. Do not assume that graphics/UI code will transfer unchanged.
- Keep deterministic, seeded scenarios; test invariant rules, economy stability, save compatibility, crew state and replay. Prefer conventional deterministic software to runtime LLMs in the game.
- Use data-driven content, original/authorized assets, Blender scripts, GLB/glTF, compressed textures, documented asset provenance, configurable geometry and memory budgets.
- Aim for 60 FPS (16.67 ms frame time) on a defined reference device; don't claim success without measured real GPU results. Record P95 frame time, 1% lows, memory and scenario/hardware. Optimize only on evidence. Use Playwright for browser gameplay/visual tests and Rust headless simulation tests. If hardware or tooling is missing, document the missing validation.
- Deliver a small vertical slice before expanding content. Keep visual direction consistent. Human approval required for creative direction, architecture changes, release/publishing, spending, and integration into the main branch.
- For each task: read existing project documentation, work only within the assigned worktree, implement the smallest useful change, run relevant tests, record what changed and remaining risks. Leave reviewable changes; never push, merge, publish, spend money or change global configuration. Write progress/checkpoints incrementally.
- Audio: use original or properly authorized assets; do not reproduce protected music.
