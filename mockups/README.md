# ZagSIP Rust UI Framework Mockups

Four standalone, interactive mockups of the ZagSIP Workspace sharing the exact same state, sample SIP traffic, and dark/light design tokens ([shared/src/lib.rs](shared/src/lib.rs)):

- **GPUI** (`gpui-app`, `gpui-ce 0.3`)
- **egui** (`egui-app`, `eframe 0.38`)
- **Iced** (`iced-app`, `iced 0.14`)
- **Floem** (`floem-app`, `floem 0.2`)

## Run any mockup

```sh
# 1. GPUI (Zed's GPU-accelerated framework)
cargo run --manifest-path mockups/gpui-app/Cargo.toml

# 2. egui (immediate-mode GPU GUI)
cargo run --manifest-path mockups/egui-app/Cargo.toml

# 3. Iced (Elm-architecture GPU GUI)
cargo run --manifest-path mockups/iced-app/Cargo.toml

# 4. Floem (fine-grained reactive GUI)
cargo run --manifest-path mockups/floem-app/Cargo.toml
```

## What you can try in every mockup

- Toggle **Dark / Light** theme in the top-right corner
- Click the **Account** pill (`Work PBX · TLS`) to cycle accounts & log switch events
- Toggle **Disconnect / Connect**
- Interact with the **Active Call** card (**Mute**, **Hold**, **Hang up**)
- Click **Simulate Incoming** to preview an incoming call (**Answer** / **Decline**)
- Click **dialpad keys** (types digits when idle; emits RFC4733 DTMF logs while in a call)
- Click **Recent calls** to populate the dialer, then click **Start Call**
- Filter **SIP Traffic** by direction (`SIP`, `Inbound`, `Outbound`, `Events`, `All`) and click any row to inspect raw SIP headers & SDP
- Switch tabs (`Workspace`, `History`, `Settings`, `AI Access`)
