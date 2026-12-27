#!/bin/bash
# tools/build-media.sh [linux] [windows]: builds the decoders that come with Graviton, into target/media:
#   graviton-media.so, graviton-media.dll   what src/media/av.rs loads, if the system has nothing for a video
#   source.tar.xz                           everything they were made from, for the download page
#
# They are parts of FFmpeg, under the LGPL 2.1 or later, with dav1d, under the BSD license with two clauses. Only decoders
# that everybody may give away are in there: VP8, VP9, AV1, Opus, Vorbis, FLAC and MP3. H.264 and AAC are not, as those who
# give them away have to pay for patents; they come from Windows, or from the FFmpeg of a Linux system.
# The LGPL wants three things, so do not take them away: it stays a file of its own that anybody can replace, its source is
# where the program is, and the licenses are in THIRD-PARTY-LICENSES.txt.
#
# Runs on Linux. Needs gcc, make, git, nasm, meson, ninja and pkg-config, and for Windows mingw-w64:
#   sudo apt install build-essential git nasm meson ninja-build pkg-config gcc-mingw-w64-x86-64
# The library for Linux runs where the C library is at least as new as here, so build it on an old system.
# With MEDIA_SOURCE=DIR it takes the source from there, which is what somebody with source.tar.xz does.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); ME=$HERE/$(basename "$0"); [ "$(basename "$HERE")" != tools ] || cd "$HERE/.."
no() { echo "$*" >&2; exit 1; }
[ "$(uname -sm)" = "Linux x86_64" ] || no "This runs on Linux with an x86_64 processor."
[ $# -gt 0 ] || set -- linux windows

# The number of a commit is a checksum of all that is in it.
FFMPEG=76c070aa057b590b75343e848f8b98b03c496572 # n9.0.3
DAV1D=6c7bee685677fd997a431302be4fea8ea4017606 # 1.5.5
# All that Graviton calls. The rest stays inside.
CALLS="avcodec_descriptor_get_by_name avcodec_find_decoder avcodec_find_decoder_by_name avcodec_alloc_context3 avcodec_free_context
  avcodec_parameters_alloc avcodec_parameters_free avcodec_parameters_to_context avcodec_open2 avcodec_send_packet
  avcodec_receive_frame avcodec_flush_buffers av_packet_alloc av_packet_free av_packet_unref av_new_packet av_frame_alloc
  av_frame_free av_mallocz av_opt_set_int av_opt_set av_opt_get_int av_get_pix_fmt av_log_set_level"
if [ -f src/media/av.rs ]; then
  [ "$(sed -n '/^functions!(Api/,/^});/s/^ *\(av[a-z0-9_]*\): fn.*/\1/p' src/media/av.rs | sort)" = "$(tr -s ' ' '\n' <<< "$CALLS" | sort)" ] || no "CALLS in $0 is not what src/media/av.rs wants."
fi

O=$PWD/target/media; mkdir -p "$O"; W=$(mktemp -d "$O/new-XXXXXX"); trap 'rm -rf -- "${W:?}"' EXIT; umask 022
if [ -n "${MEDIA_SOURCE:-}" ]; then
  A=$(cd "$MEDIA_SOURCE" && pwd)
else
  A=$W/graviton-media-source; mkdir "$A"
  get() { # NAME ADDRESS COMMIT
    git init -q "$W/$1.git"; git -C "$W/$1.git" fetch -q --depth 1 "$2" "$3"
    [ "$(git -C "$W/$1.git" rev-parse FETCH_HEAD)" = "$3" ] || no "$2 has sent something else."
    git -C "$W/$1.git" archive --format=tar --prefix="$1/" FETCH_HEAD | tar -xf - -C "$A"
  }
  get ffmpeg https://github.com/FFmpeg/FFmpeg.git $FFMPEG
  get dav1d https://github.com/videolan/dav1d.git $DAV1D
  install -m 755 "$ME" "$A/build-media.sh"
  cat > "$A/README" <<END
What graviton-media.so and graviton-media.dll, which come with the web browser Graviton, were made from:

  ffmpeg/          FFmpeg n9.0.3, commit $FFMPEG, unchanged. See LICENSE.md and COPYING.LGPLv2.1 in there.
  dav1d/           dav1d 1.5.5, commit $DAV1D, unchanged. See COPYING in there.
  build-media.sh   Makes both files from that, on Linux:  MEDIA_SOURCE=. ./build-media.sh

They end up in target/media. Put yours in the place of the one next to the program, or of the one in /usr/lib/graviton.
END
  tar --sort=name --format=gnu --owner=0 --group=0 --mtime='UTC 1970-01-01' -cf - -C "$W" graviton-media-source | xz -T0 -6 > "$W/source.tar.xz"
fi

build() { # NAME
  local B=$W/$1 P=$W/$1/made to cross=() conf=() tool= link=(); mkdir -p "$B/ffmpeg"
  # Where it was built is nobody's business, and makes no difference.
  local flags="-O2 -ffile-prefix-map=$W=. -ffile-prefix-map=$A=."
  case $1 in
    linux)
      to=graviton-media.so; flags+=" -fstack-protector-strong -D_FORTIFY_SOURCE=2"
      printf '{ global: %s local: *; };\n' "$(for c in $CALLS; do printf '%s; ' "$c"; done)" > "$B/calls"
      link=(-Wl,-soname,$to "-Wl,--version-script=$B/calls" -Wl,-Bsymbolic -Wl,--gc-sections -Wl,-z,defs -Wl,-z,text -Wl,-z,relro -Wl,-z,now -Wl,-z,noexecstack);;
    windows)
      to=graviton-media.dll; tool=x86_64-w64-mingw32-
      cross=(--cross-file "$A/dav1d/package/crossfiles/x86_64-w64-mingw32.meson")
      conf=(--enable-cross-compile --cross-prefix=$tool --arch=x86_64 --target-os=mingw32 --pkg-config=pkg-config)
      { echo "LIBRARY $to"; echo EXPORTS; printf '  %s\n' $CALLS; } > "$B/calls.def"
      link=("$B/calls.def" -static-libgcc -static -Wl,--nxcompat -Wl,--dynamicbase -Wl,--high-entropy-va);;
    *) no "There is no $1.";;
  esac
  meson setup "$B/dav1d" "$A/dav1d" "${cross[@]}" --prefix="$P" --libdir=lib --buildtype=release --default-library=static \
    -Dc_args="$flags" -Denable_tools=false -Denable_tests=false > "$B/log" 2>&1 || { tail -40 "$B/log"; exit 1; }
  ninja -C "$B/dav1d" install >> "$B/log" 2>&1 || { tail -40 "$B/log"; exit 1; }
  # Neither --enable-gpl nor --enable-nonfree nor --enable-version3: it would not be under the LGPL 2.1 any more.
  (cd "$B/ffmpeg"
    PKG_CONFIG_LIBDIR=$P/lib/pkgconfig "$A/ffmpeg/configure" --prefix=/graviton-media --extra-version=graviton --extra-cflags="$flags" \
      --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-network --disable-debug \
      --disable-avdevice --disable-avfilter --disable-avformat --disable-swscale \
      --enable-static --disable-shared --enable-pic --pkg-config-flags=--static "${conf[@]}" \
      --enable-libdav1d --enable-decoder=vp8,vp9,libdav1d,opus,vorbis,flac,mp3float || exit 1
    [ "$(sed -n 's/^#define CONFIG_\(.*\)_DECODER 1$/\1/p' config_components.h | sort | xargs)" = "FLAC LIBDAV1D MP3FLOAT OPUS VORBIS VP8 VP9" ] || no "It has other decoders than it should."
    grep -q '^#define FFMPEG_LICENSE "LGPL version 2.1 or later"$' config.h || no "It is not under the LGPL 2.1."
    grep -q '^#define HAVE_THREADS 1$' config.h || no "It has no threads."
    make -j"$(nproc)") >> "$B/log" 2>&1 || { tail -40 "$B/log"; exit 1; }
  # One file out of all the pieces, with what they want from the system.
  local want; want=$(sed -n 's/^EXTRALIBS-\(avcodec\|swresample\|avutil\)=//p' "$B/ffmpeg/ffbuild/config.mak" | xargs)
  # shellcheck disable=SC2086 # These are several words.
  ${tool}gcc -shared -s -o "$W/$to" "${link[@]}" $(printf ' -Wl,--undefined=%s' $CALLS) \
    "$B/ffmpeg/libavcodec/libavcodec.a" "$B/ffmpeg/libswresample/libswresample.a" "$B/ffmpeg/libavutil/libavutil.a" $want
  local has; has=$(if [ "$1" = linux ]; then nm -D --defined-only "$W/$to" | cut -d' ' -f3; else ${tool}objdump -p "$W/$to" | sed -n '/Name Pointer\] Table/,/^$/p'; fi | grep -o 'av[a-z0-9_]*$' | sort -u)
  [ "$has" = "$(tr -s ' ' '\n' <<< "$CALLS" | sort)" ] || no "$to offers something else: $has"
  echo "$to wants: $(${tool}objdump -p "$W/$to" | sed -n 's/.*\(NEEDED\|DLL Name:\) *//p' | sort -u | xargs)"
  mv -f "$W/$to" "$O/"
}
for s in "$@"; do build "$s"; done
[ ! -f "$W/source.tar.xz" ] || mv -f "$W/source.tar.xz" "$O/"
ls -l "$O"
