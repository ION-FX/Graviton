# For tools/package-linux.sh, which says in "from" where it has the files ready.
Name:           graviton
Version:        %{version}
Release:        1
Summary:        A small web browser with its own engine
# The second and the third one are for graviton-media.so.
License:        Apache-2.0 AND LGPL-2.1-or-later AND BSD-2-Clause
URL:            https://github.com/ION-FX/Graviton
# Only Graviton uses what is in its own folder.
%global __provides_exclude_from ^/usr/lib/graviton/.*$
# Graviton loads these when a page needs them, and runs without them. Of FFmpeg it only wants H.264 and AAC.
Recommends:     xdg-utils
Recommends:     libasound.so.2()(64bit)
Recommends:     libEGL.so.1()(64bit)
Recommends:     libGLESv2.so.2()(64bit)
Recommends:     (libavcodec.so.62()(64bit) or libavcodec.so.61()(64bit) or libavcodec.so.60()(64bit) or libavcodec.so.59()(64bit) or libavcodec.so.58()(64bit))

%description
Graviton is a web browser with an engine of its own, made to need little memory.
It locks itself in with Landlock and a filter for system calls.

%install
cp -a %{from}/. %{buildroot}

%files
%{_bindir}/graviton
%dir /usr/lib/graviton
/usr/lib/graviton/graviton-media.so
%{_datadir}/applications/graviton.desktop
%{_datadir}/icons/hicolor/*/apps/graviton.*
%{_datadir}/doc/graviton
