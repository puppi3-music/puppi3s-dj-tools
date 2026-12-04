# FFmpeg and the libraries shipped with it

The release zip's `bin/<system>/` holds, beside the `dj-track-analyzer` binary, the FFmpeg 8.1.2 shared libraries it
decodes audio with, and the libraries those need. They are the files of [PyAV](https://github.com/PyAV-Org/PyAV)
18.1.0's wheels for each system (`av/.dylibs/` on macOS, `av.libs/` on Linux and Windows), copied unchanged; PyAV
took them from its FFmpeg build, [pyav-ffmpeg](https://github.com/PyAV-Org/pyav-ffmpeg) release `8.1.2-1` (since
removed there). Its recipe is the commit that moved to FFmpeg 8.1.2,
[`cf545d99347e`](https://github.com/PyAV-Org/pyav-ffmpeg/tree/cf545d99347ea17cd00ac72f0a3c3cb137399eca/scripts)
whose library versions match the shipped files (`scripts/build-ffmpeg.py`; `scripts/pkg.py` lists each library's
source archive, the ones linked below).

FFmpeg is built as LGPL version 3 or later (`--enable-version3`), and links x264 and x265, which are GPL version 2 or
later. Shipped together, those parts are used under the GNU GPL version 3 ([`COPYING.GPLv3`](COPYING.GPLv3)), which
the analyzer's own licence, the GNU AGPL version 3, can be combined with; the LGPL parts under the GNU LGPL version 3
([`COPYING.LGPLv3`](COPYING.LGPLv3)). Each library's source is at the link in its row. The other libraries' own
licences are in this folder.

## Every system

| Library | Version | Licence | Source |
|---|---|---|---|
| FFmpeg (libavcodec, libavformat, libavfilter, libavutil, libswresample, libswscale, libavdevice) | 8.1.2 | LGPL-3.0-or-later | [ffmpeg-8.1.2.tar.xz](https://ffmpeg.org/releases/ffmpeg-8.1.2.tar.xz) |
| x264 (libx264) | core 165, commit b35605ac | GPL-2.0-or-later | [x264 at b35605ac](https://code.videolan.org/videolan/x264/-/archive/b35605ace3ddf7c1a5d67a2eb553f034aef41d55/x264-b35605ace3ddf7c1a5d67a2eb553f034aef41d55.tar.bz2) |
| x265 (libx265) | 4.2 | GPL-2.0-or-later | [x265_4.2.tar.gz](https://bitbucket.org/multicoreware/x265_git/downloads/x265_4.2.tar.gz) |
| LAME (libmp3lame) | 3.100 | LGPL-2.0-or-later | [lame_3.100.orig.tar.gz](http://deb.debian.org/debian/pool/main/l/lame/lame_3.100.orig.tar.gz) |
| dav1d | 1.5.3 | BSD-2-Clause ([`dav1d.txt`](dav1d.txt)) | [dav1d-1.5.3](https://code.videolan.org/videolan/dav1d/-/archive/1.5.3/dav1d-1.5.3.tar.bz2) |
| Opus (libopus) | 1.6.1 | BSD-3-Clause ([`opus.txt`](opus.txt)) | [opus-1.6.1.tar.gz](https://ftp.osuosl.org/pub/xiph/releases/opus/opus-1.6.1.tar.gz) |
| libvpx | 1.16.0 | BSD-3-Clause and a patent grant ([`libvpx.txt`](libvpx.txt), [`libvpx-PATENTS.txt`](libvpx-PATENTS.txt)) | [v1.16.0](https://github.com/webmproject/libvpx/archive/refs/tags/v1.16.0.tar.gz) |
| libwebp (libwebp, libwebpmux, libsharpyuv) | 1.6.0 | BSD-3-Clause and a patent grant ([`libwebp.txt`](libwebp.txt), [`libwebp-PATENTS.txt`](libwebp-PATENTS.txt)) | [v1.6.0](https://github.com/webmproject/libwebp/archive/refs/tags/v1.6.0.tar.gz) |
| SVT-AV1 (libSvtAv1Enc) | 4.1.0 | BSD-3-Clause-Clear and the AOM patent licence ([`SVT-AV1.txt`](SVT-AV1.txt), [`SVT-AV1-PATENTS.txt`](SVT-AV1-PATENTS.txt)) | [v4.1.0](https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v4.1.0/SVT-AV1-v4.1.0.tar.bz2) |
| opencore-amr (libopencore-amrnb, -amrwb) | 0.1.6 | Apache-2.0 ([`opencore-amr.txt`](opencore-amr.txt)) | [opencore-amr-0.1.6.tar.gz](https://downloads.sourceforge.net/project/opencore-amr/opencore-amr/opencore-amr-0.1.6.tar.gz) |

## Linux only

| Library | Version | Licence | Source |
|---|---|---|---|
| GnuTLS | 3.8.13 | LGPL-2.1-or-later | [gnutls-3.8.13.tar.xz](https://www.gnupg.org/ftp/gcrypt/gnutls/v3.8/gnutls-3.8.13.tar.xz) |
| Nettle (libnettle, libhogweed) | 3.10.2 | LGPL-3.0-or-later or GPL-2.0-or-later | [nettle-3.10.2.tar.gz](https://ftp.gnu.org/gnu/nettle/nettle-3.10.2.tar.gz) |
| GMP | 6.3.0 | LGPL-3.0-or-later or GPL-2.0-or-later | [gmp-6.3.0.tar.xz](https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz) |
| libunistring | 1.4.2 | LGPL-3.0-or-later or GPL-2.0-or-later | [libunistring-1.4.2.tar.gz](https://ftp.gnu.org/gnu/libunistring/libunistring-1.4.2.tar.gz) |
| ALSA (libasound) | 1.2.14 | LGPL-2.1-or-later | [alsa-lib-1.2.14.tar.bz2](https://www.alsa-project.org/files/pub/lib/alsa-lib-1.2.14.tar.bz2) |
| oneVPL (libvpl) | 2.16.0 | MIT ([`libvpl.txt`](libvpl.txt)) | [v2.16.0](https://github.com/intel/libvpl/archive/refs/tags/v2.16.0.tar.gz) |
| libxcb (libxcb, -shape, -shm, -xfixes), libXau, libdrm | as in the manylinux_2_28 build image (AlmaLinux 8) | MIT/X11 ([`libxcb.txt`](libxcb.txt), [`libXau.txt`](libXau.txt); libdrm's notices are in its source files) | [libxcb](https://gitlab.freedesktop.org/xorg/lib/libxcb), [libXau](https://gitlab.freedesktop.org/xorg/lib/libxau), [libdrm](https://gitlab.freedesktop.org/mesa/drm) |

## Windows only

| Library | Version | Licence | Source |
|---|---|---|---|
| oneVPL (libvpl) | 2.16.0 | MIT ([`libvpl.txt`](libvpl.txt)) | [v2.16.0](https://github.com/intel/libvpl/archive/refs/tags/v2.16.0.tar.gz) |
| GCC's runtime (libgcc_s_seh-1, libstdc++-6) | from the MinGW-w64 build tools | GPL-3.0-or-later with the GCC Runtime Library Exception ([`gcc-runtime-exception.txt`](gcc-runtime-exception.txt)) | [GCC](https://gcc.gnu.org) |
| winpthreads (libwinpthread-1) | from the MinGW-w64 build tools | MIT and others ([`winpthreads.txt`](winpthreads.txt)) | [mingw-w64](https://github.com/mingw-w64/mingw-w64) |
| libiconv (libiconv-2) | from the MinGW-w64 build tools | LGPL-2.1-or-later | [libiconv](https://ftp.gnu.org/pub/gnu/libiconv/) |
| zlib (zlib1) | from the MinGW-w64 build tools | Zlib | [zlib](https://zlib.net) |

The PyAV wheels themselves: <https://pypi.org/project/av/18.1.0/#files> (BSD-3-Clause).
