# Working on GPrint

GPrint is a browser-to-printer bridge. This repository contains one Rust 2021 crate and its hardware design. The current transport connects WebSocket clients to TCP printers. The USB-host board design is present, and direct printer-control firmware is a longer-term goal.

## Software

- Keep the default library compatible with `no_std` and `alloc`. Share protocol and state logic across the host, ESP32-C6, and FreeRTOS runtimes.
- `src/http.rs`, `src/ws.rs`, and `src/state.rs` define the browser interface. Preserve the JSON control messages on `/ws` and the two-byte big-endian channel ID on binary messages. Stream print jobs in chunks.
- Keep printer state consistent across clients. A completed job stays in `done_needs_clear` until the bed is cleared. Printer-specific job generation belongs to the client.
- The `host` feature uses standard TCP sockets. The standalone ESP32-C6 binary uses Embassy and esp-radio. The separate `freertos` integration exposes C functions through `include/gprint.h`. Keep the Rust exports, header, and CMake component in sync.
- Keep the bridge build self-contained. The embedded status page lives in `assets/index.html`. The files in `assets/gslicer/` support the original GSlicer browser client and its public asset names.

## Hardware

Keep editable board sources and fabrication outputs together in `hardware/usb-host-bridge/`. The design generator defines the components, connections, and geometry. When changing the design, regenerate and inspect its KiCad files, Gerbers, drill, BOM, placement list, previews, and stencil. Run the generator in a scratch copy when verifying an import since it assigns fresh KiCad UUIDs. Record pin or board changes in the board guide and update affected firmware. The hardware and software share the root AGPL-3.0-or-later license.

## Verification

Run commands from the crate root. The firmware build requires `AP_PASS`, and any 8–63 character value works for verification.

```sh
cargo check --locked --lib --target riscv32imac-unknown-none-elf
cargo test --locked --features host
AP_PASS=verify-only cargo build --locked --release --features esp32c6 --target riscv32imac-unknown-none-elf --bin gprint-esp32c6
cargo rustc --locked --lib --release --features freertos-runtime --target riscv32imac-unknown-none-elf --crate-type staticlib
```

Use doctests to show how public protocol operations work and integration tests for behavior that spans a browser and printer connection. The host integration tests need loopback sockets. Distinguish simulated printer tests, cross-builds, and tests on physical hardware when reporting results.

## Working with Arc

Read the implementation and board sources before advising on a change. Use direct language, give the reason for technical decisions, and raise disagreements with concrete evidence. Keep changes focused and respect concurrent edits. Put specification rules and their rationale next to the implementation. Commit each coherent change and credit agent contributions with a co-author trailer.

## Beta Feedback

- Beta testers install nothing. They sign in to the GSlicer site with GitHub, add the space's printers with an invite link or its QR code, and print from a browser, then report how easy that was as GitHub issues that use the form in `.github/ISSUE_TEMPLATE/usability.yml`.
- When a tester asks you to log beta feedback, or runs `/feedback` in Claude Code, follow `.agents/skills/beta-feedback/SKILL.md`. Keep the detailed steps there, not here.
- Draft the issue locally and redact passwords, invite links and codes, account names, IP addresses and personal paths. Show the tester the exact title, labels and body, and run `gh issue create` only after they say yes.
- Agent-filed issues use the form's labels and `### ` headings in form order. GSlicer uses the same form, so triage agents can read both repositories with `gh issue list --label beta --json number,title,body,labels`.
