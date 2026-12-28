%global debug_package %{nil}
Name:           atk-hub-rs
Version:        %{atk_version}
Release:        1%{?dist}
Summary:        ATK and VXE peripheral configuration utility
License:        GPL-3.0-only AND Apache-2.0
Recommends:     vulkan-loader
Requires:       libglvnd-egl
Recommends:     curl
Recommends:     wireplumber
Requires:       libxkbcommon-x11
Requires:       libX11
Requires:       libxcb
Requires:       libXi
Requires:       libXrandr
Requires:       libXcursor
Requires:       libwayland-client.so.0()(64bit)
Requires:       fontconfig
Requires:       gtk3
Recommends:     pulseaudio-utils

%description
Native configuration utility for ATK and VXE peripherals.

%install
mkdir -p "%{buildroot}"
cp -a "%{atk_payload}/." "%{buildroot}/"

%post
udevadm control --reload-rules >/dev/null 2>&1 || :

%postun
udevadm control --reload-rules >/dev/null 2>&1 || :

%files
/usr/bin/atk-hub-rs
/usr/share/applications/atk-hub-rs.desktop
/usr/share/icons/hicolor/64x64/apps/atk-hub-rs.png
/usr/lib/udev/rules.d/70-atk-hub-rs.rules
%license /usr/share/licenses/atk-hub-rs/LICENSE
%license /usr/share/licenses/atk-hub-rs/LICENSE-APACHE
