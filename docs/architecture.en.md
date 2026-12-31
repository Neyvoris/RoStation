# Architecture

**English** · [Русский](architecture.md)

| Part | What it does | Where it runs |
| --- | --- | --- |
| `crates/android-loader` | Parses, places and links Android `.so` files for x86-64. Does not change the library's code | PS4 and PC |
| `crates/android-runtime` | Stands in for liblog, a part of libandroid (activity, window, looper, input) and EGL. Turns the DualShock 4 into an Android gamepad | PS4 and PC |
| `crates/app` | The PS4 program: system functions, controller, GPU scene, check of executable memory | PS4 |
| `crates/compat` | The report for an APK, and a way to run our sample | PC |
| `guest/hello-android` | Our own Android app (NativeActivity). Knows nothing about the PS4 | through `android-loader` |
| `third_party/ps4gl_gnm` | OpenGL ES 2 and 3 on top of GNM, C++ | PS4 |
| `third_party/android_java` | The Java side of Android for the client: libjnivm and Cordial's classes, C++ | PS4 |
| `xtask` | Builds and packs the PKG | PC |

There are no folders `audio`, `networking`, `filesystem` or `launcher` on purpose: they will appear together with working code, not as stubs.

## Rules

- An Android library is loaded unchanged. No functions are hooked and nothing is patched.
- What is not supported gives an error with a list of names. There are no stubs that pretend to succeed.
- Code and data never share a 16 KiB page, and memory is never writable and executable at the same time.
- The controller is read once per frame, right before that frame is built.

## What is missing

- There is no Java bytecode and there will be none: `third_party/android_java` answers the JNI calls, and not all of them.
- The TLS segment, APS2 packed relocations, dependencies between several `.so` files.
- The shader compiler (`native/glsl_compiler.cpp`: glslang, then Mesa's ACO from opengnm-psbc) only takes `#version 300 es`. It cannot do matrices and arrays between shaders, or vertex shaders without attributes; `glGetShaderInfoLog` then names the reason.
- Vulkan, sound, ETC2 and ASTC.

## System functions for Android code

- `crates/app/src/bionic.rs`: C functions. Those that are the same come from the PS4's library, the others are written here.
- `crates/app/src/threads.rs`: threads, locks, semaphores. A PS4 object is made on first use and kept inside the Android object. Errors are translated into Android's numbers.
- `crates/app/src/memory.rs`: `mmap` and its relatives. Memory comes from direct memory, because only about 170 MiB of flexible memory are left after the library is loaded. `PROT_NONE` only takes addresses. `mmap` gives no executable memory.
- `crates/app/src/files.rs`: files. For Android code the root `/` is `/data/rostation/root`, and `..` cannot leave it.
- `crates/app/src/net.rs`: sockets and waiting for events.
- `crates/app/src/text.rs`: UTF-8, 32-bit characters, error texts. `native/varargs.c` handles 128-bit `long double` numbers.
- `crates/app/src/system.rs`: signals, properties, `dlopen`, `futex`, the end of the program.
- `crates/app/src/late.rs`: system functions that are looked up while running. If one is missing, the program still starts. New system functions are best added this way.
- `crates/app/src/screen.rs`: who draws on the screen, our own scene or Roblox. `crates/app/src/pad.rs`: the DualShock 4 for Roblox.
