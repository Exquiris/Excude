# Original space trading and crew management RPG — brief template

This is a starting record of the ideas discussed, not the final product prompt.
Complete the undecided choices with the game director before authorizing implementation.

## Vision
Single-player, browser-first space trading and fleet/crew management RPG. Original setting, factions, visual identity and mechanics. A small ship and limited credits lead to trade routes, upgrades, new ships and progressively larger operations. Avoid multiplayer and seamless planetary landings in the first slice.

## Core systems
- Dynamic commodity supply, demand, production, consumption and NPC trading.
- Procedurally seeded star systems, distinct station types and exploration.
- Ship cargo, fuel, maintenance, upgrades and capacity.
- Recruit individual crew: pilot, engineer, navigator, trade officer, medic, security, scientist, quartermaster, gunner as justified. Skills, experience/levels, rarity/traits, health, injury, fatigue, morale, loyalty and salary influence decisions and outcomes. Common recruits can develop into valued veterans. Crew capacity and operating cost matter.
- Deterministic outcomes with seeded randomness, conventional game code, versioned saves.
- Later: fleets, industry, mining, factions, piracy and a living NPC economy.

## Engineering
Rust owns all rules and authoritative state; Svelte/TypeScript and Babylon.js render the web client. Expose commands, queries and events through WASM. Headless simulation CLI and tests. Original GLB assets via Blender; final art style to be agreed. Future native Bevy presentation should be possible without rewriting simulation.
Targets are illustrative: reliable 60 FPS on a named reference device, documented initial download size, p95 frame time and memory budgets. Define real benchmark hardware before accepting performance.

## Decide before implementation
- [ ] Galaxy presentation and travel interaction.
- [ ] Camera perspective and art direction.
- [ ] Economic timing, progression speed, failure/recovery costs.
- [ ] Crew recruitment, rarity and injury severity.
- [ ] First playable loop, scope and acceptance criteria.
- [ ] Target browsers, desktop hardware and save behavior.
