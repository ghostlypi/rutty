# Packs what packaging/build.sh has built. It passes in the version and the tree with the files.
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}
%global _binary_payload w19.zstdio

Name:           rutty
Version:        %{rutty_version}
Release:        1
Summary:        A fast Vulkan terminal for Wayland
# rutty itself is BSD-3-Clause. The rest: the libraries built into it, and Zellij.
License:        BSD-3-Clause AND BSD-2-Clause AND Apache-2.0 AND MIT AND ISC AND Zlib AND Unicode-3.0
URL:            https://jit.ghostlypi.com/ghostlypi/rutty
ExclusiveArch:  x86_64 aarch64 riscv64

# Loaded while running, so rpm cannot see that they are needed.
Requires:       libvulkan.so.1()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libfontconfig.so.1()(64bit)
Requires:       libsystemd.so.0()(64bit)
Requires:       hicolor-icon-theme
Recommends:     mesa-vulkan-drivers
Recommends:     xdg-utils
# For video in rutty-view.
Recommends:     /usr/bin/ffmpeg
Recommends:     libpulse-simple.so.0()(64bit)
Provides:       bundled(zellij) = 0.46.2

%description
rutty is a small terminal for Wayland, drawn by the graphics card. It comes with rutty-view,
a viewer for pictures and video, and a patched Zellij that is only used inside rutty.

%install
cp -a %{rutty_tree} %{buildroot}/usr

%files
%dir %{_docdir}/rutty
%license %{_docdir}/rutty/LICENSE*
%doc %{_docdir}/rutty/README.md
%doc %{_docdir}/rutty/manual.md
%doc %{_docdir}/rutty/default-keybinds.md
%{_bindir}/rutty
%{_bindir}/rutty-view
%{_prefix}/lib/rutty/
%{_datadir}/applications/rutty.desktop
%{_datadir}/icons/hicolor/scalable/apps/rutty.svg
%{_datadir}/metainfo/rutty.metainfo.xml
