# Настройки

[English](settings.md) · **Русский**

Ferma → Settings… (Cmd+,) собирает все настройки по разделам: Appearance, Colors, Keyboard, Shell, History и
Notifications. Изменения действуют без перезапуска и попадают в `~/.config/ferma/config.toml`, где переписываются только
изменённые строки; комментарии остаются. Правка файла руками применяется, когда Ferma выходит на передний план.

Файл, все ключи необязательны:

```toml
font = "Monaco"
font_size = 12
theme = "dark"              # "light" или "system" — как в macOS
option_as_meta = "left"     # "right", "both", "none"
command = []                # команда новых вкладок, по умолчанию login-шелл
editor = ""                 # открывает путь из вывода по Cmd+щелчку; пусто — текстовый редактор по умолчанию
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

## Редактор

Cmd+щелчок по пути в выводе (FR-IN-11) запускает `editor`: командную строку, в которой `{file}`, `{line}` и
`{column}` заменяются абсолютным путём и местом, которое дал вывод (1, если не дал); без `{file}` путь идёт
последним. Имя программы без пути ищется по PATH login-шелла, как в терминале; `~/` — домашняя папка. Без настройки
файл открывается в текстовом редакторе macOS по умолчанию, с начала.

| Редактор | `editor` |
|---|---|
| VS Code, Cursor | `code -g {file}:{line}:{column}`, `cursor -g {file}:{line}:{column}` |
| Zed | `zed {file}:{line}:{column}` |
| Sublime Text | `subl {file}:{line}:{column}` |
| IDE JetBrains | `idea --line {line} --column {column} {file}` |
| Xcode | `xed -l {line} {file}` |

## Сочетания клавиш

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
