# P5 manual setup checklist

This checklist records steps that synthetic tests and repository code cannot complete. The current P5 branch proves a synthetic interaction path; it does not mean LIA is installed or ready on a user's desktop. Do not mark a live gate Passed from this checklist alone.

## Owner decisions before a live desktop trial

- Choose the character's visual identity and approve the source asset, redistribution rights, and any required attribution. The current Godot app draws a neutral procedural placeholder and bundles no character model.
- Confirm the exact Godot editor/runtime and export-template versions, platform export target, and hashes. The repository's 4.7.2 reference is not proof that it is installed or selected.
- Confirm target hardware and GPU tier before evaluating local speech or language models. Select supported languages and whether any hosted evaluation is allowed, including budget and time box.
- Decide the project license. No license is selected by the P5 implementation.

## Per-machine installation and commissioning

1. Install the selected Godot runtime/export templates and build the presentation app from this repository revision.
2. Install/build the Rust device agent using the pinned toolchain. Configure it to create its private runtime directory and presentation socket under the user's `XDG_RUNTIME_DIR`.
3. On the target Linux machine, verify the selected Hyprland version/build provenance and Lua configuration. Confirm the agent can discover the compositor socket, observe active-window geometry with title redaction, and constrain moves to the supported display/work area.
4. Start the agent and presentation app as the same desktop user. Confirm the hello/ready handshake, fresh snapshot, disconnect indication, and reconnect behavior.
5. In the Godot editor, import the approved character asset, map its expressions and poses to the bounded presentation schema, configure transparent-window rendering, and verify DPI/scaling and drag/pin/lock behavior. Keep the placeholder enabled until the replacement is reviewed.
6. Run a supervised live trial with synthetic providers first. Exercise text input, push-to-talk only if an approved capture path is installed, pause/stop, all five operation outcomes, preference inspect/delete, and compositor restart. Do not enable a real model or speech provider until its candidate and egress terms are approved.
7. Run the complete live procedures for `IPC-01`, `GODOT-01`, `ADAPTER-01`, `HYPR-01`, `HYPR-02`, `MODEL-01`, `SPEECH-01`, and `MEM-01` as applicable. Retain only redacted evidence, exact build/tool versions, hashes, failures, limits, and reviewer sign-off under `evidence/`; update the conformance matrix only after review.

## Current known limits

- The procedural avatar is a setup placeholder, not the final character and not evidence of imported-asset behavior.
- The checked-in Godot app currently has lifecycle/IPC scaffolding; a live audio capture and playback implementation still needs a separately reviewed provider/device integration.
- A Godot executable is not present in the development environment used for this change, so editor import, rendering, and live IPC commissioning were not verified here.
- Synthetic acceptance and retained synthetic evidence do not replace physical-machine gate execution.
