Name:           glidesend
Version:        %{glidesend_version}
Release:        1
Summary:        Local file and text sharing
License:        MIT OR Apache-2.0
URL:            https://github.com/MohamedRef/glidesend

%description
Send files, folders and text directly to another device on your local network.
GlideSend implements the LocalSend protocol and supports device chats and
resumable GlideSend transfers.

%install
mkdir -p %{buildroot}%{_prefix}
cp -a "%{glidesend_files}/." %{buildroot}%{_prefix}/

%files
%{_bindir}/*
%{_datadir}/applications/*.desktop
%{_datadir}/icons/hicolor/*/apps/*
%license %{_docdir}/glidesend/LICENSE-MIT
%license %{_docdir}/glidesend/LICENSE-APACHE
%doc %{_docdir}/glidesend/THIRD_PARTY_NOTICES.md
