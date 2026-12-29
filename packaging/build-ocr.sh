#!/usr/bin/env bash
# Build a self-contained OCR CLI. FilePika passes raw PGM pixels, so no
# additional codecs, network loaders, GUI libraries or config files are needed.
set -euo pipefail
mkdir -p "${OCR_OUTPUT:-target/ocr}"
cd "${OCR_OUTPUT:-target/ocr}"
fetch() {
  curl --retry 3 -fsSL "$2" -o "$1"
  if command -v sha256sum >/dev/null; then
    echo "$3  $1" | sha256sum -c -
  else
    echo "$3  $1" | shasum -a 256 -c -
  fi
}
fetch tesseract.tar.gz https://codeload.github.com/tesseract-ocr/tesseract/tar.gz/refs/tags/5.5.1 a7a3f2a7420cb6a6a94d80c24163e183cf1d2f1bed2df3bbc397c81808a57237
fetch leptonica.tar.gz https://codeload.github.com/DanBloomberg/leptonica/tar.gz/refs/tags/1.85.0 c01376bce0379d4ea4bc2ec5d5cbddaa49e2f06f88242619ab8c059e21adf233
data=https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0
fetch eng.traineddata "$data/eng.traineddata" 7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2
fetch fas.traineddata "$data/fas.traineddata" db1c0a91208aff00d3cf1ed2c1d23f76419afd5f024688b4f71adc3f2ce4a505
fetch tessdata-LICENSE "$data/LICENSE" cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30
tar -xzf tesseract.tar.gz
tar -xzf leptonica.tar.gz
cp tesseract-5.5.1/LICENSE Tesseract-LICENSE
cp leptonica-1.85.0/leptonica-license.txt Leptonica-LICENSE
flags=(-DCMAKE_BUILD_TYPE=Release -DSW_BUILD=OFF -DBUILD_SHARED_LIBS=OFF -DCMAKE_POLICY_VERSION_MINIMUM=3.5)
exe=tesseract
case "$(uname -s)" in
  MINGW*|MSYS*) exe=tesseract.exe; flags+=(-A x64 -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded -DCMAKE_POLICY_DEFAULT_CMP0091=NEW) ;;
  Darwin)
    cpu=$(uname -m)
    if [[ "${TARGET:-}" == x86_64-apple-darwin ]]; then cpu=x86_64; fi
    # Tesseract also selects SIMD sources based on CMake's host processor.
    flags+=("-DCMAKE_OSX_ARCHITECTURES=$cpu" "-DCMAKE_APPLE_SILICON_PROCESSOR=$cpu") ;;
  Linux) flags+=("-DCMAKE_EXE_LINKER_FLAGS=-static-libstdc++ -static-libgcc") ;;
  *) exit 1 ;;
esac
prefix=$(pwd)/install
if [[ "$exe" == *.exe ]]; then prefix=$(cygpath -m "$prefix"); fi
cmake -S leptonica-1.85.0 -B lept "${flags[@]}" "-DCMAKE_INSTALL_PREFIX=$prefix" \
  -DENABLE_ZLIB=OFF -DENABLE_PNG=OFF -DENABLE_GIF=OFF -DENABLE_JPEG=OFF \
  -DENABLE_TIFF=OFF -DENABLE_WEBP=OFF -DENABLE_OPENJPEG=OFF
cmake --build lept --config Release --parallel 3 --target install
cmake -S tesseract-5.5.1 -B tess "${flags[@]}" "-DCMAKE_PREFIX_PATH=$prefix" \
  -DWIN32_MT_BUILD=ON -DOPENMP_BUILD=OFF -DGRAPHICS_DISABLED=ON -DDISABLED_LEGACY_ENGINE=ON \
  -DENABLE_NATIVE=OFF -DBUILD_TRAINING_TOOLS=OFF -DDISABLE_TIFF=ON -DDISABLE_ARCHIVE=ON -DDISABLE_CURL=ON
cmake --build tess --config Release --parallel 3 --target tesseract
if [[ -f tess/bin/Release/$exe ]]; then cp "tess/bin/Release/$exe" .; else cp "tess/bin/$exe" .; fi
if [[ $(uname -s) == Darwin ]]; then
  lipo "$exe" -verify_arch "$cpu"
  codesign --force -s - "$exe"
fi
"./$exe" --version
node -e 'process.stdout.write("P5\n300 100\n255\n");process.stdout.write(Buffer.alloc(30000,255))' > smoke.pgm
for lang in eng fas eng+fas; do
  "./$exe" smoke.pgm stdout --tessdata-dir . -l "$lang" --psm 6
done
tar -czf OCR-licenses.tar.gz Tesseract-LICENSE Leptonica-LICENSE tessdata-LICENSE
