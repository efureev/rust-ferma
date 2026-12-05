# Архитектурные решения

Новое решение или отмена старого — новый файл `NNNN-кратко.md` по образцу существующих. Отменённое решение
не удаляется: в нём меняется статус и ставится ссылка на новое.

| ADR | Решение |
|---|---|
| [0001](0001-own-core-on-vte.md) | Своё ядро эмуляции на vte |
| [0002](0002-daemon-from-day-one.md) | Фоновый процесс fermad с первой версии |
| [0003](0003-metal-renderer-without-ui-framework.md) | Отрисовка на Metal без UI-фреймворка |
| [0004](0004-own-tabs-in-single-window.md) | Свои вкладки в одном окне |
| [0005](0005-no-async-runtime.md) | Без async-рантайма: один поток ввода-вывода на mio |
| [0006](0006-tiered-history-with-byte-budgets.md) | История в три уровня с бюджетом в байтах |
| [0007](0007-panic-isolation-in-daemon.md) | Паники в fermad изолируются по сессиям |
| [0008](0008-own-pty-layer-on-rustix.md) | Своя обёртка PTY на rustix |
| [0009](0009-agent-status-via-hooks.md) | Статусы агентов через хуки и fermactl |
| [0010](0010-macos-first.md) | Сначала macOS |
| [0011](0011-appkit-without-winit.md) | Окно на AppKit через objc2, без winit |
