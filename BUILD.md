# Building rutty for the Mac

For Linux packages see [Installing](docs/manual.md#installing) in the manual.

## In short

```sh
xcode-select --install                       # once: Apple's compiler tools; all of Xcode is not needed
git submodule update --init term view zellij # once: the emulator, the viewer and Zellij
./package-mac.sh                             # both apps, into dist/
```

| Command | For | Makes |
| --- | --- | --- |
| `./package-mac.sh kosmickrisp` | Apple silicon, macOS 26 and later | `dist/rutty-<version>-macos-arm64-kosmickrisp.dmg` |
| `./package-mac.sh moltenvk` | Intel and Apple silicon, macOS 12 and later | `dist/rutty-<version>-macos-universal-moltenvk.dmg` |
| `./package-mac.sh` | both | both |

The apps themselves are next to them, in `dist/kosmickrisp/Rutty.app` and `dist/moltenvk/Rutty.app`.
Both are complete: who installs one needs neither Vulkan nor Homebrew. To play video, rutty-view
needs `ffmpeg` in the shell's `PATH`.

The two differ only in the driver that turns Vulkan into Metal. [KosmicKrisp](https://docs.mesa3d.org/drivers/kosmickrisp.html)
is Mesa's and needs Metal 4; [MoltenVK](https://github.com/KhronosGroup/MoltenVK) also runs on what came before.

The first time takes long, most of it for Zellij. Later builds only redo what changed.
For a quick one: `ZELLIJ=0 ./package-mac.sh kosmickrisp`.

## Settings

| Variable | Means |
| --- | --- |
| `SIGN` | the identity to sign with, such as `"Developer ID Application: Name (TEAM)"` |
| `NOTARY` | a `notarytool` profile, to have Apple notarize the app; needs `SIGN` |
| `ZELLIJ=0` | leave Zellij out |
| `JOBS` | how many compilers to run at once, in total; otherwise one for each core |
| `KEEP` | where to keep what can be used again; otherwise `target/packages` |

## Giving it to others

Without `SIGN` the app is signed for no one in particular ("ad hoc"). It runs on the Mac that built it, but
one that downloaded it says that Apple could not check it, until its owner allows it in System Settings,
Privacy & Security, or runs `xattr -dr com.apple.quarantine /Applications/Rutty.app`.

To avoid that you need a *Developer ID Application* certificate, from a paid Apple developer account
("Apple Development" and "Apple Distribution" are for other things). Then:

```sh
xcrun notarytool store-credentials rutty     # once: asks for the Apple ID, the team and an app password
SIGN="Developer ID Application: Name (TEAM)" NOTARY=rutty ./package-mac.sh
```

## What it does

1. Installs the Rust that rutty and Zellij ask for into `target/packages`, not into your system.
2. Builds rutty, rutty-view and Zellij, for each processor at the same time. The logs are `target/packages/mac-*.log`.
3. Downloads the driver, and stops if its SHA-256 is not the one in `packaging/mac/`.
4. Puts together the app, with everything the driver needs in `Contents/Frameworks`, and signs it.
5. Starts each program once, checks that nothing outside the app is needed, and makes the `.dmg`.

| File | What |
| --- | --- |
| `package-mac.sh` | all of the above |
| `packaging/mac/kosmickrisp.txt` | Homebrew's packages of Mesa and what it needs, built for macOS 26, with their SHA-256 |
| `packaging/mac/moltenvk.txt` | the MoltenVK release and its SHA-256 |
| `packaging/mac/Info.plist`, `entitlements.plist` | what macOS wants to know about the app |
| `packaging/mac/icon.swift` | makes `rutty.icns`; only needed when the logo changes |

**A newer MoltenVK:** put the tag and the SHA-256 of `MoltenVK-macos.tar` into `moltenvk.txt`.

**A newer KosmicKrisp:** for each name in `kosmickrisp.txt`, take `bottle.stable.files.arm64_tahoe.sha256` from
`https://formulae.brew.sh/api/formula/<name>.json`. If the driver has come to need another library, the script
stops with an error; add that library's package to the list.

## While working on it

```sh
cargo test --workspace
RUTTY_VULKAN_DRIVER=$PWD/dist/moltenvk/Rutty.app/Contents/Frameworks/libMoltenVK.dylib cargo run --release
```

`RUTTY_VULKAN_DRIVER` names the driver to use, here the one from an app made before. If you have no Rust of your own,
use the script's: `export CARGO_HOME=$PWD/target/packages/cargo RUSTUP_HOME=$PWD/target/packages/rustup PATH=$PWD/target/packages/cargo/bin:$PATH`.

What is particular to the Mac is in `src/mac.rs` and `src/coretext.rs`.
