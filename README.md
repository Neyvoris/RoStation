# RoStation

Экспериментальный слой совместимости Android для PlayStation 4 на Rust. **Roblox он пока не запускает.**
Сейчас это проба (probe): она проверяет на консоли то, от чего зависит весь проект.

Исследование и выбор архитектуры: см. технический отчёт. Устройство кода: [docs/architecture.md](docs/architecture.md).
Что проверено и чем: [docs/test-results.md](docs/test-results.md).

## Проверка на консоли

1. Включите GoldHEN и установите `IV0000-RSTN00001_00-ROSTATIONPROBE00.pkg` через Package Installer.
2. Запустите RoStation Probe. Должны появиться 200 кубов и текстовая панель слева вверху.
3. Подвигайте стики: камера должна поворачиваться. Подождите 30 секунд, пока накопится статистика кадров.
4. Нажмите ТРЕУГОЛЬНИК. Должен появиться зелёный квадрат: левый стик двигает его, X меняет цвет, OPTIONS возвращает назад.
   Это отдельное Android-приложение, загруженное нашим слоем. Если консоль запретит исполнение, программа покажет код ошибки или закроется.
5. Заберите по FTP `/data/rostation/log.txt` и `/data/ps4gl/log.txt`.

Проба не повышает привилегии и пишет только в эти две папки.

## Сборка

Нужны: Rust stable, LLVM 18 или новее (`clang`, `ld.lld`, `llc`, `opt`, `llvm-link`, `llvm-mc`, `llvm-objcopy`), Python 3,
[OpenOrbis PS4 Toolchain v0.5.4](https://github.com/OpenOrbis/OpenOrbis-PS4-Toolchain/releases) и .NET для `PkgTool.Core`.
На Linux `PkgTool.Core` требует ещё OpenSSL 1.1.

    rustup target add x86_64-unknown-freebsd x86_64-linux-android
    # OO_PS4_TOOLCHAIN указывает на папку OpenOrbis/PS4Toolchain
    cargo xtask pkg        # build/pkg/*.pkg
    cargo xtask guest      # только тестовое Android-приложение
    cargo xtask selftest   # build/selftest/eboot.bin для shadPS4, без графики
    cargo test

Сборка проверена на Ubuntu 24.04. На Windows она ещё не проверялась.

## Отчёт о совместимости APK

    cargo run -p compat -- report roblox.apk

Программа только читает файл: показывает ABI, библиотеки x86_64 и системные функции, которых нам не хватает. Клиент она не меняет и не запускает.

## Лицензии

Код проекта: GPL-3.0-or-later. `third_party/ps4gl_gnm`: MIT, взят без изменений из
[markabrazuk336-maker/PS4GL_GNM](https://github.com/markabrazuk336-maker/PS4GL_GNM), коммит в `UPSTREAM_COMMIT`.
