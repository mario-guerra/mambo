# MAMBO — Brand Identity & Visual Design Plans

**Name:** **MAMBO**  
**Expansion:** *Mostly Autonomous, Managed Build Orchestration*  
**CLI:** `mambo` (`mambo ticket lint`, `mambo plan`, `mambo verify-chain`, `mambo evidence <id> --verify`, `mambo kill --all`)  
**Lineage:** Industrializes the [SOLO Protocol](https://marioguerra.xyz/solo-protocol/)  
**Core Positioning:** *"A coding agent is a power tool. MAMBO is the factory that operates power tools."*

---

## The Creative Tension That Makes MAMBO Iconic

Every great developer brand lives in productive tension. **MAMBO** has one built straight into its DNA:
- **The Surface:** Warm, rhythmic, cheeky, self-aware (*MAMBO — Mostly Autonomous*, deadpan *Hitchhiker's Guide* energy).
- **The Machine Underneath:** Cold, unforgiving, deterministic Rust (`#![forbid(unsafe_code)]`), SHA-256 hash chains, insert-only Postgres roles, pinned Linux sandboxes, atomic daily spend ceilings, and a hard `kill --all` switch.

**Hard Brand Guardrails (Apply Across ALL Three Directions):**
1. **Zero AI-slop clichés:** No glowing purple gradients, no neural-network brains, no magic sparkles (`✨`), no cute robot mascots.
2. **Zero dance/cartoon clichés:** No clip-art dancers, no maracas, no tropical palm trees. The *rhythm* of MAMBO is expressed through **Swiss geometric cadence, interlocking call-and-response loops, and industrial timing marks**—never novelty cartoons.
3. **Radical visual honesty:** Real terminal outputs, real SHA-256 prefixes, real dollar actuals (`$0.92`, `$0.68`, `$0.00`), and real incident IDs (`E3-08`, `seq 115`) are first-class visual design elements.

---

## Visual Direction Ranking Summary

| Rank | Brand World | Visual Vibe | Primary Palette | Logo Mark | Best For |
|---|---|---|---|---|---|
| **#1 (Top Pick)** | **Blue Note Cleanroom** | 1950s Reid Miles jazz-sleeve Swiss grids × ASML semiconductor telemetry | Studio Obsidian `#0C0E11`, Record Sleeve Cream `#F4F1EA`, Photolith Amber `#F59E0B`, Signal Emerald `#10B981`, Vermilion Stop `#E11D48` | **The Interlocking `M`-Loop:** Two opposing geometric loops (`plan ⇄ critique`, `code ⇄ review`) locked by a central precision detent notch | **Category creation + instant cult recognition.** Looks unlike any other devtool in 2026; works equally well in a terminal, on HN, and in a VP Eng deck. |
| **#2** | **Braun / Teenage Engineering Control Deck** | Dieter Rams tactile industrial hardware, light-first anodized aluminum shell, recessed CRT displays & physical toggle switches | Anodized Off-White `#EEEDE8`, CRT Graphite `#1C1F22`, Braun Signal Orange `#FF4F00`, Phosphor Green `#00C46A` | **The 5-Bar Toggle `M`:** Five machined vertical bars tracing an `M` (the 5 letters + 5 pipeline stages) with one recessed safety-orange exception LED | **Maximum "Mostly Autonomous" tactile wit & standout light-mode web presence.** Makes the difference between a chat box and a governed control deck physical. |
| **#3** | **Forensic Flight Recorder** | Aviation black-box telemetry, NTSB incident manifests, Certificate Transparency ledgers | Cockpit Void `#080A0D`, Bulkhead Slate `#11161D`, Flight-Recorder Orange `#FF5A1F`, Telemetry Cyan `#22D3EE` | **The Black-Box Telemetry Seal:** Octagonal certification frame with an angular hash-chained `M` oscilloscope trace | **Maximum CISO / regulated enterprise authority.** Weaponizes the deadpan contrast between a playful name (*MAMBO*) and aerospace black-box severity. |

---

## Direction #1 (Top Pick): "Blue Note Cleanroom"

*Mid-Century Swiss Rhythm Meets Semiconductor Wafer-Fab Telemetry*

**Concept Sheet:** [mambo-brand-01-blue-note-cleanroom.jpg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-01-blue-note-cleanroom.jpg)

![MAMBO Brand Direction 1 — Blue Note Cleanroom](./assets/mambo-brand-01-blue-note-cleanroom.jpg)

### The Big Idea
In the 1950s and 60s, Reid Miles designed the legendary Blue Note Records sleeves (the exact golden age of mambo and Afro-Cuban jazz) using razor-sharp Swiss asymmetric typography, stark two-color contrast, and tight rhythmic geometry. Meanwhile, modern semiconductor wafer fabs run inside photolithography cleanrooms bathed in yellow-amber safe light, tracked by immutable lot-traveller cards.

**Blue Note Cleanroom** fuses those two worlds: **warm mid-century rhythmic confidence on the outside, surgical photolithography discipline on the inside.**

### Logo System
- **Primary Mark ("The Interlocking M-Loop"):** A bold geometric **`M`** formed by two opposing, continuous ribbon/track paths that meet at a crisp central **detent/gate notch**.
  - *Symbolic truth:* One loop is the builder (`architect`/`code`); the opposing loop is the independent adversary (`critique`/`review`). They meet at the fail-closed gate—neither can bypass the center notch.
- **Wordmark:** `MAMBO` set in heavy geometric uppercase (`Space Grotesk Bold` or `Syne ExtraBold`), tight tracking (`-0.04em`), paired with a thin `1px` rule and monospace micro-subtitle: `MOSTLY AUTONOMOUS · MANAGED BUILD ORCHESTRATION`.
- **16×16 Favicon / CLI Glyph:** The interlocking `M` in `#F59E0B` on `#0C0E11` (reads crisply down to 12px and renders cleanly in Unicode block art for terminal headers).

### Color Palette

| Token | Role | Hex | Usage |
|---|---|---|---|
| `studio-obsidian` | Primary Dark Canvas | `#0C0E11` | Terminal, web dark mode, hero banners, stickers |
| `sleeve-cream` | Primary Light Canvas | `#F4F1EA` | Editorial essays, W4 one-pager PDF, docs light mode |
| `machined-slate` | Card / Surface | `#161A20` | Evidence envelopes, code blocks, attribution tables |
| `etch-steel` | Structural `1px` Grid | `#262C36` | Asymmetric Swiss layout dividers, table hairlines |
| `photolith-amber` | **Primary Brand Accent** | `#F59E0B` | Logo mark, active stage indicator, cleanroom safe-light |
| `signal-emerald` | Verified / `GO` State | `#10B981` | `verify-chain: clean`, test `PASS`, critique `GO` |
| `vermilion-stop` | `HOLD` / Kill Switch | `#E11D48` | `mambo kill --all`, fail-closed refusals, budget stops |
| `alabaster-ink` | Primary Dark-Mode Text | `#F3F4F6` | High-legibility copy |
| `lead-gray` | Metadata & Hashes | `#8B949E` | `sha256:` prefixes, sequence numbers, timestamps |

### Typography
- **Display & Wordmark:** `Space Grotesk` (700) or `Syne` (700/800) — bold geometric character with unmistakable mid-century poster energy.
- **UI & Long-Form Prose:** `Inter` or `IBM Plex Sans` — clean, neutral, built for dense technical specs.
- **Evidence, CLI & Digests:** `Berkeley Mono` or `JetBrains Mono` (`font-variant-numeric: tabular-nums`) — every dollar figure and SHA-256 hash aligns vertically to the pixel.

### Signature Design Elements
1. **The LP-Spine Evidence Strip:** Every PR comment, README proof card, and dashboard row opens with a tight horizontal metadata bar styled like a Blue Note catalog number:  
   `MAMBO // LOT 01a21e49 · SEQ 115 · SPEND $0.92 · CRITIQUE GO · CHAIN CLEAN`
2. **Asymmetric Swiss Hero Grid:** Oversized `MAMBO` display type cropped tightly to a `1px` hairline grid, paired with an embedded, live-styled terminal transcript of `mambo verify-chain` and `mambo kill --all`.
3. **CLI Aesthetic:** Zero emojis. Crisp box-drawing frames (`┌─ MAMBO ─┐`), Photolith Amber tags for `[HOLD]`, Emerald for `[GO]`, Vermilion for `[REFUSED]`.
4. **Swag & Stickers:** Matte black 3×3" square vinyl sticker with the Photolith Amber interlocking `M`, hairline inner border, and tiny bottom catalog print: `CAT. NO. 001 // MOSTLY AUTONOMOUS`.

---

## Direction #2: "Braun / Teenage Engineering Control Deck"

*Dieter Rams Industrial Hardware Meets Exception-Based Autonomy*

**Concept Sheet:** [mambo-brand-02-braun-control-deck.jpg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-02-braun-control-deck.jpg)

![MAMBO Brand Direction 2 — Braun Control Deck](./assets/mambo-brand-02-braun-control-deck.jpg)

### The Big Idea
Every AI product in 2026 presents itself as a dark-mode chat window. **Direction #2 rejects the chat window visually.** It styles MAMBO as a **physical, light-mode anodized aluminum control deck** (think Dieter Rams' Braun T3 radio, Teenage Engineering's OP-1 synthesizer, and Oxide's physical hardware craft).

On a control deck, **"Mostly Autonomous"** makes immediate, visceral sense: you dial in the dollar ceiling (`$15.00`), click the physical risk-tier switch (`T0` / `T1` / `T2` / `T3`), press `RUN`, and know there is a big machined orange **`KILL --ALL`** switch right under your thumb.

### Logo System
- **Primary Mark ("The 5-Bar Toggle M"):** Five crisp vertical machined slots/bars whose staggered heights trace an unmistakable geometric **`M`**—representing the 5 letters of `MAMBO` and the 5 core pipeline stages (`plan · critique · code · review · test`)—anchored by a single **recessed Braun Signal Orange LED dot** (the human-exception light).
- **Wordmark:** Clean neo-grotesque lowercase or all-caps (`MAMBO`) engraved directly onto the anodized off-white chassis with micro-etched technical labels (`MODEL: RUST-CP · VER: 0.3`).

### Color Palette

| Token | Role | Hex | Usage |
|---|---|---|---|
| `anodized-alabaster` | **Primary Light Chassis** | `#EEEDE8` | Web landing page, docs, dashboard shell (instant differentiation!) |
| `brushed-stone` | Secondary Panel | `#E2E0D8` | Recessed control bays, sidebar, card frames |
| `crt-graphite` | Embedded Terminal Screen | `#1C1F22` | CLI blocks, JSON evidence envelopes, SQL ledger readouts |
| `chassis-charcoal` | Dark-Mode Shell | `#141517` | Optional dark mode for terminal-native engineers |
| `braun-orange` | **Primary Brand Accent** | `#FF4F00` | Exception LED, `KILL --ALL` switch, active toggle |
| `phosphor-green` | Pass / Clean LED | `#00C46A` | `verify-chain` green indicator, CI pass |
| `warning-ochre` | Hold / Revise LED | `#D97706` | Critique loop retry counter (`LOOP 2/3`) |
| `matte-ink` | Primary Ink | `#111213` | Crisp Braun-style high-contrast labels |

### Typography
- **Hardware Labels & Headlines:** `Neue Haas Grotesk` / `Helvetica Neue` / `Inter Tight` (uppercase micro-labels with wide tracking `+0.08em`: `DAILY SPEND CEILING`, `EVALUATOR INDEPENDENCE: ENFORCED`).
- **LCD Displays & Terminal:** `IBM Plex Mono` or `Space Mono`.

### Signature Design Elements
1. **The Physical Control Header:** The homepage hero isn't a vague gradient illustration—it's an interactive-looking hardware control panel displaying four live gauges: `BUDGET CAP ($50/DAY)`, `RISK TIER (T0–T3)`, `CHAIN HEAD (sha256:4b6f…)`, and a recessed orange `KILL --ALL` button.
2. **Light-First Differentiation:** 90% of AI devtool sites are pitch-black with neon glow. Landing on crisp Braun off-white aluminum with razor-sharp dark terminal insets makes MAMBO look immediately more serious, crafted, and trustworthy.
3. **Swag & Stickers:** Die-cut anodized-silver metallic sticker styled like a hardware serial-number plate: `MAMBO CONTROL PLANE // MOSTLY AUTONOMOUS // DO NOT REMOVE .LOCKEDFILES`.

---

## Direction #3: "Forensic Flight Recorder"

*Aviation Black-Box Telemetry & Cryptographic Proof*

**Concept Sheet:** [mambo-brand-03-flight-recorder.jpg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-03-flight-recorder.jpg)

![MAMBO Brand Direction 3 — Forensic Flight Recorder](./assets/mambo-brand-03-flight-recorder.jpg)

### The Big Idea
Why are aircraft "black boxes" actually painted **international safety orange**? So investigators can pull the indestructible evidence record straight out of the wreckage.

**Direction #3** plays the ultimate deadpan contrast: a tool cheerfully called **MAMBO** (*Mostly Autonomous*) wrapped in the austere, unmistakable visual language of an **aerospace flight data recorder and cryptographic ledger**. Every incident, critique hold, cost overrun, and merge approval looks like an official black-box manifest.

### Logo System
- **Primary Mark ("The Black-Box Telemetry Seal"):** An octagonal aerospace certification badge containing a stark angular **`M`** drawn as a continuous **telemetry waveform / hash-chain link**, flanked by micro-tick registration marks.
- **Wordmark:** Condensed aerospace-stencil sans (`DIN Next Bold` or `Barlow Semi Condensed Bold`) paired with stamped certification tags (`EVIDENCE-ENVELOPE.V2 // INSERT-ONLY`).

### Color Palette

| Token | Role | Hex | Usage |
|---|---|---|---|
| `cockpit-void` | Primary Background | `#080A0D` | Main dark canvas |
| `bulkhead-slate` | Elevated Surface | `#11161D` | Flight-data tables, PR comment previews |
| `panel-seam` | Precision Grid Line | `#1E2631` | Schematic borders, telemetry rows |
| `flight-orange` | **Primary Brand Accent** | `#FF5A1F` | Black-box safety orange — primary logo, critical callouts |
| `telemetry-cyan` | Cryptographic Binding | `#22D3EE` | SHA-256 digests, three-way digest binding lines |
| `nominal-green` | Verified / Clean | `#22C55E` | `verify-chain: clean`, consistency checks |
| `fault-crimson` | Hard Refusal / Escalation | `#EF4444` | Secret-scan refusal, budget refusal, deletion guard block |
| `titanium-white` | Primary Text | `#F8FAFC` | Crisp cockpit legibility |

### Typography
- **Headings & Spec Headers:** `Barlow Semi Condensed` (600/700) or `DIN Next` — aerospace instrumentation authority.
- **Telemetry & Evidence:** `JetBrains Mono` — crisp hex digests, UTC timestamps, sequence numbers.

### Signature Design Elements
1. **The Black-Box Incident Card:** The flagship proof section of the site renders live factory incidents (`01a22a1c` 4× critique hold at `$0.68`, `E3-08` container skew, `E2-22` tracked-but-ignored file guard) as authentic **NTSB-style Flight Data Manifests**.
2. **Three-Way Digest Binding Schematic:** Cyan vector lines visually locking `PLAN SHA-256` ↔ `RESULT-TREE SHA-256` ↔ `COMMIT SHA-256` on a dark aerospace blueprint grid.
3. **Swag & Stickers:** High-visibility Flight-Recorder Orange rectangular decal with heavy black stencil text: `FLIGHT DATA RECORDER — DO NOT MUTATE // MAMBO (MOSTLY AUTONOMOUS)`.

---

## Voice & Copy System (Shared Across All 3 Directions)

- **Hero Headline:**
  > **MAMBO**  
  > *Mostly Autonomous, Managed Build Orchestration.*  
  > A coding agent is a power tool. MAMBO is the factory that operates power tools.
- **Voice Rule:** Dry, surgical, zero hype. Let *"Mostly Autonomous"* carry the entire wink—everything beneath it speaks in hard numbers (`$0.92`, `76 invariant tests`, `64 concurrent budget tasks`, `UPDATE permission denied`).
- **The Signature Tagline Pair:**
  - *Developer-facing:* **"Mostly autonomous. Always auditable."**
  - *Enterprise-facing:* **"Ask your agent harness for its incident ledger."**



---

## Round 2 — Three Additional Directions (Breaking Out of the Orange-`M`-on-Black Rut)

*Self-critique of Round 1:* Direction #2 (*Braun Control Deck*) is genuinely strong, especially its tactile hardware UI panel, while Direction #1 drifted toward a generic folded-ribbon dark-mode `M` and Direction #3 leaned too close to cybersecurity stencil cliché. Directions #4, #5, and #6 below abandon the orange-`M`-on-black box completely and explore three museum-grade visual territories that *only* **MAMBO** (*Mostly Autonomous, Managed Build Orchestration*) can own.

| Rank (Overall) | Direction | Visual Heritage | Primary Palette | Logo Concept |
|---|---|---|---|---|
| **#4 (New Contender)** | **Vignelli Swiss Transit Control** | Massimo Vignelli 1972 NYC Subway Map × SBB Swiss Federal Railways clock (`Mondaine`) | Railway Porcelain White `#FAFAFA`, Track Black `#0A0A0A`, Signal Red `#D90429`, Cobalt Line `#0052CC`, Verify Green `#00875A` | **The Interlocking Rail Switch + Red Stop Paddle:** Bold black track junction with a single unmistakable Swiss Railway Red circular signal dot |
| **#5 (New Contender)** | **Havana / Paul Rand Modernist Print** | 1960s Havana modernist graphic posters (Felix Beltrán) × Paul Rand flat-ink geometric minimalism | Archival Bone `#F5EFE6`, Carbon Ink `#121212`, Havana Cobalt `#1B3B82`, Coral Vermilion `#E84A27`, Ochre Gold `#E6A817` | **The Counterpoint Ratchet Mark:** Interlocking flat-ink geometric half-arcs suggesting both a mechanical ratchet and a two-step call-and-response rhythm |
| **#6 (New Contender)** | **Bell Labs Punch-Card & Phosphor** | 1974 Bell Labs Unix Technical Manuals × IBM 80-column punch cards × Oxide P31 rack phosphor | Manila Card Stock `#EDE7D5`, Terminal Pitch `#090B09`, Oxide Phosphor Green `#4ADE80`, Carbon Typewriter `#141413`, Interrupt Red `#DC2626` | **The 5×3 Perforated Matrix:** Punched rectangular apertures tracing an abstract `M` that renders 1:1 natively in terminal ASCII/UTF-8 block characters |

---

## Direction #4: "Vignelli Swiss Transit Control"

*1972 NYC Subway Schematic Meets SBB Swiss Railway Precision*

**Concept Sheet:** [mambo-brand-04-vignelli-transit.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-04-vignelli-transit.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-04-vignelli-transit.svg))

![MAMBO Brand Direction 4 — Vignelli Swiss Transit Control](./assets/mambo-brand-04-vignelli-transit.png)

### The Big Idea
Your software assembly line (`intake → plan ⇄ critique → happy-gate → code ⇄ review → test → publish`) is literally a **railroad interlocking system**: trains only enter the next block when the signal turns green, a loop routes back to the inspection yard until clean, and the red stop paddle halts the whole line on demand.

Inspired by Massimo Vignelli's 1972 NYC Subway Map and the Swiss Federal Railways (`SBB`) station clock, **Direction #4** makes MAMBO look like **50-year public infrastructure**, not a fleeting AI startup.

### Logo & Visual System
- **Logo Mark ("The Rail Interlock & Red Paddle"):** Thick black geometric parallel transit lines splitting through a crisp 45° switch junction, guarded by one bold **Swiss Signal Red (`#D90429`) circular stop-paddle dot**. No cliché folded letters.
- **Wordmark:** Bold `Helvetica Neue` set beneath a thick horizontal black station-sign bar (`4px` solid rule), exactly like Vignelli's subway signage.
- **Signature Visual Artifact:** The **Pipeline Transit Map**—Cobalt Express line (`PLAN / CRITIQUE`), Green Local line (`CODE / REVIEW / TEST`), circular station stops for each gate, and a red signal box at `KILL --ALL / HOLD`.
- **Palette:** `Railway Porcelain` `#FAFAFA`, `Track Black` `#0A0A0A`, `Signal Vermilion Red` `#D90429`, `Cobalt Express` `#0052CC`, `Verify Green` `#00875A`.

---

## Direction #5: "Havana / Paul Rand Modernist Print"

*Mid-Century Flat-Ink Silkscreen Modernism Meets Forensic Code Proof*

**Concept Sheet:** [mambo-brand-05-havana-modernist.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-05-havana-modernist.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-05-havana-modernist.svg))

![MAMBO Brand Direction 5 — Havana Paul Rand Modernist Print](./assets/mambo-brand-05-havana-modernist.png)

### The Big Idea
Stop running away from the cultural warmth of the word **MAMBO**—elevate it to **MoMA-grade 1960s modernist graphic design** (Felix Beltrán's iconic Havana posters + Paul Rand's IBM/NeXT corporate marks). Zero kitsch, zero cartoons—pure geometric flat-ink color blocking, bold negative space, and tactile archival paper paired with deadpan Rust/Postgres proof data.

### Logo & Visual System
- **Logo Mark ("The Counterpoint Ratchet"):** Two bold, interlocking geometric modular shapes (a Cobalt arc and a Coral Vermilion tooth) locking around a crisp central pin—simultaneously evoking a **mechanical ratchet gear**, a **keyway**, and **two-step call-and-response rhythm**.
- **Wordmark:** High-contrast geometric display typography with mid-century warmth (`Futura Bold` / `Avant Garde` / `Neue Kabel`) set over razor-clean monospace technical metadata.
- **Signature Visual Artifact:** Bold flat-ink silkscreen **Release Cards & Essay Covers** on `Archival Bone Paper` (`#F5EFE6`), turning every incident postmortem (`E3-08`, `SEQ 115 · $0.92`) into collectible engineering print art.
- **Palette:** `Archival Bone` `#F5EFE6`, `Carbon Ink` `#121212`, `Havana Cobalt` `#1B3B82`, `Coral Vermilion` `#E84A27`, `Ochre Gold` `#E6A817`.

---

## Direction #6: "Bell Labs Punch-Card & Phosphor"

*1974 Unix Technical Monograph Meets IBM 80-Column Evidence Card*

**Concept Sheet:** [mambo-brand-06-bell-labs-punchcard.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-06-bell-labs-punchcard.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-06-bell-labs-punchcard.svg))

![MAMBO Brand Direction 6 — Bell Labs Punch-Card and Phosphor](./assets/mambo-brand-06-bell-labs-punchcard.png)

### The Big Idea
Strip away every ounce of modern SaaS marketing gloss and channel **1974 Bell Labs Unix manuals, vintage IBM 80-column punch cards, and Oxide Computer rack telemetry**. Hardcore Rust, Postgres, and distributed-systems engineers trust artifacts that look like real computing history rather than startup pitch decks.

### Logo & Visual System
- **Logo Mark ("The Perforated Punch-Card Matrix"):** A crisp 5×3 grid of rectangular punch-card perforations that forms an abstract, unmistakable **`M`** while doubling as a binary hash-digest pattern—designed so it renders identically as an SVG icon, a laser-cut punch card, and raw UTF-8 terminal block art.
- **Wordmark:** Authentic technical-manual monospace (`IBM Plex Mono Bold` or `Univers` paired with crisp numbered section headers: `§01 INTAKE · §02 CRITIQUE · §03 EVIDENCE`).
- **Signature Visual Artifact:** **The 80-Column Manila Evidence Card**—an authentic beveled-corner IBM punch card on `#EDE7D5` stock displaying punched columns across the top and printed audit lines below: `LOT 01A21E49 // SEQ 0115 // COST $0.92 // CHAIN CLEAN // NO UPDATE-DELETE`.
- **Palette:** `Manila Punch-Card` `#EDE7D5`, `Terminal Pitch` `#090B09`, `Oxide Phosphor Green` `#4ADE80`, `Carbon Typewriter` `#141413`, `Interrupt Red` `#DC2626`.


---

## Round 3 — Three Dance-Driven Directions (Celebrating MAMBO the Dance — Without Kitsch)

*Design thesis:* Mambo is not chaotic freestyle; it is one of the most structured partner dances ever invented. Its defining law is **"Break on 2"** (`1 [pause] → 2 [BREAK!] → 3 [recover] → 4 [close/hold]`)—a tight **Lead & Follow** call-and-response where every step snaps back to a strict beat. That maps 1:1 to an autonomous software factory where the builder leads, an independent critic breaks and checks, and the pipeline holds until verified.

| Direction | Dance Heritage | Primary Palette | Logo Concept |
|---|---|---|---|
| **#7 — The Step Chart** | 1950s ballroom footwork instruction manuals (Arthur Murray diagrams) × Swiss editorial blueprint | Dance Manual Cream `#FAF6EE`, Ballroom Ink `#141414`, Break-on-2 Crimson `#D62828`, Lead Navy `#1D3557`, Floor Brass `#C9972B` | **The Break-on-2 Footprint Pair:** Minimalist solid-navy (Lead) and outlined-crimson (Follow) geometric shoe-sole silhouettes linked by a crisp dotted pivot arc and a bold `2` beat badge |
| **#8 — Saul Bass / Palladium Ballroom** | 1950s NYC Palladium Ballroom (*"Home of the Mambo"*) × Saul Bass kinetic cut-paper modernism | Palladium Charcoal `#181615`, Marquee White `#F7F2E8`, Tito Vermilion `#E63926`, Spotlight Ochre `#F2B705`, Turquoise Cue `#1CA39E` | **The Syncopated Partner Spin:** Two expressive cut-paper angular partner forms leaning in a dynamic cross-body spin, paired with syncopated off-beat `M A M B O` lettering |
| **#9 — Midnight Vinyl & On-2 Beat Grid** | Late-night 2am Havana/NYC supper club × 45 RPM vinyl center labels × 8-count *On-2* choreography grid | Midnight Vinyl `#0D0C10`, Mahogany Slate `#1A171C`, Spotlight Brass `#E5A93C`, Velvet Rose `#E03E52`, Ivory Label `#F3ECE0`, Emerald Cue `#2EC4B6` | **The On-2 Vinyl Orbit:** Concentric 45 RPM vinyl grooves notched at Beats 2 and 6 around two interlocking orbital partner arcs spinning around a central brass spindle |

---

## Direction #7: "The Step Chart"

*1950s Ballroom Footwork Manual Meets Architectural Blueprint*

**Concept Sheet:** [mambo-brand-07-step-chart.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-07-step-chart.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-07-step-chart.svg))

![MAMBO Brand Direction 7 — The Step Chart](./assets/mambo-brand-07-step-chart.png)

### The Big Idea
Classic 1950s ballroom instruction diagrams are already iconic works of technical graphic design: clean numbered left/right footprint outlines connected by crisp dotted arcs showing exactly where to step, where to break, and where to hold.

**Direction #7** turns the **Mambo Basic ("Break on 2")** into MAMBO's signature visual language:
- **Beat 1 (Pause / Intake):** Ticket lint (`$0.00`)
- **Beat 2 (THE BREAK!):** Independent Adversarial Critique Gate
- **Beat 3 (Recover / Build):** Sandboxed Code, Review & Test
- **Beat 4 (Hold / Ship):** Verified Hash Chain & Branch/PR

---

## Direction #8: "Saul Bass / Palladium Ballroom"

*1950s NYC Palladium Marquee Energy × Kinetic Paper-Cut Modernism*

**Concept Sheet:** [mambo-brand-08-palladium-bass.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-08-palladium-bass.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-08-palladium-bass.svg))

![MAMBO Brand Direction 8 — Saul Bass Palladium Ballroom](./assets/mambo-brand-08-palladium-bass.png)

### The Big Idea
From 1948 to 1966, the Palladium Ballroom on Broadway was the *"Home of the Mambo."* At the exact same moment in graphic design history, **Saul Bass** invented kinetic mid-century modernism using expressive cut-paper silhouettes and slightly off-beat, bouncing typography.

**Direction #8** brings that unapologetic swagger to developer tooling—abstract geometric partner silhouettes caught mid-spin, syncopated `M A M B O` lettering, and marquee-style release bills packed with deadpan Rust/Postgres proof numbers.

---

## Direction #9: "Midnight Vinyl & On-2 Beat Grid"

*2am Supper-Club 45 RPM Vinyl × 8-Count Choreography Sequencer*

**Concept Sheet:** [mambo-brand-09-midnight-on2.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-09-midnight-on2.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-09-midnight-on2.svg))

![MAMBO Brand Direction 9 — Midnight Vinyl and On-2 Beat Grid](./assets/mambo-brand-09-midnight-on2.png)

### The Big Idea
A sleek, late-night dark-mode identity anchored in **mambo vinyl culture and the 8-count choreography measure**. The logo notches concentric 45 RPM vinyl grooves at Beats 2 and 6 (the exact break beats of *On-2* mambo), and every pipeline run renders like a collectible **45 RPM center record label** (`SIDE A · LOT 01a21e49 · SEQ 115 · $0.92 · CHAIN CLEAN`).


---

## Verbal & Editorial Hook: The *Hitchhiker's Guide* Layer ("Mostly Autonomous")

*"Mostly Autonomous"* naturally echoes Douglas Adams' *"Mostly Harmless."* Used with **dry, deadpan restraint** (verbal wit and 2–3 surgical Easter eggs—**never** sci-fi spaceship clipart), it gives MAMBO an unforgettable engineering voice that pairs effortlessly with the dance visuals:

1. **The Cover Entry (README / Landing Page Opigraph):**
   > *"The entry for MAMBO was recently expanded from `Autonomous` to **`Mostly Autonomous`**—because the merge button still belongs to a human, the critique model is forbidden from grading its own work, and `mambo kill --all` is always one command away."*
2. **The Deep Thought Problem (Ticket Lint & Discovery-First Planning Hook):**
   > *"Coding harnesses are Deep Thought: hand them a vague prompt and they will happily burn \$40 generating a confident, unverified `42`. MAMBO lints the question at \$0.00 before a single token leaves the gateway."*
3. **The `"DON'T PANIC"` Recovery Runbook & Kill Switch (`SALSA-3-03`, Audit Row 3.11):**
   - Title `docs/operations/runbooks.md` **"DON'T PANIC — Operator Recovery & Kill-Switch Runbook."**
   - Stamp the emergency stop button or daily-ceiling alert banner with understated micro-copy: `DON'T PANIC · FAIL-CLOSED`.
4. **The Boundary Rule:** Keep the *Hitchhiker's* angle strictly in **copy, runbooks, and CLI micro-wit**. Let the **Mambo Dance** system (#7 *The Step Chart* or #9 *Midnight Vinyl & On-2*) own 100% of the visual identity so the brand stays cohesive rather than mixing two visual themes.


---

## Round 3 — Three Dance-Driven Directions (Celebrating MAMBO the Dance — Without Kitsch)

*Design thesis:* Mambo is not chaotic freestyle; it is one of the most structured partner dances ever invented. Its defining law is **"Break on 2"** (`1 [pause] → 2 [BREAK!] → 3 [recover] → 4 [close/hold]`)—a tight **Lead & Follow** call-and-response where every step snaps back to a strict beat. That maps 1:1 to an autonomous software factory where the builder leads, an independent critic breaks and checks, and the pipeline holds until verified.

| Direction | Dance Heritage | Primary Palette | Logo Concept |
|---|---|---|---|
| **#7 — The Step Chart** | 1950s ballroom footwork instruction manuals (Arthur Murray diagrams) × Swiss editorial blueprint | Dance Manual Cream `#FAF6EE`, Ballroom Ink `#141414`, Break-on-2 Crimson `#D62828`, Lead Navy `#1D3557`, Floor Brass `#C9972B` | **The Break-on-2 Footprint Pair:** Minimalist solid-navy (Lead) and outlined-crimson (Follow) geometric shoe-sole silhouettes linked by a crisp dotted pivot arc and a bold `2` beat badge |
| **#8 — Saul Bass / Palladium Ballroom** | 1950s NYC Palladium Ballroom (*"Home of the Mambo"*) × Saul Bass kinetic cut-paper modernism | Palladium Charcoal `#181615`, Marquee White `#F7F2E8`, Tito Vermilion `#E63926`, Spotlight Ochre `#F2B705`, Turquoise Cue `#1CA39E` | **The Syncopated Partner Spin:** Two expressive cut-paper angular partner forms leaning in a dynamic cross-body spin, paired with syncopated off-beat `M A M B O` lettering |
| **#9 — Midnight Vinyl & On-2 Beat Grid** | Late-night 2am Havana/NYC supper club × 45 RPM vinyl center labels × 8-count *On-2* choreography grid | Midnight Vinyl `#0D0C10`, Mahogany Slate `#1A171C`, Spotlight Brass `#E5A93C`, Velvet Rose `#E03E52`, Ivory Label `#F3ECE0`, Emerald Cue `#2EC4B6` | **The On-2 Vinyl Orbit:** Concentric 45 RPM vinyl grooves notched at Beats 2 and 6 around two interlocking orbital partner arcs spinning around a central brass spindle |

---

## Direction #7: "The Step Chart"

*1950s Ballroom Footwork Manual Meets Architectural Blueprint*

**Concept Sheet:** [mambo-brand-07-step-chart.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-07-step-chart.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-07-step-chart.svg))

![MAMBO Brand Direction 7 — The Step Chart](./assets/mambo-brand-07-step-chart.png)

### The Big Idea
Classic 1950s ballroom instruction diagrams are already iconic works of technical graphic design: clean numbered left/right footprint outlines connected by crisp dotted arcs showing exactly where to step, where to break, and where to hold.

**Direction #7** turns the **Mambo Basic ("Break on 2")** into MAMBO's signature visual language:
- **Beat 1 (Pause / Intake):** Ticket lint (`$0.00`)
- **Beat 2 (THE BREAK!):** Independent Adversarial Critique Gate
- **Beat 3 (Recover / Build):** Sandboxed Code, Review & Test
- **Beat 4 (Hold / Ship):** Verified Hash Chain & Branch/PR

---

## Direction #8: "Saul Bass / Palladium Ballroom"

*1950s NYC Palladium Marquee Energy × Kinetic Paper-Cut Modernism*

**Concept Sheet:** [mambo-brand-08-palladium-bass.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-08-palladium-bass.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-08-palladium-bass.svg))

![MAMBO Brand Direction 8 — Saul Bass Palladium Ballroom](./assets/mambo-brand-08-palladium-bass.png)

### The Big Idea
From 1948 to 1966, the Palladium Ballroom on Broadway was the *"Home of the Mambo."* At the exact same moment in graphic design history, **Saul Bass** invented kinetic mid-century modernism using expressive cut-paper silhouettes and slightly off-beat, bouncing typography.

**Direction #8** brings that unapologetic swagger to developer tooling—abstract geometric partner silhouettes caught mid-spin, syncopated `M A M B O` lettering, and marquee-style release bills packed with deadpan Rust/Postgres proof numbers.

---

## Direction #9: "Midnight Vinyl & On-2 Beat Grid"

*2am Supper-Club 45 RPM Vinyl × 8-Count Choreography Sequencer*

**Concept Sheet:** [mambo-brand-09-midnight-on2.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-09-midnight-on2.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-09-midnight-on2.svg))

![MAMBO Brand Direction 9 — Midnight Vinyl and On-2 Beat Grid](./assets/mambo-brand-09-midnight-on2.png)

### The Big Idea
A sleek, late-night dark-mode identity anchored in **mambo vinyl culture and the 8-count choreography measure**. The logo notches concentric 45 RPM vinyl grooves at Beats 2 and 6 (the exact break beats of *On-2* mambo), and every pipeline run renders like a collectible **45 RPM center record label** (`SIDE A · LOT 01a21e49 · SEQ 115 · $0.92 · CHAIN CLEAN`).


---

## Verbal & Editorial Hook: The *Hitchhiker's Guide* Layer ("Mostly Autonomous")

*"Mostly Autonomous"* naturally echoes Douglas Adams' *"Mostly Harmless."* Used with **dry, deadpan restraint** (verbal wit and 2–3 surgical Easter eggs—**never** sci-fi spaceship clipart), it gives MAMBO an unforgettable engineering voice that pairs effortlessly with the dance visuals:

1. **The Cover Entry (README / Landing Page Opigraph):**
   > *"The entry for MAMBO was recently expanded from `Autonomous` to **`Mostly Autonomous`**—because the merge button still belongs to a human, the critique model is forbidden from grading its own work, and `mambo kill --all` is always one command away."*
2. **The Deep Thought Problem (Ticket Lint & Discovery-First Planning Hook):**
   > *"Coding harnesses are Deep Thought: hand them a vague prompt and they will happily burn \$40 generating a confident, unverified `42`. MAMBO lints the question at \$0.00 before a single token leaves the gateway."*
3. **The `"DON'T PANIC"` Recovery Runbook & Kill Switch (`SALSA-3-03`, Audit Row 3.11):**
   - Title `docs/operations/runbooks.md` **"DON'T PANIC — Operator Recovery & Kill-Switch Runbook."**
   - Stamp the emergency stop button or daily-ceiling alert banner with understated micro-copy: `DON'T PANIC · FAIL-CLOSED`.
4. **The Boundary Rule:** Keep the *Hitchhiker's* angle strictly in **copy, runbooks, and CLI micro-wit**. Let the **Mambo Dance** system (#7 *The Step Chart* or #9 *Midnight Vinyl & On-2*) own 100% of the visual identity so the brand stays cohesive rather than mixing two visual themes.


---

## Round 4 — The Remix Suite (#10, #11, #12)

*Synthesis brief:* Combine **Board #1's interlocking geometric `M` & tight heavy wordmark**, **Board #8's off-kilter syncopated cut-paper swagger** (strictly zero people/figures), and **Board #9's dark midnight theme, 45 RPM vinyl record motif, and On-2 choreography rhythm**—with subtle *Hitchhiker's Guide* deadpan micro-copy (`MOSTLY AUTONOMOUS`, `DON'T PANIC`).

| Remix | Core Formula | Standout Feature | Assets |
|---|---|---|---|
| **#10 — Blue Note 45** *(Top Remix Pick)* | Interlocking `M` centered inside a notched 45 RPM vinyl disc + off-kilter -2.5° wordmark & angled cut-paper strip | **LP Record Sleeve Release Card** (Record Sleeve Cream `#F4F1EA` with peeking black vinyl disc & angled Vermilion wedge) + full 45 RPM center-label evidence disc | [PNG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-10-blue-note-45.png) · [SVG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-10-blue-note-45.svg) |
| **#11 — The Off-Beat Sequencer** | Leaning interlocking `M` + **"Break on 2" wordmark** (letter `A` shifted off-beat in amber) + dark 8-count choreography sequencer | **Off-kilter `BREAK ON 2` / `BREAK ON 6` stamps** over the 8-count UI grid + dark/cream **Perforated Ballroom Evidence Stub** | [PNG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-11-offbeat-sequencer.png) · [SVG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-11-offbeat-sequencer.svg) |
| **#12 — Turntable Monolith** | Razor-clean interlocking `M` nested in a broken brass/rose 45 RPM vinyl ring + single tilted vermilion tape subtitle | **Minimalist Turntable Run Card** with sleek brass tonearm + tilted `CHAIN VERIFIED` rubber stamp + twin collectible vinyl/LP stickers | [PNG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-12-turntable-monolith.png) · [SVG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-12-turntable-monolith.svg) |

---

## Remix #10: "Blue Note 45"

**Concept Sheet:** [mambo-brand-10-blue-note-45.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-10-blue-note-45.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-10-blue-note-45.svg))

![MAMBO Remix 10 — Blue Note 45](./assets/mambo-brand-10-blue-note-45.png)

---

## Remix #11: "The Off-Beat Sequencer"

**Concept Sheet:** [mambo-brand-11-offbeat-sequencer.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-11-offbeat-sequencer.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-11-offbeat-sequencer.svg))

![MAMBO Remix 11 — The Off-Beat Sequencer](./assets/mambo-brand-11-offbeat-sequencer.png)

---

## Remix #12: "Turntable Monolith"

**Concept Sheet:** [mambo-brand-12-turntable-monolith.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-12-turntable-monolith.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-12-turntable-monolith.svg))

![MAMBO Remix 12 — Turntable Monolith](./assets/mambo-brand-12-turntable-monolith.png)


---

## Round 5 — Direction #13: "Blue Note Cleanroom // Off-Kilter Edition" (No Turntable)

*Finalized synthesis:* Faithfully reproduces **Board #1's folded-ribbon stylized `M` logo** (now in flush, infinitely scalable standalone vector SVGs) and **exact Board #1 color palette** (`#0C0E11`, `#F4F1EA`, `#F59E0B`, `#10B981`, `#E11D48`), paired with **Board #10's off-kilter cut-paper stylings** (`-2.5°` wordmark tilt, angled Photolith Amber subtitle strip, syncopated swatches, diagonal Sleeve Cream proof card, and tilted `DON'T PANIC` / `VERIFY-CHAIN` decals)—with **zero turntable/vinyl elements**.

- **Brand Sheet:** [mambo-brand-13-blue-note-offkilter.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-13-blue-note-offkilter.png) ([SVG source](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-13-blue-note-offkilter.svg))
- **Standalone Color Logo:** [mambo-logo-mark.svg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-logo-mark.svg) ([PNG preview](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-logo-mark.png))
- **Standalone Monochrome Logo (for light surfaces):** [mambo-logo-mark-mono.svg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-logo-mark-mono.svg)

![MAMBO Brand #13 — Blue Note Cleanroom Off-Kilter Edition](./assets/mambo-brand-13-blue-note-offkilter.png)
