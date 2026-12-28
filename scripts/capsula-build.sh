#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p build/capsula
tools=$PWD/build/capsula
ZIG=$(command -v "${ZIG:-zig}")
export ZIG JARVIS_ZIG_TARGET=aarch64-linux-musl
cat > "$tools/cc" <<'EOF'
#!/bin/sh
original=$#
while [ "$original" -gt 0 ]; do
    case "$1" in --target=*) ;; *) set -- "$@" "$1" ;; esac
    shift
    original=$((original - 1))
done
exec "$ZIG" cc -target "$JARVIS_ZIG_TARGET" ${JARVIS_ZIG_CPU:+-mcpu="$JARVIS_ZIG_CPU"} "$@"
EOF
cat > "$tools/ar" <<'EOF'
#!/bin/sh
exec "$ZIG" ar "$@"
EOF
chmod +x "$tools/cc" "$tools/ar"
export CC_aarch64_unknown_linux_musl="$tools/cc" AR_aarch64_unknown_linux_musl="$tools/ar"
export CMAKE_TOOLCHAIN_FILE_aarch64_unknown_linux_musl="$PWD/scripts/aarch64-musl.cmake" CMAKE_GENERATOR_aarch64_unknown_linux_musl=Ninja
npm run build:panel
cd jarvis
cargo build --locked --release --target aarch64-unknown-linux-musl -p jarvis --features capsula
