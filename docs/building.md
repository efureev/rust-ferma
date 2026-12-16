# Building

**English** · [Русский](building.ru.md)

How to build Ferma from source. To install it without building: [README, Installation](../README.md#installation).

## Requirements

Rust 1.100+ and the Xcode Command Line Tools (the Metal compiler for the prebuilt shader). Apple Silicon, macOS 14 or
newer.

## Build and run

```sh
scripts/bundle.sh            # target/Ferma.app: the window, fermad, fermactl, ferma-update, ferma-text; ad-hoc signed
open target/Ferma.app
```

For development: `cargo run -p ferma-app --bin ferma` (macOS notifications need the app bundle). Tests:
`cargo test --workspace`; the AppKit tests open windows and run by hand ([testing.md](testing.md), section 1.4).

## A release for other Macs

`SIGN_ID="Developer ID Application: …" NOTARY_PROFILE=<profile> scripts/bundle.sh` signs with Apple's timestamp, has
the app notarized, staples the ticket and writes `target/Ferma-<version>.zip` with its `.sha256`; the home folder in
the binaries becomes `~`. The profile and the checks: [testing.md](testing.md), section 1.4. Installed Ferma takes an
update only from a release that has the `.sha256` file.

## The icon

The app icon is drawn by `scripts/icon.py` (Python with Pillow) into `assets/icon/`: the layers of the Icon Composer
icon `Ferma.icon` and a flat `Ferma.icns`. With Xcode, `scripts/bundle.sh` compiles the layered icon (`actool`), so
macOS draws the glass and the clear and tinted looks; with the Command Line Tools only it takes the flat one. Building
needs no Python.
