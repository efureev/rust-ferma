# Архитектурные решения

[English](README.md) · **Русский**

Новое решение или отмена старого — новый файл `NNNN-кратко.md` по образцу существующих. Отменённое решение
не удаляется: в нём меняется статус и ставится ссылка на новое.

| ADR | Решение |
|---|---|
| [0001](0001-own-core-on-vte.ru.md) | Своё ядро эмуляции на vte |
| [0002](0002-daemon-from-day-one.ru.md) | Фоновый процесс fermad с первой версии |
| [0003](0003-metal-renderer-without-ui-framework.ru.md) | Отрисовка на Metal без UI-фреймворка |
| [0004](0004-own-tabs-in-single-window.ru.md) | Свои вкладки в одном окне |
| [0005](0005-no-async-runtime.ru.md) | Без async-рантайма: один поток ввода-вывода на mio |
| [0006](0006-tiered-history-with-byte-budgets.ru.md) | История в три уровня с бюджетом в байтах |
| [0007](0007-panic-isolation-in-daemon.ru.md) | Паники в fermad изолируются по сессиям |
| [0008](0008-own-pty-layer-on-rustix.ru.md) | Своя обёртка PTY на rustix |
| [0009](0009-agent-status-via-hooks.ru.md) | Статусы агентов через хуки и fermactl |
| [0010](0010-macos-first.ru.md) | Сначала macOS |
| [0011](0011-appkit-without-winit.ru.md) | Окно на AppKit через objc2, без winit |
| [0012](0012-settings-window-over-the-file.ru.md) | Окно настроек поверх файла настроек |
| [0013](0013-tab-group-per-window.ru.md) | Группа вкладок на окно, подключение на окно |
| [0014](0014-closing-ends-sessions.ru.md) | Закрытие и выход завершают сессии, работа остаётся по выбору |
| [0015](0015-own-updater.ru.md) | Своя программа обновления вместо Sparkle |
| [0016](0016-shell-integration.ru.md) | Метки команд: OSC 133 в строке, zsh сам |
| [0017](0017-history-search.ru.md) | Поиск по истории в fermad, поле поиска в кадре |
| [0018](0018-session-line.ru.md) | Строка сессии: текст на своих слоях, новости по меткам шелла |
| [0019](0019-notices.ru.md) | Сообщения — карточки на своих слоях, отрисованные вне главного потока |
| [0020](0020-tab-bar-title-bar.ru.md) | Полоса вкладок в строке заголовка: свои слои, отрисовка вне главного потока |
