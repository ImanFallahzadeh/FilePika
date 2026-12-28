#!/usr/bin/env bash
# Run from the repo root on the target architecture (MINGW64 for Windows).
set -euo pipefail
version=8.1.4
sha=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
mkdir -p target/media
cd target/media
archive="ffmpeg-$version.tar.xz"
curl -fsSL --retry 3 "https://ffmpeg.org/releases/$archive" -o "$archive"
if command -v sha256sum >/dev/null; then
    echo "$sha  $archive" | sha256sum -c -
else
    echo "$sha  $archive" | shasum -a 256 -c -
fi
tar -xJf "$archive"
cd "ffmpeg-$version"
suffix=
option=--cc=cc
case "$(uname -s)" in
    MINGW*) suffix=.exe; option=--extra-ldflags=-static;;
    Darwin) option="--cc=clang -arch $(uname -m)";;
esac
./configure "$option" --disable-autodetect --disable-network --disable-doc --disable-debug \
    --disable-ffplay --disable-shared --enable-static --disable-x86asm \
    --disable-everything --enable-ffmpeg --enable-ffprobe \
    --enable-protocol=file,pipe --enable-indev=lavfi \
    --enable-demuxer=mov,matroska,avi,flv,mpegps,mpegts,asf,ogg,wav,flac,mp3,aac \
    --enable-muxer=rawvideo,pcm_f32le,mp4,mov,matroska,gif,wav,flac,adts --enable-encoder=rawvideo,pcm_f32le,pcm_s16le,mpeg4,aac,gif,flac \
    --enable-decoder=h264,hevc,mpeg4,mpeg1video,mpeg2video,mjpeg,prores,vp8,vp9,theora,flv,h263,wmv1,wmv2,wmv3,vc1,rawvideo,wrapped_avframe,aac,aac_latm,mp3,mp3float,mp2,ac3,eac3,vorbis,opus,flac,wmav1,wmav2,pcm_u8,pcm_s16le,pcm_s24le,pcm_f32le,pcm_s16be \
    --enable-parser=h264,hevc,mpeg4video,mpegvideo,vp8,vp9,aac,mpegaudio,ac3,opus,flac,vorbis,vc1 \
    --enable-bsf=aac_adtstoasc,h264_mp4toannexb,hevc_mp4toannexb \
    --enable-filter=scale,pad,fps,format,aformat,aresample,anull,null,trim,atrim,transpose,hflip,vflip,color,anullsrc
make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || nproc)" "ffmpeg$suffix" "ffprobe$suffix"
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
for output in test.mkv test.mov test.gif test.wav test.flac test.aac; do test -s "$output"; done
