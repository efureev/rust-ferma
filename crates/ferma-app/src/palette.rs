//! FR-WIN-7: the command palette's list — what it holds, what an empty field shows, what
//! typing finds and which row is chosen. Plain functions: the window gathers what the list is
//! made of, and the picture is drawn off the main thread (`ferma_render::palette`).

use ferma_config::{KeyAction, Shortcut};

use crate::state::Home;

/// What a row does when it is chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// An action of `[keys]`, as its shortcut runs it.
    Key(KeyAction),
    /// View → Enter Full Screen (a menu item with no `[keys]` action).
    FullScreen,
    /// `claude` in a new tab, in the folder of the tab in front.
    NewClaudeTab,
    RenameTab,
    /// FR-AG-10: the tab in front without notifications, or with them again.
    MuteTab,
    /// FR-AG-3: Ferma's hooks into the agent's settings, after showing what changes.
    InstallHooks,
    /// FR-TAB-10: the tab in front goes on in the background, out of the window.
    KeepInBackground,
    /// FR-WIN-11: shows the quick terminal, or hides it.
    QuickTerminal,
    /// FR-TAB-19: the tab in front goes into the quick terminal.
    MoveToQuick,
    /// The second step: the folders to open a tab, a window or Claude Code in.
    NewTabInFolder,
    /// A folder of that step (its path, not shortened).
    Folder(String),
    /// The step's last row: a folder picked on a sheet of the window.
    ChooseFolder,
    /// FR-HIS-7: the tab's whole history into a text file picked on a sheet.
    SaveHistory,
    /// FR-SES-5: an ended tab's command again, in its folder and place.
    RestartTab,
    /// FR-AG-11: the conversation cut short in the tab.
    ContinueTab,
    /// FR-TAB-3: every other tab of this window closes (work asks first).
    CloseOthers,
    ShowFolder,
    CopyFolder,
    OpenFolderInEditor,
    /// The one row an empty field shows for the settings: it opens into the panes.
    SettingsPanes,
    /// FR-UPD-2: Ferma → Check for Updates….
    CheckUpdates,
    /// A pane of the settings window, by its number.
    SettingsPane(usize),
    /// An open tab, in whatever window it is.
    Tab(u32),
}

/// The groups of an empty field, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Recent,
    Agents,
    Tabs,
    Output,
    Folder,
    Ferma,
    /// The open tabs of every window.
    Open,
    /// New Tab in Folder…: the folders of open tabs, recent ones, the rest.
    OpenFolders,
    RecentFolders,
    OtherFolders,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Recent => "Recent",
            Group::Agents => "Agents",
            Group::Tabs => "Tabs",
            Group::Output => "Output",
            Group::Folder => "Folder",
            Group::Ferma => "Ferma",
            Group::Open => "Open tabs",
            Group::OpenFolders => "Folders of open tabs",
            Group::RecentFolders => "Recent folders",
            Group::OtherFolders => "Other",
        }
    }
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub act: Act,
    pub group: Group,
    pub name: String,
    pub detail: String,
    /// Other words that find it ("theme" finds Settings: Appearance).
    pub aliases: &'static str,
    /// As the menu shows it ("⇧⌘G"); empty: none.
    pub shortcut: String,
    /// FR-TAB-12: the tab, in the list of tabs: its row tells all of it.
    pub tab: Option<Box<TabItem>>,
}

/// Cmd+/ opens the commands, Cmd+P the same panel at the tabs with what they do and use
/// (FR-TAB-12); New Tab in Folder… turns it into the folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Commands,
    Tabs,
    Folders,
}

/// What Enter opens in a folder: a tab, Option+Enter a window, Cmd+Enter Claude Code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Open {
    #[default]
    Tab,
    Window,
    Agent,
}

/// The shortcut of the commands as Cmd+P's footer names it ("⌘/"): only one with Cmd, since
/// only those reach the commands with the panel open (others go into its field); empty when
/// `[keys]` gives the commands none such.
pub fn commands_hint(keys: &[(Shortcut, KeyAction)]) -> String {
    shortcut_for(&KeyAction::CommandPalette, keys).filter(|s| s.cmd).map(|s| shortcut_text(&s)).unwrap_or_default()
}

/// FR-WIN-9: the card of the first start: the shortcuts worth knowing first, as `[keys]` has
/// them now (one unbound is left out).
pub fn welcome(keys: &[(Shortcut, KeyAction)]) -> String {
    let parts: Vec<String> = [
        (KeyAction::NewTab, "new tab"),
        (KeyAction::NextWaiting, "next waiting"),
        (KeyAction::CommandPalette, "all commands"),
        (KeyAction::Settings, "settings"),
    ]
    .into_iter()
    .filter_map(|(a, what)| shortcut_for(&a, keys).map(|s| format!("{} {what}", shortcut_text(&s))))
    .collect();
    format!("Welcome to Ferma: {}", parts.join(" · "))
}

/// The left of the panel's footer: the keys of the list shown. Over the tabs (Cmd+P) it also
/// says how to get to the commands: `commands`, the shortcut of `command_palette` now ("⌘/"),
/// empty when it has none.
pub fn footer(mode: Mode, query_empty: bool, commands: &str) -> String {
    match mode {
        Mode::Commands if query_empty => "commands with a shortcut: type to find them".into(),
        Mode::Folders => "↵ tab    ⌥↵ window    ⌘↵ Claude Code    ⌫ back".into(),
        Mode::Tabs if !commands.is_empty() => format!("↑↓ select    ↵ go to    {commands} commands    esc close"),
        Mode::Tabs => "↑↓ select    ↵ go to    esc close".into(),
        Mode::Commands => "↑↓ select    ⇥ complete    ↵ run    esc close".into(),
    }
}

/// Folders a tab has been in, or chosen, kept at most: so many, and so many bytes of paths.
pub const RECENT_FOLDERS: usize = 16;
pub const RECENT_FOLDER_BYTES: usize = 4096;

/// `path` first among the recent folders, the oldest going past [`RECENT_FOLDERS`] or
/// [`RECENT_FOLDER_BYTES`]. A folder already there keeps its place unless `chosen` (picked in
/// New Tab in Folder…), so that the tabs reporting their folders again and again move nothing.
/// A chosen folder not there yet is not added: fermad may find none there; its tab tells it.
pub fn remember_folder(recent: &mut Vec<String>, path: &str, chosen: bool) {
    if path.is_empty() || path.len() > RECENT_FOLDER_BYTES {
        return;
    }
    if let Some(i) = recent.iter().position(|p| p == path) {
        if chosen {
            recent[..=i].rotate_right(1);
        }
        return;
    }
    if chosen {
        return;
    }
    recent.insert(0, path.to_string());
    while recent.len() > RECENT_FOLDERS || recent.iter().map(String::len).sum::<usize>() > RECENT_FOLDER_BYTES {
        recent.pop();
    }
}

/// `path` as shown: the home folder as ~ (`homes`: as HOME has it and with its links resolved;
/// a folder reported by a process has them resolved).
pub fn tilde(path: &str, homes: &[&str]) -> String {
    for home in homes.iter().filter(|h| !h.is_empty()) {
        if let Some(rest) = path.strip_prefix(home)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// New Tab in Folder…: the folders of the open tabs (each once, with how many), the recent ones
/// that are not open, the home folder and Choose in Finder….
/// `homes`: the home folder as HOME has it (the row of its own), then with its links resolved.
pub fn folder_commands(tabs: &[TabItem], recent: &[String], homes: &[&str]) -> Vec<Command> {
    let home = homes.first().copied().unwrap_or_default();
    let mut open: Vec<(&str, usize)> = Vec::new();
    for t in tabs.iter().filter(|t| !t.cwd.is_empty()) {
        match open.iter_mut().find(|(p, _)| *p == t.cwd) {
            Some((_, n)) => *n += 1,
            None => open.push((&t.cwd, 1)),
        }
    }
    let row = |path: &str, group: Group, detail: String| Command {
        tab: None,
        act: Act::Folder(path.to_string()),
        group,
        name: tilde(path, homes),
        detail,
        aliases: "",
        shortcut: String::new(),
    };
    let mut out: Vec<Command> = open
        .iter()
        .map(|&(p, n)| row(p, Group::OpenFolders, if n == 1 { "1 tab".into() } else { format!("{n} tabs") }))
        .collect();
    out.extend(
        recent
            .iter()
            .filter(|r| !open.iter().any(|(p, _)| p == r) && !homes.contains(&r.as_str()))
            .map(|r| row(r, Group::RecentFolders, String::new())),
    );
    // Home, unless a tab is there already (then it is among the open ones).
    if !home.is_empty() && !open.iter().any(|(p, _)| homes.contains(p)) {
        out.push(Command { aliases: "home", ..row(home, Group::OtherFolders, "Home Folder".into()) });
    }
    out.push(Command {
        tab: None,
        act: Act::ChooseFolder,
        group: Group::OtherFolders,
        name: "Choose in Finder…".into(),
        detail: "any folder".into(),
        aliases: "browse pick other",
        shortcut: String::new(),
    });
    out
}

/// A line of the list as shown: a group's title, or a command with the part of its name the
/// query matched (characters, from..to).
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Header(Group),
    Item { index: usize, matched: Option<(usize, usize)> },
}

/// The panes of the settings window, with what finds each besides its name.
pub const PANES: [(&str, &str, &str); 6] = [
    ("Appearance", "theme, font, cursor", "theme colors font cursor"),
    ("Colors", "text, background, palette", "colors"),
    ("Keyboard", "Option as Meta, shortcuts", "keys meta"),
    ("Shell", "command, folder of new tabs and windows", "directory folder command"),
    ("History", "memory and disk limits", "scrollback memory disk"),
    ("Notifications", "notifications, bell, clipboard", "bell clipboard"),
];

/// The shortcuts the menus give, before `[keys]` changes them. An action with two: the one told
/// first, then the other.
const DEFAULTS: [(&str, &str); 24] = [
    ("new_window", "cmd+n"),
    ("new_tab", "cmd+t"),
    ("close_tab", "cmd+w"),
    ("reopen_closed_tab", "cmd+shift+t"),
    ("pin_tab", "cmd+ctrl+p"),
    ("next_tab", "cmd+}"),
    ("previous_tab", "cmd+{"),
    ("next_tab", "cmd+alt+right"),
    ("previous_tab", "cmd+alt+left"),
    ("next_waiting", "cmd+j"),
    ("clear_history", "cmd+k"),
    ("copy", "cmd+c"),
    ("copy_last_output", "cmd+shift+c"),
    ("paste", "cmd+v"),
    ("select_all", "cmd+a"),
    ("bigger", "cmd+="),
    ("smaller", "cmd+-"),
    ("reset_font", "cmd+0"),
    ("settings", "cmd+,"),
    ("find", "cmd+f"),
    ("find_next", "cmd+g"),
    ("find_previous", "cmd+shift+g"),
    ("command_palette", "cmd+/"),
    ("quick_open", "cmd+p"),
];

/// The shortcut of `action` now: the last one `[keys]` binds to it, else the menu's first that
/// `[keys]` does not give to something else (or to nothing).
pub fn shortcut_for(action: &KeyAction, keys: &[(Shortcut, KeyAction)]) -> Option<Shortcut> {
    if let Some((s, _)) = keys.iter().rev().find(|(_, a)| a == action) {
        return Some(s.clone());
    }
    DEFAULTS
        .iter()
        .filter(|(name, _)| KeyAction::parse(name).as_ref() == Some(action))
        .filter_map(|(_, s)| Shortcut::parse(s))
        .find(|d| !keys.iter().rev().find(|(s, _)| s == d).is_some_and(|(_, a)| a != action))
}

/// What a `[keys]` action is called in the menus (FR-WIN-11: the shortcut of the quick terminal
/// may be taken by one).
pub fn action_name(action: &KeyAction) -> Option<String> {
    Some(match action {
        KeyAction::Tab(9) => "Last Tab".into(),
        KeyAction::Tab(n) => format!("Tab {n}"),
        KeyAction::Settings => "Settings…".into(),
        KeyAction::PinTab => "Pin Tab".into(),
        KeyAction::CommandPalette => "Commands…".into(),
        a => ACTIONS.iter().find(|x| KeyAction::parse(x.0).as_ref() == Some(a))?.2.into(),
    })
}

/// A shortcut as menus show it: ⌃⌥⇧⌘ then the key ("⇧⌘G", "⌘}").
pub fn shortcut_text(s: &Shortcut) -> String {
    let mut out = String::new();
    // A symbol typed with Shift shows as itself ("⌘}"), as the menu shows it.
    let shifted = (s.shift && s.key.chars().count() == 1 && !s.key.chars().all(char::is_alphanumeric))
        .then(|| ferma_config::with_shift(&s.key));
    for (on, m) in [(s.ctrl, '⌃'), (s.alt, '⌥'), (s.shift && shifted.is_none(), '⇧'), (s.cmd, '⌘')] {
        if on {
            out.push(m);
        }
    }
    let key = match s.key.as_str() {
        "enter" => "↩".to_string(),
        "escape" => "⎋".to_string(),
        "tab" => "⇥".to_string(),
        "space" => "Space".to_string(),
        "backspace" => "⌫".to_string(),
        "delete" => "⌦".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        "home" => "↖".to_string(),
        "end" => "↘".to_string(),
        "pageup" => "⇞".to_string(),
        "pagedown" => "⇟".to_string(),
        k => shifted.unwrap_or_else(|| k.to_uppercase()),
    };
    out.push_str(&key);
    out
}

/// An open tab as the palette lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabItem {
    pub session: u32,
    pub title: String,
    /// The folder as the window shows it (with ~), and the status in a word.
    pub folder: String,
    pub status: String,
    /// FR-AG-1, FR-AG-12: what its agent asks, otherwise what it is doing; told before the
    /// folder, which may take all the room.
    pub asks: String,
    pub waiting: bool,
    /// FR-TAB-12: what its process tree uses; None before the first sample, and without a program.
    pub usage: Option<Usage>,
    /// FR-TAB-10: the session is in a hidden window; Enter brings it into this one.
    pub background: bool,
    /// FR-TAB-19: in the quick terminal: Enter shows it there.
    pub quick: bool,
    /// Its folder, not shortened (New Tab in Folder…).
    pub cwd: String,
    /// FR-TAB-15.
    pub pinned: bool,
    /// What follows is for the list of tabs alone (FR-TAB-12). Its mark, as in the bar.
    pub mark: (&'static str, ferma_render::Rgba),
    /// FR-TAB-18: the agent in the foreground; FR-AG-13: its model and effort, how full its
    /// context is, in percent.
    pub agent: Option<ferma_proto::Agent>,
    pub model: String,
    pub context: Option<u8>,
    /// What goes on in it.
    pub now: crate::tabbar::Now,
    pub branch: String,
    /// The tab in front of the window the list is in.
    pub here: bool,
}

impl TabItem {
    /// Where it is, when not in an ordinary window on the screen.
    pub fn place(&self) -> &'static str {
        match (self.background, self.quick) {
            (true, _) => "in background",
            (_, true) => "in quick terminal",
            _ => "",
        }
    }

    /// Its row in words: they are searched, and VoiceOver reads them. Without the times and
    /// the numbers, which change every moment: a row found by them would go at once.
    fn words(&self) -> String {
        let now: Vec<&str> = self.now.what.iter().map(|(s, _)| s.as_str()).collect();
        let now = now.join(" · ");
        let said = self.now.what.iter().any(|(s, _)| s.eq_ignore_ascii_case(&self.status));
        let status = if said { "" } else { self.status.as_str() };
        let agent = self.agent.map(|a| format!("{a:?}")).unwrap_or_default();
        let pinned = if self.pinned { "pinned" } else { "" };
        [&now, status, &self.folder, &self.branch, &agent, &self.model, pinned, self.place()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Its row as FERMA_DEBUG and the tests read it.
    pub fn told(&self) -> String {
        let now: Vec<&str> = self.now.parts().map(|(s, _)| s).collect();
        let branch = if self.branch.is_empty() { String::new() } else { format!(" ⎇ {}", self.branch) };
        let mut more = vec![self.mark.0.to_string()];
        more.extend(self.agent.map(|a| format!("{a:?}")));
        more.extend(self.pinned.then(|| "pinned".to_string()));
        more.extend((!self.place().is_empty()).then(|| self.place().to_string()));
        more.extend(self.here.then(|| "here".to_string()));
        [
            self.title.clone(),
            now.join(" · "),
            format!("{}{branch}", self.folder),
            self.model.clone(),
            self.context.map(|c| format!("{c}%")).unwrap_or_default(),
            self.usage.as_ref().map(cpu_text).unwrap_or_default(),
            self.usage.as_ref().map(|u| bytes_text(u.bytes)).unwrap_or_default(),
            more.join(" "),
        ]
        .join(" | ")
    }
}

/// What a session's process tree uses (FR-SES-8), as the list of tabs shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    /// Share of one core over the last interval (1.0: a whole core); None before a second
    /// sample.
    pub cpu: Option<f64>,
    pub bytes: u64,
}

/// "820 KB", "240 MB", "1.2 GB" (1000s, as Activity Monitor counts).
pub fn bytes_text(b: u64) -> String {
    let b = b as f64;
    if b < 1e6 {
        format!("{:.0} KB", b / 1e3)
    } else if b < 1e9 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.1} GB", b / 1e9)
    }
}

/// "12%" of a core; "…" before a second sample.
pub fn cpu_text(u: &Usage) -> String {
    match u.cpu {
        None => "…".to_string(),
        Some(c) => format!("{:.0}%", (c * 100.0).max(0.0)),
    }
}

/// What the commands are made of, gathered by the window.
#[derive(Default)]
pub struct Context<'a> {
    pub keys: &'a [(Shortcut, KeyAction)],
    /// The folder of the tab in front, with ~; empty when unknown.
    pub folder: String,
    pub title: String,
    /// The tab in front posts no notifications (FR-AG-10).
    pub muted: bool,
    /// The tab in front is pinned (FR-TAB-15).
    pub pinned: bool,
    /// The tab in front has ended, or sleeps: nothing to keep in the background (FR-TAB-10), its
    /// command to restart (FR-SES-5).
    pub ended: bool,
    /// The tab in front has a conversation to go on with (FR-AG-11).
    pub resumable: bool,
    /// The other tabs of this window (Close Other Tabs, FR-TAB-3).
    pub others: usize,
    /// FR-TAB-19: whether this is the quick terminal's window, or one beside it.
    pub home: Home,
    /// The program of the `editor` setting ("Zed", "code"); empty: no such command.
    pub editor: String,
    pub tabs: Vec<TabItem>,
}

/// The `[keys]` actions the palette offers, as the menus name them.
const ACTIONS: [(&str, Group, &str, &str, &str); 21] = [
    ("next_waiting", Group::Agents, "Next Session Waiting for Input", "", "jump wait permission"),
    ("new_tab", Group::Tabs, "New Tab", "", "open"),
    ("new_window", Group::Tabs, "New Window", "", "open"),
    ("close_tab", Group::Tabs, "Close Tab", "", "kill end"),
    ("reopen_closed_tab", Group::Tabs, "Reopen Closed Tab", "the last one closed in this window", "undo restore again"),
    ("next_tab", Group::Tabs, "Next Tab", "", "switch"),
    ("previous_tab", Group::Tabs, "Previous Tab", "", "switch"),
    (
        "quick_open",
        Group::Tabs,
        "Go to Tab…",
        "what each one does, where, its CPU and memory",
        "switch find session overview sessions list processes cpu memory resources activity monitor agents",
    ),
    ("move_tab_to_new_window", Group::Tabs, "Move Tab to New Window", "", "split"),
    ("merge_windows", Group::Tabs, "Merge All Windows", "", "join"),
    ("find", Group::Output, "Find in History", "the whole history of the tab", "search scrollback"),
    ("find_next", Group::Output, "Find Next", "", "search"),
    ("find_previous", Group::Output, "Find Previous", "", "search"),
    ("clear_history", Group::Output, "Clear Screen and History", "", "reset scrollback"),
    ("copy", Group::Output, "Copy", "", ""),
    (
        "copy_last_output",
        Group::Output,
        "Copy Last Command Output",
        "what the last command printed, or the agent's last answer",
        "clipboard result answer reply agent",
    ),
    ("paste", Group::Output, "Paste", "", ""),
    ("select_all", Group::Output, "Select All", "", ""),
    ("bigger", Group::Ferma, "Bigger", "the font of this window", "font size zoom"),
    ("smaller", Group::Ferma, "Smaller", "the font of this window", "font size zoom"),
    ("reset_font", Group::Ferma, "Actual Size", "the font size of the settings", "font zoom"),
];

/// Every command the palette knows now, in the order of an empty field's groups.
pub fn commands(ctx: &Context<'_>) -> Vec<Command> {
    let key = |name: &str| KeyAction::parse(name).expect("a known action");
    let short = |a: &KeyAction| shortcut_for(a, ctx.keys).map(|s| shortcut_text(&s)).unwrap_or_default();
    let mut out = Vec::new();
    let mut push = |act: Act, group: Group, name: &str, detail: String, aliases: &'static str, shortcut: String| {
        out.push(Command { act, group, name: name.to_string(), detail, aliases, shortcut, tab: None });
    };
    let here = if ctx.folder.is_empty() { String::new() } else { format!("claude in {}", ctx.folder) };
    push(Act::NewClaudeTab, Group::Agents, "New Claude Code Tab Here", here, "agent claude new", String::new());
    if ctx.resumable {
        push(
            Act::ContinueTab,
            Group::Agents,
            "Continue Conversation",
            "the one cut short in this tab".into(),
            "resume claude agent session again",
            String::new(),
        );
    }
    let hooks_detail = "statuses from the agent's own hooks; shows the change first";
    push(
        Act::InstallHooks,
        Group::Agents,
        "Install Agent Hooks…",
        hooks_detail.into(),
        "hooks claude setup statuses",
        String::new(),
    );
    push(Act::RenameTab, Group::Tabs, "Rename Tab", ctx.title.clone(), "title name", String::new());
    let (mute, what) = if ctx.muted {
        ("Unmute Tab", "notifications and the Dock badge again")
    } else {
        ("Mute Tab", "no notifications, not counted on the Dock")
    };
    let pin = key("pin_tab");
    let (pin_name, pin_what) = if ctx.pinned {
        ("Unpin Tab", "an ordinary tab again: its history goes when it closes")
    } else {
        ("Pin Tab", "it comes back with its history after a quit")
    };
    let s = short(&pin);
    push(Act::Key(pin), Group::Tabs, pin_name, pin_what.into(), "keep save persist restore history", s);
    push(Act::MuteTab, Group::Tabs, mute, what.into(), "silence quiet notifications do not disturb", String::new());
    push(
        Act::NewTabInFolder,
        Group::Tabs,
        "New Tab in Folder…",
        "↵ tab, ⌥↵ window, ⌘↵ Claude Code".into(),
        "open directory cd project window claude",
        String::new(),
    );
    if ctx.ended {
        push(
            Act::RestartTab,
            Group::Tabs,
            "Restart Tab Command",
            "the same command again, in the tab's folder".into(),
            "rerun again respawn run",
            String::new(),
        );
    }
    if ctx.others > 0 {
        let n = if ctx.others == 1 { "1 tab".to_string() } else { format!("{} tabs", ctx.others) };
        push(
            Act::CloseOthers,
            Group::Tabs,
            "Close Other Tabs",
            format!("{n} of this window; work asks first"),
            "close others kill rest",
            String::new(),
        );
    }
    if ctx.home == Home::BesideQuick {
        push(
            Act::MoveToQuick,
            Group::Tabs,
            "Move Tab to Quick Terminal",
            "its program goes on there".into(),
            "drop down visor quake",
            String::new(),
        );
    }
    if !ctx.ended {
        push(
            Act::KeepInBackground,
            Group::Tabs,
            "Keep Tab in Background",
            "runs on without a window; back from Go to Tab…".into(),
            "detach hide background",
            String::new(),
        );
    }
    push(
        Act::SaveHistory,
        Group::Output,
        "Save History to File…",
        "the whole history of the tab, as text".into(),
        "export scrollback log text output",
        String::new(),
    );
    for (name, group, title, detail, aliases) in ACTIONS {
        let a = key(name);
        let s = short(&a);
        push(Act::Key(a), group, title, detail.to_string(), aliases, s);
    }
    if ctx.home != Home::Quick {
        push(Act::FullScreen, Group::Ferma, "Enter Full Screen", String::new(), "zoom maximize", "⌃⌘F".into());
    }
    if ctx.home != Home::Ordinary {
        push(
            Act::QuickTerminal,
            Group::Ferma,
            "Quick Terminal",
            "shows it over any app, or hides it".into(),
            "drop down visor hotkey quake show hide",
            String::new(),
        );
    }
    if !ctx.folder.is_empty() {
        push(Act::ShowFolder, Group::Folder, "Show Folder in Finder", ctx.folder.clone(), "reveal open", String::new());
        push(Act::CopyFolder, Group::Folder, "Copy Folder Path", ctx.folder.clone(), "clipboard", String::new());
        if !ctx.editor.is_empty() {
            let detail = format!("{} in {}", ctx.folder, ctx.editor);
            push(Act::OpenFolderInEditor, Group::Folder, "Open Folder in Editor", detail, "code", String::new());
        }
    }
    let settings = key("settings");
    let s = short(&settings);
    push(Act::Key(settings), Group::Ferma, "Settings…", String::new(), "preferences config", s);
    let panes: Vec<&str> = PANES.iter().map(|p| p.0).collect();
    push(Act::SettingsPanes, Group::Ferma, "Settings: …", panes.join(", "), "", String::new());
    for (i, (pane, detail, aliases)) in PANES.iter().enumerate() {
        let name = format!("Settings: {pane}");
        push(Act::SettingsPane(i), Group::Ferma, &name, detail.to_string(), aliases, String::new());
    }
    push(
        Act::CheckUpdates,
        Group::Ferma,
        "Check for Updates…",
        "a newer release of Ferma, now".into(),
        "upgrade version new release",
        String::new(),
    );
    // Each group together, in the groups' order (an empty field shows a title per run).
    out.sort_by_key(|c| c.group);
    out.extend(tab_commands(&ctx.tabs, false));
    out
}

/// The rows of the open tabs: those waiting first, then the others as the windows have them.
/// `full`: for the list of tabs, whose rows tell all of a tab (FR-TAB-12); among the commands a
/// tab has a line: what its agent asks or does, its folder, its status.
pub fn tab_commands(tabs: &[TabItem], full: bool) -> Vec<Command> {
    let mut tabs = tabs.to_vec();
    tabs.sort_by_key(|t| !t.waiting);
    tabs.into_iter()
        .map(|t| {
            let detail = if full {
                t.words()
            } else {
                let status = if t.asks.is_empty() { t.status.as_str() } else { "" };
                let pinned = if t.pinned { "pinned" } else { "" };
                // The folder always, an unknown one too: the rows keep their form.
                let folder = std::iter::once(t.folder.as_str());
                let asks = std::iter::once(t.asks.as_str()).filter(|s| !s.is_empty());
                let rest = [status, pinned, t.place()].into_iter().filter(|s| !s.is_empty());
                asks.chain(folder).chain(rest).collect::<Vec<_>>().join(" · ")
            };
            Command {
                act: Act::Tab(t.session),
                group: Group::Open,
                name: t.title.clone(),
                detail,
                aliases: "tab",
                shortcut: String::new(),
                tab: full.then(|| Box::new(t)),
            }
        })
        .collect()
}

/// Shown in an empty field: no shortcut of its own (the keyboard has the rest), not a pane
/// (one row stands for them), and every open tab.
fn in_empty(c: &Command) -> bool {
    c.group == Group::Open || (c.shortcut.is_empty() && !matches!(c.act, Act::SettingsPane(_)))
}

/// A character in lower case, one for one: a lower case of several characters ("İ") keeps
/// its first, so that positions in the lowered text are positions in the text.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Characters of `hay` where `needle` (lowered by [`lower`]) starts, case ignored; None
/// when absent.
fn find_chars(hay: &str, needle: &[char]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let hay: Vec<char> = hay.chars().map(lower).collect();
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The rank of a command found by its detail or aliases alone, the last.
const BY_DETAIL: u8 = 7;

/// How well `c` answers `words` (lower case); lower is better, None: not at all. The name
/// counts first: its start, then the start of a word in it, then anywhere; then the detail
/// and the aliases. Every word must be somewhere.
/// `by_path`: the folders of New Tab in Folder… are found by their path, not by what the
/// detail says of them ("Home Folder" is no match for "old").
fn score(c: &Command, words: &[Vec<char>], by_path: bool) -> Option<(u8, Option<(usize, usize)>)> {
    let hay =
        if by_path { format!("{} {}", c.name, c.aliases) } else { format!("{} {} {}", c.name, c.detail, c.aliases) };
    if !words.iter().all(|w| find_chars(&hay, w).is_some()) {
        return None;
    }
    let first = &words[0];
    let whole: Vec<char> = words
        .iter()
        .enumerate()
        .flat_map(|(i, w)| {
            let sep = if i == 0 { None } else { Some(' ') };
            sep.into_iter().chain(w.iter().copied())
        })
        .collect();
    let name: Vec<char> = c.name.chars().collect();
    // Where a piece starts in the name: its start, the start of a word in it, anywhere.
    let place = |at: usize| match at.checked_sub(1).and_then(|i| name.get(i)) {
        None => 0,
        Some(c) if !c.is_alphanumeric() => 1,
        Some(_) => 2,
    };
    // The name that is the whole query first ("new tab": New Tab before New Tab in Folder…),
    // then the whole query in the name before its first word alone, before the detail.
    let (rank, lit) = if let Some(at) = find_chars(&c.name, &whole) {
        let all = at == 0 && name.len() - usize::from(name.last() == Some(&'…')) == whole.len();
        (if all { 0 } else { 1 + place(at) }, Some((at, at + whole.len())))
    } else if let Some(at) = find_chars(&c.name, first) {
        (4 + place(at), Some((at, at + first.len())))
    } else {
        (BY_DETAIL, None)
    };
    Some((rank, lit))
}

/// The rows for `query`: an empty field shows the recent commands, then the groups, then
/// the open tabs; a query shows the commands it finds best first, then the tabs it finds.
pub fn rows(commands: &[Command], query: &str, mode: Mode, recent: &[Act]) -> Vec<Row> {
    rows_with(commands, query, mode, recent, &[])
}

/// The same, with the tabs `found` before by this query, whatever they do now.
fn rows_with(commands: &[Command], query: &str, mode: Mode, recent: &[Act], found: &[Act]) -> Vec<Row> {
    let before = found;
    let words: Vec<Vec<char>> = query.split_whitespace().map(|w| w.chars().map(lower).collect()).collect();
    let tabs_only = mode == Mode::Tabs;
    let mut out = Vec::new();
    if words.is_empty() {
        let mut taken = vec![false; commands.len()];
        if mode == Mode::Commands {
            let mut first = true;
            for act in recent {
                let Some(i) = commands.iter().position(|c| c.act == *act && in_empty(c) && c.group != Group::Open)
                else {
                    continue;
                };
                if std::mem::take(&mut first) {
                    out.push(Row::Header(Group::Recent));
                }
                taken[i] = true;
                out.push(Row::Item { index: i, matched: None });
            }
        }
        let mut last = None;
        for (i, c) in commands.iter().enumerate() {
            if taken[i] || !in_empty(c) || (tabs_only && c.group != Group::Open) {
                continue;
            }
            if last != Some(c.group) && !tabs_only {
                out.push(Row::Header(c.group));
                last = Some(c.group);
            }
            out.push(Row::Item { index: i, matched: None });
        }
        return out;
    }
    // How well, which command, the part of its name lit.
    type Found = (u8, usize, Option<(usize, usize)>);
    let mut found: Vec<Found> = commands
        .iter()
        .enumerate()
        .filter(|(_, c)| c.act != Act::SettingsPanes && (!tabs_only || c.group == Group::Open))
        .filter_map(|(i, c)| {
            // Not found by its name, as one found by what it did: its place stays too.
            let kept = || before.contains(&c.act).then_some((BY_DETAIL, None));
            score(c, &words, mode == Mode::Folders).or_else(kept).map(|(r, lit)| (r, i, lit))
        })
        .collect();
    found.sort_by_key(|&(r, i, _)| (commands[i].group == Group::Open, r, i));
    let mut header = false;
    for (_, i, lit) in found {
        if commands[i].group == Group::Open && !header && !tabs_only {
            out.push(Row::Header(Group::Open));
            header = true;
        }
        out.push(Row::Item { index: i, matched: lit });
    }
    out
}

/// The palette of a window: its commands, its query and the chosen row.
#[derive(Clone, Debug)]
pub struct Palette {
    pub mode: Mode,
    pub commands: Vec<Command>,
    pub query: String,
    pub rows: Vec<Row>,
    /// The chosen row (an index into `rows`, always an item when there is one).
    pub sel: usize,
    /// The first row shown: the list scrolls to keep `sel` in sight.
    pub top: usize,
    /// Rows shown at most (as many as the window has room for); more scroll.
    pub visible: usize,
    /// The user chose a row or typed: tabs that come later keep that choice.
    moved: bool,
    recent: Vec<Act>,
    /// The open tabs as last given, so that a change of list shows them its way.
    tabs: Vec<TabItem>,
    /// Where ⌫ in an empty field goes back to (the list came from the commands).
    back: Option<Mode>,
    /// The commands a step replaced, for ⌫ to bring back.
    stash: Option<Vec<Command>>,
}

/// Rows a picture shows at most in a window with room for them; more scroll.
pub const VISIBLE: usize = 16;

impl Palette {
    pub fn new(mode: Mode, commands: Vec<Command>, recent: Vec<Act>) -> Palette {
        let mut p = Palette {
            mode,
            commands,
            query: String::new(),
            rows: Vec::new(),
            sel: 0,
            top: 0,
            visible: VISIBLE,
            moved: false,
            recent,
            tabs: Vec::new(),
            back: None,
            stash: None,
        };
        p.refilter();
        p
    }

    /// FR-TAB-12: the list of tabs in place of the commands; ⌫ in an empty field comes back.
    pub fn open_tabs(&mut self) {
        self.back = Some(self.mode);
        self.mode = Mode::Tabs;
        self.query.clear();
        self.moved = false;
        self.relist();
    }

    /// The open tabs as last given.
    pub fn tabs(&self) -> &[TabItem] {
        &self.tabs
    }

    /// New Tab in Folder…: the folders in place of the commands; ⌫ in an empty field comes back.
    pub fn open_folders(&mut self, folders: Vec<Command>) {
        self.back = Some(self.mode);
        self.mode = Mode::Folders;
        self.stash = Some(std::mem::replace(&mut self.commands, folders));
        self.query.clear();
        self.moved = false;
        self.refilter();
    }

    /// The folders found (they are looked at off the main thread): the query stays, and a row
    /// the user chose stays chosen when it is still there.
    pub fn set_folders(&mut self, folders: Vec<Command>) {
        if self.mode != Mode::Folders {
            return;
        }
        let chosen = self.selected().map(|c| c.act.clone()).filter(|_| self.moved);
        self.commands = folders;
        self.rows = rows(&self.commands, &self.query, self.mode, &self.recent);
        let first = self.rows.iter().position(|r| matches!(r, Row::Item { .. })).unwrap_or(0);
        self.sel = chosen
            .and_then(|a| {
                self.rows.iter().position(|r| matches!(r, Row::Item { index, .. } if self.commands[*index].act == a))
            })
            .unwrap_or(first);
        self.keep_in_sight();
    }

    /// The left of the panel's footer ([`footer`]); over the tabs that came from the commands, how
    /// to get back to them.
    pub fn footer(&self, commands: &str) -> String {
        if self.mode == Mode::Tabs && self.back.is_some() {
            return "↑↓ select    ↵ go to    ⌫ back    esc close".into();
        }
        footer(self.mode, self.query.is_empty(), commands)
    }

    /// ⌫ in an empty field: the list this one came from; false when there is none.
    pub fn go_back(&mut self) -> bool {
        let Some(mode) = self.back.take() else { return false };
        if let Some(commands) = self.stash.take() {
            self.commands = commands;
        }
        self.mode = mode;
        self.query.clear();
        self.moved = false;
        self.relist();
        true
    }

    /// The tab rows again, the way the mode shows them; the first item chosen.
    fn relist(&mut self) {
        self.commands.retain(|c| c.group != Group::Open);
        self.commands.extend(tab_commands(&self.tabs, self.mode == Mode::Tabs));
        self.refilter();
    }

    fn refilter(&mut self) {
        self.rows = rows(&self.commands, &self.query, self.mode, &self.recent);
        self.sel = self.rows.iter().position(|r| matches!(r, Row::Item { .. })).unwrap_or(0);
        self.top = 0;
        self.keep_in_sight();
    }

    /// The open tabs again (those of the other windows come a moment after the palette opens):
    /// a row the user chose stays chosen when it is still there; otherwise the first row is.
    pub fn set_tabs(&mut self, tabs: &[TabItem]) {
        self.put_tabs(tabs, self.moved, &[]);
    }

    /// FR-TAB-12: news of the tabs in an open list: the chosen row stays, whoever chose it —
    /// Enter goes where it was a moment ago. So do the rows the query found, by what their tabs did
    /// then: they go with the next letter, or when their tabs do.
    pub fn renew_tabs(&mut self, tabs: &[TabItem]) {
        let act = |r: &Row| match r {
            Row::Item { index, .. } => self.commands.get(*index).map(|c| c.act.clone()),
            Row::Header(_) => None,
        };
        let found: Vec<Act> = self.rows.iter().filter_map(act).collect();
        self.put_tabs(tabs, true, &found);
    }

    fn put_tabs(&mut self, tabs: &[TabItem], keep: bool, found: &[Act]) {
        // The folders are a list of their own: the tabs are kept for the way back.
        if self.mode == Mode::Folders {
            self.tabs = tabs.to_vec();
            return;
        }
        let chosen = self.selected().map(|c| c.act.clone()).filter(|_| keep);
        self.tabs = tabs.to_vec();
        self.commands.retain(|c| c.group != Group::Open);
        self.commands.extend(tab_commands(tabs, self.mode == Mode::Tabs));
        self.rows = rows_with(&self.commands, &self.query, self.mode, &self.recent, found);
        let at = |act: &Act| {
            self.rows.iter().position(|r| matches!(r, Row::Item { index, .. } if self.commands[*index].act == *act))
        };
        let first = self.rows.iter().position(|r| matches!(r, Row::Item { .. })).unwrap_or(0);
        self.sel = chosen.as_ref().and_then(at).unwrap_or(first);
        self.keep_in_sight();
    }

    pub fn set_query(&mut self, query: String) {
        if query != self.query {
            self.query = query;
            self.moved = true;
            self.refilter();
        }
    }

    /// The chosen command.
    pub fn selected(&self) -> Option<&Command> {
        match self.rows.get(self.sel)? {
            Row::Item { index, .. } => self.commands.get(*index),
            Row::Header(_) => None,
        }
    }

    /// ↑ (-1) and ↓ (+1): the next item, over the groups' titles; at an end it stays.
    pub fn step(&mut self, by: i32) {
        let mut i = self.sel as i64;
        loop {
            i += i64::from(by.signum());
            if i < 0 || i >= self.rows.len() as i64 {
                return;
            }
            if matches!(self.rows[i as usize], Row::Item { .. }) {
                self.moved = true;
                self.sel = i as usize;
                self.keep_in_sight();
                return;
            }
        }
    }

    /// A row chosen by the pointer (an index into `rows`); a title is not chosen.
    pub fn choose(&mut self, row: usize) -> bool {
        if matches!(self.rows.get(row), Some(Row::Item { .. })) {
            self.moved = true;
            self.sel = row;
            self.keep_in_sight();
            true
        } else {
            false
        }
    }

    fn keep_in_sight(&mut self) {
        if self.sel < self.top {
            // A group's title above the first item of the list stays in sight.
            self.top =
                if self.sel > 0 && matches!(self.rows[self.sel - 1], Row::Header(_)) { self.sel - 1 } else { self.sel };
        } else if self.sel >= self.top + self.visible {
            self.top = self.sel + 1 - self.visible;
        }
    }

    /// As many rows as the window has room for (at least 3, of the higher ones of tabs 2; at most
    /// [`VISIBLE`]).
    pub fn set_visible(&mut self, rows: usize) {
        self.visible = rows.clamp(if self.mode == Mode::Tabs { 2 } else { 3 }, VISIBLE);
        self.keep_in_sight();
    }

    /// The rows shown now.
    pub fn shown(&self) -> std::ops::Range<usize> {
        self.top..(self.top + self.visible).min(self.rows.len())
    }

    /// Tab: the chosen command's name into the field (Settings: … opens into its panes).
    pub fn complete(&mut self) {
        let Some(c) = self.selected() else { return };
        let text = if c.act == Act::SettingsPanes { "settings ".to_string() } else { c.name.clone() };
        self.set_query(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(keys: &[(Shortcut, KeyAction)]) -> Context<'_> {
        Context {
            resumable: false,
            keys,
            folder: "~/ferma".into(),
            title: "ferma".into(),
            muted: false,
            pinned: false,
            ended: false,
            others: 0,
            home: Home::Ordinary,
            editor: "Zed".into(),
            tabs: vec![
                TabItem {
                    session: 1,
                    title: "tests".into(),
                    folder: "~/ferma".into(),
                    status: "done".into(),
                    asks: String::new(),
                    waiting: false,
                    ..Default::default()
                },
                TabItem {
                    session: 2,
                    title: "api agent".into(),
                    folder: "~/api".into(),
                    status: "waits".into(),
                    asks: String::new(),
                    waiting: true,
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn new_tab_in_folder_lists_the_folders_and_comes_back() {
        // FR-WIN-7: the folders of open tabs once each with their count, the recent ones not
        // open, home and Choose in Finder…; typing filters by path; ⌫ in the empty field goes
        // back to the commands as they were.
        let mut c = ctx(&[]);
        c.tabs[0].cwd = "/Users/me/ferma".into();
        c.tabs[1].cwd = "/Users/me/api".into();
        let mut third = c.tabs[0].clone();
        third.session = 3;
        c.tabs.push(third);
        let mut p = Palette::new(Mode::Commands, commands(&c), Vec::new());
        p.set_tabs(&c.tabs);
        let before = p.commands.clone();
        let recent = vec!["/Users/me/api".to_string(), "/tmp/old".to_string(), "/private/Users/me".to_string()];
        p.open_folders(folder_commands(p.tabs(), &recent, &["/Users/me", "/private/Users/me"]));
        assert_eq!(p.mode, Mode::Folders);
        assert_eq!(
            names(&p.commands, &p.rows),
            [
                "# Folders of open tabs",
                "~/ferma",
                "~/api",
                "# Recent folders",
                "/tmp/old",
                "# Other",
                "~",
                "Choose in Finder…"
            ]
        );
        assert_eq!(p.commands[0].detail, "2 tabs");
        assert_eq!(p.commands[1].detail, "1 tab");
        assert_eq!(p.selected().unwrap().act, Act::Folder("/Users/me/ferma".into()));
        p.set_query("home".into());
        assert_eq!(names(&p.commands, &p.rows), ["~"], "review: home finds it");
        p.set_query("old".into());
        assert_eq!(names(&p.commands, &p.rows), ["/tmp/old"]);
        // Tabs that come meanwhile do not mix into the folders.
        p.set_tabs(&c.tabs);
        assert_eq!(names(&p.commands, &p.rows), ["/tmp/old"]);
        p.set_query(String::new());
        assert!(p.go_back());
        assert_eq!(p.mode, Mode::Commands);
        assert_eq!(p.commands, before);
        assert!(!p.go_back());
        // Review: a tab at home: ~ once, among the open ones.
        let mut at_home = c.tabs.clone();
        at_home[0].cwd = "/private/Users/me".into();
        let n: Vec<String> =
            folder_commands(&at_home, &[], &["/Users/me", "/private/Users/me"]).into_iter().map(|c| c.name).collect();
        assert_eq!(n.iter().filter(|x| *x == "~").count(), 1, "{n:?}");
    }

    #[test]
    fn recent_folders_keep_to_their_budget() {
        // FR-WIN-7: newest first; a tab's folder again moves nothing, one chosen moves first;
        // at most 16 and 4 KB of paths.
        let mut r = Vec::new();
        remember_folder(&mut r, "/a", false);
        remember_folder(&mut r, "/b", false);
        remember_folder(&mut r, "/a", false);
        assert_eq!(r, ["/b", "/a"]);
        remember_folder(&mut r, "/a", true);
        assert_eq!(r, ["/a", "/b"]);
        remember_folder(&mut r, "", false);
        for i in 0..40 {
            remember_folder(&mut r, &format!("/f{i}"), false);
        }
        assert_eq!(r.len(), RECENT_FOLDERS);
        assert_eq!(r[0], "/f39");
        let long = format!("/{}", "x".repeat(1500));
        for i in 0..4 {
            remember_folder(&mut r, &format!("{long}{i}"), false);
        }
        assert!(r.iter().map(String::len).sum::<usize>() <= RECENT_FOLDER_BYTES, "{}", r.len());
        assert!(r[0].ends_with('3'));
        remember_folder(&mut r, &"y".repeat(5000), false);
        assert!(!r.iter().any(|p| p.starts_with('y')), "a path over the budget is not kept");
        remember_folder(&mut r, "/never-seen", true);
        assert!(!r.iter().any(|p| p == "/never-seen"), "chosen but not seen: not yet");
        assert_eq!(tilde("/Users/me/x", &["/Users/me"]), "~/x");
        assert_eq!(tilde("/Users/me", &["/Users/me"]), "~");
        assert_eq!(tilde("/Users/meow", &["/Users/me"]), "/Users/meow");
        assert_eq!(tilde("/private/var/h/x", &["/var/h", "/private/var/h"]), "~/x", "HOME through a link");
    }

    #[test]
    fn each_group_shows_once_in_an_empty_field() {
        // Review: a command pushed out of its group's run gave a second "# Tabs".
        let cs = commands(&ctx(&[]));
        let n = names(&cs, &rows(&cs, "", Mode::Commands, &[]));
        let titles: Vec<&String> = n.iter().filter(|x| x.starts_with("# ")).collect();
        let mut once = titles.clone();
        once.sort();
        once.dedup();
        assert_eq!(titles.len(), once.len(), "{n:?}");
        assert!(n.contains(&"Save History to File…".to_string()));
    }

    #[test]
    fn reopen_closed_tab_is_found_with_its_shortcut() {
        // FR-TAB-3: ⇧⌘T, found by typing, not in an empty field (the keyboard has it).
        let cs = commands(&ctx(&[]));
        let r = cs.iter().find(|c| c.name == "Reopen Closed Tab").unwrap();
        assert_eq!(r.shortcut, "⇧⌘T");
        assert_eq!(names(&cs, &rows(&cs, "reopen", Mode::Commands, &[]))[0], "Reopen Closed Tab");
        assert!(!names(&cs, &rows(&cs, "", Mode::Commands, &[])).contains(&"Reopen Closed Tab".to_string()));
        // FR-HIS-8: ⇧⌘C the same way.
        let c = cs.iter().find(|c| c.name == "Copy Last Command Output").unwrap();
        assert_eq!(c.shortcut, "⇧⌘C");
        assert_eq!(names(&cs, &rows(&cs, "last output", Mode::Commands, &[]))[0], "Copy Last Command Output");
    }

    #[test]
    fn the_tabs_say_how_to_get_to_the_commands() {
        // FR-WIN-7: Cmd+P's footer names the shortcut of the commands as [keys] has it now.
        let now = commands_hint(&[]);
        assert_eq!(now, "⌘/");
        assert_eq!(footer(Mode::Tabs, true, &now), "↑↓ select    ↵ go to    ⌘/ commands    esc close");
        let moved = [(Shortcut::parse("cmd+shift+p").unwrap(), KeyAction::CommandPalette)];
        assert!(footer(Mode::Tabs, true, &commands_hint(&moved)).contains("⇧⌘P commands"));
        // Review: a shortcut without Cmd goes into the field with the panel open: not named.
        let alt = [(Shortcut::parse("alt+/").unwrap(), KeyAction::CommandPalette)];
        assert_eq!(commands_hint(&alt), "");
        let none = [(Shortcut::parse("cmd+/").unwrap(), KeyAction::Nothing)];
        assert_eq!(commands_hint(&none), "", "cmd+/ bound to none");
        assert_eq!(footer(Mode::Tabs, true, ""), "↑↓ select    ↵ go to    esc close", "no shortcut, no hint");
        assert!(!footer(Mode::Commands, false, "⌘/").contains("commands"), "only over the tabs");
    }

    #[test]
    fn the_first_start_names_the_shortcuts_as_they_are() {
        // FR-WIN-9.
        assert_eq!(welcome(&[]), "Welcome to Ferma: ⌘T new tab · ⌘J next waiting · ⌘/ all commands · ⌘, settings");
        let keys = [
            (Shortcut::parse("cmd+shift+p").unwrap(), KeyAction::CommandPalette),
            (Shortcut::parse("cmd+j").unwrap(), KeyAction::Nothing),
        ];
        let w = welcome(&keys);
        assert!(w.contains("⇧⌘P all commands"), "{w}");
        assert!(!w.contains("waiting"), "an unbound one is left out: {w}");
        assert!(welcome(&[]).chars().count() < 80, "short enough for a narrow card");
    }

    #[test]
    fn the_name_that_is_the_query_comes_first() {
        // "new tab": New Tab before New Tab in Folder….
        let cs = commands(&ctx(&[]));
        let n = names(&cs, &rows(&cs, "new tab", Mode::Commands, &[]));
        assert_eq!(&n[..2], ["New Tab", "New Tab in Folder…"], "{n:?}");
        let n = names(&cs, &rows(&cs, "new tab in folder", Mode::Commands, &[]));
        assert_eq!(n[0], "New Tab in Folder…");
    }

    #[test]
    fn keep_in_background_and_what_is_there() {
        // FR-TAB-10: the command for a tab that runs, none for one that ended; a session of a
        // hidden window is marked so in the list of tabs.
        let mut c = ctx(&[]);
        c.tabs[1].background = true;
        let cs = commands(&c);
        assert!(cs.iter().any(|c| c.act == Act::KeepInBackground && c.group == Group::Tabs));
        let api = cs.iter().find(|c| c.act == Act::Tab(2)).unwrap();
        assert_eq!(api.detail, "~/api · waits · in background");
        let tests = cs.iter().find(|c| c.act == Act::Tab(1)).unwrap();
        assert_eq!(tests.detail, "~/ferma · done");
        assert!(!cs.iter().any(|c| c.act == Act::RestartTab), "FR-SES-5: not for a tab that runs");
        // FR-AG-11: only with a conversation that was cut short.
        assert!(!cs.iter().any(|c| c.act == Act::ContinueTab));
        c.resumable = true;
        assert!(commands(&c).iter().any(|c| c.act == Act::ContinueTab && c.group == Group::Agents));
        c.ended = true;
        assert!(!commands(&c).iter().any(|c| c.act == Act::KeepInBackground));
        assert!(commands(&c).iter().any(|c| c.act == Act::RestartTab && c.group == Group::Tabs));
        // FR-TAB-3: Close Other Tabs when the window has others.
        assert!(!commands(&c).iter().any(|c| c.act == Act::CloseOthers));
        c.others = 2;
        let close = commands(&c).into_iter().find(|c| c.act == Act::CloseOthers).unwrap();
        assert_eq!(close.detail, "2 tabs of this window; work asks first");
    }

    #[test]
    fn numbers_of_the_tabs_read_short() {
        // FR-TAB-12.
        assert_eq!(bytes_text(820_000), "820 KB");
        assert_eq!(bytes_text(240_400_000), "240 MB");
        assert_eq!(bytes_text(1_250_000_000), "1.2 GB");
        let u = Usage { cpu: None, bytes: 240_000_000 };
        assert_eq!(cpu_text(&u), "…");
        assert_eq!(cpu_text(&Usage { cpu: Some(0.124), ..u }), "12%");
        assert_eq!(cpu_text(&Usage { cpu: Some(2.0), ..u }), "200%", "two cores");
    }

    #[test]
    fn go_to_tab_among_the_commands_turns_them_into_the_tabs_and_comes_back() {
        // FR-TAB-12: one list of tabs, under the words of the overview it was; waiting on top, each
        // with all of it; ⌫ in an empty field goes back to the commands.
        let c = ctx(&[]);
        let mut p = Palette::new(Mode::Commands, commands(&c), Vec::new());
        let mut tabs = c.tabs.clone();
        tabs[0].usage = Some(Usage { cpu: Some(0.5), bytes: 2_000_000 });
        tabs[1].usage = Some(Usage { cpu: None, bytes: 300_000_000 });
        p.set_tabs(&tabs);
        for q in ["go to tab", "overview", "session overview", "memory"] {
            p.set_query(q.into());
            assert_eq!(p.selected().unwrap().act, Act::Key(KeyAction::QuickOpen), "{q}");
        }
        p.set_query(String::new());
        let told = |p: &Palette| -> Vec<String> {
            p.rows
                .iter()
                .filter_map(|r| match r {
                    Row::Item { index, .. } => p.commands[*index].tab.as_ref().map(|t| t.told()),
                    Row::Header(_) => None,
                })
                .collect()
        };
        assert!(told(&p).is_empty(), "among the commands a tab has a line");
        p.open_tabs();
        assert_eq!(p.mode, Mode::Tabs);
        assert!(p.footer("⌘/").contains("⌫ back"));
        assert!(Palette::new(Mode::Tabs, Vec::new(), Vec::new()).footer("⌘/").contains("⌘/ commands"));
        assert_eq!(
            told(&p),
            ["api agent |  | ~/api |  |  | … | 300 MB | ", "tests |  | ~/ferma |  |  | 50% | 2 MB | "],
            "the one that waits first"
        );
        // The next sample: the chosen tab stays so, whoever chose it (the first row was not
        // touched): Enter goes where it was a moment ago.
        tabs[0].waiting = true;
        tabs[1].waiting = false;
        p.renew_tabs(&tabs);
        assert_eq!(names(&p.commands, &p.rows), ["tests", "api agent"]);
        assert_eq!(p.selected().unwrap().name, "api agent", "still chosen");
        // One that ended leaves the choice to the first.
        p.renew_tabs(&tabs[..1]);
        assert_eq!(p.selected().unwrap().name, "tests");
        p.renew_tabs(&tabs);
        p.set_query("api".into());
        assert_eq!(told(&p).len(), 1);
        p.set_query(String::new());
        assert!(p.go_back());
        assert_eq!(p.mode, Mode::Commands);
        assert!(told(&p).is_empty(), "no numbers again");
        assert!(!p.go_back(), "nowhere further back");
    }

    #[test]
    fn what_a_query_found_stays_while_its_tabs_go_on() {
        // Review: found by what its agent did, a tab went with the next sample, two seconds later;
        // another became the chosen one, and Enter went there.
        use crate::tabbar::{Level, Now};
        let does = |session, what: &str| TabItem {
            session,
            title: format!("t{session}"),
            now: Now { what: vec![(what.into(), Level::Calm)], ..Default::default() },
            ..Default::default()
        };
        let mut p = Palette::new(Mode::Tabs, Vec::new(), Vec::new());
        p.set_tabs(&[does(1, "cargo test"), does(2, "npm run dev"), does(3, "cargo build")]);
        p.set_query("cargo".into());
        assert_eq!(names(&p.commands, &p.rows), ["t1", "t3"]);
        let next = [does(1, "Reading app.rs"), does(2, "cargo fmt"), does(3, "cargo build")];
        p.renew_tabs(&next);
        assert_eq!(names(&p.commands, &p.rows), ["t1", "t2", "t3"], "in their places, and one found now");
        assert_eq!(p.selected().unwrap().name, "t1", "still chosen");
        p.renew_tabs(&next);
        assert_eq!(names(&p.commands, &p.rows), ["t1", "t2", "t3"], "at every sample");
        p.renew_tabs(&next[1..]);
        assert_eq!(names(&p.commands, &p.rows), ["t2", "t3"], "a tab closed goes");
        p.renew_tabs(&next);
        p.set_query("cargo ".into());
        assert_eq!(names(&p.commands, &p.rows), ["t2", "t3"], "the next letter looks at what they do now");
    }

    #[test]
    fn a_tab_is_found_by_all_its_row_tells() {
        // FR-TAB-12: by its folder, branch, command, model, agent and place, not by times and
        // shares, which change under the query.
        use crate::tabbar::{Level, Now};
        let t = TabItem {
            session: 1,
            title: "api".into(),
            folder: "~/work/service".into(),
            status: "working".into(),
            mark: ("●", Default::default()),
            agent: Some(ferma_proto::Agent::Claude),
            model: "Opus 5.5 · xhigh".into(),
            context: Some(93),
            now: Now {
                what: vec![("cargo test".into(), Level::Calm), ("exit 3".into(), Level::Bad)],
                progress: Some(("64%".into(), Level::Calm)),
                time: "2 min".into(),
            },
            branch: "fix-limits".into(),
            pinned: true,
            background: true,
            here: true,
            usage: Some(Usage { cpu: Some(1.0), bytes: 5_000_000 }),
            ..Default::default()
        };
        assert_eq!(
            t.told(),
            "api | cargo test · exit 3 · 64% · 2 min | ~/work/service ⎇ fix-limits | Opus 5.5 · xhigh | 93% | 100% | 5 MB | \
             ● Claude pinned in background here"
        );
        let other = TabItem { session: 2, title: "web".into(), folder: "~/web".into(), ..Default::default() };
        let cs = tab_commands(&[t.clone(), other], true);
        for q in ["API", "service", "fix-lim", "cargo", "exit", "opus", "claude", "working", "pinned", "background"] {
            assert_eq!(names(&cs, &rows(&cs, q, Mode::Tabs, &[])), ["api"], "{q}");
        }
        for q in ["93%", "64%", "5 MB", "2 min"] {
            assert!(rows(&cs, q, Mode::Tabs, &[]).is_empty(), "{q}");
        }
        // What goes on is not said twice where the status is the same words.
        let now = Now { what: vec![("Needs your answer".into(), Level::Warn)], ..Default::default() };
        let asks = TabItem { now, status: "needs your answer".into(), ..t };
        assert!(!asks.words().contains("needs your answer"), "{}", asks.words());
        let what = vec![("Ended".into(), Level::Calm), ("exit 9".into(), Level::Bad)];
        let ended = TabItem { now: Now { what, ..Default::default() }, status: "ended".into(), ..asks };
        assert!(ended.words().starts_with("Ended · exit 9 · ~/work"), "{}", ended.words());
    }

    fn names(cs: &[Command], rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Header(g) => format!("# {}", g.title()),
                Row::Item { index, .. } => cs[*index].name.clone(),
            })
            .collect()
    }

    #[test]
    fn an_empty_field_leaves_out_what_the_keyboard_has() {
        // FR-WIN-7: commands without a shortcut, one row for the settings, the open tabs.
        let cs = commands(&ctx(&[]));
        let r = rows(&cs, "", Mode::Commands, &[]);
        assert_eq!(
            names(&cs, &r),
            [
                "# Agents",
                "New Claude Code Tab Here",
                "Install Agent Hooks…",
                "# Tabs",
                "Rename Tab",
                "Mute Tab",
                "New Tab in Folder…",
                "Keep Tab in Background",
                "Move Tab to New Window",
                "Merge All Windows",
                "# Output",
                "Save History to File…",
                "# Folder",
                "Show Folder in Finder",
                "Copy Folder Path",
                "Open Folder in Editor",
                "# Ferma",
                "Settings: …",
                "Check for Updates…",
                "# Open tabs",
                "api agent",
                "tests",
            ]
        );
    }

    #[test]
    fn pin_or_unpin_by_the_tab_in_front() {
        // FR-TAB-15: found by what it is for, with its shortcut; each command keeps its own words.
        let mut c = ctx(&[]);
        let cs = commands(&c);
        let pin = cs.iter().find(|x| x.name == "Pin Tab").unwrap();
        assert_eq!((pin.shortcut.as_str(), &pin.act), ("⌃⌘P", &Act::Key(KeyAction::PinTab)));
        assert!(cs.iter().any(|x| x.name == "Mute Tab" && x.detail.contains("notifications")));
        assert!(names(&cs, &rows(&cs, "keep", Mode::Commands, &[])).contains(&"Pin Tab".to_string()));
        c.pinned = true;
        let cs = commands(&c);
        assert!(cs.iter().any(|x| x.name == "Unpin Tab") && !cs.iter().any(|x| x.name == "Pin Tab"));
    }

    #[test]
    fn mute_or_unmute_by_the_tab_in_front() {
        // FR-AG-10.
        let mut c = ctx(&[]);
        assert!(commands(&c).iter().any(|x| x.act == Act::MuteTab && x.name == "Mute Tab"));
        c.muted = true;
        let cs = commands(&c);
        assert!(cs.iter().any(|x| x.act == Act::MuteTab && x.name == "Unmute Tab"));
        assert_eq!(names(&cs, &rows(&cs, "quiet", Mode::Commands, &[])), ["Unmute Tab"]);
    }

    #[test]
    fn the_rule_follows_the_keys_in_force() {
        // A shortcut unbound brings its command back to the empty field, one bound takes it out.
        let keys = vec![
            (Shortcut::parse("cmd+k").unwrap(), KeyAction::Nothing),
            (Shortcut::parse("cmd+shift+r").unwrap(), KeyAction::MergeWindows),
        ];
        let cs = commands(&ctx(&keys));
        let n = names(&cs, &rows(&cs, "", Mode::Commands, &[]));
        assert!(n.contains(&"Clear Screen and History".to_string()), "{n:?}");
        assert!(!n.contains(&"Merge All Windows".to_string()), "{n:?}");
        let merge = cs.iter().find(|c| c.name == "Merge All Windows").unwrap();
        assert_eq!(merge.shortcut, "⇧⌘R");
    }

    #[test]
    fn typing_finds_commands_with_a_shortcut_too() {
        let cs = commands(&ctx(&[]));
        let r = rows(&cs, "new tab", Mode::Commands, &[]);
        let n = names(&cs, &r);
        assert_eq!(n[0], "New Tab", "{n:?}");
        assert_eq!(cs.iter().find(|c| c.name == "New Tab").unwrap().shortcut, "⌘T");
        assert_eq!(
            r[0],
            Row::Item { index: cs.iter().position(|c| c.name == "New Tab").unwrap(), matched: Some((0, 7)) }
        );
        // The settings open into their panes; "theme" finds Appearance.
        let n = names(&cs, &rows(&cs, "settings", Mode::Commands, &[]));
        assert_eq!(n.iter().filter(|x| x.starts_with("Settings: ")).count(), 6, "{n:?}");
        assert!(!n.contains(&"Settings: …".to_string()));
        assert!(n.contains(&"Settings…".to_string()));
        assert_eq!(names(&cs, &rows(&cs, "theme", Mode::Commands, &[])), ["Settings: Appearance"]);
        assert_eq!(names(&cs, &rows(&cs, "settings shell", Mode::Commands, &[]))[0], "Settings: Shell");
        // Tabs come after the commands, under their title.
        let n = names(&cs, &rows(&cs, "api", Mode::Commands, &[]));
        assert_eq!(n, ["# Open tabs", "api agent"]);
        assert!(rows(&cs, "zzz", Mode::Commands, &[]).is_empty());
    }

    #[test]
    fn titles_from_programs_with_letters_that_lower_into_two() {
        // Security review: "İ" lowers into two characters; positions in the lowered title were
        // off, past the name's end, and the palette (the window's main thread) panicked. A
        // program names its tab (OSC 0/2).
        let mut c = ctx(&[]);
        c.tabs = vec![TabItem {
            session: 9,
            title: "İİİ İstanbul".into(),
            folder: "~".into(),
            status: String::new(),
            asks: String::new(),
            waiting: false,
            ..Default::default()
        }];
        let cs = commands(&c);
        for q in ["i", "İ", "istanbul", "i\u{307}", "İstanbul x", "İİİ"] {
            for r in rows(&cs, q, Mode::Commands, &[]) {
                if let Row::Item { index, matched: Some((a, b)) } = r {
                    assert!(a <= b && b <= cs[index].name.chars().count(), "{q}: {a}..{b} of {}", cs[index].name);
                }
            }
        }
        let r = rows(&cs, "istanbul", Mode::Commands, &[]);
        assert!(r.iter().any(|r| matches!(r, Row::Item { matched: Some((4, 12)), .. })), "{r:?}");
    }

    #[test]
    fn the_best_answer_first() {
        // The start of a name before a word in it, before anywhere, before the detail.
        let cs = commands(&ctx(&[]));
        let n = names(&cs, &rows(&cs, "find", Mode::Commands, &[]));
        assert_eq!(&n[..3], ["Find in History", "Find Next", "Find Previous"], "{n:?}");
        let n = names(&cs, &rows(&cs, "tab", Mode::Commands, &[]));
        assert!(n.iter().position(|x| x == "Close Tab") < n.iter().position(|x| x == "Go to Tab…").map(|i| i + 100));
    }

    #[test]
    fn what_an_agent_asks_comes_before_the_folder() {
        // FR-AG-1: a long path left no room for the command that waits for a yes.
        let t = TabItem {
            session: 1,
            title: "api".into(),
            folder: "~/projects/api".into(),
            status: "needs your answer".into(),
            asks: "Allow Bash: rm -rf node_modules".into(),
            waiting: true,
            ..Default::default()
        };
        let detail = |t: &TabItem| tab_commands(std::slice::from_ref(t), false)[0].detail.clone();
        assert_eq!(detail(&t), "Allow Bash: rm -rf node_modules · ~/projects/api");
        // Asked by an agent whose hook does not tell what.
        assert_eq!(detail(&TabItem { asks: String::new(), ..t }), "~/projects/api · needs your answer");
    }

    #[test]
    fn cmd_p_lists_the_tabs_only_those_waiting_first() {
        let cs = commands(&ctx(&[]));
        assert_eq!(names(&cs, &rows(&cs, "", Mode::Tabs, &[])), ["api agent", "tests"]);
        assert_eq!(names(&cs, &rows(&cs, "te", Mode::Tabs, &[])), ["tests"]);
        assert!(rows(&cs, "new tab", Mode::Tabs, &[]).is_empty());
    }

    #[test]
    fn tabs_of_other_windows_come_later_and_keep_the_choice() {
        let mut c = ctx(&[]);
        c.tabs.truncate(1);
        let mut p = Palette::new(Mode::Commands, commands(&c), Vec::new());
        p.step(1);
        assert_eq!(p.selected().unwrap().name, "Install Agent Hooks…");
        let mut all = ctx(&[]).tabs;
        all.push(TabItem {
            session: 3,
            title: "other window".into(),
            folder: "~".into(),
            status: String::new(),
            asks: String::new(),
            waiting: false,
            ..Default::default()
        });
        p.set_tabs(&all);
        assert_eq!(p.selected().unwrap().name, "Install Agent Hooks…", "still chosen");
        let n = names(&p.commands, &p.rows);
        let open = n.iter().position(|x| x == "# Open tabs").unwrap();
        assert_eq!(&n[open + 1..], ["api agent", "tests", "other window"], "waiting first, across windows");
        // Cmd+P: untouched, the first row (a waiting tab of another window) is the one chosen.
        let mut c = ctx(&[]);
        c.tabs.retain(|t| !t.waiting);
        let mut p = Palette::new(Mode::Tabs, commands(&c), Vec::new());
        assert_eq!(p.selected().unwrap().name, "tests");
        p.set_tabs(&ctx(&[]).tabs);
        assert_eq!(p.selected().unwrap().name, "api agent", "the waiting one, shown first");
    }

    #[test]
    fn recent_commands_come_first_once() {
        let cs = commands(&ctx(&[]));
        let n = names(&cs, &rows(&cs, "", Mode::Commands, &[Act::CopyFolder, Act::Key(KeyAction::NewTab)]));
        assert_eq!(&n[..2], ["# Recent", "Copy Folder Path"], "a command with a shortcut is not recent: {n:?}");
        assert_eq!(n.iter().filter(|x| *x == "Copy Folder Path").count(), 1);
    }

    #[test]
    fn choosing_steps_over_titles_and_keeps_in_sight() {
        let mut p = Palette::new(Mode::Commands, commands(&ctx(&[])), Vec::new());
        assert_eq!(p.selected().unwrap().name, "New Claude Code Tab Here");
        p.step(-1);
        assert_eq!(p.selected().unwrap().name, "New Claude Code Tab Here", "stays at the top");
        p.step(1);
        assert_eq!(p.selected().unwrap().name, "Install Agent Hooks…");
        p.step(1);
        assert_eq!(p.selected().unwrap().name, "Rename Tab", "over the title of Tabs");
        for _ in 0..20 {
            p.step(1);
        }
        assert_eq!(p.selected().unwrap().name, "tests", "stays at the end");
        assert!(p.shown().contains(&p.sel));
        assert_eq!(p.shown().len(), VISIBLE.min(p.rows.len()));
        p.set_visible(5);
        assert_eq!(p.shown().len(), 5);
        assert!(p.shown().contains(&p.sel));
        p.step(-20);
        assert!(p.shown().contains(&p.sel));
        p.set_query("Settings: …".into());
        p.set_query(String::new());
        p.sel = p
            .rows
            .iter()
            .position(|r| matches!(r, Row::Item { index, .. } if p.commands[*index].act == Act::SettingsPanes))
            .unwrap();
        p.complete();
        assert_eq!(p.query, "settings ");
        assert_eq!(p.selected().unwrap().name, "Settings…");
    }

    #[test]
    fn shortcuts_as_menus_show_them() {
        let t = |s: &str| shortcut_text(&Shortcut::parse(s).unwrap());
        assert_eq!(t("cmd+shift+g"), "⇧⌘G");
        assert_eq!(t("cmd+}"), "⌘}");
        assert_eq!(t("cmd+/"), "⌘/");
        assert_eq!(t("ctrl+alt+enter"), "⌃⌥↩");
        assert_eq!(shortcut_for(&KeyAction::CommandPalette, &[]).map(|s| shortcut_text(&s)).as_deref(), Some("⌘/"));
        let keys = [(Shortcut::parse("cmd+shift+p").unwrap(), KeyAction::CommandPalette)];
        assert_eq!(shortcut_for(&KeyAction::CommandPalette, &keys).map(|s| shortcut_text(&s)).as_deref(), Some("⇧⌘P"));
        let keys = [(Shortcut::parse("cmd+p").unwrap(), KeyAction::Nothing)];
        assert_eq!(shortcut_for(&KeyAction::QuickOpen, &keys), None, "taken by none");
        // FR-TAB-4: a tab beside has two, the arrows are told when the first is taken.
        let next = |keys: &[_]| shortcut_for(&KeyAction::NextTab, keys).map(|s| shortcut_text(&s));
        assert_eq!(next(&[]).as_deref(), Some("⌘}"));
        let keys = [("cmd+}", KeyAction::Nothing), ("cmd+alt+right", KeyAction::NewTab)]
            .map(|(s, a)| (Shortcut::parse(s).unwrap(), a));
        assert_eq!(next(&keys[..1]).as_deref(), Some("⌥⌘→"));
        assert_eq!(next(&keys), None, "both taken");
    }

    #[test]
    #[ignore = "a measure: cargo test --release -p ferma-app palette::tests::filtering_is_quick -- --ignored --nocapture"]
    fn filtering_is_quick() {
        // FR-WIN-7: 200 commands are filtered within 1 ms.
        let mut c = ctx(&[]);
        c.tabs = (0..170)
            .map(|i| TabItem {
                session: i,
                title: format!("agent {i} работает"),
                folder: format!("~/work/project-{i}"),
                status: "working".into(),
                asks: String::new(),
                waiting: i % 7 == 0,
                ..Default::default()
            })
            .collect();
        let cs = commands(&c);
        assert!(cs.len() >= 200, "{}", cs.len());
        let at = std::time::Instant::now();
        let n = 1000;
        for i in 0..n {
            let q = ["s", "se", "set", "sett", "agent 1", "pro", "x"][i % 7];
            std::hint::black_box(rows(&cs, q, Mode::Commands, &[]));
        }
        let each = at.elapsed() / n as u32;
        println!("{} commands: {each:?} a query", cs.len());
        assert!(each < std::time::Duration::from_millis(1), "{each:?}");
    }
}
