//! FR-WIN-7, FR-TAB-12: Cmd+P, the one list of tabs: what each does, where, what it uses
//! (docs/img/readme-agents.png). As a user meets it: the keys pressed, the rows read.

use super::*;

macro_rules! scenarios {
    ($($name:ident,)*) => {
        pub const SCENARIOS: &[Scenario] =
            &[$(Scenario { name: stringify!($name), config: "", steps: $name },)*];
    };
}

scenarios! {
    cmd_p_tells_what_every_tab_does,
    cmd_p_tells_what_an_agent_does_and_has_left,
    the_palette_has_one_list_of_tabs,
    cmd_p_and_enter_do_not_wait_for_the_numbers,
    the_row_chosen_stays_while_the_list_changes,
    the_close_button_takes_the_place_of_the_share,
}

// ---- what the scenarios look at ----

/// The rows of the open list, each as its parts in a line, the name first.
fn rows() -> Vec<String> {
    shown().first().and_then(|w| w.palette_lines.clone()).unwrap_or_default()
}

fn row(name: &str) -> String {
    rows().into_iter().find(|r| r.starts_with(name)).unwrap_or_default()
}

fn closed() -> bool {
    shown().first().is_some_and(|w| w.palette.is_none())
}

fn chosen() -> String {
    shown().first().and_then(|w| w.palette.clone()).and_then(|p| p.1).unwrap_or_default()
}

/// The memory of its processes: the row has its numbers.
fn measured(r: &str) -> bool {
    r.contains(" MB") || r.contains(" KB")
}

fn typed(text: &'static str) {
    app::later(move |a| a.insert_text(text));
}

fn command(name: &'static str) {
    app::later(move |a| a.command(name));
}

/// What the terminal prints to be called so.
fn title(name: &str) -> String {
    format!("printf '\\033]2;{name}\\007'")
}

/// A new tab with this title, in front, at its prompt.
fn tab(name: &'static str, count: usize) -> Vec<Step> {
    vec![
        act(name, || press("cmd+t")),
        until("its prompt", move || tabs().len() == count && active() == tabs()[count - 1] && prompt()),
        act("its title", move || type_text(&(title(name) + "\n"))),
        until("told", move || front().bar_titles.get(count - 1).is_some_and(|t| t == name)),
    ]
}

/// `fermactl status` with these arguments from the first tab, as a hook of its agent runs it.
fn status(args: &[&str], run: &str, input: &str) {
    use std::io::Write as _;
    let mut c = Command::new(std::env::var_os("FERMA_FERMACTL").unwrap())
        .args(args)
        .env("FERMA_SESSION", tabs()[0].to_string())
        .env("FERMA_RUN", run)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    assert!(c.wait().unwrap().success(), "{args:?}");
}

/// What the run of Ferma is called, as the agent in the first tab was told.
fn run() -> String {
    std::fs::read_to_string(config_file().with_file_name("run")).unwrap_or_default()
}

/// An agent in the first tab after its turn, its context 93% full.
fn an_agent() -> Vec<Step> {
    fn program() -> PathBuf {
        config_file().with_file_name("claude")
    }
    const SOURCE: &str = "#include <stdio.h>\n#include <stdlib.h>\nint main(int argc, char **argv) { FILE *f = fopen(argv[1], \"w\"); fputs(getenv(\"FERMA_RUN\"), f); fclose(f); printf(\"\\033]2;agent\\007\"); fflush(stdout); while (getchar() != EOF) {} return 0; }\n";
    vec![
        until("the prompt", prompt),
        act("an agent", || {
            use std::io::Write as _;
            let mut cc = Command::new("cc")
                .args(["-x", "c", "-o"])
                .arg(program())
                .arg("-")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            cc.stdin.take().unwrap().write_all(SOURCE.as_bytes()).unwrap();
            assert!(cc.wait().unwrap().success(), "cc did not build it");
            let run = config_file().with_file_name("run");
            type_text(&format!("'{}' '{}'\n", program().display(), run.display()));
        }),
        until("its sign on the tab", || {
            front().bar_agents.first() == Some(&Some(ferma_render::tabbar::AgentSign::Claude)) && !run().is_empty()
        }),
        act("its model and context, after its turn", || {
            status(&["status", "turn-done", "--hook"], &run(), r#"{"hook_event_name":"Stop"}"#);
            std::thread::sleep(Duration::from_millis(300));
            let json = r#"{"session_id":"x","model":{"display_name":"Opus 5.5"},"effort":{"level":"xhigh"},"context_window":{"used_percentage":93}}"#;
            let socket = PathBuf::from(std::env::var_os("FERMA_SOCKET").unwrap());
            let file = format!("agent-{}-{}.json", run(), tabs()[0]);
            std::fs::write(socket.with_file_name(file), format!("{json}\n")).unwrap();
        }),
        until("on the tab", || front().bar_meters.first().is_some_and(|m| m == "93%")),
    ]
}

// ---- scenarios ----

fn cmd_p_tells_what_every_tab_does() -> Vec<Step> {
    thread_local! {
        static BEFORE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
        static SAMPLES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let samples = || front().overview_samples;
    let mut steps = vec![
        until("the prompt", prompt),
        act("api: a repository on fix-limits, a command that runs", || {
            let repo = home_file("api");
            std::fs::create_dir_all(repo.join(".git")).unwrap();
            std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/fix-limits\n").unwrap();
            type_text(&format!("cd ~/api; {}; printf '\\033]133;A\\007\\033]133;C\\007'; sleep 300\n", title("api")));
        }),
        until("it runs", || front().line.is_some_and(|l| l.1.starts_with("● sleep"))),
    ];
    steps.extend(tab("build", 2));
    steps.extend([
        // A new tab starts in the folder of the one before: out of the repository.
        act("a command that fails with 3", || {
            type_text(
                "cd; printf '\\033]133;A\\007\\033]133;C\\007'; sleep 2; printf '\\033]133;D;3\\007\\033]133;A\\007'\n",
            );
        }),
        until("it failed", || front().line.is_some_and(|l| l.1.contains("✗ 3 sleep"))),
    ]);
    steps.extend(tab("scratch", 3));
    steps.extend([
        act("Cmd+P", || press("cmd+p")),
        until("the three tabs", || rows().len() == 3),
        until("CPU and memory of each", || rows().iter().all(|r| r.contains('%') && measured(r))),
        check("what runs and for how long", || row("api").contains("sleep · ") && row("api").contains(" s")),
        check("the folder and the branch", || row("api").contains("~/api ⎇ fix-limits")),
        check("no branch where there is none", || row("api").contains('⎇') && !row("build").contains('⎇')),
        check("how the last command ended", || row("build").contains("sleep · exit 3 · ")),
        check("only the tab in front is marked as this one", || {
            row("scratch").contains("here") && !row("api").contains("here") && !row("build").contains("here")
        }),
        act("what it says of api now", || BEFORE.set(row("api"))),
        until("the time goes on while the list is open", || {
            let part = |r: &str| r.split(" | ").find(|p| p.starts_with("sleep · ")).map(str::to_string);
            let now = part(&row("api"));
            now.is_some() && now != part(&BEFORE.with_borrow(|b| b.clone()))
        }),
        act("the branch typed", || typed("fix-limits")),
        until("its tab alone", || rows().len() == 1 && rows()[0].starts_with("api")),
        act("Enter", || command("insertNewline:")),
        until("that tab in front, the list gone", || active() == tabs()[0] && closed()),
        act("count the samples", move || SAMPLES.set(samples())),
        pause(4500),
        check("the closed list looks at no process", move || SAMPLES.get() > 0 && samples() == SAMPLES.get()),
    ]);
    steps
}

fn cmd_p_tells_what_an_agent_does_and_has_left() -> Vec<Step> {
    let mut steps = an_agent();
    steps.extend(tab("shell", 2));
    steps.extend([
        act("Cmd+P", || press("cmd+p")),
        until("the sign of the agent, its model and context", || {
            let r = row("agent");
            r.contains("Claude") && r.contains("Opus 5.5 · xhigh") && r.contains("93%")
        }),
        check("nothing of an agent on the shell's row", || {
            let r = row("shell");
            r.starts_with("shell") && !r.contains("Claude") && !r.contains("Opus")
        }),
        // The list is open: the news comes into it.
        act("it runs a command", || {
            status(
                &["doing", "--hook"],
                &run(),
                r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"cargo test"}}"#,
            );
        }),
        until("the command in its row", || row("agent").contains("cargo test")),
        act("Esc", || command("cancelOperation:")),
        until("closed", closed),
    ]);
    steps
}

fn the_close_button_takes_the_place_of_the_share() -> Vec<Step> {
    // The owner: under the pointer the close button came over a half of the share, and cut the
    // line under the title. It takes the place of the whole end of the tab.
    fn hover_tab(i: usize) {
        let (_, x0, x1, _) = front().bar[i];
        hover(wid(), (x0 + x1) / 2.0, front().bar_h / 2.0);
    }
    let cover = |i: usize| front().tab_covers.get(i).copied().flatten();
    let mut steps = an_agent();
    steps.extend(tab("shell", 2));
    steps.extend([
        act("the agent runs a command", || {
            status(
                &["doing", "--hook"],
                &run(),
                r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"cargo test"}}"#,
            );
        }),
        check("nothing gives way while the pointer is elsewhere", move || cover(0).is_none() && cover(1).is_none()),
        act("the pointer over the agent's tab in the back", || hover_tab(0)),
        until("its close button in place of the share, as high as the tab", move || {
            // "93%" on its ground is about 34 points wide, 10 from the edge.
            front().tab_grounds[0].1 && cover(0).is_some_and(|(w, h)| w > 38.0 && w < 56.0 && h == 38.0)
        }),
        act("the pointer over the tab in front", || hover_tab(1)),
        until("nothing gives way there: it has room for both", move || cover(0).is_none() && cover(1).is_none()),
        check("its close button shows", || front().tab_grounds[1].1),
    ]);
    steps
}

fn the_palette_has_one_list_of_tabs() -> Vec<Step> {
    let names = || shown().first().and_then(|w| w.palette.clone()).map(|p| p.2).unwrap_or_default();
    let mut steps = vec![until("the prompt", prompt)];
    steps.extend(tab("second", 2));
    steps.extend([
        act("Cmd+/", || press("cmd+/")),
        until("the commands", move || names().iter().any(|n| n == "Rename Tab")),
        check("no second list among them", move || !names().iter().any(|n| n == "Session Overview")),
        act("the old name typed", || typed("session overview")),
        until("it finds the list of tabs", || chosen() == "Go to Tab…"),
        act("Enter", || command("insertNewline:")),
        until("the tabs with what they use", || rows().len() == 2 && rows().iter().all(|r| measured(r))),
        act("⌫ in the empty field", || command("deleteBackward:")),
        until("the commands again", move || names().iter().any(|n| n == "Rename Tab")),
        act("Cmd+P over them", || press("cmd+p")),
        until("the same list", || rows().len() == 2 && rows().iter().all(|r| measured(r))),
        act("Cmd+P again", || press("cmd+p")),
        until("closed", closed),
    ]);
    steps
}

fn cmd_p_and_enter_do_not_wait_for_the_numbers() -> Vec<Step> {
    let mut steps = vec![
        until("the prompt", prompt),
        act("the first tab's title", || type_text(&(title("first") + "\n"))),
        until("told", || front().bar_titles.first().is_some_and(|t| t == "first")),
    ];
    steps.extend(tab("second", 2));
    steps.extend([
        act("Cmd+P, a name and Enter in one go", || {
            press("cmd+p");
            typed("first");
            command("insertNewline:");
        }),
        until("that tab in front, the list gone", || active() == tabs()[0] && closed()),
        check("nothing of it went to the shell", || !screen().iter().any(|l| l.ends_with("$ first"))),
    ]);
    steps
}

fn the_row_chosen_stays_while_the_list_changes() -> Vec<Step> {
    let mut steps = vec![
        until("the prompt", prompt),
        act("the first tab's title", || type_text(&(title("first") + "\n"))),
        until("told", || front().bar_titles.first().is_some_and(|t| t == "first")),
    ];
    steps.extend(tab("second", 2));
    steps.extend(tab("third", 3));
    steps.extend([
        act("Cmd+P, ↓", || {
            press("cmd+p");
            command("moveDown:");
        }),
        until("the second row chosen, with numbers", || chosen() == "second" && measured(&row("second"))),
        act("a question in the third tab", || {
            let session = tabs()[2];
            app::with(|a| {
                let status = ferma_proto::Status::Asking;
                let message = "Allow Bash: make";
                a.send(&ferma_proto::Msg::SetStatus { session, status, message, parts: 1, who: "", agents: "?" })
            });
        }),
        until("it leads the open list, with what it asks", || {
            rows().first().is_some_and(|r| r.starts_with("third") && r.contains("Allow Bash: make"))
        }),
        check("the row chosen is the same tab", || chosen() == "second"),
        act("Enter", || command("insertNewline:")),
        until("it is in front", || active() == tabs()[1] && closed()),
    ]);
    steps
}
