#!/bin/sh
# Run one binding's smoke test, or all available bindings with no argument.
set -eu
cd "$(dirname "$0")/../.."
out=target/neuma-mobile-bindings
target=${1:-all}
case "$target" in
  all|python|swift|kotlin) ;;
  *) echo "usage: $0 [all|python|kotlin|swift]" >&2; exit 2 ;;
esac
cargo rustc --locked -q -p neuma-mobile --lib --crate-type cdylib
case "$(uname)" in
  Darwin) lib=target/debug/libneuma_mobile.dylib ;;
  *) lib=target/debug/libneuma_mobile.so ;;
esac

for lang in python kotlin swift; do
  if [ "$target" != all ] && [ "$target" != "$lang" ]; then continue; fi
  cargo run --locked -q -p neuma-mobile --features bindgen --bin uniffi-bindgen -- \
    generate --library "$lib" --language "$lang" --no-format --out-dir "$out/$lang" >/dev/null
done

if [ "$target" = python ] || [ "$target" = all ]; then
  cp "$lib" "$out/python/"
  PYTHONPATH="$out/python" python3 crates/neuma-mobile/smoke.py
fi

if [ "$target" = kotlin ] || { [ "$target" = all ] && [ -n "${NEUMA_KOTLINC:-}" ] && [ -n "${NEUMA_JNA:-}" ]; }; then
  "${NEUMA_KOTLINC:?set NEUMA_KOTLINC}" -nowarn -include-runtime -cp "${NEUMA_JNA:?set NEUMA_JNA}" -d "$out/kotlin.jar" \
    "$out/kotlin/org/orthodoxwest/neuma/neuma.kt" crates/neuma-mobile/Smoke.kt
  java -Djna.library.path="$(dirname "$lib")" -cp "$out/kotlin.jar:$NEUMA_JNA" SmokeKt
fi

if [ "$target" = swift ] || { [ "$target" = all ] && command -v swiftc >/dev/null 2>&1 && [ "$(uname)" = Darwin ]; }; then
  swiftc -module-name NeumaSmoke -I "$out/swift" \
    -Xcc -fmodule-map-file="$out/swift/NeumaFFI.modulemap" \
    -L target/debug -lneuma_mobile \
    "$out/swift/Neuma.swift" crates/neuma-mobile/swift/main.swift -o "$out/swift-smoke"
  DYLD_LIBRARY_PATH=target/debug "$out/swift-smoke"
fi
