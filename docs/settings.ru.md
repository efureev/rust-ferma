# Настройки

[English](settings.md) · **Русский**

Ferma → Settings… (Cmd+,) собирает настройки по разделам (кроме нескольких, которые только в файле, —
таблица «Пункты Settings и ключи файла»): Appearance, Colors, Keyboard, Shell, History и
Notifications (со значком в строке меню). Изменения действуют без перезапуска и попадают в `~/.config/ferma/config.toml`, где переписываются только
изменённые строки; комментарии остаются. Правка файла руками применяется, когда Ferma выходит на передний план.

Файл, все ключи необязательны:

```toml
font = "Monaco"             # моноширинный шрифт из установленных в macOS
font_size = 12              # кегль, от 6 до 72; Cmd+= и Cmd+- меняют его только в окне, до Cmd+0
theme = "dark"              # тема из списка ниже или "system" — как в macOS
dark_theme = "dark"         # темы, которые "system" берёт в тёмном и в светлом оформлении
light_theme = "light"
option_as_meta = "left"     # какая Option работает как Meta (Alt): "left", "right", "both", "none";
                            # другая печатает особые символы (Option+E)
command = []                # команда новых вкладок, по умолчанию login-шелл
new_tab_dir = "current"     # где открываются новые вкладки: "current" — папка текущей вкладки, "home" или путь ("~/work")
new_window_dir = "home"     # то же для новых окон (см. «Папка новых вкладок и окон»)
editor = ""                 # Cmd+щелчок по пути, чьё приложение по умолчанию не просто показывает файл; пусто — текстовый редактор по умолчанию
cursor_blink = false        # мигание курсора, только при фокусе окна
status_line = true          # строка сессии под терминалом: папка, ветка git, команды (FR-WIN-6)
bell_sound = false          # BEL ещё и играет звук (вкладка вспыхивает всегда), не чаще раза в секунду
clipboard_notice = "unexpected"  # копия программы (OSC 52): сразу после вашей клавиши или щелчка — слово в строке
                            # сессии, иначе карточка с программой и вкладкой; "always": карточка, "never": ничего
notifications.enabled = true      # уведомления macOS, когда агент ждёт ввода или закончил
notifications.min_interval = 30   # секунд между уведомлениями одной вкладки
notifications.command = []        # программа, когда агент вас ждёт, например ["~/.cargo/bin/ferma-telegram"]
                                  # (см. «Сообщение вдали от Mac»)
notifications.command_after = 60  # через сколько секунд без ответа, 0.1–86400
notifications.prefix = ""         # какой Mac зовёт: стоит перед именем вкладки, например "Дом"; до 24 знаков
updates.check = true        # раз в час искать новую Ferma и предлагать её; без Update ничего не ставится.
                            # Только в этом файле (в Settings флажка нет): false — только по Check for Updates… в меню
menu_bar_icon = false       # сессии, которые работают и ждут, ещё и в строке меню (в меню Dock они есть всегда)
shell_integration = true    # zsh новых вкладок отмечает свои команды для Cmd+↑/↓ (см. «Метки команд»)

[history]
hot_rows = 2000             # строк над экраном в памяти; ячеек не больше 16 МиБ
warm_mb = 8                 # тёплый уровень на сессию
warm_total_mb = 64          # тёплый уровень всех сессий вместе
cold_mb = 1024              # на диске, на сессию
cold_total_mb = 10240       # на диске, все сессии
disk = true                 # держать старую историю на диске; false — только в памяти

[session]
kill_grace = 3              # секунды между SIGHUP, SIGTERM и SIGKILL
idle_after = 5              # тишина, после которой сессия «простаивает»

[quick_terminal]            # окно у края экрана по сочетанию клавиш из любой программы (см. «Быстрый терминал»)
enabled = false
shortcut = "alt+below_esc"  # запись как в [keys]; below_esc — клавиша под Esc
edge = "top"                # "top", "bottom", "left", "right"
length = 80                 # % вдоль края, 20–100
depth = 45                  # % вглубь экрана, 20–100
screen = "pointer"          # "pointer" — где указатель, "keyboard" — где клавиатура
keep_open = false           # true — не прятать, когда клавиатура ушла к другому окну

[colors]
background = "#1e1e1e"      # foreground, cursor, selection, color0…color15
```

## Пункты Settings и ключи файла

| Раздел | Пункт Settings | Ключ файла | Значения |
|---|---|---|---|
| Appearance | Theme | `theme` | тема из списка; Match System — `"system"` |
| Appearance | Import Theme… | `theme` | файл копируется в `themes/` и становится темой (см. «Темы») |
| Appearance | Font | `font` | |
| Appearance | Size | `font_size` | 6–72 |
| Appearance | Cursor: Blink while the window is focused | `cursor_blink` | `true`, `false` |
| Appearance | Session line | `status_line` | `true`, `false` |
| Colors | Text, Background, Cursor, Selection | `colors.foreground`, `colors.background`, `colors.cursor`, `colors.selection` | `"#rrggbb"` |
| Colors | Normal colors 0–7, Bright colors 8–15 | `colors.color0` … `colors.color15` | `"#rrggbb"` |
| Colors | Use Theme Colors | раздел `[colors]` | убирает все свои цвета |
| Keyboard | Option key acts as Meta | `option_as_meta` | Left Option — `"left"`, Right Option — `"right"`, Both — `"both"`, None — `"none"` |
| Keyboard | Quick Terminal: Open from any app with a shortcut | `quick_terminal.enabled` | `true`, `false` |
| Keyboard | Shortcut | `quick_terminal.shortcut` | щёлкните по полю и нажмите сочетание; Esc отменяет |
| Keyboard | Opens from | `quick_terminal.edge` | Top edge — `"top"`, Bottom edge — `"bottom"`, Left edge — `"left"`, Right edge — `"right"` |
| Keyboard | Width, Height | `quick_terminal.length`, `quick_terminal.depth` | %, 20–100; у левого и правого края меняются местами |
| Keyboard | Opens on | `quick_terminal.screen` | Screen with the pointer — `"pointer"`, Screen with the keyboard — `"keyboard"` |
| Keyboard | Keep open when it loses the keyboard | `quick_terminal.keep_open` | `true`, `false` |
| Shell | Command for new tabs | `command` | пусто — login-шелл |
| Shell | New tabs open in | `new_tab_dir` | Same as Current Tab — `"current"`, Home Folder — `"home"`, папка — путь |
| Shell | New windows open in | `new_window_dir` | так же |
| Shell | Editor for paths | `editor` | команда с `{file}`, `{line}`, `{column}` |
| Shell | Closing a tab waits | `session.kill_grace` | секунды, 0,1–60 |
| Shell | A tab is idle after | `session.idle_after` | секунды, 0,5–3600 |
| Shell | Shell integration | `shell_integration` | `true`, `false` |
| History | In memory | `history.hot_rows` | строки, 100–100 000 |
| History | Compressed, per tab | `history.warm_mb` | МБ, 1–4096 |
| History | Compressed, all tabs | `history.warm_total_mb` | МБ, 1–16 384 |
| History | Disk | `history.disk` | `true`, `false` |
| History | On disk, per tab | `history.cold_mb` | МБ, 0–1 048 576 |
| History | On disk, all tabs | `history.cold_total_mb` | МБ, 0–16 777 216 |
| Notifications | Notifications | `notifications.enabled` | `true`, `false` |
| Notifications | At most one per tab every | `notifications.min_interval` | секунды, 0–3600 |
| Notifications | Bell: Play the alert sound | `bell_sound` | `true`, `false` |
| Notifications | A program copies | `clipboard_notice` | Card when I did not ask — `"unexpected"`, Card every time — `"always"`, Say nothing — `"never"` |
| Notifications | Menu bar | `menu_bar_icon` | `true`, `false` |
| — | только в файле | `dark_theme`, `light_theme` | темы, которые берёт Match System |
| — | только в файле | `updates.check` | `true`, `false` |
| — | только в файле | `notifications.command`, `notifications.command_after`, `notifications.prefix` | программа с аргументами; секунды; до 24 знаков (см. «Сообщение вдали от Mac») |
| — | только в файле | раздел `[keys]` | свои сочетания (см. «Сочетания клавиш») |

## Сообщение вдали от Mac

Уведомление macOS видно только у Mac. `notifications.command` — программа, которую Ferma запускает, когда агент ждёт вас уже
`notifications.command_after` секунд: спрашивает, ждёт ввода или закончил, а его вкладку вы не трогали. Клавиша, вставка,
прокрутка, поиск, копирование и переход на вкладку начинают отсчёт заново; на экране ли она, не важно. О каждом ожидании — один раз. Вкладка с Mute Tab
молчит, а `notifications.enabled` здесь ничего не меняет (FR-AG-17).

Для Telegram есть готовая программа: [telegram.ru.md](telegram.ru.md). Своя получает на stdin строку JSON:

```json
{"status":"asking","text":"Allow Bash","title":"Fix the build","cwd":"/Users/me/work/site","agent":"claude","session":3,"run":"66352754ab08f-3c49","wait":7,"background":1,"prefix":"Дом"}
```

- `status`: `asking` (нужен ответ), `waiting` (ждёт ввода), `turn-done` (ход завершён).
- `text`: слова уведомления macOS. Команды, на которую агент просит разрешения, его вопроса и текста сигнала терминала (OSC 9) там
  нет: в них может быть секрет.
- `title`: ваше имя вкладки или заголовок, который поставил агент; без них — папка и агент (`site — codex`). Заголовок оболочки не
  берётся: в нём бывают имя пользователя и набранная строка.
- `agent`: `null` у скрипта, который сам сообщает свой статус (`fermactl status`).
- `background`: сколько задач агент оставил в фоне, закончив ход («1 shell» у строки Claude Code); 0 — их нет или агент о них не
  говорит. Когда такая задача кончится, он продолжит сам. Субагенты не считаются: пока они работают, вкладка вас не ждёт.
- `prefix`: `notifications.prefix`, пусто, если не задан. Ferma на нескольких Mac — дайте каждой свой, и по сообщению видно, какая из них
  зовёт. Имя компьютера Ferma сама не берёт: в нём часто стоит ваше. Файл настроек, общий для всех Mac, даёт им один префикс.

Программа запускается без оболочки; нужна оболочка — напишите её: `["/bin/sh", "-c", "…"]`. То, что программа пишет в stderr, и её
конец с ошибкой попадают в `~/Library/Logs/Ferma/fermad.log`.

## Темы

Settings → Appearance → Theme или `theme =` в файле. Смена действует сразу, без перезапуска.

| `theme =` | Название | |
|---|---|---|
| `dark` | Ferma Dark | Мягкие цвета для текста на тёмном фоне; по умолчанию |
| `light` | Ferma Light | То же на светлом фоне |
| `classic` | Classic | Цвета xterm на чёрном: mc, dialog и другие программы, которые красят фон базовыми цветами, выглядят как задумано |
| `solarized-dark`, `solarized-light` | Solarized Dark, Solarized Light | В светлой текст — base01: base00 не дотягивает до контраста ниже |
| `dracula` | Dracula | |
| `nord` | Nord | |
| `gruvbox-dark`, `gruvbox-light` | Gruvbox Dark, Gruvbox Light | |
| `tokyo-night` | Tokyo Night | |
| `catppuccin-mocha`, `catppuccin-latte` | Catppuccin Mocha, Catppuccin Latte | |

Текст на фоне каждой встроенной темы держит контраст WCAG AA (4,5:1). 16 цветов у каждой темы свои: тема, где это мягкие
цвета для текста (Ferma Dark, Gruvbox Light), показывает программы, которые красят ими фон, например mc, иначе, чем
терминал с цветами xterm. Для таких программ — Classic.

**Свои темы.** Settings → Appearance → Import Theme… берёт пресет цветов iTerm2 (`.itermcolors`) или тему Alacritty
(`.toml`) и делает её текущей. Файл копируется в `~/.config/ferma/themes/` (рядом с файлом настроек) и называется по
нему: `theme = "Night Owl"` для `Night Owl.toml`. Файл, положенный туда руками, тоже попадает в список; файл, который не
читается как тема, — нет. Имя встроенной темы (без учёта регистра), «system» или «Match System» получает « (imported)»,
а файл с таким именем, положенный руками, в список не попадает. Импорт темы с именем, которое уже есть (без учёта
регистра), заменяет её, в том числе в другом формате, и сразу применяется. Файл темы, который добавили, изменили или
вернули в папку руками, применяется, когда Ferma выходит на передний план или открывается Settings, — как правка файла
настроек.

Тема, которую называют настройки, а файла у неё нет (пропал, перестал читаться, имя с опечаткой), сохраняет имя: окно
предупреждает, рисует Ferma Dark, а Settings показывает её с пометкой «(not found)», пока не выбрана другая или не
вернулся файл. Так же с `dark_theme` и `light_theme`.

Из файла темы Ferma берёт 16 цветов, текст, фон, курсор и выделение; яркий цвет, которого нет, — обычный, курсора нет —
цвет текста. Цвета Display P3 из `.itermcolors` переводятся в sRGB, другие цветовые пространства считаются sRGB; пресет
только с цветами «(Dark)» и «(Light)» даёт тёмные. Таблицы Alacritty можно писать как `[colors.primary]`,
`primary.background =` или `primary = { … }`.

**Цвета поверх темы.** `[colors]` задаёт отдельные цвета поверх любой темы: `background`, `foreground`, `cursor`,
`selection`, `color0` … `color15` (Settings → Colors; Use Theme Colors возвращает цвета темы).

## Папка новых вкладок и окон

Settings → Shell → New tabs open in и New windows open in, или `new_tab_dir` и `new_window_dir` в файле (FR-TAB-14):

| Значение | В Settings | Где открывается |
|---|---|---|
| `"current"` | Same as Current Tab | В папке вкладки впереди: её сообщает шелл (OSC 7), иначе берётся папка программы, которая сейчас идёт во вкладке. Папка не на локальном диске (сетевой диск, /net) берётся из OSC 7, только если программа тоже в ней |
| `"home"` | Home Folder | В домашней папке |
| `"~/work"`, `"/srv/app"` | путь, Choose Folder… | В этой папке; путь абсолютный или с `~` |

По умолчанию новые вкладки — в папке текущей, новые окна — в домашней. Настройка действует на Cmd+T, кнопку +, Shell → New
Tab, Cmd+N и пункты меню у + и в Dock. `fermactl new` открывает в папке, откуда его вызвали, или в `--cwd`.

Для нового окна текущая вкладка — та, что впереди в окне на переднем плане; окна нет — вкладка, которую показывали
последней. Папка, которую шелл назвал на другом компьютере (ssh), здесь не берётся: вкладка откроется там,
где запущен `ssh`. Папки нет, это файл или в неё нельзя войти — вкладка открывается в домашней. О своей папке (не
«current») окно говорит сообщением с кнопкой Settings… один раз, пока папка снова не откроется. Сетевой диск, который
не отвечает, задерживает новую вкладку не больше чем на 0,2 с, и только первую: пока он молчит, следующие сразу
открываются в домашней папке. Диск, который отвечает, но медленнее, задерживает каждую новую вкладку на 0,2 с и всё равно
даёт домашнюю папку.

## Ссылки и пути

Пока зажат Cmd, ссылка под указателем подчёркнута, а указатель становится рукой; Cmd+щелчок её открывает
(FR-IN-10, FR-IN-11). Без Cmd ничего не ищется. Cmd+щелчок по ссылке остаётся у Ferma, даже если программа читает мышь
(Claude Code, vim с `mouse=a`); перетаскивание с Cmd по-прежнему выделяет.

**Гиперссылки (OSC 8).** Текст, который программа пометила ссылкой, подчёркнут всегда; Cmd+щелчок открывает его адрес.

**URL в тексте.** Текст, начинающийся с `https://`, `http://`, `file://` или `mailto:`, — если перед ним не стоит
буква или цифра (`xhttps://` — не URL). URL идёт до пробела, управляющего символа, одного из
`< > " ' \` { } | \ ^` или символа рамки (рамки программ вроде Claude Code). Затем с его конца снимаются:

- знаки препинания предложения вокруг: `.` `,` `:` `;` `!` `?`;
- закрывающие скобки, которые он не открывал: `(см. https://example.com/a)` даёт `https://example.com/a`, а
  `https://en.wikipedia.org/wiki/Rust_(language)` свою скобку сохраняет.

URL, внутри которого есть другой, — архив (`https://web.archive.org/web/2020/https://example.com/`) или переадресация
(`…?next=https://…`), — одна ссылка, весь внешний URL, где бы на нём ни был указатель.

**Пути.** Слово из букв, цифр и `_ - . / ~ + @ % :` — путь, если в нём есть `/`, точка не первым символом
(`Cargo.toml`) или после него номер строки, и если такой файл или папка существует. Место в файле
после пути — часть ссылки:

| Вывод | Пример | Открывается на |
|---|---|---|
| rustc, cargo, Go, grep `-n`, tsc `--pretty` | `src/term.rs:120:5` | строке 120, колонке 5 |
| pytest, make, компиляторы без колонки | `tests/test_x.py:42: AssertionError` | строке 42 |
| tsc без `--pretty` | `src/app.ts(12,5)`, `src/app.ts(12)` | строке 12, колонке 5 |
| трассировки Python | `File "/work/app/main.py", line 7` | строке 7 |
| имена тестов pytest | `FAILED test_calc.py::test_add` | файле |
| git diff | `--- a/src/math.rs`, `+++ b/src/math.rs` | файле `src/math.rs` |
| Claude Code и другие | `⏺ Update(src/term.rs)`, `src/math.rs:1` | файле, строке 1 |

Не входят в ссылку: конец предложения (`см. ./README.md.`), многоточие (`Checking src/lib.rs...`), двоеточия перед
путём и то, что идёт после места в файле (`src/lib.rs:3:fn main()` подчёркивает `src/lib.rs:3`). Точки `..`
остаются: `src/..` — папка.

**Где ищется путь.** Абсолютный — как есть; `~/` — от домашней папки; относительный — от папки программы, которая
впереди во вкладке, от папки её оболочки и от последней папки, о которой сообщила оболочка (OSC 7), и ещё до семи
папок над каждой — cargo печатает пути от корня рабочего пространства, который может быть выше папки запуска, — но не
от самого `/` (`usr/lib` в каком-нибудь тексте — не ссылка). `a/` и `b/` из git может отбрасываться. Путь, которого
там нигде нет, — не ссылка. На файловых системах не с этого Mac ничего не ищется — сетевые папки и папки, которые macOS
подключает при обращении (`/Volumes/<сетевая папка>`, `/net`, `/home`): путь туда — не ссылка, поэтому текст на
экране никогда не заставляет Ferma ждать сервер.

**Строки, разрезанные краем окна.** Путь или URL, перенесённый на следующую строку, — одна ссылка, подчёркнуты обе
части. Строки, прокрученные вверх в историю, берутся по одной.

**Что открывается.** Файл — в приложении по умолчанию, тем, которым его открыл бы Finder, если про это приложение
известно, что оно только показывает файлы: редактор или IDE из таблицы ниже (файл открывается на своей строке и
колонке через собственную программу приложения) или программа просмотра — Просмотр, TextEdit, QuickTime Player,
Консоль, Pages, Numbers, Keynote, Nova, BBEdit, CotEditor (`open -a`), — и если подпись в порядке: приложение целиком
цело, вместе с ресурсами и вложенными фреймворками, и подписано на свой идентификатор: самой Apple — для приложений
Apple, JetBrains или Microsoft — для их IDE и VS Code (проверяется идентификатор их команды), разработчиком, которого
знает Apple (App Store или Developer ID), — для остальных. Проверка идёт не в главном потоке и для большой IDE
занимает до секунды. Файл, у которого приложение по умолчанию — Xcode, открывается системным `xed`, а он запускает
Xcode, выбранный через `xcode-select`. Любое другое приложение по умолчанию могло бы файл запустить, а не показать
(терминал запускает `.command`, Python Launcher — скрипт, браузер — скрипты страницы), а программа может напечатать
путь к любому файлу, который сама записала. Тогда, как и файл без приложения по умолчанию, файл, который запускается
сам (исполняемый, `.command`, `.jar`, `.pkg`, `.webloc` и подобные), или проект, который IDE открыла бы целиком с его
задачами (`.code-workspace`, `.iml`, `.sublime-project`, `.sln`, `.csproj`, `Package.swift`, `pom.xml`,
`build.gradle`, `Cargo.toml`, `CMakeLists.txt` и подобные), он открывается в редакторе из настройки `editor` (ниже).
Папка показывается в Finder (открытие могло бы её запустить: `.app` — это папка); URL открывается в браузере для
`http`, `https` и `mailto`; ссылка `file://` показывается в Finder.

### Редактор

Файл без приложения по умолчанию, которое его показывает, открывается командой `editor`: командной строкой, в которой `{file}`, `{line}` и
`{column}` заменяются абсолютным путём и местом, которое дал вывод (1, если не дал); без `{file}` путь идёт
последним. Имя программы без пути ищется по PATH login-шелла, как в терминале; `~/` в начале — домашняя папка. Без
настройки файл открывается в текстовом редакторе macOS по умолчанию, с начала.

Команда редактора попадает в PATH, когда установлен его запускатель командной строки (VS Code: «Shell Command: Install
'code' command in PATH»; JetBrains: Toolbox → Settings → Tools → Shell scripts). Без него пишется программа внутри
приложения. Приложения, установленные JetBrains Toolbox, лежат в `~/Applications`: `~/Applications/WebStorm.app/…`.

Если одно из этих приложений — приложение по умолчанию для файла, Ferma сама берёт программу внутри него.

| Редактор | Команда из PATH | Программа внутри приложения |
|---|---|---|
| VS Code | `code -g {file}:{line}:{column}` | `"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code" -g {file}:{line}:{column}` |
| Cursor | `cursor -g {file}:{line}:{column}` | `/Applications/Cursor.app/Contents/Resources/app/bin/cursor -g {file}:{line}:{column}` |
| Zed | `zed {file}:{line}:{column}` | `/Applications/Zed.app/Contents/MacOS/cli {file}:{line}:{column}` |
| Sublime Text | `subl {file}:{line}:{column}` | `"/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl" {file}:{line}:{column}` |
| IntelliJ IDEA | `idea --line {line} --column {column} {file}` | `"/Applications/IntelliJ IDEA.app/Contents/MacOS/idea" --line {line} --column {column} {file}` |
| IntelliJ IDEA Community | `idea --line {line} --column {column} {file}` | `"/Applications/IntelliJ IDEA CE.app/Contents/MacOS/idea" --line {line} --column {column} {file}` |
| WebStorm | `webstorm --line {line} --column {column} {file}` | `/Applications/WebStorm.app/Contents/MacOS/webstorm --line {line} --column {column} {file}` |
| GoLand | `goland --line {line} --column {column} {file}` | `/Applications/GoLand.app/Contents/MacOS/goland --line {line} --column {column} {file}` |
| PyCharm | `pycharm --line {line} --column {column} {file}` | `/Applications/PyCharm.app/Contents/MacOS/pycharm --line {line} --column {column} {file}` |
| RustRover | `rustrover --line {line} --column {column} {file}` | `/Applications/RustRover.app/Contents/MacOS/rustrover --line {line} --column {column} {file}` |
| CLion | `clion --line {line} --column {column} {file}` | `/Applications/CLion.app/Contents/MacOS/clion --line {line} --column {column} {file}` |
| PhpStorm | `phpstorm --line {line} --column {column} {file}` | `/Applications/PhpStorm.app/Contents/MacOS/phpstorm --line {line} --column {column} {file}` |
| RubyMine | `rubymine --line {line} --column {column} {file}` | `/Applications/RubyMine.app/Contents/MacOS/rubymine --line {line} --column {column} {file}` |
| Android Studio | `studio --line {line} --column {column} {file}` | `"/Applications/Android Studio.app/Contents/MacOS/studio" --line {line} --column {column} {file}` |
| Xcode | `xed -l {line} {file}` | `/usr/bin/xed -l {line} {file}` |
| TextMate | `mate -l {line}:{column} {file}` | `/Applications/TextMate.app/Contents/MacOS/mate -l {line}:{column} {file}` |
| BBEdit | `bbedit +{line} {file}` | — |

Путь с пробелами берётся в кавычки — так он вводится в Settings → Shell → «Editor for paths»:
`"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code" -g {file}:{line}:{column}`. В `config.toml`
внутренние кавычки экранируются:

```toml
editor = "\"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code\" -g {file}:{line}:{column}"
```

Редакторы в терминале (vim, Neovim, Helix) требуют терминала и пока не могут быть `editor`.

## Быстрый терминал

Окно у края экрана: сочетание клавиш вызывает его из любой программы, в том числе полноэкранной, и так же прячет (FR-WIN-11,
FR-TAB-19). Выключен, пока вы не включите его в Settings → Keyboard: сочетание действует во всех программах. По умолчанию это
⌥ и клавиша под Esc: ⌥§ на европейских клавиатурах, ⌥` на американских.

![Settings → Keyboard: Quick Terminal включён, его сочетание ⌥§, край, размер, экран и Keep open](img/settings-quick.png)

- **Одно на Mac, со своими вкладками.** Пока окно спрятано, они работают. Move Tab to Quick Terminal и Move Tab to New Window
  переносят вкладку туда и обратно, не прерывая программу.
- **Прячется** по тому же сочетанию и когда клавиатура ушла к другому окну. Второе отключает булавка Keep Open в его полосе.
- **Размер** — в процентах свободной части экрана. Меняется перетаскиванием краёв или в Settings.
- **Ferma остаётся без окон,** пока он включён: иначе сочетание перестало бы работать. Завершает её Cmd+Q.
- **Выключенный** отдаёт вкладки обычному окну, которым пользовались последним. Опечатка в файле при работающей Ferma его не
  выключает.
- **Сочетанию** нужна Cmd, Ctrl или Option (F1–F12 обходятся без них), и его не должны занимать меню Ferma, `[keys]` или macOS:
  поле скажет, чем оно занято. Занято ли оно другой программой, macOS не говорит. На японской клавиатуре клавиши под Esc нет:
  задайте другое сочетание.

## Закреплённые вкладки

Закреплённая вкладка (правый щелчок → Pin Tab, ⌃⌘P) возвращается после выхода вместе со своей историей. Своих настроек у
неё нет: действуют пределы истории из раздела `[history]`.

- **Сколько хранится.** Без срока, в пределах `cold_mb` на вкладку и `cold_total_mb` на все. Сверх предела уходят самые
  старые строки: у общего — сначала обычных вкладок. Вкладка один раз говорит, что заполнилась на 90%. Занятое место —
  Settings → History, Pinned tabs.
- **Где.** `~/Library/Application Support/Ferma/pinned`. Файлы доступны только вам, в Time Machine не попадают, сама Ferma
  их не шифрует.
- **Как удалить.** Закрыть вкладку (Cmd+W спросит), или стереть историю, не закрывая: Cmd+K либо `clear`. Unpin Tab
  оставляет историю до закрытия вкладки. Если Ferma удалена с Mac, удалите папку сами.
- **`disk = false`** сильнее закрепления: с этой минуты истории вкладок на диск не пишутся. Сохранённое раньше остаётся,
  пока вкладка не закрыта или не очищена; закреплённая уже при `false` вернётся без истории.
- **Программы не возвращаются.** В обычной вкладке стартует новый шелл, вкладка со своей командой ждёт Enter. От программы
  на весь экран (vim, агент) остаётся последний кадр.

## Метки команд

Шелл, который печатает метки OSC 133, позволяет Ferma различать его команды (FR-HIS-8, ADR-0016): Cmd+↑ и Cmd+↓
переходят к предыдущему и следующему промпту по всей истории; полоска в левом поле у каждого промпта серая, пока
команда идёт, зелёная, если она завершилась успешно, красная, если с ошибкой, а указатель на ней показывает код выхода
и сколько команда шла.

zsh новой вкладки получает метки сам и как обычно читает ваши `.zshenv`, `.zprofile`, `.zshrc` и `.zlogin`
(собственный старт Ferma для zsh лежит в `~/Library/Application Support/Ferma/shell-<версия>`).
`shell_integration = false` (Settings → Shell) это выключает. fish 4 ставит метки сам, ничего добавлять не нужно. Для
bash, для fish 3 (или fish 4.0.6 и новее с `no-mark-prompt`) или для шелла на другой машине (ssh), где `fermactl` есть в PATH,
добавьте одну строку в его файл запуска. Проверка `fermactl` перед ней нужна для других терминалов, где его нет в PATH:

```sh
command -v fermactl >/dev/null && eval "$(fermactl shell-integration bash)"   # в конце ~/.bashrc
command -v fermactl >/dev/null && eval "$(fermactl shell-integration zsh)"    # ~/.zshrc, если shell_integration = false
type -q fermactl; and fermactl shell-integration fish | source              # ~/.config/fish/config.fish; в fish 4 без no-mark-prompt ничего не делает
```

bash в macOS открывается как login-шелл и читает `~/.bash_profile`, а не `~/.bashrc`: если `~/.bash_profile` не
подключает `~/.bashrc`, поставьте строку в конец `~/.bash_profile`. Экспортированный `PROMPT_COMMAND` строка делает
неэкспортированным: иначе шеллы, запущенные из вкладки, получили бы наши команды без наших функций.

Ещё интеграция привязывает Option+← и Option+→ (FR-IN-12), которые Ferma шлёт как Meta+B и Meta+F (`ESC b`,
`ESC f`), и Alt+← и Alt+→, которые передают tmux и другие полноэкранные программы: курсор встаёт в начало слова
слева и в конец слова справа. Только в раскладке emacs: в режиме vi Option+← — это Esc и затем B, как в vi. В zsh
слова делят только пробелы, так что `~/projects/ferma` — одно слово; bash 4 и новее идёт словами шелла (пробелы и
`|`, `;`, `&`, `<`, `>`, скобки); bash 3.2 из macOS — словами readline, которые останавливаются ещё и на `/` и
`.`. Meta+B и Meta+F, набранные левой Option, прыгают так же. Своя привязка остаётся вашей: интеграция берёт эти
клавиши, только если на них ничего нет или обычный прыжок по словам (bash 3.2 не показывает ваш `bind -x` и
заменяет его).
Без интеграции, а также в fish, Python и других редакторах строки Meta+B и Meta+F — их собственный прыжок по словам.
Cmd+← и Cmd+→ интеграции не нужны: это Ctrl+A и Ctrl+E, начало и конец строки.

Подсказка на полоске: «Done · 0.4 s», «Exit code 2 · 12.3 s», у идущей команды — «Running · 1 min 01 s», сколько она
идёт до сих пор. До минуты время пишется в секундах с десятыми, дальше — «2 min 05 s», после часа — «1 h 03 min».
Подсказка появляется только над полоской и уходит, когда строка уезжает из-под указателя. Код и время не переходят
новому `fermad` (`fermactl upgrade`): цвет полоски у старых команд остаётся, а подсказка короче — «Done» или
«Failed». Цвета полосок от темы не зависят.

Полоски нет у промпта, который ещё ждёт команду, а также после Enter на пустой строке и Ctrl+C на промпте: такие
промпты ничего не запустили. `clear` и Ctrl+L стирают строки вместе с их метками. vim, htop, less и другие
полноэкранные программы сами меток не печатают, поэтому на их экране полосок нет; промпт, с которого программа
запущена, остаётся серым и получает итог после выхода. Метка стоит на первой строке промпта: у промпта в две строки —
на верхней. На самой старой команде Cmd+↑ вид больше не двигает, Cmd+↓ после последней возвращает живой экран.

Ограничения (подробно — [ADR-0016](adr/0016-shell-integration.ru.md)):

- команда, которая вывела так много, что её промпт ушёл в тёплую историю, пока она шла, остаётся серой и итога не
  получает;
- в bash с ловушкой DEBUG другой программы или своей (`trap … DEBUG`) отмечаются только промпты — кроме программ,
  которые встраивают уже стоящую нашу ловушку в свою (starship в bash 3.2, подключённый после строки подключения). Такая ловушка срабатывает и на
  наших командах в конце `PROMPT_COMMAND`: ловушка, которая пишет `$BASH_COMMAND` в заголовок, покажет на промпте
  `_ferma_pass`, а таймер команды посчитает время на промпте; помогает пропуск наших команд в самой ловушке —
  `trap '[[ $BASH_COMMAND == _ferma_* ]] || timer_start' DEBUG`;
- в bash с `set -T` и starship 1.27 и старше, подключённым после строки подключения, пустые строки и Ctrl+C получают
  итог прошлой команды: starship выполняет наши команды промпта внутри своей функции (помогает строка подключения
  в самом конце файла); `set -x` на промпте печатает и трассировку наших функций — у каждого промпта и каждой
  команды;
- в bash в сессии, выведенной через `tee`: если через него идёт только stdout (`exec > >(tee log)`), итог команды
  изредка встаёт на следующую строку; если идёт всё (`exec > >(tee log) 2>&1`), команда с `> >(…) 2>&1` или
  `2> >(…)` получает метку начала команды в свой канал;
- в bash у команды в подоболочке, `( … )`, у составной команды в фоне (`{ …; } > f &`, `coproc`) и у функции, объявленной в командной строке (`f() { …; }`), полоски нет;
  ловушка пользователя на сигнал (`trap … WINCH`, `USR1`), сработавшая на промпте, делает следующую пустую строку
  «успешной командой», и так же — `${ …; }` или `${| …; }` в PS1 bash 5.3; в bash 3.2 ловушка DEBUG портит `PIPESTATUS` (как и у bash-preexec): после `false | true` он
  `[0]`, а не `[1 0]`; команды промпта после нашей строки (модуль pipestatus у starship и подобные) в любом bash видят
  `PIPESTATUS` нашей строки, а не набранной команды: `$?` мы передаём дальше, а `PIPESTATUS` передать нельзя; после
  повторного `source` файла, который заново подключает bash-preexec, сам bash-preexec перестаёт работать, а там, где он
  работает через ловушку DEBUG (bash до 5.3 или bash-preexec 0.6 и старше), остаются только метки промптов; `PROMPT_COMMAND`, заданный заново прямо в командной строке, убирает наши команды:
  у этой команды итога нет, дальше отмечаются только промпты, а если новая команда сама задаёт PS1 (`__git_ps1` с
  двумя аргументами), то меток нет совсем (помогает повторный `source` файла со строкой подключения); `PROMPT_COMMAND`, ставший только для чтения (`readonly`, так бывает в настройках аудита) до строки подключения,
  Ferma не трогает: отмечаются только промпты, а если и `PS1` только для чтения — меток нет совсем; в bash 3.2 клавиша, назначенная через `bind -x`, выглядит для ловушки как
  команда: пустая строка после неё получает «Done»;
- в bash со starship или другой командой, которая задаёт PS1 после нашей, один промпт может остаться без метки — тот,
  на котором устанавливается bash-preexec или после строки подключения дописали команду промпта; следующие
  отмечаются. Если команду промпта дописывают в файле запуска после строки подключения (так делают direnv и
  частая строка `PROMPT_COMMAND="history -a; $PROMPT_COMMAND"`), это первый промпт каждой новой вкладки: первая команда в ней остаётся без итога;
- тема zsh, которая очищает `precmd_functions`, убирает и метки; `ZDOTDIR`, заданный в `/etc/zshenv`, отключает
  метки zsh от Ferma. В обоих случаях помогает строка для zsh в конце своего `.zshrc`.

## Сочетания клавиш

Все сочетания клавиш и действия мышью — [hotkeys.ru.md](hotkeys.ru.md).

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
`paste`, `select_all`, `bigger`, `smaller`, `reset_font`, `settings`, `move_tab_to_new_window`, `merge_windows`, `reopen_closed_tab`, `pin_tab`, `copy_last_output`, `find`,
`find_next`, `find_previous`, `command_palette`, `quick_open`, `none`,
`text:…`.
