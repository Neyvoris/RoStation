# Официальный клиент 2.751.1608 (versionCode 27600)

Источник: Google Play, подпись Roblox Corporation проверена `apksigner`. Клиент не изменялся, в репозитории его нет.

`libroblox.so`: 123128000 байт, sha256 `295f1bc18db13fa8164ad56b2eda1ccf478e776af5f28060d8a2c8dfb5a0f297`.

| Свойство | Значение |
| --- | --- |
| Адресное пространство | 0x8541408 байт, выравнивание сегментов 16 КиБ |
| Перемещения | APS2: 598281, JMPREL: 560, вместе 598841. Типы только RELATIVE, GLOB_DAT, 64, JUMP_SLOT |
| TLS-сегмент | нет |
| Конструкторы | 2409 |

## Чего не хватает RoStation 0.4.0

Из 594 функций не хватает 263. Необязательные (weak) недостающими не считаются.

| Часть | Нужно | Осталось |
| --- | --- | --- |
| GL | 74 | 6: `glCompressedTexSubImage2D`, `glCopyTexSubImage2D`, `glClearStencil`, `glStencilFunc`, `glStencilMask`, `glStencilOp` |
| EGL | 17 | `eglCreatePbufferSurface` |
| NDK | 71 | 64: ресурсы, видео, настройки, часть `ALooper` |
| libc и другое | 432 | файлы, сеть, сигналы, многобайтовые строки, свойства системы |

Почему часть функций нельзя просто взять из библиотеки PS4, написано в начале `crates/app/src/bionic.rs`: на Android другой размер `long double` и `wchar_t`, другие коды ошибок и структуры.

Функции, которые клиент запрашивает через `eglGetProcAddress` и `dlsym`, и его Java-часть в список не входят.
