# Ferma

[English](README.md) · **Русский**

![Ferma: вкладки с сессиями и статусами агентов, fermactl list и fermactl stats](docs/img/hero.png)

Эмулятор терминала для macOS на Rust для долгих консольных команд и AI-агентов (Claude Code).
Главное: малый расход памяти, высокая скорость и ноль затрат в простое. Сессии работают в фоновом
процессе `fermad`, поэтому переживают закрытие окна.

**Статус:** этап 6 — совместимость и выпуск. Ядро, фоновый процесс, окно с вкладками, статусы агентов,
уведомления и история в три уровня работают; результаты замеров — в [docs/testing.ru.md](docs/testing.ru.md).

## Сборка и запуск

Нужны Rust 1.100+ и Xcode Command Line Tools (компилятор Metal для заранее собранного шейдера).

```sh
scripts/bundle.sh            # target/Ferma.app: окно, fermad и fermactl, подпись ad-hoc
open target/Ferma.app
```

Подписанный и нотаризованный `target/Ferma-<версия>.zip` для других Mac: `SIGN_ID="Developer ID Application: …"
NOTARY_PROFILE=<профиль> scripts/bundle.sh` ([docs/testing.ru.md](docs/testing.ru.md), раздел 1.4).

Для разработки: `cargo run -p ferma-app --bin ferma` (без пакета нет уведомлений macOS).

Иконку приложения рисует `scripts/icon.py` (Python с Pillow) в `assets/icon/`: слои иконки Icon Composer `Ferma.icon`
и плоский `Ferma.icns`. С Xcode `scripts/bundle.sh` компилирует многослойную иконку (`actool`), и macOS сама рисует стекло,
прозрачный и тонированный виды; с одними Command Line Tools берётся плоская. Python для сборки не нужен.

## Агенты

Статусы сессий приходят от хуков агента. `fermactl hooks print` печатает фрагмент настроек хуков
(UserPromptSubmit, Notification, Stop, SessionEnd); его нужно добавить в настройки агента. Вне Ferma
`fermactl status` ничего не делает и завершается с кодом 0.

```sh
fermactl new --name review -- claude        # новая вкладка с агентом
fermactl list                               # сессии и их статусы
fermactl attach 2                           # посмотреть сессию в другом терминале (Ctrl+] — выйти)
```

## Настройки

Ferma → Settings… (Cmd+,) собирает все настройки по разделам: Appearance, Colors, Keyboard, Shell, History и
Notifications. Изменения действуют без перезапуска и попадают в `~/.config/ferma/config.toml`, где переписываются только
изменённые строки; комментарии остаются. Правка файла руками применяется, когда Ferma выходит на передний план.

Файл, все ключи необязательны:

```toml
font = "Menlo"
font_size = 13
theme = "dark"              # "light" или "system" — как в macOS
option_as_meta = "left"     # "right", "both", "none"
command = []                # команда новых вкладок, по умолчанию login-шелл
cursor_blink = false        # мигание курсора, только при фокусе окна
notifications.enabled = true
notifications.min_interval = 30   # секунд между уведомлениями одной вкладки

[history]
hot_rows = 2000             # строк над экраном в памяти; ячеек не больше 16 МиБ
warm_mb = 8                 # тёплый уровень на сессию
warm_total_mb = 64
cold_mb = 1024              # на диске, на сессию
cold_total_mb = 10240       # на диске, все сессии
disk = true

[session]
kill_grace = 3              # секунды между SIGHUP, SIGTERM и SIGKILL
idle_after = 5              # тишина, после которой сессия «простаивает»

[colors]
background = "#1e1e1e"      # foreground, cursor, selection, color0…color15
```

### Сочетания клавиш

`[keys]` назначает сочетанию действие (FR-CFG-5); назначение главнее меню, поэтому может заменить сочетание из меню.
Клавиша — та, что стоит на этом месте американской клавиатуры, поэтому сочетания работают в любой раскладке.

```toml
[keys]
"cmd+shift+d" = "new_window"
"cmd+k" = "none"                     # сочетание ничего не делает
"ctrl+alt+enter" = "text:\e[13;7u"   # эти байты уходят программе; \e — Escape
```

Символ, набираемый через Shift, означает Shift и свою клавишу: `"cmd++"` — это `"cmd+shift+="`. Меню продолжает
показывать своё сочетание. `alt` — любая клавиша Option, в том числе та, что набирает спецсимволы при `option_as_meta`
`left` или `right`. Модификаторы: `cmd`, `ctrl`, `alt` (`opt`), `shift`. Клавиши: символ, `enter`, `tab`, `space`, `escape`, `backspace`,
`delete`, `home`, `end`, `pageup`, `pagedown`, стрелки `left` `right` `up` `down`, `f1`…`f12`. Действия: `new_window`,
`new_tab`, `close_tab`, `next_tab`, `previous_tab`, `next_waiting`, `tab_1`…`tab_9` (9 — последняя), `clear_history`, `copy`,
`paste`, `select_all`, `bigger`, `smaller`, `reset_font`, `settings`, `move_tab_to_new_window`, `merge_windows`, `none`,
`text:…`.

## Документация

У каждого документа есть английская версия рядом (`*.md` без `.ru`).

| Документ | О чём |
|---|---|
| [docs/tz.ru.md](docs/tz.ru.md) | Техническое задание: функциональные и нефункциональные требования, приёмка, этапы |
| [docs/architecture.ru.md](docs/architecture.ru.md) | Процессы, потоки, крейты, протокол, отрисовка, вкладки, статусы агентов |
| [docs/memory-model.ru.md](docs/memory-model.ru.md) | Ячейки, страницы, стили, три уровня истории, бюджеты |
| [docs/testing.ru.md](docs/testing.ru.md) | Слои тестов и методики замеров для каждого нефункционального требования |
| [docs/adr/](docs/adr/) | Принятые архитектурные решения |
| [docs/glossary.ru.md](docs/glossary.ru.md) | Термины |
| [docs/checklist.md](docs/checklist.md) | Проверки перед «готово» в зависимости от затронутой области |
| [REVIEW.md](REVIEW.md) | На что смотрит рецензент |

## Состав

| Программа | Роль |
|---|---|
| `ferma` | Окно на AppKit и Metal: вкладки, отрисовка, ввод, уведомления |
| `fermad` | Фоновый процесс: PTY, состояние экранов, история, статусы |
| `fermactl` | Командная строка: управление сессиями, статусы из хуков агентов |
