# RoStation

[English](README.md) · **Русский**

Экспериментальный слой совместимости Android для PlayStation 4 на Rust. Он запускает на консоли неизменённый
официальный Android-клиент Roblox: без ПК, стриминга и Linux.

> **В разработке.** Roblox запускается, вход в аккаунт работает. Главная проблема сейчас: примерно через минуту после входа
> в игру Roblox завершает сессию с сообщением о повреждённых файлах. Файлы целы, точная причина пока не установлена.
> Вероятнее всего, Roblox не принимает такую среду.

**Состояние (0.12.2, 31.12.2026).** На PS4 Pro клиент запускается, входит в аккаунт по коду с телефона и показывает
меню и страницы игр, до 60 кадров в секунду. Геймпад и звук работают. В игру (проверено на RIVALS, 0.11.9) можно играть:
модели целые, картинки чёткие, 23–40 кадров в секунду, во время загрузки меньше. Кеш обновлений клиента сохраняется. Roblox закрывает соединение с игрой примерно через минуту, см.
[ограничение](docs/test-results.md#the-limit-roblox-ends-the-session). С 0.12.2 вход сохраняется между запусками (проверено в эмуляторе, на консоли ещё не подтверждено).

Это не продукт Roblox или Sony. Защита клиента и проверки целостности не обходятся.

Исследование и выбор архитектуры: см. технический отчёт. Устройство кода: [docs/architecture.md](docs/architecture.md).
Что проверено и чем: [docs/test-results.md](docs/test-results.md).

## Проверка на консоли

1. Включите GoldHEN и установите `IV0000-RSTN00001_00-ROSTATIONPROBE00.pkg` через Package Installer.
2. Запустите RoStation Probe. Должны появиться 200 кубов и текстовая панель слева вверху.
3. Подвигайте стики: камера должна поворачиваться. Подождите 30 секунд, пока накопится статистика кадров.
4. Нажмите ТРЕУГОЛЬНИК. Должны появиться вращающийся куб и зелёный квадрат: левый стик двигает их, X меняет цвет, OPTIONS возвращает назад.
   Это отдельное Android-приложение, загруженное нашим слоем. Если консоль запретит исполнение, программа покажет код ошибки или закроется.
5. Нажмите КВАДРАТ. Консоль сама скомпилирует шейдеры из текста, и те же кубы станут рамками с просветами, которые качаются волной.
   Повторное нажатие возвращает старые шейдеры.
6. КРУГ проверяет, помещается ли `libroblox.so` в память. Файл нужно положить в `/data/rostation/client`. Перед этим проверяются функции C, потоки, память и файлы. Код клиента не запускается.
7. R1 запускает Roblox. Нужны `libroblox.so`, а также папка `assets` из APK в `/data/rostation/root/data/app/assets` и `cacert.pem` в `/data/rostation/root/data/data/com.roblox.client/files/exe`.
   Первый запуск долгий: консоль собирает около 650 шейдеров и сохраняет их.
8. Заберите по FTP `/data/rostation/log.txt` и `/data/ps4gl/log.txt`.

Проба не повышает привилегии и пишет только в эти две папки.

## Обновление без переустановки

Начиная с 0.2.0 программа при запуске смотрит в `/data/rostation/update`. Положите туда по FTP сначала `eboot.bin`
(из `build/pkg/stage`), затем `version.txt` с номером версии, например `0.2.1`. Более новая версия запустится сама.
Если она не дожила до 30 кадров, в следующий раз запустится встроенная. L1 при запуске тоже выбирает встроенную. R2 при запуске возвращает предыдущую рабочую версию (начиная с 0.12.1).
Проверено на PS4 Pro с прошивкой 12.00.

Пакет можно ставить и без флешки: положить PKG по FTP в `/data/pkg` и выбрать источник `Hdd` в Package Installer GoldHEN.

## Сборка

Нужны: Rust stable, LLVM 18 или новее (`clang`, `ld.lld`, `llc`, `opt`, `llvm-link`, `llvm-mc`, `llvm-objcopy`), Python 3,
[OpenOrbis PS4 Toolchain v0.5.4](https://github.com/OpenOrbis/OpenOrbis-PS4-Toolchain/releases) и .NET для `PkgTool.Core`.
На Linux `PkgTool.Core` требует ещё OpenSSL 1.1.

    rustup target add x86_64-unknown-freebsd x86_64-linux-android
    # OO_PS4_TOOLCHAIN указывает на папку OpenOrbis/PS4Toolchain
    # один раз собрать компилятор шейдеров: <deps> содержит репозитории из списка ниже
    git -C <deps>/opengnm-psbc apply "$PWD/native/opengnm-psbc.patch"
    sh tools/psbc-gen.sh <deps>/opengnm-psbc
    sh tools/build-shaderc.sh <deps> build/shaderc
    cargo xtask pkg        # build/pkg/*.pkg
    cargo xtask guest      # только тестовое Android-приложение
    cargo xtask selftest   # build/selftest/eboot.bin для shadPS4, без графики
    cargo test

Компилятору шейдеров нужны [opengnm-psbc](https://github.com/PS4-OpenGNM/opengnm-psbc) `28697f00` (внутри Mesa: NIR и ACO),
[opengnm](https://github.com/PS4-OpenGNM/opengnm) `4b295ca5`, [glslang](https://github.com/KhronosGroup/glslang) 15.4.0 `8a85691a`,
[Vulkan-Headers](https://github.com/KhronosGroup/Vulkan-Headers) `b32b336a`, [SPIRV-Headers](https://github.com/KhronosGroup/SPIRV-Headers) `ce4f29cd`
и модули Python `mako` и `pyyaml`.

Сборка проверена на Ubuntu 24.04. На Windows она ещё не проверялась.

## Отчёт о совместимости APK

    cargo run -p compat -- report roblox.apk

Программа только читает файл: показывает ABI, библиотеки x86_64 и системные функции, которых нам не хватает. Клиент она не меняет и не запускает.

## Лицензии

Код проекта: GPL-3.0-or-later (`LICENSE`). `third_party/android_java`: libjnivm (MIT) и классы Cordial (GPL-3.0). `third_party/ps4gl_gnm`: MIT, с тремя отмеченными изменениями (`THIRD_PARTY.md`), взят из
[markabrazuk336-maker/PS4GL_GNM](https://github.com/markabrazuk336-maker/PS4GL_GNM), коммит в `UPSTREAM_COMMIT`.
`native/mesa_stubs.c`: MIT, из vulkan-ps4 проекта PS4-OpenGNM.

Файлов Roblox в репозитории нет. Для проверки нужна собственная копия официального клиента, она не изменяется.

## Что ещё лежит в репозитории

- `update-<версия>/`: готовые файлы для обновления на консоли, `update/`: версия 0.2.1.
- `IV0000-RSTN00001_00-ROSTATIONPROBE00.pkg`: пакет для первой установки. Дальше он обновляется сам.
- `log-<версия>.txt`: журналы запусков на PS4 Pro.
- `usb-backup-2026-12-31/`: старый пакет.
