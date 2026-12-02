# Felt & Air

A piano simulated from its mechanics, in real time on a Mac: stiff strings moving in two
directions and stretching along their length, felt hammers on springy shanks, an action,
dampers and three pedals, a ribbed anisotropic soundboard with bridges, the air on the
board, and a room. No samples, no filter bank standing in for the instrument.

It is a working instrument and a research prototype. It is **not** a validated model of a
whole piano. [docs/MODEL.md](docs/MODEL.md) says what is modelled, how it was checked, and
what is missing or guessed.

## Build and run

Needs Rust (cargo) and the Xcode Command Line Tools. The plug-in/app crate pins Rust 1.85.0;
its editor uses nih-plug and egui. Builds use at most four cargo jobs by default.
See [BUILDING.md](BUILDING.md) for exact offline toolchains and
[release packaging](docs/RELEASING.md) for controlled Apple Silicon builds and source/notices obligations.

```bash
make                 # engine, app, Audio Unit, CLAP plug-in, test hosts
make test            # numerical, plugin/MIDI routing and offline AU/CLAP host tests
open build/FeltAndAir.app
```

The instrument is ready to play on launch. A fresh, unexcited instrument avoids unnecessary mechanical work after an exact zero-state check. Once played, it continues the full simulation, including its tails. See [measured performance and limits](docs/MODEL.md#processor-budget).

| Keys | Action |
|---|---|
| `A W S E D F T G Y H U J K O L P ;` | play (one octave and a bit) |
| `Z` / `X` | octave down / up |
| `C` / `V` | softer / harder |
| `Space` | sustain pedal |
| `,` / `.` | soft pedal / sostenuto |

MIDI keyboards are picked up automatically, with release velocity and a continuous sustain
pedal. The mouse plays the on-screen keys.

The shared editor opens on Soundboard. Action follows one key, its hammer and damper; Strings shows the wires of that key together. In Room, drag the piano or listener or use their position controls. Inspect plots engine readings over time. Double-click a knob to return to its default. Saved setups live in `~/Library/Application Support/Felt & Air/setups.json`.

In Player, choose a collection and press Play. Pause, seek or change speed (50–150%) without transposing the piano. The incoming notes fall onto their corresponding keys; brightness follows note velocity. Performances with a note-by-note part annotation use blue for the left hand and amber for the right. Turn off a marked part to play it yourself, or disable recorded pedals and use your own. Unannotated pieces remain playable in full, without a guessed hand split. Annotations are practice aids, not verified fingering.

To inspect the UI without any audio or MIDI device:

```bash
build/FeltAndAir.app/Contents/MacOS/FeltAndAir --backend dummy
```

Normal app launch uses CoreAudio output and watches MIDI sources for connection changes
about every half second. Existing connections are preserved; removing a keyboard releases
only its notes and pedal contributions. An explicit `--midi-input` selects a single input
through the host wrapper instead of automatic discovery. Audio input is unsupported.
Joining the selected CoreAudio device's realtime workgroup is not implemented in this shell.
MIDI routing/disconnect logic is tested without devices; physical hot-plug behavior remains
unverified. The library is indexed by the repository catalog, including its bundled snapshot.

## Plug-ins

```bash
make install-au      # Audio Unit  -> ~/Library/Audio/Plug-Ins/Components
make install-clap    # CLAP        -> ~/Library/Audio/Plug-Ins/CLAP
make vst3            # VST3 bundle in build/ (see the licence note below)
```

Every physical setting is a host parameter in both plug-ins; changing one rebuilds the
instrument in the background. CLAP and VST3 have the integrated egui editor; the Audio Unit
uses its host's generic parameter controls. CLAP/VST3 also expose board grid as a parameter.
Rust's built-in symbol stripping is disabled because its 1.85 implementation can produce a
Mach-O string table that macOS 27 rejects. Release packaging uses Apple's Xcode `strip -S`
for linker debug maps instead, verifies code-section bytes remain unchanged, preserves host
exports, and checks offline AU/CLAP loading after processing.

The pinned `vst3-sys` bindings grant GPLv3-or-later. The original project sources remain
MIT; a combined VST3 binary is distributed on GPLv3-compatible terms, with matching source
and dependency/font notices. It is not built by default and has not been run in a real DAW.

## Tools

```bash
./engine/target/release/render out/phrase.wav phrase     # offline render of a short phrase
./engine/target/release/render out/x.wav demos/01.mid    # ... or of a MIDI file
./engine/target/release/cycles demos/05.mid              # work per time step, in processor cycles
./engine/target/release/bench                            # share of each block's deadline used
./engine/target/release/report                           # bridge impedance across the compass
./build/metalbench                                       # GPU against CPU for this kind of work
python3 tools/compare_wav.py a.wav b.wav                 # level of the difference between two renders
```

## Layout

- `engine` the instrument, a Rust crate with no dependencies; `engine/include` its C interface
- `engine/tests` validation suite
- `plugin` shared Rust Mac app and CLAP (optional VST3) plug-in, on nih-plug/egui
- `src/app` standalone app bundle metadata
- `src/au` Audio Unit
- `src/shared` the Audio Unit's C++ wrapper around the engine's C interface

## MIDI library

`assets/demos/library.json` is the single library index for the header and Player. It lists 26 performances in order, with titles, genre, source URL, selected MIDI channels, byte hashes and credits. The app includes a verified snapshot and reads the public catalog anonymously when Player opens. No GitHub login is required. Downloaded MIDI is verified and prepared outside the audio callback, then cached locally. Browsing does not start playback. Existing personal files and saved setups are not modified.

Code is MIT-licensed, but third-party performance MIDI has separate rights. Read [MAESTRO attribution and CC BY-NC-SA terms](assets/demos/maestro/ATTRIBUTION.md) and the [jazz performance rights notice](assets/demos/jazz/ATTRIBUTION.md) before redistribution or recording. Neither the code license nor non-commercial use grants blanket rights to the compositions or performances.
