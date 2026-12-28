#!/usr/bin/env bash
# KeyDeck for others to run:
#   ./build.sh app       dist/keydeck (the server) and dist/keydeck-config (its window), built in a container (AlmaLinux 8), for
#                        any Linux from glibc 2.28 (2018) on
#   ./build.sh windows   the same two for Windows, built in a container with MinGW-w64
#   ./build.sh install   the two into the ~/Works/System/bin pool; the running service starts again with its own
#   ./build.sh check     the licence at the head of every source file
#   ./build.sh clean     removes what was built here
# On a Mac: packaging/macos.sh
# The window is written over Ialos, which is looked for beside this repository's folder: ../../C++/ialos
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; root="$(cd "$here/../../C++/ialos" && pwd)"; cd "$here"
image=keydeck-builder-ialos
case "${1:-help}" in
app)
  docker build -q -t ialos-linux - < "$root/scripts/linux.Dockerfile" >/dev/null
  docker build -q --build-arg USER_ID="$(id -u)" --build-arg GROUP_ID="$(id -g)" -t "$image" -f packaging/Dockerfile packaging >/dev/null
  mkdir -p dist target/container-linux
  # the container's own build of the C library, and only target/container-linux and dist to write in
  docker run --rm -u "$(id -u):$(id -g)" -v "$root:/work/C++/ialos:ro" -v "$here:/work/Rust/keydeck:ro" -v "$here/target/container-linux:/build" -v "$here/dist:/dist" "$image" bash -euc '
    cmake -S /work/C++/ialos -B /build/ialos -G Ninja -DCMAKE_BUILD_TYPE=Release >/dev/null
    ninja -C /build/ialos ialos
    export CARGO_HOME=/build/cargo IALOS_LIB_DIR=/build/ialos CARGO_TARGET_DIR=/build/target
    # each alone, so that the server takes nothing that only the window asks of a library
    cargo build --release --locked -p keydeck-config --bin keydeck-config
    CARGO_PROFILE_RELEASE_PANIC=abort cargo build --release --locked -p keydeck
    for p in keydeck keydeck-config; do cp /build/target/release/$p /dist/$p.new && mv /dist/$p.new /dist/$p; done'
  ls -lh dist/keydeck dist/keydeck-config ;;
windows)
  docker build -q --build-arg USER_ID="$(id -u)" --build-arg GROUP_ID="$(id -g)" -t "$image-windows" -f packaging/Dockerfile.windows packaging >/dev/null
  mkdir -p dist target/container-windows
  # KEYDECK_WITH_TESTS: the tests' programs too, in dist/windows-tests
  docker run --rm -u "$(id -u):$(id -g)" -e KEYDECK_WITH_TESTS -v "$root:/work/C++/ialos:ro" -v "$here:/work/Rust/keydeck:ro" -v "$here/target/container-windows:/build" -v "$here/dist:/dist" "$image-windows" bash -euc '
    cmake -S /work/C++/ialos -B /build/ialos -G Ninja -DCMAKE_TOOLCHAIN_FILE=/work/C++/ialos/cmake/clang-mingw-x64.cmake -DCMAKE_BUILD_TYPE=Release >/dev/null
    ninja -C /build/ialos ialos
    export CARGO_HOME=/build/cargo IALOS_LIB_DIR=/build/ialos CARGO_TARGET_DIR=/build/target
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=clang CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-Clink-arg=--target=x86_64-w64-mingw32 -Clink-arg=-fuse-ld=lld"
    to=/build/target/x86_64-pc-windows-gnu
    cargo build --release --locked --target x86_64-pc-windows-gnu -p keydeck-config --bin keydeck-config
    CARGO_PROFILE_RELEASE_PANIC=abort cargo build --release --locked --target x86_64-pc-windows-gnu -p keydeck
    for p in keydeck.exe keydeck-config.exe; do cp $to/release/$p /dist/$p.new && mv /dist/$p.new /dist/$p; done
    if [ -n "${KEYDECK_WITH_TESTS:-}" ]; then
      mkdir -p /dist/windows-tests; rm -f /dist/windows-tests/*.exe
      cargo test --workspace --features keydeck-config/demo --no-run --locked --target x86_64-pc-windows-gnu --message-format=json-render-diagnostics |
        grep -oE "\"executable\":\"[^\"]+\"" | cut -d\" -f4 | xargs -I{} cp {} /dist/windows-tests/
    fi'
  ls -lh dist/keydeck.exe dist/keydeck-config.exe ;;
install)
  [ -f dist/keydeck ] && [ -f dist/keydeck-config ] || { echo "dist/keydeck and dist/keydeck-config are not there: ./build.sh app" >&2; exit 1; }
  pool="$HOME/Works/System/bin"; mkdir -p "$pool/all" "$pool/linux-x86_64"
  was="$(systemctl --user is-active keydeck || true)"
  for p in keydeck keydeck-config; do
    # beside it and then in its place, so that a half of it is never seen; what runs keeps the old file until it starts again
    cp dist/$p "$pool/all/$p.linux.tmp"; chmod +x "$pool/all/$p.linux.tmp"; mv -f "$pool/all/$p.linux.tmp" "$pool/all/$p.linux"
    ln -sfn ../all/$p.linux "$pool/linux-x86_64/$p"
  done
  apps="$HOME/.local/share/applications"; icons="$HOME/.local/share/icons/hicolor/scalable/apps"; mkdir -p "$apps" "$icons"
  sed "s|^Exec=.*|Exec=$pool/linux-x86_64/keydeck-config|" packaging/keydeck.desktop > "$apps/com.teras.keydeck.desktop"
  cp assets/keydeck-icon.svg "$icons/com.teras.keydeck.svg"
  if systemctl --user is-enabled -q keydeck; then "$pool/linux-x86_64/keydeck" --daemon install; fi
  [ "$was" != active ] || systemctl --user restart keydeck
  systemctl --user --no-pager -n 0 status keydeck || true ;;
check)
  bad=0
  while read -r f; do grep -q "SPDX-License-Identifier" "$f" || { echo "no licence: $f"; bad=1; }; done < <(find src config/src keydeck-types/src build.rs -name '*.rs')
  [ $bad = 0 ] && echo "every file has its licence"; exit $bad ;;
clean) rm -rf "$here/target" "$here/dist" ;;
*) sed -n '2,11p' "$0" ;;
esac
