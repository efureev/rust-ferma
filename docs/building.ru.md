# Сборка

[English](building.md) · **Русский**

Как собрать Ferma из исходников. Поставить без сборки — [README, «Установка»](../README.ru.md#установка).

## Что нужно

Rust 1.100+ и Xcode Command Line Tools (компилятор Metal для заранее собранного шейдера). Apple Silicon, macOS 14 или
новее.

## Сборка и запуск

```sh
scripts/bundle.sh            # target/Ferma.app: окно, fermad, fermactl, ferma-update, ferma-text; подпись ad-hoc
open target/Ferma.app
```

Для разработки: `cargo run -p ferma-app --bin ferma` (без пакета нет уведомлений macOS). Тесты:
`cargo test --workspace`; тесты AppKit открывают окна и запускаются руками ([testing.ru.md](testing.ru.md), раздел 1.4).

## Выпуск для других Mac

`SIGN_ID="Developer ID Application: …" NOTARY_PROFILE=<профиль> scripts/bundle.sh` подписывает с отметкой времени
Apple, отдаёт приложение на нотаризацию, прикрепляет билет и пишет `target/Ferma-<версия>.zip` с его `.sha256`;
домашняя папка в бинарниках становится `~`. Профиль и проверки — [testing.ru.md](testing.ru.md), раздел 1.4.
Установленная Ferma берёт обновление только из выпуска, где есть файл `.sha256`.

## Иконка

Иконку приложения рисует `scripts/icon.py` (Python с Pillow) в `assets/icon/`: слои иконки Icon Composer
`Ferma.icon` и плоский `Ferma.icns`. С Xcode `scripts/bundle.sh` компилирует многослойную иконку (`actool`), и macOS
сама рисует стекло, прозрачный и тонированный виды; с одними Command Line Tools берётся плоская. Python для сборки не
нужен.
