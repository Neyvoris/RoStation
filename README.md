# RoStation

**English** · [Русский](README.ru.md)

An experimental Android compatibility layer for the PlayStation 4, written in Rust. It runs the unmodified
official Android client of Roblox on the console itself: no PC, no streaming, no Linux.

> **In development.** Roblox starts and the sign-in works. The main problem now: about one minute after joining a game,
> Roblox ends the session with a message about missing or corrupted files. The files are complete; the exact cause is not
> established yet. Most likely Roblox does not accept this environment.

**Status (0.12.2, 2026-12-31).** On a PS4 Pro the client starts, signs in with a code from a phone, and shows its menu
and game pages at up to 60 frames a second. The controller and the sound work. A game (tried: RIVALS on 0.11.9) can be played
with whole models and sharp pictures at 23 to 40 frames a second, slower while it loads. The client's patch cache is kept.
Roblox closes the connection to a game after about a minute; see [the limit](docs/test-results.md#the-limit-roblox-ends-the-session). Since 0.12.2 the sign-in is kept between starts (checked in the emulator, not confirmed on the console yet).

This is not a product of Roblox or Sony. The client's protection and integrity checks are not bypassed.

How the code is built: [docs/architecture.en.md](docs/architecture.en.md).
What was tested and how: [docs/test-results.md](docs/test-results.md).

## Trying it on the console

1. Enable GoldHEN and install `IV0000-RSTN00001_00-ROSTATIONPROBE00.pkg` with the Package Installer.
2. Start RoStation Probe. You should see 200 cubes and a text panel in the upper left corner.
3. Move the sticks: the camera should turn. Wait 30 seconds for the frame statistics.
4. Press TRIANGLE. A spinning cube and a green square should appear: the left stick moves them, X changes the colour, OPTIONS goes back.
   This is a separate Android app loaded by our layer. If the console refuses to run it, the program shows an error code or closes.
5. Press SQUARE. The console compiles shaders from text by itself, and the same cubes become frames that sway in a wave.
   Press it again to return to the old shaders.
6. CIRCLE checks whether `libroblox.so` fits into memory. Put the file into `/data/rostation/client`. C functions, threads, memory and files are checked first. No code of the client runs.
7. R1 starts Roblox. It needs `libroblox.so`, the `assets` folder of the APK in `/data/rostation/root/data/app/assets`, and `cacert.pem` in `/data/rostation/root/data/data/com.roblox.client/files/exe`.
   The first start is slow: the console compiles about 650 shaders and keeps them.
8. Fetch `/data/rostation/log.txt` and `/data/ps4gl/log.txt` over FTP.

RoStation does not raise its privileges and writes only to these two folders.

## Updating without reinstalling

Since 0.2.0 the program looks into `/data/rostation/update` when it starts. Upload `eboot.bin` there over FTP first
(from `build/pkg/stage`), then `version.txt` with the version number, for example `0.2.1`. A newer version starts by itself.
If it does not live for 30 frames, the built-in one starts next time. Holding L1 at the start also picks the built-in one. Holding R2 at the start goes back to the version that ran well before (from 0.12.1 on).
Checked on a PS4 Pro with firmware 12.00.

`eboot.bin` must have the right to run (`SITE CHMOD 777`). The package can also be installed without a USB stick: put the PKG
into `/data/pkg` over FTP and choose the source `Hdd` in GoldHEN's Package Installer.

## Building

You need Rust stable, LLVM 18 or newer (`clang`, `ld.lld`, `llc`, `opt`, `llvm-link`, `llvm-mc`, `llvm-objcopy`), Python 3,
[OpenOrbis PS4 Toolchain v0.5.4](https://github.com/OpenOrbis/OpenOrbis-PS4-Toolchain/releases) and .NET for `PkgTool.Core`.
On Linux `PkgTool.Core` also needs OpenSSL 1.1.

    rustup target add x86_64-unknown-freebsd x86_64-linux-android
    # OO_PS4_TOOLCHAIN points to the folder OpenOrbis/PS4Toolchain
    # build the shader compiler once: <deps> holds the repositories listed below
    git -C <deps>/opengnm-psbc apply "$PWD/native/opengnm-psbc.patch"
    sh tools/psbc-gen.sh <deps>/opengnm-psbc
    sh tools/build-shaderc.sh <deps> build/shaderc
    cargo xtask pkg        # build/pkg/*.pkg
    cargo xtask guest      # only the Android test app
    cargo xtask selftest   # build/selftest/eboot.bin for shadPS4, without graphics
    cargo test

The shader compiler needs [opengnm-psbc](https://github.com/PS4-OpenGNM/opengnm-psbc) `28697f00` (with Mesa's NIR and ACO inside),
[opengnm](https://github.com/PS4-OpenGNM/opengnm) `4b295ca5`, [glslang](https://github.com/KhronosGroup/glslang) 15.4.0 `8a85691a`,
[Vulkan-Headers](https://github.com/KhronosGroup/Vulkan-Headers) `b32b336a`, [SPIRV-Headers](https://github.com/KhronosGroup/SPIRV-Headers) `ce4f29cd`
and the Python modules `mako` and `pyyaml`.

The build was checked on Ubuntu 24.04. It has not been tried on Windows yet.

## Compatibility report for an APK

    cargo run -p compat -- report roblox.apk

It only reads the file: it lists the ABIs, the x86_64 libraries and the system functions we lack. It neither changes nor runs the client.

## Licences

The project's code: GPL-3.0-or-later (`LICENSE`). `third_party/android_java`: libjnivm (MIT) and Cordial's classes (GPL-3.0).
`third_party/ps4gl_gnm`: MIT, with marked changes (`THIRD_PARTY.md`), from
[markabrazuk336-maker/PS4GL_GNM](https://github.com/markabrazuk336-maker/PS4GL_GNM), commit in `UPSTREAM_COMMIT`.
`native/mesa_stubs.c`: MIT, from vulkan-ps4 of the PS4-OpenGNM project.

There are no Roblox files in this repository. You need your own copy of the official client, and it is not changed.

## What else is here

- `update-<version>/`: ready files for updating the console; `update/` holds version 0.2.1.
- `IV0000-RSTN00001_00-ROSTATIONPROBE00.pkg`: the package for the first installation. It updates itself afterwards.
- `log-<version>.txt`: logs of runs on a PS4 Pro.
- `usb-backup-2026-12-31/`: an old package.
