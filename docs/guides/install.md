# 🌈 Installing and updating Aurora

Back to the [Aurora README](../../README.md).

This guide is for anyone who wants to use the app. You don't need a developer setup unless you intentionally want to build it yourself.

## Release status

- **Windows x86_64:** [Aurora-Preview-1-Windows-x64.zip](https://github.com/nueidris/flaxative/releases/download/aurora-preview-1/Aurora-Preview-1-Windows-x64.zip) is published. The portable preview was tested on Windows; use this exact version and verify its SHA-256 below.
- **Linux x86_64:** an Aurora AppImage is planned. The following Linux walkthroughs describe the intended package format and inherited runtime requirements. Aurora's own Linux packages have not yet been built and tested across these distributions.
- **Windows installer and automatic updates:** planned; not currently published. The original Flaxative update feed is disabled by default. See [issue #24](https://github.com/nueidris/flaxative/issues/24). Until our feed is ready, use manual Aurora preview updates.

Do not download an original Flaxative release if you intend to install Aurora. The release notes will identify supported operating systems and architectures. ARM devices are not confirmed supported.

## 🪟 Windows 10 or 11, 64-bit

### Install a portable preview

1. Save [Aurora-Preview-1-Windows-x64.zip](https://github.com/nueidris/flaxative/releases/download/aurora-preview-1/Aurora-Preview-1-Windows-x64.zip) to Downloads. Use this published ZIP, not an original Flaxative release.
2. Right-click it and choose **Extract All…**. For example, extract to Documents → Aurora → your version number.
3. Open the extracted folder and double-click **Open Aurora.cmd**. Keep the FFmpeg, eSpeak and ONNX runtime files together in the extracted folder.
4. Don't move only the EXE out of its folder or overwrite individual DLLs. The preview needs its accompanying runtime files.
5. Enter `https://fluxer.com` in Aurora's Instance field for the public service, or the address given by the administrator of your Fluxer instance. Use your normal Fluxer login. If offered and supported, browser sign-in is an alternative.
6. Open Settings → Themes to choose a theme. The bundled Luna's Theme is the intended starting theme for a fresh profile; an existing preference is preserved.

The portable preview is not a signed installer. If Windows reports a security warning, verify the origin and published SHA-256 checksum before continuing; don't bypass a warning for an unknown or unexpected file. Ask the maintainers if something doesn't match.

### Update the preview

1. Quit Aurora via its tray menu or Quit option. Closing the window may minimize it instead; confirm it is no longer running. Do not need to close the official Fluxer app.
2. Download the newer complete Aurora ZIP.
3. Extract it to a **new** folder. Run the new launcher.
4. Check the version in Aurora and test your usual chat/call functions. Keep the previous folder until you've confirmed everything works. To roll back, quit Aurora and run the previous launcher.
5. Do not delete your application configuration, cache or operating-system keyring to update. Do not copy your login or session tokens between machines.

A supported user-scoped installer will simplify this once the fork's packaging and independent update channel have been verified.

### Verify a download, if a checksum is supplied

Open PowerShell in the Downloads folder and use:

```powershell
Get-FileHash -Algorithm SHA256 ".\Aurora-Preview-1-Windows-x64.zip"
```

For Preview 1, compare the returned Hash with this maintainer-provided SHA-256: `843dd3b14d711548043d39200c6502f1c5b332c0fd48aad3c0e166b63b71b57e`. A different version has a different checksum.

## 🐧 Linux (Ubuntu, Debian, Arch and Fedora)

**These are planned instructions for Aurora's own Linux x86_64 AppImage once it is available.** Use the exact asset name and requirements in the future Aurora release notes. We aren't claiming a released Linux build today.

Our starting compatibility target (inherited from Flaxative packaging) is glibc 2.35 or newer, PipeWire 0.3.53 or newer, a working Vulkan graphics driver, Wayland or X11, and standard runtime libraries. Ubuntu 24.04+, Debian 12+, updated Arch and modern Fedora are intended targets. Stock Ubuntu 22.04 is not within that tested requirement. Install current security and graphics updates from your distribution normally; do not enable unknown repositories just to obtain Aurora.

### Step 1: obtain the package

From the [Aurora Releases page](https://github.com/nueidris/flaxative/releases), when published, download the Linux x86_64 AppImage for your version and the published checksum file. Don't use a Windows ZIP on Linux.

### Step 2: run it without a terminal if possible

Open your file manager, go to Downloads, right-click the AppImage → Properties or Permissions → allow execution as a program, and double-click it.

If your file manager doesn't offer that option, open a terminal in Downloads:

```sh
chmod +x ./Aurora-VERSION-linux-x86_64.AppImage
./Aurora-VERSION-linux-x86_64.AppImage
```

Replace `VERSION` and the filename with the actual release asset name. The application does not need root permissions to run.

### Step 3: only if your distribution reports missing libraries

The package's launcher should name missing libraries. Install supported distro packages only if they are missing, through your normal package manager. The commands below reflect the existing packaging requirements; we will verify them again when Aurora's Linux package is released.

#### Ubuntu 24.04+

```sh
sudo apt update
sudo apt install libasound2t64 libpipewire-0.3-0t64 libglib2.0-0t64 libva2 libva-drm2
```

#### Debian 12 (Bookworm)

```sh
sudo apt update
sudo apt install libasound2 libpipewire-0.3-0 libglib2.0-0 libva2 libva-drm2
```

For a newer Debian version, use the package names reported by the launcher or your distribution documentation if aliases differ.

#### Arch Linux

```sh
sudo pacman -S --needed alsa-lib libpipewire glib2 libva
```

Use a normally up-to-date Arch system and the correct graphics driver for your hardware. The AppImage is the planned distribution format; an AUR package is not currently promised.

#### Fedora

```sh
sudo dnf install alsa-lib pipewire-libs glib2 libva
```

Use a supported Fedora release with the appropriate graphics driver.

### Step 4: if the AppImage complains about FUSE

If your Linux distribution uses FUSE 3 by default, AppImage may need the FUSE 2
compatibility package: Ubuntu 24.04 `libfuse2t64`; Debian 12 `libfuse2`;
Arch `fuse2`; Fedora `fuse-libs`. Install only the matching package through your
distribution's normal package manager if necessary.

The inherited launcher supports an extract-and-run fallback. Use the actual filename:

```sh
APPIMAGE_EXTRACT_AND_RUN=1 ./Aurora-VERSION-linux-x86_64.AppImage
```

If the AppImage runtime supports the command-line form, `./Aurora-VERSION-linux-x86_64.AppImage --appimage-extract-and-run` is an alternative.

If audio, notifications or Wayland screen sharing fail, check that your desktop has an active PipeWire session, session D-Bus/notification service, a desktop keyring and a matching ScreenCast portal backend. GNOME, KDE and wlroots-based desktops use their corresponding `xdg-desktop-portal` backend. The exact graphics and screen-share behavior will be validated when Aurora ships Linux builds.

### Step 5: first sign-in

Enter `https://fluxer.com` or the address of your own Fluxer server. Sign into your regular account, then choose a theme in settings. Do not manually expose any account token.

### Updating on Linux

Once our AppImage is published, quit the old Aurora and download the new AppImage directly from the fork's release page. Make it executable and run it. Keep the old verified AppImage as a rollback option until the new version is confirmed. Your settings live in the platform's separate app configuration and account credentials are stored through the desktop keyring; do not remove those folders as part of updating.

If the release includes a checksum manifest, verify in the download folder:

```sh
sha256sum --check SHA256SUMS
```

Compare only against checksums distributed with the same trusted Aurora version. Automatic updates stay disabled by default until Aurora has its own tested update feed.

## 🆘 Need help?

Please [open an Aurora issue](https://github.com/nueidris/flaxative/issues/new) with the OS and version, app version, and the error message. Remove private messages and account identifiers before attaching screenshots. If the problem is a missing package, include the exact name reported by the launcher.

## For developers

See [Building from source](building.md), [Graphics](graphics.md), and [Licences](licences.md). The executable, crates and existing data-directory names may still use the internal Flaxative name for compatibility. Those internals are not the installation steps for ordinary preview users.
