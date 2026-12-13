# P5 manual setup checklist

This checklist records steps that synthetic tests and repository code cannot complete. The current P5 branch proves a synthetic interaction path; it does not mean LIA is installed or ready on a user's desktop. Do not mark a live gate Passed from this checklist alone.

## Owner decisions before a live desktop trial

- Choose the character's visual identity and approve the source asset, redistribution rights, and any required attribution. The current Godot app draws a neutral procedural placeholder and bundles no character model.
- Confirm the exact Godot editor/runtime and export-template versions, platform export target, and hashes. The repository's 4.7.2 reference is not proof that it is installed or selected.
- Confirm target hardware and GPU tier before evaluating local speech or language models. Select supported languages and whether any hosted evaluation is allowed, including budget and time box.
- Decide the project license. No license is selected by the P5 implementation.

## Per-machine installation and commissioning

1. Install the selected Godot runtime/export templates and build the presentation app from this repository revision.
2. Build the Rust agent with `cargo build -p lia-device-agent`. Start Godot first, then start the agent with `LIA_RENDERER_PID` set to that Godot process's PID. The agent rejects same-UID sibling processes and binds the endpoint only under the user's private `XDG_RUNTIME_DIR`.
3. For a no-effect local trial, run `LIA_RENDERER_PID=<godot-pid> cargo run -p lia-device-agent -- --mock-compositor`. For a Hyprland trial, omit `--mock-compositor`; the agent discovers `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock` and follows `.socket2.sock` events. The default runtime authority permits R0/R1 presentation and conversation controls only; R3 window moves remain denied until an approved current permission authority is integrated.
4. The database defaults to `$XDG_DATA_HOME/lia/agent.db` (or `$HOME/.local/share/lia/agent.db`). `--db PATH` overrides it only when its parent already exists, is owned by the current user, and has mode `0700`. Migrations run on open; the database is restricted to mode `0600`.
5. Confirm the hello/ready handshake, fresh snapshot, disconnect indication, and reconnect behavior. In the toggleable controls panel, try a text message and `/memory save <low-sensitivity preference>`, `/memory show`, and `/memory delete`.
6. In the Godot editor, import the approved character asset, map its expressions and poses to the bounded presentation schema, configure transparent-window rendering, and verify DPI/scaling and drag/pin/lock behavior. Keep the placeholder enabled until the replacement is reviewed.
7. Run a supervised live trial with synthetic providers first. Exercise text input, push-to-talk only if an approved capture path is installed, pause/stop, all five operation outcomes, preference inspect/delete, and compositor restart. Do not enable a real model or speech provider until its candidate and egress terms are approved.
8. Run the complete live procedures for `IPC-01`, `GODOT-01`, `ADAPTER-01`, `HYPR-01`, `HYPR-02`, `MODEL-01`, `SPEECH-01`, and `MEM-01` as applicable. Retain only redacted evidence, exact build/tool versions, hashes, failures, limits, and reviewer sign-off under `evidence/`; update the conformance matrix only after review.

## Current known limits

- The procedural avatar is a setup placeholder, not the final character and not evidence of imported-asset behavior.
- The checked-in Godot app currently has lifecycle/IPC scaffolding; a live audio capture and playback implementation still needs a separately reviewed provider/device integration.
- The default local runtime has no R3 permission grants; it demonstrates denial and cannot move a desktop window until an approved permission authority is integrated.
- A Godot executable is not present in the development environment used for this change, so editor import, rendering, and live IPC commissioning were not verified here.
- Synthetic acceptance and retained synthetic evidence do not replace physical-machine gate execution.
