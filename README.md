# KeyDeck

Stream Decks and their like, on Linux first (macOS and Windows too): pages, templates, macros, services, buttons that
show the time or the processor's load, pages that come by themselves with the window in focus.

Two programs, as the one before it had:

- `keydeck`, the server. The system runs it (systemd, launchd, Windows' start), and it has the decks. It is the earlier one, with the
  faults mended that a review of it found.
- `keydeck-config`, the window. It was a Tauri application, a page of JavaScript in a web view over a Rust half; it is one native
  program now, over Ialos, whose repository is looked for in `../../C++/ialos`. It never opens a deck. What becomes of the server is nothing to it, and the other way round.

## How it is made

| | |
|---|---|
| `src/main.rs`, `src/server.rs` | the server: its command line; its loop, events in, pictures and actions out |
| `src/paged_device.rs` | a deck's pages and what their buttons do |
| `src/render.rs` | how a button looks: the same on the deck and on the window's grid |
| `src/platform/` | each system's part, and the service (`keydeck --daemon`) |
| `src/listener_context.rs` | the socket: `--set`, and `watch`, by which the window hears the values that buttons show |
| `config/src/lib.rs`, `config/src/model.rs` | the window; all that it does to a configuration, without a window |
| `config/src/server.rs` | the server as the window sees it: `keydeck` run as a command, and its socket |
| `config/src/store.rs` | the configuration's file: checked, then replaced whole; ten earlier ones are kept |
| `keydeck-types/`, `driver/` | the configuration's types; the driver of Mirabox and Ajazz decks (MPL-2.0) |

`Configuration.md` tells what may be in the configuration.

## What is safer than before

- No web view, no HTML, no JSON between the two halves of the window: a value of the wrong kind does not compile.
- A configuration that the server cannot run is refused before it is written, and said why. The file is replaced whole.
- Colours that name each other, a macro that calls itself, a wrong time format, a press effect larger than the button: each
  was the daemon's end, and is an error in the log.
- A backup is unpacked beside the configuration and looked at before anything is replaced; names that lead out of its folder
  are refused.
- The socket is open to the user alone. An icon is made into a PNG, and is taken only when it can be drawn.

## Packages

    ./build.sh app                  # dist/keydeck and dist/keydeck-config, built in a container for every Linux from glibc 2.28 (2018) on
    ./build.sh windows              # the same two for Windows, in a container with MinGW-w64
    ./build.sh install              # into the ~/Works/System/bin pool; a service that runs starts again with it
    packaging/macos.sh 2.0.0        # on a Mac: KeyDeck.app with both, in a .dmg, signed and notarized; --local: for that Mac alone

`.github/workflows/keydeck-release.yml` makes all three systems' packages from a tag `v2.0.0`.

## Tests

    cargo test --workspace --features keydeck-config/demo

The feature `demo` puts a deck that is not there in the place of the real ones, for the tests alone: the whole server is driven by it, and
the window is used as a user does. `KEYDECK_SHOTS=<dir>` writes pictures of it. The C library is built first
(`cmake -S ../../C++/ialos -B ../../C++/ialos/build -G Ninja && ninja -C ../../C++/ialos/build`), or by cargo itself.

## Licence

The server GPL-3.0-or-later, the window AGPL-3.0-or-later, as in the files' heads.
