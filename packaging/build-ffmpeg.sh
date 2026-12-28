#!/usr/bin/env bash
# Run from the repo root on the target architecture (MINGW64 for Windows).
set -euo pipefail
version=8.1.4
sha=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
mkdir -p target/media
cd target/media
fetch_source() {
    local archive=$1 digest=$2 url=$3
    if [[ ! -f "$archive" ]]; then
        curl -fsSL --retry 3 "$url" -o "$archive.part"
        mv "$archive.part" "$archive"
    fi
    if command -v sha256sum >/dev/null; then
        echo "$digest  $archive" | sha256sum -c -
    else
        echo "$digest  $archive" | shasum -a 256 -c -
    fi
    tar -xf "$archive"
}
fetch_source "ffmpeg-$version.tar.xz" "$sha" "https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"
fetch_source lame-3.100.tar.gz ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e \
    https://deb.debian.org/debian/pool/main/l/lame/lame_3.100.orig.tar.gz
fetch_source opus-1.5.2.tar.gz 65c1d2f78b9f2fb20082c38cbe47c951ad5839345876e46941612ee87f9a7ce1 \
    https://downloads.xiph.org/releases/opus/opus-1.5.2.tar.gz
fetch_source libvpx-1.15.2.tar.gz 26fcd3db88045dee380e581862a6ef106f49b74b6396ee95c2993a260b4636aa \
    https://codeload.github.com/webmproject/libvpx/tar.gz/refs/tags/v1.15.2
tar -czf Media-codecs.tar.gz lame-3.100.tar.gz opus-1.5.2.tar.gz libvpx-1.15.2.tar.gz \
    lame-3.100/{LICENSE,COPYING} opus-1.5.2/COPYING libvpx-1.15.2/{LICENSE,PATENTS}
jobs=$(getconf _NPROCESSORS_ONLN 2>/dev/null || nproc)
prefix="$PWD/codecs"
suffix=
option=--cc=cc
case "$(uname -s)" in
    MINGW*) suffix=.exe; option=--extra-ldflags=-static; export CC=gcc;;
    Darwin) export CC="clang -arch $(uname -m)"; option="--cc=$CC";;
esac
# Build static archives in a private prefix. Use portable VP9 C kernels so
# neither the host assembler nor host-specific SIMD is required.
(
    cd lame-3.100
    ./configure --build="$(sh ../opus-1.5.2/config.guess)" --prefix="$prefix" \
        --disable-shared --enable-static --disable-frontend --disable-decoder --disable-gtktest \
        CFLAGS="-O3 -std=gnu11 -fPIC"
    make -j"$jobs"
    make install
)
(
    cd opus-1.5.2
    ./configure --prefix="$prefix" --disable-shared --enable-static --with-pic \
        --disable-doc --disable-extra-programs
    make -j"$jobs"
    make install
)
(
    cd libvpx-1.15.2
    ./configure --target=generic-gnu --prefix="$prefix" --enable-pic --disable-shared \
        --disable-examples --disable-tools --disable-docs --disable-unit-tests \
        --disable-vp8 --disable-vp9-decoder --disable-libyuv --disable-webm-io
    make -j"$jobs"
    make install
)
if [[ -n "$suffix" ]]; then
    native=$(cygpath -m "$prefix")
    sed -i "s|$prefix|$native|g" "$prefix"/lib/pkgconfig/*.pc
    prefix=$native
fi
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig" PKG_CONFIG_PATH=
cd "ffmpeg-$version"
./configure "$option" --disable-autodetect --disable-network --disable-doc --disable-debug \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib" --pkg-config-flags=--static \
    --enable-libmp3lame --enable-libvpx --enable-libopus \
    --disable-ffplay --disable-shared --enable-static --disable-x86asm \
    --disable-everything --enable-ffmpeg --enable-ffprobe \
    --enable-protocol=file,pipe --enable-indev=lavfi \
    --enable-demuxer=mov,matroska,avi,flv,mpegps,mpegts,asf,ogg,wav,flac,mp3,aac \
    --enable-muxer=rawvideo,pcm_f32le,mp4,mov,matroska,gif,wav,flac,adts,mp3,webm \
    --enable-encoder=rawvideo,pcm_f32le,pcm_s16le,mpeg4,aac,gif,flac,libmp3lame,libvpx_vp9,libopus \
    --enable-decoder=h264,hevc,mpeg4,mpeg1video,mpeg2video,mjpeg,prores,vp8,vp9,theora,flv,h263,wmv1,wmv2,wmv3,vc1,rawvideo,wrapped_avframe,aac,aac_latm,mp3,mp3float,mp2,ac3,eac3,vorbis,opus,flac,wmav1,wmav2,pcm_u8,pcm_s16le,pcm_s24le,pcm_f32le,pcm_s16be \
    --enable-parser=h264,hevc,mpeg4video,mpegvideo,vp8,vp9,aac,mpegaudio,ac3,opus,flac,vorbis,vc1 \
    --enable-bsf=aac_adtstoasc,h264_mp4toannexb,hevc_mp4toannexb \
    --enable-filter=scale,pad,fps,format,aformat,aresample,anull,null,trim,atrim,transpose,hflip,vflip,color,anullsrc
make -j"$jobs" "ffmpeg$suffix" "ffprobe$suffix"
for name in ffmpeg ffprobe; do
    cp "$name$suffix" "../$name$suffix"
    if [[ $(uname -s) == Darwin ]]; then
        lipo "../$name" -verify_arch "$(uname -m)"
        codesign --force --sign - "../$name"
    fi
done
cd ..
./ffmpeg -L 2>&1 | grep 'Lesser General Public License'
./ffmpeg -v error -y -f lavfi -i color=red:s=160x90:r=24 -f lavfi -i anullsrc=r=48000:cl=stereo \
    -t 1 -c:v mpeg4 -c:a aac sample.mp4
./ffprobe -v error -show_streams sample.mp4
./ffmpeg -v error -i sample.mp4 -map 0:v:0 -an -vf 'fps=24,scale=960:540:force_original_aspect_ratio=decrease,pad=960:540:(ow-iw)/2:(oh-ih)/2' -pix_fmt bgra -f rawvideo pipe:1 > video.raw
./ffmpeg -v error -i sample.mp4 -map 0:a:0 -vn -ac 2 -ar 48000 -f f32le pipe:1 > audio.raw
test -s video.raw
test -s audio.raw
./ffmpeg -v error -y -i sample.mp4 -c:v mpeg4 -c:a aac test.mkv
./ffmpeg -v error -y -i sample.mp4 -c:v mpeg4 -c:a aac test.mov
./ffmpeg -v error -y -i sample.mp4 -an -vf 'fps=12,scale=320:-2' -c:v gif test.gif
./ffmpeg -v error -y -i sample.mp4 -vn -c:a pcm_s16le test.wav
./ffmpeg -v error -y -i test.wav -c:a flac test.flac
./ffmpeg -v error -y -i test.flac -c:a aac test.aac
./ffmpeg -v error -y -i test.wav -c:a libmp3lame -b:a 192k test.mp3
./ffmpeg -v error -y -i sample.mp4 -c:v libvpx-vp9 -c:a libopus test.webm
for output in test.mkv test.mov test.gif test.wav test.flac test.aac test.mp3 test.webm; do test -s "$output"; done
