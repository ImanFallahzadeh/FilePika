#!/usr/bin/env bash
# Run from the repository root, using MINGW64 on Windows.
set -euo pipefail
mkdir -p target/smartctl
cd target/smartctl
src=smartmontools-7.5
archive=$src.tar.gz
curl -fsSL --retry 3 "https://distfiles.macports.org/smartmontools/$archive" -o "$archive" ||
  curl -fsSL --retry 3 "https://downloads.sourceforge.net/project/smartmontools/smartmontools/7.5/$archive" -o "$archive"
hash=690b83ca331378da9ea0d9d61008c4b22dde391387b9bbad7f29387f2595f76e
if command -v sha256sum >/dev/null; then
  echo "$hash  $archive" | sha256sum -c -
else
  echo "$hash  $archive" | shasum -a 256 -c -
fi
work=$(mktemp -d ./build-XXXXXXXX)
tar -xzf "$archive" -C "$work"
tool=smartctl
case "$(uname -s)" in
  MINGW*|MSYS*) tool=smartctl.exe; export LDFLAGS=-static ;;
  Darwin)
    arch=$(uname -m)
    export CXXFLAGS="-O2 -arch $arch" CFLAGS="-O2 -arch $arch" LDFLAGS="-arch $arch"
    ;;
  Linux) export LDFLAGS="-static-libgcc -static-libstdc++" ;;
  *) exit 1 ;;
esac
(
  cd "$work/$src"
  ./configure --without-drivedbdir --without-libcap-ng --without-libsystemd --disable-dependency-tracking
  make -j3 "$tool"
)
cp "$work/$src/COPYING" smartmontools-COPYING
cp "$work/$src/$tool" "$tool"
case "$(uname -s)" in
  Darwin) lipo "$tool" -verify_arch "$arch"; codesign --force -s - "$tool" ;;
  MINGW*|MSYS*)
    objdump -p "$tool" > imports.txt
    if grep -Ei 'DLL Name:.*(libgcc|libstdc|libwinpthread|msys-)' imports.txt; then exit 1; fi ;;
esac
"./$tool" --version > version.txt
grep '^smartctl 7\.5 ' version.txt
