# Built by package-rpm.sh, which makes the sources and passes in `version`.
%global debug_package %{nil}
%global _build_id_links none

Name:           rutty
Version:        %{rutty_version}
Release:        1%{?dist}
Summary:        A fast Vulkan terminal for Wayland
# rutty itself is BSD-3-Clause. The rest: the libraries built into it, and Zellij.
License:        BSD-3-Clause AND BSD-2-Clause AND Apache-2.0 AND MIT AND ISC AND Zlib AND Unicode-3.0
Source0:        rutty-%{version}.tar.gz
ExclusiveArch:  x86_64
BuildRequires:  desktop-file-utils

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

%prep
%autosetup

%build
export RUSTFLAGS="--remap-path-prefix=$PWD=/usr/src/rutty --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/usr/src/cargo"
cargo build --release --locked --offline

%install
target=${CARGO_TARGET_DIR:-target}
install -Dpm755 -t %{buildroot}%{_bindir} $target/release/rutty $target/release/rutty-view
install -Dpm755 bundle/zellij %{buildroot}%{_prefix}/lib/rutty/zellij
install -Dpm644 assets/rutty.desktop %{buildroot}%{_datadir}/applications/rutty.desktop
install -Dpm644 assets/rutty-circle.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/rutty.svg
install -Dpm644 assets/rutty.metainfo.xml %{buildroot}%{_metainfodir}/rutty.metainfo.xml
mkdir licenses
cp LICENSE bundle/LICENSE-zellij.md licenses/

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/rutty.desktop
%{buildroot}%{_bindir}/rutty --version
%{buildroot}%{_bindir}/rutty-view --version
%{buildroot}%{_prefix}/lib/rutty/zellij --version

%files
%license licenses/*
%doc README.md docs/manual.md docs/default-keybinds.md
%{_bindir}/rutty
%{_bindir}/rutty-view
%{_prefix}/lib/rutty/
%{_datadir}/applications/rutty.desktop
%{_datadir}/icons/hicolor/scalable/apps/rutty.svg
%{_metainfodir}/rutty.metainfo.xml
