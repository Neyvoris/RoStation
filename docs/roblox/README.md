# Официальный клиент 2.751.1608 (versionCode 27600)

Источник: Google Play, подпись Roblox Corporation проверена `apksigner`. Клиент не изменялся, в репозитории его нет.

`libroblox.so`: 123128000 байт, sha256 `295f1bc18db13fa8164ad56b2eda1ccf478e776af5f28060d8a2c8dfb5a0f297`.

| Свойство | Значение |
| --- | --- |
| Адресное пространство | 0x8541408 байт, выравнивание сегментов 16 КиБ |
| Перемещения | APS2: 598281, JMPREL: 560, вместе 598841. Типы только RELATIVE, GLOB_DAT, 64, JUMP_SLOT |
| TLS-сегмент | нет |
| Конструкторы | 2409 |

## Чего не хватает RoStation 0.2.2

| Часть | Нужно | Состояние |
| --- | --- | --- |
| GL | 74 | 64 работают; нет `glCompressedTexSubImage2D`, `glCopyTexSubImage2D`, `glGetActiveUniform`; заглушки: `glCheckFramebufferStatus`, `glClearStencil`, `glReleaseShaderCompiler`, `glStencilFunc`, `glStencilMask`, `glStencilOp`, `glTexParameterfv` |
| EGL | 17 | нет `eglCreatePbufferSurface`, `eglGetCurrentContext` |
| NDK | 71 | есть 7 |
| libc, libm, libdl и журнал | 432 | одноимённые символы в библиотеках OpenOrbis или у нас есть для 381. Это не значит, что они подходят: `epoll`, `eventfd`, `timerfd`, `prctl`, `syscall` рассчитаны на Linux, а структуры и коды ошибок bionic отличаются |

Функции, которые клиент запрашивает через `eglGetProcAddress` и `dlsym`, и его Java-часть в список не входят.
