<div align="center">

<img src="packaging/logo/flaxative.svg" alt="Aurora's Veil icon" width="120">

# ✨ Aurora

**Your Fluxer. A little more you.**

A free, open-source desktop client for Fluxer, with expressive themes, familiar chats and calls, and a native Rust foundation.

[![Preview](https://img.shields.io/badge/Status-Development%20preview-F5A9B8?style=for-the-badge&labelColor=263246)](https://github.com/nueidris/flaxative/releases)
[![Windows](https://img.shields.io/badge/Windows-x64-5BCEFA?style=for-the-badge&logo=windows&logoColor=white&labelColor=263246)](#-quick-start)
[![Linux](https://img.shields.io/badge/Linux-packaging%20planned-C4B5FD?style=for-the-badge&logo=linux&logoColor=white&labelColor=263246)](docs/guides/install.md)
[![Open Source](https://img.shields.io/badge/Open%20source-AGPL--3.0%2B-F5A9B8?style=for-the-badge&labelColor=263246)](LICENSE)

[**🌈 Releases**](https://github.com/nueidris/flaxative/releases) · [📖 Installation & updates](docs/guides/install.md) · [💬 Report a bug](https://github.com/nueidris/flaxative/issues)

</div>

---

## 🌸 What is Aurora?

Aurora is an independent, community-made Fluxer desktop client. It's for people who want a familiar place to chat with friends, make their desktop feel like their own, and enjoy voice calls without a bundled browser engine.

Aurora is built on the open-source Flaxative project. It connects to Fluxer; it isn't a new chat service, and you don't need to create a different kind of account.

> **Development preview:** The Windows x64 portable Preview 1 ZIP is available from the [Aurora release](https://github.com/nueidris/flaxative/releases/download/aurora-preview-1/Aurora-Preview-1-Windows-x64.zip). A dedicated installer, validated Linux packages and Aurora's own automatic update channel are still being prepared. Update the preview manually. Do not download Flaxative from the original project's releases expecting Aurora.

## 💖 Made for everyday use

- **Make it yours.** Luna's Theme, custom CSS, image and animated wallpaper support, and your own notification sounds. Existing theme choices stay yours.
- **Talk to your people.** Servers, private messages, group chats, replies, reactions, stickers, GIFs, and familiar voice controls.
- **Stay organized.** Server folders, Personal Notes, channel shortcuts and configurable notifications.
- **Customize at your pace.** One-click theme selection, without needing to write CSS to get started.
- **Native desktop foundation.** Aurora is written in Rust rather than shipping a browser engine. Performance and feature parity are actively being tested.

Some newer or experimental Fluxer features remain in progress. For screen sharing, calls, Linux packaging and other changes, check the current preview notes before relying on them.

## 🚀 Quick start

### 🪟 Windows (64-bit)

If a maintainer sends you the Aurora Windows preview ZIP:

1. Download the published [Aurora-Preview-1-Windows-x64.zip](https://github.com/nueidris/flaxative/releases/download/aurora-preview-1/Aurora-Preview-1-Windows-x64.zip).
2. Right-click the ZIP → **Extract All**. Keep the extracted files together.
3. Open the extracted folder and double-click **Open Aurora.cmd**.
4. In Aurora, enter `https://fluxer.com` for the public Fluxer service, or your own instance's address. Sign in with your regular Fluxer account.
5. Pick a theme under Settings → Themes. You're ready!

There is no need to install Rust, Python or a developer toolchain to use a packaged Windows preview. The full [Windows and Linux guide](docs/guides/install.md) covers troubleshooting and manual updates. Aurora's public installer is planned, not published yet.

### 🐧 Linux (64-bit)

A future Aurora AppImage is planned for modern x86_64 Linux desktops. See the **Ubuntu, Debian, Arch and Fedora** walkthroughs in the [installation guide](docs/guides/install.md). We will label supported distributions once our own package has been tested there. An original Flaxative AppImage is not an Aurora release.

## 🔄 Updating Aurora

For development previews, close **Aurora**, extract the new complete ZIP into a new folder and open the new launcher. Keep your old working copy until you're happy with the new one. Your account and settings live separately from the program folder; don't delete them.

**Automatic Aurora updates are not ready yet.** The inherited release feed is disabled by default; automatic updates remain unavailable until Aurora has its own tested release feed. For the status of our own release system, see [issue #24](https://github.com/nueidris/flaxative/issues/24).

## 🫶 Help make Aurora better

If something feels off, open a [bug report](https://github.com/nueidris/flaxative/issues/new) with your operating system, Aurora version, what happened and what you expected. Screenshots help, but please remove private messages, account details, or other sensitive information before sharing them.

Developers can find the [build guide](docs/guides/building.md), [project conventions](CLAUDE.md) and [feature parity notes](docs/parity/) here. Contributions are welcome.

## 📜 Open source

Aurora is licensed under the [GNU AGPL v3 or later](LICENSE), based on Flaxative and the open-source [Fluxer](https://github.com/fluxerapp/fluxer) ecosystem. Aurora is an independent community project, not the official Fluxer client. Bundled components keep their own [licenses](docs/guides/licences.md).

<div align="center">

**A little more color. A little more yours.** 🩵🩷

</div>
