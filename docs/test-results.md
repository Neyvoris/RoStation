# Результаты проверок

Дата: 31.12.2026, проверки на консоли сделаны с версиями 0.1.0 и 0.1.1. Консоль: PS4 Pro CUH-70xx, прошивка 12.00, GoldHEN. Данные консоли взяты с фотографии экрана и из сообщений владельца консоли.

| Проверка | Где | Результат |
| --- | --- | --- |
| Модульные и сквозные тесты, `cargo test` | Linux x86-64 | 5 из 5 прошли |
| Android-приложение загружено, стик двигает квадрат, X меняет цвет, поток остановлен | Linux x86-64 | прошла; вызовы OpenGL записывались, а не рисовались |
| Структура, хеши и подписи PKG, `PkgTool.Core pkg_validate` | Linux | все пункты OK |
| Rust-программа стартует, пишет журнал, открывает геймпад | эмулятор shadPS4 0.22.5 | прошла |
| Исполнение кода из выделенной памяти | shadPS4 | прошла; эмулятор может быть мягче консоли |
| То же Android-приложение внутри программы для PS4 | shadPS4, сборка `selftest` | прошла: 74 кадра, квадрат 900 -> 1332 |
| Трёхмерная сцена на GPU | shadPS4 | **не проверена**: эмулятор не принимает шейдеры PS4GL («Shader binary info not found»). Исходный пример PS4GL падает так же, хотя его автор сообщает о 60 FPS на PS4 Pro |
| Запуск PKG, вывод 1920x1080, режим Pro | PS4 Pro | прошла |
| Сцена на GPU, 200 кубов | PS4 Pro | 59.9 FPS, худший кадр 16.7 мс, опозданий 0 из 120, CPU 0.28 мс на кадр |
| Процессор и память | PS4 Pro | SSE4.1, SSE4.2, POPCNT, AVX, F16C, BMI1 есть, AVX2 нет; прямой памяти 5120 МиБ, свободной гибкой 438 МиБ |
| Исполнение загруженного кода | PS4 Pro | прошла: Android-библиотека работает внутри обычной программы |
| Android-приложение рисует и получает кнопки | PS4 Pro | прошла: по X цвет меняется с зелёного на оранжевый |
| Android-приложение: квадрат 120x120 под левым стиком | PS4 Pro, 0.1.0 | **не прошла**: цвет заливал весь экран, потому что `glClear` в PS4GL не учитывал `GL_SCISSOR_TEST`. Исправлено в 0.1.1, на консоли ещё не проверено |
| Блок исполняемой памяти | PS4 Pro, 0.1.1 | прошла: 64, 128, 256 и 384 МиБ; больше не пробовали |
| Слот `fs:0x28` (защита стека в Android x86-64) | PS4 Pro, 0.1.1 | читается и не меняется в двух потоках; значение 0 |
| Android-приложение: запуск, 17 с работы, чистая остановка | PS4 Pro, 0.1.1 | прошла по журналу; после неё сцена снова идёт при 59.9 FPS |
| Компиляция шейдеров из текста кодом для PS4 | shadPS4, 0.2.0 | прошла: код и регистры совпали по контрольной сумме со сборкой на ПК (`1a585149`, `b9fbc2df`); 2-3 мс на шейдер, первый 150 мс |
| Компиляция шейдеров из текста | PS4 Pro, 0.2.0 | прошла: два шейдера и подготовка сцены за 290 мс |
| Рисование этими шейдерами (КВАДРАТ), 200 кубов | PS4 Pro, 0.2.0 | 59.9 FPS, худший кадр 16.7 мс, опозданий 0 из 119, CPU 0.08 мс на кадр. Верность картинки владелец ещё не подтвердил |
| Установка PKG по FTP через `/data/pkg` | PS4 Pro, 0.2.0 | прошла |
| Android-приложение само компилирует шейдеры и рисует куб | PS4 Pro, 0.2.1 | прошла: владелец видит вращающийся куб и квадрат |
| Обновление через `/data/rostation/update` | PS4 Pro, 0.2.0 -> 0.2.1 | прошла: установленная 0.2.0 запустила 0.2.1, присланную по FTP. Защита от повторного сбоя проверена только в shadPS4 |
| Задержка ввода | PS4 Pro | не измерена |
| Упакованные перемещения Android (APS2) | Linux x86-64 | прошла: библиотека с ними загружается так же, как с обычными |
| Загрузка неизменённой `libroblox.so` 2.751.1608 (КРУГ), код не запускается | PS4 Pro, 0.2.2 | прошла: 133 МиБ, 598841 перемещение, чтение 1178 мс, загрузка 111 мс, контрольная сумма страниц `0xca20a` совпала с shadPS4. После загрузки 59.9 FPS |
| Функции, которых не хватает `libroblox.so` | PS4 Pro, 0.2.2 и 0.3.0 | было 529 из 594, стало 326. Прежняя запись «480» неверна: в сборке `selftest` считались и заглушки |
| Потоки, блокировки, семафоры: 13 проверок настоящими потоками | PS4 Pro и shadPS4, 0.4.0 | прошли, 4 запуска подряд |
| Память (`mmap`, `mprotect`, `mremap`, `madvise`) из direct memory: 14 проверок | PS4 Pro и shadPS4, 0.4.0 | прошли, вся память возвращается, 4 запуска подряд. Flexible memory после загрузки библиотеки 134, 134, 130, 130 МиБ (компилятор шейдеров и образец Android были запущены раньше) |
| Функции, которых не хватает `libroblox.so` | PS4 Pro и shadPS4, 0.4.0 | 263 из 594 |
| Файлы: 21 проверка | PS4 Pro и shadPS4, 0.5.0 | прошли, 4 запуска подряд |
| Замена `eboot.bin` по FTP при открытом RoStation | PS4 Pro, 0.3.0 | сервер отказал (550). В 0.5.0 работающий файл переименовывается, а на его место кладётся копия; на консоли файл переименован и скопирован за 200 мс, сама замена по FTP ещё не проверена |
| Функции, которых не хватает `libroblox.so` | PS4 Pro и shadPS4, 0.5.0 | 191 из 594 |
| Запуск 0.6.0 и 0.7.0 | PS4 Pro | **не запустились**, до первой строки журнала не дошли. Перенос сетевых функций (0.7.0) не помог. Предположение: копия `eboot.bin`, которую сделала 0.5.0, не имела права на запуск, а загрузка по FTP поверх неё права не меняет. В 0.7.1 копия получает права 0777 |
| Сеть: 19 проверок (TCP внутри консоли, `epoll`, `eventfd`, `timerfd`, `select`) | shadPS4, 0.6.0 | прошли через `select`: `poll` в shadPS4 ничего не делает. Поиск адреса по имени там не проверен, нет DNS |
| Строки в UTF-8, сигналы, `futex`, свойства: 13 проверок | shadPS4, 0.6.0 | прошли; на консоли ещё не запускались |
| Функции, которых не хватает `libroblox.so` | shadPS4, 0.6.0 | 71 из 594 |
| Функции C для Android-кода, 28 проверок ответов | PS4 Pro и shadPS4, 0.3.0 | прошли. Библиотека загружена 7 раз подряд с одним результатом, свободно 170 МиБ после каждой загрузки, около 60 FPS |
| `glGetActiveUniform`, `glCheckFramebufferStatus`, `glTexParameterfv` | - | собраны, работой ещё не проверены |
| Импорты `libroblox.so` 2.751.1608 | ПК | 594: EGL 17, GL 74, NDK 71, прочие 432. Список: `docs/roblox/` |
| Официальный клиент Roblox | - | не запускался |

## 0.7.1 on the PS4 Pro, 2026-12-31

- 0.7.1 starts. 0.6.0 and 0.7.0 did not, because `eboot.bin` had the rights `rw-rw-rw-`: the copy made by 0.5.0 had no right to run, and an FTP upload keeps the rights of the file it replaces. After `SITE CHMOD 777` the next start worked.
- CIRCLE: C 28, threads 13, memory 14 and files 21 checks passed. Then the program stopped, twice at the same place: after "waiting with poll", inside the network checks. `poll` itself works on the console. The cause is not known yet.
- 0.7.2 logs every network step and the first use of each system function, runs these checks last and on their own thread, and also sets SO_NBIO on sockets that must not wait. In the emulator all 19 network checks pass. Not run on the console yet.

## 0.7.2 on the PS4 Pro, 2026-12-31

- CIRCLE passes to the end: 19 network checks, www.roblox.com found in 83 ms by the console's DNS, the client library loads, 60 FPS afterwards. TRIANGLE and SQUARE work too.
- The stop in 0.7.1 was most likely `accept` on a socket that ignored O_NONBLOCK: SO_NBIO is the change that removed it. This was not tested separately.

## 0.8.0 in the emulator, 2026-12-31

- 0 of 594 functions missing. 8 new checks for the Android libraries pass.
- The first code of the unmodified Roblox library runs: all 2409 constructors, 364 ms. `JNI_OnLoad` is not called.
- The new OpenGL functions (stencil, texture copies, DXT parts, offscreen surface) need the console: shadPS4 cannot run PS4GL's shaders, so CIRCLE checks them on the console by reading pixels back.
- Not seen working yet: the crash report of `start.rs`, because nothing crashed.

## 0.8.0 on the PS4 Pro, 2026-12-31

- **The first code of the unmodified Roblox library runs on the console**: all 2409 constructors, 274 ms, no error. 0 of 594 functions missing.
- CIRCLE: C 28, threads 13, memory 14, files 21, Android libraries 8, text and system 13, network 19 and graphics 10 checks passed. The graphics checks read real pixels back. www.roblox.com found in 170 ms.
- 60 FPS. With the client library loaded twice (R1, then CIRCLE) 24 MiB of flexible memory were left, once 279.
- One block of code can be 256 MiB, not 384.

## 0.9.0 in the emulator, 2026-12-31

- The Java side (`third_party/android_java`) starts, C++ exceptions work, and `JNI_OnLoad` of the unmodified library returns JNI 1.6 in 8 ms.
- Nine Java methods the client looked up there have no answer yet: six about purchases and advertising, `saveImageToAlbum`, `onExtendedAnalyticsRecvCallback`, `onVrSessionStateUpdate`. They are listed in the log as "java-missing".

## 0.9.0 on the PS4 Pro, 2026-12-31

- C++ exceptions work, the Java side starts, `JNI_OnLoad` returns JNI 1.6 in 31 ms. All checks of 0.8.0 pass again, 60 FPS.

## 0.10.0 in the emulator, 2026-12-31

- **The Roblox application starts.** After 41 calls in the order of the Android app, none failed, its Lua part runs and reports the screens `PlatformAccountRouter`, `Startup` and `Landing` as ready, about a second after `JNI_OnLoad`. The library, the assets and the certificates are the unmodified ones of the official 2.751.1608.
- There is no picture: the window is not handed over yet. The client brings shaders for OpenGL ES 3 and Vulkan only, and PS4GL is OpenGL ES 2.
- No network in the emulator (no DNS), so nothing was asked of Roblox's servers. No sound: `AudioDevice.init` is answered with a failure.
- The settings ("flags") are those built into the library: `settings.json` is optional.
- Not run on the console yet.

## 0.10.0 on the PS4 Pro, 2026-12-31

- **The Roblox application starts on the console.** 41 calls answered, none failed; `Startup` is ready after 6.05 s and `Landing` after 6.28 s. No picture, as in the emulator.
- The first attempt stopped while Roblox started. Most likely flexible memory: 1 MiB was left, because the checks under CIRCLE had loaded the library a second time. They are blocked now once Roblox starts.
- Requests to users, apis and locale.roblox.com ended without an answer after about 30 s, though names are found. The cause is not known; 0.11.0 logs every connection.

## 0.11.0 in the emulator, 2026-12-31

- PS4GL has the OpenGL ES 3 functions the client asks for: 3D textures, arrays, cube maps with levels, uniform blocks, several colour targets, instances, fences. ETC2, ASTC and `glCopyImageSubData` are missing, and the log says so.
- All 1166 OpenGL ES 3 shaders found in the client compile for the PS4's GPU.
- **Roblox gets the window, compiles its shaders and shows frames.** The emulator cannot run this GPU code, so nobody has seen a picture yet. The 15 new graphics checks run on the console before Roblox starts and read their results back from the GPU.
- Connections and TLS work here with a local test server, so the missing answers in 0.10.0 belong to the console.
- Missing: sound, controller input for the client, the settings from Roblox's server.
- Not run on the console yet.

## 0.11.0 on the PS4 Pro, 2026-12-31

- **Roblox draws its own screen on the console**: the logo, the background and a "Connection Error" window with Retry. `Startup` was ready after 33.9 s, `Landing` after 34.0 s; then up to 60 frames per second.
- The first frame took 28 s: the console compiled about 650 shaders at every start. While that ran, each line of the log held its thread for about 2.5 s; the cause of that part is not known.
- 3 of the 15 graphics checks passed. Three errors explain the others: ordinary uniforms were put in the wrong place of the resource table, `glReadPixels` ignored `glReadBuffer`, and `gl_InstanceID` was not asked for. The client's shaders use none of the three.
- Requests to Roblox's servers fail: the client opens sockets but never calls `connect`. The likely cause is that the console refuses `fcntl(F_SETFL)` on a socket. With the same refusal added in the emulator the client reports the same error (`InvalidUrl`).

## 0.11.1 in the emulator, 2026-12-31

- Compiled shaders are kept in `/data/rostation/shaders.bin`. With them the first frame comes 0.7 s after the start of the Java side, instead of 6 s.
- DualShock 4: the client accepts the controller, its buttons and sticks. Whether its menu reacts was not seen.
- Sockets answer F_GETFL and F_SETFL through the PS4's own option SO_NBIO, so the client connects again.
- Threads of the client share the cores in turns, the log is written by a thread of its own, and R1 also makes one connection step by step for the log.
- Not run on the console yet.

## 0.11.1 on the PS4 Pro and 0.11.3, 31.12.2026

0.11.1 on the console:

- Connections work: TLS to Roblox's servers, answers within 110 ms.
- Without the settings document Roblox asked the Java side for a login screen (`ACTION_LOG_IN`) and waited for ever.
  With the public document for `GoogleAndroidApp` it showed its landing screen, signed in with a code from a phone, and showed Home and a game page. The controller works. Up to 60 frames a second.
- With the shaders kept from the first start, `StartAppWithParams` took 8 s instead of 27 s.
- Play did nothing: nobody listened to `Game.launch`.
- Graphics checks: 12 of 15 passed. Cube map level 1, several colour targets and `gl_InstanceID` failed.

0.11.3 (0.11.2 plus telling the game who signed in), checked in the emulator only (no GPU there):

- The console fetches the settings document itself (not run in the emulator).
- `Game.launch` starts the game: the client logs `launchUGCGame` and stops without a network because it lacks its in-game patch.
- A large block of memory may consist of several parts, ETC2 textures are unpacked, the three failed graphics checks have fixes. The GPU has to confirm them.

## 0.11.3 on the PS4 Pro and 0.11.4, 31.12.2026

0.11.3 on the console, two starts:

- The settings document was fetched in 1.6 s. Graphics checks: 16 of 16 passed.
- Roblox never drew. Its log: `failed to load core script patch!`, `Unrecognized format: \x00...`. The cached app patch `files/UniversalApp_cache` (64 477 271 bytes), saved during the 0.11.1 run, held only zeros.
- Why it was written as zeros is not proven. The likely place is the write-back of files mapped with `MAP_SHARED`: it happened only at `msync` and `munmap`, in one call whose result was not checked, and `MADV_DONTNEED` cleared such pages.

0.11.4, checked in the emulator only:

- Changed pages of a mapped file reach the file within a second, and before it is opened again; failures are logged.
- At the start, cached patches that begin with zeros are removed. The client downloads them again. Checked with an artificial zero file.

## 0.11.4 on the PS4 Pro and 0.11.5, 31.12.2026

0.11.4 on the console, one start:

- The zero cache was removed and the menu came back. 16 of 16 graphics checks passed.
- The first game opened: connection, join, terrain and materials, about 50 frames a second at best. Denis saw wrong textures and artifacts.
- Lumber Tycoon 2 connected and then stopped drawing. The client's allocator (mimalloc) asked 27 times for a block of 1 GiB and got error 12 with 1.5 GiB free. That the hang comes from this is likely, not proven.
- `UniversalApp_cache` was written as zeros again, and not through a mapping. The cause is open; 0.11.4 and later remove the file at the next start.

0.11.5, checked in the emulator only (no GPU there):

- Large mappings get addresses above 64 GiB; the space below 32 GiB was the likely shortage. `/proc/sys/vm/overcommit_memory` says 2, so mimalloc takes memory only when it needs it.
- Changing a texture that queued draws still read goes through the GPU, in order. Before, the change also reached what was drawn earlier.
- `glCopyTexSubImage2D` accepts every colour format; before it failed with error 502 in each frame.
- Constant and code caches are cleared with the others. OpenGL errors are logged with the place, large writes with their first bytes, and pictures are saved inside a game.

## 0.11.5 on the PS4 Pro and 0.11.6, 31.12.2026

0.11.5 on the console, one start, two places of one game (RIVALS):

- Graphics checks: 19 of 19. No OpenGL error in the client's log, against hundreds in 0.11.4. No failed memory request, about 1.2 GiB free in the game.
- About 65 s of very few frames while loading, then 60 frames a second.
- The game's logo was drawn from a texture about 16 pixels wide: larger levels never arrived. About 30 of the game's own materials failed to load, with an empty asset name. The sharp 3D picture was not captured.
- Roblox's own disconnect came 60.5 s after joining, see below. The program itself did not crash.

0.11.6, checked in the emulator only:

- Roblox gets an answer to how much it may store: a limit of 4 GiB less what it uses, because the PS4 refuses `_fstatfs`. Before, it got an error or 0. That the small textures come from this is a guess.
- Sound: the client's stereo stream at 48 kHz goes to the system's port. 20 of 20 test buffers were played in the emulator.

## 0.11.6 on the PS4 Pro and 0.11.7, 31.12.2026

0.11.6 on the console, one game (RIVALS):

- The world is in a picture for the first time. The character, a wooden floor and all 2D parts are right. Many static models are torn into long triangles. 2 to 3 frames a second.
- The sound port opened. No disk space errors any more. Some pictures became sharp, the game's logo did not.
- Roblox's own disconnect came about 62 s after joining.

Cause of the torn models: indexed draws read their indices in a small fetch shader, which made its address in register v1. The GPU keeps `gl_InstanceID` there, so every indexed draw with several instances got a wrong instance number. The older check drew instances without indices and did not see it.

0.11.7: the address is made in v2, and two new checks draw instances with 16 and 32-bit indices. They need the GPU and were not run on the console yet. A frame that takes longer than 0.5 s is now waited for, before its data could be overwritten. Copies out of video memory use streaming reads.

## 0.11.7 on the PS4 Pro and 0.11.8, 31.12.2026

0.11.7 on the console: all 21 graphics checks passed, also the two for instances with indices. In RIVALS no model is torn any more; walls, signs, other players and decorations are in place. The owner heard the sound.

- Speed: from 1 to 28 frames in 5 s while the game loads, 43 to 136 frames in 5 s later, about 27 a second at best. The program never waited for the GPU in the game, so the processor side is the limit.
- In the slow parts up to 133 buffers were copied in 5 s, about 1.4 MiB each: a small change to a buffer that a drawing still needs copied the whole buffer out of slow video memory.
- The game's logo and some small pictures are still blurred.

0.11.8: such changes go into the frame's own data and the GPU puts them in place, in order with the drawings. The same holds for mapped ranges and for copies between buffers. Two new checks cover it; they need the GPU and were not run on the console yet. The log now also has the processor time per 5 s, and every step done to `UniversalApp_cache`, which is found full of zeros after each run for a reason not known yet.

## 0.11.8 on the PS4 Pro and 0.11.9, 31.12.2026

0.11.8 on the console: all 23 graphics checks passed. In RIVALS no whole buffer was copied any more, and the playable part ran at 19 to 33 frames a second. The logo of the game is sharp for the first time. The drawing thread was busy for only 30 to 60 % of the time and did not wait for the GPU, so something else holds the frames up. The same loaded world ran at 60 frames a second once the session had ended.

`UniversalApp_cache`: the client makes the file with `posix_fallocate`, maps it shared (64,477,271 bytes), closes it at once, fills the mapping and renames the file. Nothing from the mapping reached the disk: every byte of the file is zero. The line that a registered mapping writes to the log was missing, so the mapping was dropped at an early exit without a word.

0.11.9:

- Every early exit there is logged, with protection, flags and the result of duplicating the file number. If the system gives no second number, the client's own one stays open until the mapping ends. A shared mapping that may not be written yet is registered too.
- The same check of a small mapping had failed on the console before (0.11.4), but it only ran on demand. The checks of mapped files now run at every start.
- New checks: a mapping that gets write access later; two mappings that outlive their file number, with and without a second number; 64 MiB written through a mapping with the file closed at once, read back after `msync` and after `rename` and `munmap`. All pass in the emulator. The 64 MiB check runs once per version.
- The log lists the busiest threads and how long they waited, every 5 s.

## 0.11.9 on the PS4 Pro and 0.12.0, 31.12.2026

0.11.9 on the console: 4 checks of mapped files and 23 of graphics passed. The cause of the empty cache is confirmed: `dup` is refused with error 1 and `F_DUPFD` with 22, so the client's own number is kept open. `UniversalApp_cache` has data for the first time (64,477,271 bytes, 16 of 16 places). Whether the client accepts it at its next start was not seen yet.

In a RIVALS match 23 to 40 frames a second. One worker thread of the client was busy for 71 to 83 % of the time, the other workers mostly waited, the drawing thread was busy for 27 to 44 % and did not wait for the GPU.

0.12.0: samples the two busiest workers during a game with a signal and logs whether they were inside the client, RoStation or the system. Waiting on a futex no longer goes through one lock for all threads. Checked in the emulator.

## 0.12.1: the network layer, 31.12.2026

Checked in the emulator only, not on the console yet. 31 network checks pass (19 before).

Errors found and fixed:

- A timer that fired while a wait ended was not looked at again: a 10 ms wait with a 10 ms timer gave 0 events instead of 1. The event came with the next wait, so it was late and not lost.
- `recvmmsg` ignored its time limit and `MSG_WAITFORONE`.
- Epoll: `EPOLLONESHOT` was missing; with edge-triggered lists the end of a connection was told again at each call; a timer nobody reads was told once instead of at each expiry; "may be written" was told after every packet instead of only after a full buffer; a short list always favoured the same descriptors.
- `IP_MTU_DISCOVER` was unknown. It now sets the system's `IP_DONTFRAG`; modes without an equal are refused.
- `UDP_GRO` and `UDP_SEGMENT` do not exist on this system and are refused with `ENOPROTOOPT`, as an older Linux does.
- `IP_TOS` was answered with success although nothing was set. It now gives the system's answer.
- `MSG_ERRQUEUE` took ordinary data; it now gives `EAGAIN`. Control data that cannot be sent is refused instead of dropped.
- `sendto` with the address a UDP socket is already connected to failed; Linux allows it.

No difference found in: error numbers, sizes of the structures, absolute and relative timers, the clocks, and the order of pause, stop and leave when a game ends.

New: network numbers every 5 s for the whole game (packets, bytes, errors, pauses, waits, late timers; no contents and no addresses). RoStation keeps the last two versions that ran well; R2 held at launch goes back to the one before.

What this says about the disconnect after 60 s: no network error was in the 0.11.9 log before it, and none of the errors above would end a session after a fixed time. The connection is not known to be at fault. Whether anything changes needs a game on the console.

## 0.12.2: the sign-in is kept, 31.12.2026

Checked in the emulator only. The client keeps its cookies in memory and expects its Android side to store them; RoStation did not, so each start asked for a new code. Now they are written to `/data/rostation/account/session` 2 s after signing in and looked at every 15 s, and given back to the client before its menu starts. Signing out in Roblox, or Roblox ending the session, deletes the file.

With made-up cookies and the unmodified library: the client had 2 of 2 after setting them, 8 of 8 after reading them back from the file, and the file was gone after signing out. A real account was not tried yet.

The file is a live session and not encrypted. Whoever can read the console's files, also over an open FTP server, can use it. It is never logged and never leaves the console by RoStation's doing.

## The limit: Roblox ends the session

Seen with 0.11.4 on 31.12.2026, twice in the same place: the client joins, plays, and is disconnected about 61 s after joining, with
"Roblox has detected missing or corrupted files. Please uninstall and reinstall Roblox from an official app store."

- The files are complete. All 607 assets of the official `base.apk` are on the console with the right sizes; 23 of them and `libroblox.so` were compared by SHA-256 and are equal. The client is not modified.
- The log does not name the check. The likely reason is that the client does not run on a device and in an install that Roblox accepts. The Cordial project describes the same message after about a minute and also found no file missing.
- RoStation does not work around this: no invented device, no changes to the client, nothing hidden from it. Until Roblox accepts such a client, online games end after about a minute, and an account used this way may be restricted.
