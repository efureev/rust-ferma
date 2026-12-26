//! AppKit tests: the real window app against a temporary fermad, driven by the calls
//! the menu, the keyboard and the settings window use (docs/testing.md, section 1.4).
//! Windows open on the screen of the Mac they run on, so these tests are not part of
//! `cargo test --workspace` and CI:
//!
//!     cargo test -p ferma-app --features appkit-tests --test appkit [name]
//!
//! Every scenario runs in a process of its own (AppKit and the window registry are
//! global), with its own fermad, socket and settings file.

#[path = "appkit/quick.rs"]
mod quick;
#[path = "appkit/tabs_list.rs"]
mod tabs_list;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ferma_app::platform::testing::{
    SavedPasteboard, Step, act, answer_modal, answer_modal_button, check, choose_menu, click, clipboard, cmd_click,
    cmd_hover, come_forward, drag, drive, front_title, has_keyboard, hover, menu_items, modal_open, modifiers, pause,
    scroll, set_clipboard, type_text, until,
};
use ferma_app::platform::{app, start};
use ferma_app::theme::Theme;

const FAKE_UPDATER: &str = r#"#!/bin/sh
echo "$@" >> "$HOME/updater-calls"
mode=$(cat "$HOME/updater-mode" 2>/dev/null)
v=$(cat "$HOME/updater-version" 2>/dev/null || echo 9.9.9)
case "$1" in
check)
  [ -f "$HOME/updater-slow" ] && sleep 2
  if [ "$mode" = offline ]; then
    echo '{"status":"error","error":"could not resolve the host"}'
  elif [ "$mode" = unsigned ]; then
    echo '{"status":"unsigned"}'
  elif [ -n "$mode" ] && [ "$mode" != current ]; then
    echo "{\"status\":\"newer\",\"version\":\"$v\",\"page\":\"https://example.com/p\",\"zip\":\"https://example.com/z\",\"sha256\":\"https://example.com/s\"}"
  else
    echo '{"status":"current","version":"0.0.1"}'
  fi ;;
install)
  echo '{"status":"progress","step":"download"}'
  if [ "$mode" = dies ]; then kill -9 $$; fi
  if [ "$mode" = slow ]; then
    # Each next report waits for the scenario: no timing.
    # A scenario that failed meanwhile took its folder: no waiting for good.
    while [ ! -f "$HOME/go-verify" ]; do [ -d "$HOME" ] || exit 1; sleep 0.05; done
    echo '{"status":"progress","step":"verify"}'
    touch "$HOME/verify-sent"
    while [ ! -f "$HOME/go-end" ]; do [ -d "$HOME" ] || exit 1; sleep 0.05; done
    echo '{"status":"error","error":"slow and broken"}'; exit 1
  fi
  if [ "$mode" = broken ]; then echo '{"status":"error","error":"the download does not match its checksum"}'; exit 1; fi
  echo '{"status":"progress","step":"verify"}'
  echo "{\"status\":\"ready\",\"staged\":\"$HOME/.Ferma-$v.app\"}" ;;
swap)
  # As the real one: until Ferma is gone, or it gives up on it.
  [ -f "$HOME/swap-gives-up" ] || cat >/dev/null ;;
notes)
  if [ -f "$HOME/slow-notes" ]; then
    # Answers when the scenario says, and not well.
    rm "$HOME/slow-notes"
    while [ ! -f "$HOME/go-notes" ]; do [ -d "$HOME" ] || exit 1; sleep 0.05; done
    echo '{"status":"error","error":"timed out"}'
    touch "$HOME/notes-sent"
  elif [ -f "$HOME/no-network" ]; then
    echo '{"status":"error","error":"could not resolve the host"}'
  elif [ -f "$HOME/no-notes" ]; then
    echo '{"status":"notes","text":""}'
  else
    printf '{"status":"notes","text":"%s **Ferma %s** today\\n\\n- **One** change"}\n' '##' "$v"
  fi ;;
esac
"#;

/// The real window for text, and all that was said to it in $HOME/text-said.
const TEXT_WINDOW: &str = "#!/bin/sh\ntee -a \"$HOME/text-said\" | \"$FERMA_TEXT_REAL\"\n";

/// Settings of every scenario: a plain shell starts fast and prints nothing of the user.
const BASE: &str = "command = [\"/bin/sh\"]\n\n[session]\nkill_grace = 0.2\n";

struct Scenario {
    name: &'static str,
    /// Lines put before BASE in the settings file.
    config: &'static str,
    steps: fn() -> Vec<Step>,
}

const SCENARIOS: &[Scenario] = &[
    Scenario { name: "the_menu_of_a_tab_acts_on_that_tab", config: "", steps: the_menu_of_a_tab_acts_on_that_tab },
    Scenario { name: "a_pinned_tab_has_a_pin_and_asks", config: "", steps: a_pinned_tab_has_a_pin_and_asks },
    Scenario {
        name: "fermad_knows_the_size_a_window_was_given",
        config: "",
        steps: fermad_knows_the_size_a_window_was_given,
    },
    Scenario {
        name: "pinned_tabs_are_dragged_among_themselves",
        config: "",
        steps: pinned_tabs_are_dragged_among_themselves,
    },
    Scenario {
        name: "pinned_tabs_come_back_asleep_after_a_quit",
        config: "",
        steps: pinned_tabs_come_back_asleep_after_a_quit,
    },
    Scenario {
        name: "a_pinned_tab_near_its_limit_says_so",
        config: "history.cold_mb = 1\n",
        steps: a_pinned_tab_near_its_limit_says_so,
    },
    Scenario {
        name: "coming_to_the_front_reads_the_file_then_checks_once",
        config: "",
        steps: coming_to_the_front_reads_the_file_then_checks_once,
    },
    Scenario { name: "updates_turn_off_in_the_file", config: "", steps: updates_turn_off_in_the_file },
    Scenario { name: "the_only_tab_stays_in_its_window", config: "", steps: the_only_tab_stays_in_its_window },
    Scenario {
        name: "a_dragged_tab_follows_the_pointer_and_can_leave_the_window",
        config: "",
        steps: a_dragged_tab_follows_the_pointer_and_can_leave_the_window,
    },
    Scenario {
        name: "a_busy_tab_can_go_on_in_the_background",
        config: "",
        steps: a_busy_tab_can_go_on_in_the_background,
    },
    Scenario { name: "tabs_open_switch_and_close", config: "", steps: tabs_open_switch_and_close },
    Scenario {
        name: "cmd_option_arrows_go_to_the_tab_beside",
        config: "",
        steps: cmd_option_arrows_go_to_the_tab_beside,
    },
    Scenario {
        name: "commands_pressed_right_after_a_switch_are_about_that_tab",
        config: "",
        steps: commands_pressed_right_after_a_switch_are_about_that_tab,
    },
    Scenario {
        name: "a_tab_that_comes_or_goes_leaves_the_others_alone",
        config: "",
        steps: a_tab_that_comes_or_goes_leaves_the_others_alone,
    },
    Scenario {
        name: "typing_right_after_a_switch_goes_to_the_tab_switched_to",
        config: "",
        steps: typing_right_after_a_switch_goes_to_the_tab_switched_to,
    },
    Scenario {
        name: "what_waits_goes_on_when_another_window_has_the_keyboard",
        config: "",
        steps: what_waits_goes_on_when_another_window_has_the_keyboard,
    },
    Scenario {
        name: "news_that_came_to_busy_windows_are_heard",
        config: "",
        steps: news_that_came_to_busy_windows_are_heard,
    },
    Scenario {
        name: "cmd_9_right_after_merge_all_is_the_last_of_all_tabs",
        config: "",
        steps: cmd_9_right_after_merge_all_is_the_last_of_all_tabs,
    },
    Scenario { name: "a_busy_tab_asks_before_it_closes", config: "", steps: a_busy_tab_asks_before_it_closes },
    Scenario { name: "a_question_does_not_stop_the_window", config: "", steps: a_question_does_not_stop_the_window },
    Scenario {
        name: "a_key_with_shift_names_the_key_in_the_kitty_protocol",
        config: "",
        steps: a_key_with_shift_names_the_key_in_the_kitty_protocol,
    },
    Scenario { name: "an_update_quits_with_a_sheet_open", config: "", steps: an_update_quits_with_a_sheet_open },
    Scenario { name: "windows_take_and_merge_tabs", config: "", steps: windows_take_and_merge_tabs },
    Scenario {
        name: "key_bindings_come_before_the_menu",
        config: "[keys]\n\"cmd+k\" = \"new_tab\"\n\"cmd+t\" = \"none\"\n\n",
        steps: key_bindings_come_before_the_menu,
    },
    Scenario {
        name: "settings_window_writes_only_the_changed_line",
        config: "# my own note\nfont_size = 13\n",
        steps: settings_window_writes_only_the_changed_line,
    },
    Scenario {
        name: "esc_closes_the_settings",
        config: "# my own note\nfont_size = 13\n",
        steps: esc_closes_the_settings,
    },
    Scenario {
        name: "system_theme_follows_the_appearance",
        config: "theme = \"system\"\n",
        steps: system_theme_follows_the_appearance,
    },
    Scenario {
        name: "system_theme_takes_the_chosen_pair",
        config: "theme = \"system\"\ndark_theme = \"nord\"\nlight_theme = \"solarized-light\"\n",
        steps: system_theme_takes_the_chosen_pair,
    },
    Scenario {
        name: "a_theme_of_the_gallery_applies_at_once",
        config: "",
        steps: a_theme_of_the_gallery_applies_at_once,
    },
    Scenario { name: "an_imported_theme_becomes_the_theme", config: "", steps: an_imported_theme_becomes_the_theme },
    Scenario {
        name: "a_theme_whose_file_broke_stays_the_theme",
        config: "",
        steps: a_theme_whose_file_broke_stays_the_theme,
    },
    Scenario {
        name: "a_missing_theme_gives_way_to_a_chosen_one",
        config: "theme = \"Gone\"\n",
        steps: a_missing_theme_gives_way_to_a_chosen_one,
    },
    Scenario {
        name: "a_reimport_in_another_case_keeps_the_appearance_pair",
        config: "dark_theme = \"night owl\"\n",
        steps: a_reimport_in_another_case_keeps_the_appearance_pair,
    },
    Scenario {
        name: "a_theme_deleted_while_settings_are_open_keeps_its_name",
        config: "",
        steps: a_theme_deleted_while_settings_are_open_keeps_its_name,
    },
    Scenario {
        name: "importing_a_missing_theme_takes_the_warning_down",
        config: "theme = \"Gone\"\n",
        steps: importing_a_missing_theme_takes_the_warning_down,
    },
    Scenario {
        name: "a_theme_file_put_back_or_edited_applies",
        config: "theme = \"Gone\"\n",
        steps: a_theme_file_put_back_or_edited_applies,
    },
    Scenario {
        name: "an_import_wins_over_an_edit_of_the_file_made_meanwhile",
        config: "",
        steps: an_import_wins_over_an_edit_of_the_file_made_meanwhile,
    },
    Scenario {
        name: "a_new_release_is_offered_and_can_be_skipped",
        config: "",
        steps: a_new_release_is_offered_and_can_be_skipped,
    },
    Scenario {
        name: "check_for_updates_in_the_menu_tells_every_outcome",
        config: "",
        steps: check_for_updates_in_the_menu_tells_every_outcome,
    },
    Scenario {
        name: "an_offer_asked_for_stays_until_answered",
        config: "",
        steps: an_offer_asked_for_stays_until_answered,
    },
    Scenario {
        name: "check_for_updates_is_answered_where_it_is_seen",
        config: "nonsense = 1\n",
        steps: check_for_updates_is_answered_where_it_is_seen,
    },
    Scenario {
        name: "check_for_updates_works_with_the_daily_check_off",
        config: "updates.check = false\n",
        steps: check_for_updates_works_with_the_daily_check_off,
    },
    Scenario {
        name: "check_for_updates_joins_a_check_or_an_install_that_runs",
        config: "",
        steps: check_for_updates_joins_a_check_or_an_install_that_runs,
    },
    Scenario {
        name: "update_quits_for_the_swap_and_keeps_the_sessions",
        config: "",
        steps: update_quits_for_the_swap_and_keeps_the_sessions,
    },
    Scenario {
        name: "a_failed_update_says_why_and_gives_the_release_page",
        config: "",
        steps: a_failed_update_says_why_and_gives_the_release_page,
    },
    Scenario { name: "update_works_while_a_check_runs", config: "", steps: update_works_while_a_check_runs },
    Scenario { name: "a_new_window_shows_the_offer", config: "", steps: a_new_window_shows_the_offer },
    Scenario {
        name: "whats_new_shows_the_changes_and_updates",
        config: "",
        steps: whats_new_shows_the_changes_and_updates,
    },
    Scenario {
        name: "whats_new_has_the_colours_of_the_window",
        config: "theme = \"system\"\ndark_theme = \"nord\"\nlight_theme = \"solarized-light\"\n",
        steps: whats_new_has_the_colours_of_the_window,
    },
    Scenario { name: "whats_new_takes_the_last_answer_only", config: "", steps: whats_new_takes_the_last_answer_only },
    Scenario {
        name: "whats_new_goes_with_the_offer_and_not_while_read",
        config: "",
        steps: whats_new_goes_with_the_offer_and_not_while_read,
    },
    Scenario { name: "whats_new_without_an_answer_says_so", config: "", steps: whats_new_without_an_answer_says_so },
    Scenario {
        name: "a_failed_swap_is_told_at_the_next_start",
        config: "",
        steps: a_failed_swap_is_told_at_the_next_start,
    },
    Scenario { name: "calls_put_off_wait_for_busy_windows", config: "", steps: calls_put_off_wait_for_busy_windows },
    Scenario {
        name: "a_check_beside_busy_windows_is_not_lost",
        config: "",
        steps: a_check_beside_busy_windows_is_not_lost,
    },
    Scenario {
        name: "a_check_during_an_install_does_not_stop_later_ones",
        config: "",
        steps: a_check_during_an_install_does_not_stop_later_ones,
    },
    Scenario { name: "an_install_killed_midway_says_so", config: "", steps: an_install_killed_midway_says_so },
    Scenario {
        name: "closed_during_an_install_stays_closed_until_its_outcome",
        config: "",
        steps: closed_during_an_install_stays_closed_until_its_outcome,
    },
    Scenario {
        name: "background_sessions_show_in_a_chip_and_open_here",
        config: "",
        steps: background_sessions_show_in_a_chip_and_open_here,
    },
    Scenario {
        name: "the_dock_and_the_menu_bar_list_what_works",
        config: "menu_bar_icon = true\n",
        steps: the_dock_and_the_menu_bar_list_what_works,
    },
    Scenario { name: "no_menu_bar_item_unless_asked", config: "", steps: no_menu_bar_item_unless_asked },
    Scenario { name: "the_dock_menu_shows_a_hidden_session", config: "", steps: the_dock_menu_shows_a_hidden_session },
    Scenario {
        name: "the_chip_follows_the_appearance",
        config: "theme = \"system\"\n",
        steps: the_chip_follows_the_appearance,
    },
    Scenario {
        name: "a_hidden_window_keeps_its_tabs_told_after_a_reconnect",
        config: "",
        steps: a_hidden_window_keeps_its_tabs_told_after_a_reconnect,
    },
    Scenario { name: "show_ferma_brings_a_window_back", config: "", steps: show_ferma_brings_a_window_back },
    Scenario {
        name: "a_mark_tooltip_goes_when_output_moves_its_row",
        config: "",
        steps: a_mark_tooltip_goes_when_output_moves_its_row,
    },
    Scenario {
        name: "commands_are_marked_and_cmd_up_walks_them",
        config: "",
        steps: commands_are_marked_and_cmd_up_walks_them,
    },
    Scenario {
        name: "a_session_gone_from_a_menu_touches_no_window",
        config: "",
        steps: a_session_gone_from_a_menu_touches_no_window,
    },
    Scenario {
        name: "the_chip_keeps_its_picture_with_a_new_terminal_font",
        config: "font = \"Courier New\"\nfont_size = 13\n",
        steps: the_chip_keeps_its_picture_with_a_new_terminal_font,
    },
    Scenario {
        name: "a_hidden_window_whose_sessions_are_lost_goes",
        config: "",
        steps: a_hidden_window_whose_sessions_are_lost_goes,
    },
    Scenario { name: "two_windows_start_fermad_at_once", config: "", steps: two_windows_start_fermad_at_once },
    Scenario {
        name: "no_check_when_updates_are_off",
        config: "updates.check = false\n",
        steps: no_check_when_updates_are_off,
    },
    Scenario {
        name: "the_cursor_blinks_as_a_layer",
        config: "cursor_blink = true\n",
        steps: the_cursor_blinks_as_a_layer,
    },
    Scenario { name: "typing_reaches_the_program", config: "", steps: typing_reaches_the_program },
    Scenario {
        name: "cmd_f_finds_and_steps_through_the_history",
        config: "",
        steps: cmd_f_finds_and_steps_through_the_history,
    },
    Scenario {
        name: "the_find_bar_draws_no_frames_while_idle",
        config: "cursor_blink = true\n",
        steps: the_find_bar_draws_no_frames_while_idle,
    },
    Scenario {
        name: "enter_before_the_first_match_goes_to_it",
        config: "",
        steps: enter_before_the_first_match_goes_to_it,
    },
    Scenario {
        name: "the_session_line_shows_the_folder_the_branch_and_the_commands",
        config: "",
        steps: the_session_line_shows_the_folder_the_branch_and_the_commands,
    },
    Scenario {
        name: "cmd_and_option_arrows_move_along_the_line_typed",
        config: "command = [\"/bin/zsh\", \"-i\"]\n[x]\n",
        steps: cmd_and_option_arrows_move_along_the_line_typed,
    },
    Scenario {
        name: "the_session_line_keeps_the_folder_of_a_pipeline_whose_first_command_ended",
        // An interactive zsh: job control gives the pipeline its own group. [x] takes BASE's
        // command line.
        config: "command = [\"/bin/zsh\", \"-i\"]\n[x]\n",
        steps: the_session_line_keeps_the_folder_of_a_pipeline_whose_first_command_ended,
    },
    Scenario {
        name: "a_message_is_a_card_that_draws_no_frame_and_goes_by_itself",
        config: "",
        steps: a_message_is_a_card_that_draws_no_frame_and_goes_by_itself,
    },
    Scenario {
        name: "a_card_lights_its_button_and_turns_its_spinner_where_they_are",
        config: "",
        steps: a_card_lights_its_button_and_turns_its_spinner_where_they_are,
    },
    Scenario {
        name: "a_card_follows_the_window_keeps_its_time_and_leaves_keys_to_the_program",
        config: "",
        steps: a_card_follows_the_window_keeps_its_time_and_leaves_keys_to_the_program,
    },
    Scenario {
        name: "the_progress_of_a_program_is_a_strip_of_its_tab",
        config: "",
        steps: the_progress_of_a_program_is_a_strip_of_its_tab,
    },
    Scenario { name: "a_tab_with_an_agent_has_its_sign", config: "", steps: a_tab_with_an_agent_has_its_sign },
    Scenario {
        name: "a_reply_in_a_notification_reaches_the_agent",
        config: "",
        steps: a_reply_in_a_notification_reaches_the_agent,
    },
    Scenario {
        name: "agents_in_the_back_hold_the_tab_until_the_last_is_done",
        config: "",
        steps: agents_in_the_back_hold_the_tab_until_the_last_is_done,
    },
    Scenario {
        name: "a_request_of_an_agent_in_the_back_is_answered_and_the_agents_go_on",
        config: "",
        steps: a_request_of_an_agent_in_the_back_is_answered_and_the_agents_go_on,
    },
    Scenario { name: "a_command_in_the_back_holds_no_tab", config: "", steps: a_command_in_the_back_holds_no_tab },
    Scenario {
        name: "agents_stopped_by_hand_let_the_tab_go",
        config: "",
        steps: agents_stopped_by_hand_let_the_tab_go,
    },
    Scenario {
        name: "decline_in_a_notification_refuses_the_request",
        config: "",
        steps: decline_in_a_notification_refuses_the_request,
    },
    Scenario {
        name: "an_old_notification_answers_no_new_question",
        config: "",
        steps: an_old_notification_answers_no_new_question,
    },
    Scenario { name: "a_reply_spares_a_draft", config: "", steps: a_reply_spares_a_draft },
    Scenario { name: "a_reply_never_reaches_the_shell", config: "", steps: a_reply_never_reaches_the_shell },
    Scenario {
        name: "what_comes_of_a_reply_is_told_at_once",
        config: "",
        steps: what_comes_of_a_reply_is_told_at_once,
    },
    Scenario { name: "replies_that_did_not_go_are_all_kept", config: "", steps: replies_that_did_not_go_are_all_kept },
    Scenario { name: "a_tab_shows_what_its_agent_does", config: "", steps: a_tab_shows_what_its_agent_does },
    Scenario {
        name: "an_agent_tells_its_model_context_and_limits",
        config: "",
        steps: an_agent_tells_its_model_context_and_limits,
    },
    Scenario {
        name: "a_new_line_under_a_title_sets_no_layer",
        config: "",
        steps: a_new_line_under_a_title_sets_no_layer,
    },
    Scenario {
        name: "an_older_agent_gets_the_statuses_and_a_word_to_update",
        config: "",
        steps: an_older_agent_gets_the_statuses_and_a_word_to_update,
    },
    Scenario {
        name: "a_right_click_on_the_text_opens_its_menu",
        config: "",
        steps: a_right_click_on_the_text_opens_its_menu,
    },
    Scenario { name: "the_tab_bar_is_the_title_bar", config: "", steps: the_tab_bar_is_the_title_bar },
    Scenario {
        name: "the_session_line_can_be_turned_off",
        config: "status_line = false\n",
        steps: the_session_line_can_be_turned_off,
    },
    Scenario {
        name: "typing_in_the_find_bar_stays_in_the_bar",
        // BASE follows: the shell is set here, and the table [x] takes BASE's `command`, which
        // would otherwise land in [keys].
        config: "command = [\"/bin/sh\"]\n[keys]\n\"shift+enter\" = \"text:echo LEAK-$((40+2))\\r\"\n\n[x]\n",
        steps: typing_in_the_find_bar_stays_in_the_bar,
    },
    Scenario {
        name: "a_drag_released_over_the_find_bar_ends_where_it_began",
        config: "",
        steps: a_drag_released_over_the_find_bar_ends_where_it_began,
    },
    Scenario { name: "mouse_selection_and_copy", config: "", steps: mouse_selection_and_copy },
    Scenario { name: "paste_reaches_the_program", config: "", steps: paste_reaches_the_program },
    Scenario { name: "tab_bar_click_rename_and_close", config: "", steps: tab_bar_click_rename_and_close },
    Scenario { name: "font_size_keys", config: "font_size = 13\n", steps: font_size_keys },
    Scenario {
        name: "the_last_window_closed_with_nothing_running_quits",
        config: "",
        steps: the_last_window_closed_with_nothing_running_quits,
    },
    Scenario {
        name: "a_window_with_work_asks_and_can_keep_it_running",
        config: "",
        steps: a_window_with_work_asks_and_can_keep_it_running,
    },
    Scenario { name: "cmd_w_on_the_last_tab_quits", config: "", steps: cmd_w_on_the_last_tab_quits },
    Scenario { name: "exit_in_the_last_tab_quits", config: "", steps: exit_in_the_last_tab_quits },
    Scenario { name: "cmd_q_with_nothing_running_quits", config: "", steps: cmd_q_with_nothing_running_quits },
    Scenario {
        name: "cmd_q_with_a_job_in_the_background_asks",
        config: "",
        steps: cmd_q_with_a_job_in_the_background_asks,
    },
    Scenario {
        name: "the_dock_icon_brings_back_the_window_with_the_work",
        config: "",
        steps: the_dock_icon_brings_back_the_window_with_the_work,
    },
    Scenario { name: "cmd_j_goes_to_waiting_tabs", config: "", steps: cmd_j_goes_to_waiting_tabs },
    Scenario { name: "the_wheel_scrolls_through_history", config: "", steps: the_wheel_scrolls_through_history },
    Scenario { name: "the_window_rests_and_wakes_up", config: "", steps: the_window_rests_and_wakes_up },
    Scenario { name: "a_narrower_window_wraps_lines_anew", config: "", steps: a_narrower_window_wraps_lines_anew },
    Scenario { name: "a_bell_flashes_its_tab", config: "bell_sound = true\n", steps: a_bell_flashes_its_tab },
    Scenario { name: "agent_hooks_go_in_after_a_yes", config: "", steps: agent_hooks_go_in_after_a_yes },
    Scenario { name: "the_history_goes_into_a_file", config: "", steps: the_history_goes_into_a_file },
    Scenario { name: "an_ended_command_runs_again", config: "", steps: an_ended_command_runs_again },
    Scenario {
        name: "a_conversation_cut_short_goes_on_from_the_palette",
        config: "",
        steps: a_conversation_cut_short_goes_on_from_the_palette,
    },
    Scenario { name: "other_tabs_close_after_a_question", config: "", steps: other_tabs_close_after_a_question },
    Scenario { name: "a_closed_tab_comes_back", config: "", steps: a_closed_tab_comes_back },
    Scenario { name: "ferma_opens_where_finder_says", config: "", steps: ferma_opens_where_finder_says },
    Scenario {
        name: "the_first_start_says_where_things_are",
        config: "",
        steps: the_first_start_says_where_things_are,
    },
    Scenario {
        name: "the_last_output_goes_to_the_clipboard",
        config: "",
        steps: the_last_output_goes_to_the_clipboard,
    },
    Scenario {
        name: "new_tab_in_folder_opens_a_tab_the_agent_and_a_window",
        config: "new_tab_dir = \"home\"\nnew_window_dir = \"home\"\n",
        steps: new_tab_in_folder_opens_a_tab_the_agent_and_a_window,
    },
    Scenario { name: "a_tab_kept_in_background_comes_back", config: "", steps: a_tab_kept_in_background_comes_back },
    Scenario { name: "the_overview_samples_only_while_open", config: "", steps: the_overview_samples_only_while_open },
    Scenario {
        name: "a_muted_tab_flashes_without_a_sound",
        config: "bell_sound = true\n",
        steps: a_muted_tab_flashes_without_a_sound,
    },
    Scenario {
        name: "a_failed_disk_says_what_to_do",
        config: "history.warm_mb = 1\n",
        steps: a_failed_disk_says_what_to_do,
    },
    Scenario {
        name: "a_stopped_fermad_can_be_started_again",
        config: "",
        steps: a_stopped_fermad_can_be_started_again,
    },
    Scenario {
        name: "new_window_and_new_tab_while_fermad_stops_say_so",
        config: "",
        steps: new_window_and_new_tab_while_fermad_stops_say_so,
    },
    Scenario {
        name: "one_bell_one_sound_in_two_windows",
        config: "bell_sound = true\n",
        steps: one_bell_one_sound_in_two_windows,
    },
    Scenario {
        name: "a_selection_dragged_onto_the_message_ends",
        config: "no_such_key = 1\n",
        steps: a_selection_dragged_onto_the_message_ends,
    },
    Scenario {
        name: "a_press_on_the_message_let_go_over_the_tabs",
        config: "no_such_key = 1\n",
        steps: a_press_on_the_message_let_go_over_the_tabs,
    },
    Scenario {
        name: "a_right_click_on_the_message_stays_with_it",
        config: "no_such_key = 1\n",
        steps: a_right_click_on_the_message_stays_with_it,
    },
    Scenario {
        name: "a_copy_of_ones_own_is_quiet_and_one_out_of_the_blue_names_its_tab",
        config: "",
        steps: a_copy_of_ones_own_is_quiet_and_one_out_of_the_blue_names_its_tab,
    },
    Scenario {
        name: "a_copys_card_waits_behind_a_warning_and_for_the_window_to_be_seen",
        config: "",
        steps: a_copys_card_waits_behind_a_warning_and_for_the_window_to_be_seen,
    },
    Scenario {
        name: "a_copy_is_told_every_time_or_never_as_set",
        config: "",
        steps: a_copy_is_told_every_time_or_never_as_set,
    },
    Scenario {
        name: "a_message_with_a_button_outlasts_others",
        // The copy must make a card: one right after a key is only a word in the line.
        config: "history.warm_mb = 1\nclipboard_notice = \"always\"\n",
        steps: a_message_with_a_button_outlasts_others,
    },
    Scenario { name: "a_fermad_of_another_version_is_named", config: "", steps: a_fermad_of_another_version_is_named },
    Scenario {
        name: "a_retry_takes_the_message_down_in_a_window_without_the_tab",
        config: "history.warm_mb = 1\n",
        steps: a_retry_takes_the_message_down_in_a_window_without_the_tab,
    },
    Scenario {
        name: "a_retry_from_elsewhere_takes_the_message_down",
        config: "history.warm_mb = 1\n",
        steps: a_retry_from_elsewhere_takes_the_message_down,
    },
    Scenario {
        name: "a_folder_for_new_tabs_that_is_gone_is_told_once_with_its_setting",
        config: "new_tab_dir = \"~/gone\"\n",
        steps: a_folder_for_new_tabs_that_is_gone_is_told_once_with_its_setting,
    },
    Scenario {
        name: "the_palette_finds_and_runs_without_a_terminal_frame",
        config: "",
        steps: the_palette_finds_and_runs_without_a_terminal_frame,
    },
    Scenario {
        name: "cmd_click_opens_paths_and_urls",
        config: "editor = \"~/opened.sh {file} {line} {column}\"\n",
        steps: cmd_click_opens_paths_and_urls,
    },
];

/// Those of the quick terminal and of the list of tabs are in files of their own.
fn all() -> impl Iterator<Item = &'static Scenario> {
    SCENARIOS.iter().chain(quick::SCENARIOS).chain(tabs_list::SCENARIOS)
}

// ---- what the scenarios look at ----

fn shown() -> Vec<app::Seen> {
    app::seen().into_iter().filter(|w| w.shown).collect()
}

/// Two windows shown, and the new one has the tab it was opened for: a window is shown before
/// fermad gives it its tabs, so a step that looks for one by its tabs waits for them.
fn two_windows_with_tabs() -> bool {
    let s = shown();
    s.len() == 2 && s.iter().all(|w| !w.tabs.is_empty())
}

/// Tabs of the first shown window.
fn tabs() -> Vec<u32> {
    shown().first().map(|w| w.tabs.clone()).unwrap_or_default()
}

fn active() -> u32 {
    shown().first().map_or(0, |w| w.active)
}

fn screen() -> Vec<String> {
    shown().first().map(|w| w.screen.clone()).unwrap_or_default()
}

/// The screen row that reads exactly `text`.
fn row_of(text: &str) -> Option<usize> {
    screen().iter().position(|l| l == text)
}

/// A row that starts with `text`, and the shell's prompt on a row below it.
fn prompt_below(text: &str) -> bool {
    let s = screen();
    s.iter().position(|r| r.starts_with(text)).is_some_and(|i| s[i + 1..].iter().any(|r| r.ends_with('$')))
}

/// The shell waits for a command: its prompt ends a row.
fn prompt() -> bool {
    screen().iter().any(|l| l.ends_with('$'))
}

fn wid() -> usize {
    shown().first().map_or(0, |w| w.wid)
}

/// The centre of a cell of the first shown window, in pixels.
fn cell_px(col: usize, row: usize) -> (f32, f32) {
    let w = &shown()[0];
    (w.grid.0 + (col as f32 + 0.5) * w.cell.0, w.grid.1 + (row as f32 + 0.5) * w.cell.1)
}

/// The middle of tab `i` in the bar and of its close button, in pixels.
fn tab_px(i: usize) -> ((f32, f32), (f32, f32)) {
    let w = &shown()[0];
    let (_, x0, x1, close) = w.bar[i];
    let y = w.bar_h / 2.0;
    (((x0 + close) / 2.0, y), ((close + x1) / 2.0, y))
}

fn press(keys: &str) {
    start::press(keys);
}

/// Cmd+Q as AppKit hands it on: `terminate:`, the path of the menu item and of Quit in the
/// Dock. Pressed through the menu while another app is in front, the key equivalent stops the
/// steps' timer before it reaches the app.
fn quit() {
    let mtm = objc2::MainThreadMarker::new().unwrap();
    objc2_app_kit::NSApplication::sharedApplication(mtm).terminate(None);
}

fn config_file() -> PathBuf {
    PathBuf::from(std::env::var_os("FERMA_CONFIG").expect("FERMA_CONFIG"))
}

fn config_text() -> String {
    std::fs::read_to_string(config_file()).unwrap_or_default()
}

// ---- scenarios ----

fn tabs_open_switch_and_close() -> Vec<Step> {
    // FR-TAB-2 (Cmd+T), FR-TAB-4 (switching), FR-TAB-3 (Cmd+W).
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+T twice", || {
            press("cmd+t");
            press("cmd+t");
        }),
        until("three tabs, the last one active", || tabs().len() == 3 && active() == tabs()[2]),
        act("Cmd+1", || press("cmd+1")),
        until("the first tab", || active() == tabs()[0]),
        act("Cmd+}", || press("cmd+}")),
        until("the second tab", || active() == tabs()[1]),
        act("Cmd+9", || press("cmd+9")),
        until("the last tab", || active() == tabs()[2]),
        act("Cmd+} on the last tab", || press("cmd+}")),
        until("around to the first", || active() == tabs()[0]),
        act("Cmd+{ on the first tab", || press("cmd+{")),
        until("around to the last", || active() == tabs()[2]),
        act("Cmd+W on an idle shell", || press("cmd+w")),
        until("the tab is gone without a question", || tabs() == [1, 2] && !modal_open()),
    ]
}

fn cmd_option_arrows_go_to_the_tab_beside() -> Vec<Step> {
    // FR-TAB-4: Cmd+Option+← and Cmd+Option+→, as in Chrome and Firefox: the tab to the left and to
    // the right, in a circle. The program gets nothing of them, and they work from the palette.
    let runs = || screen().iter().any(|r| r.ends_with("$ cat -v"));
    let mut steps = three_tabs();
    steps.extend([
        act("a program that shows every key", || type_text("cat -v\n")),
        until("it runs", runs),
        act("Cmd+Option+→", || press("cmd+alt+right")),
        until("the second tab", || active() == tabs()[1]),
        act("Cmd+Option+→ twice", || {
            press("cmd+alt+right");
            press("cmd+alt+right");
        }),
        until("around to the first", || active() == tabs()[0]),
        act("Cmd+Option+←", || press("cmd+alt+left")),
        until("around to the last", || active() == tabs()[2]),
        act("Cmd+Option+← twice", || {
            press("cmd+alt+left");
            press("cmd+alt+left");
        }),
        until("the first tab", move || active() == tabs()[0] && runs()),
        act("a line to the program", || type_text("nothing else came\n")),
        until("it got the line alone", || {
            screen().iter().filter(|r| *r == "nothing else came").count() == 2
                && !screen().iter().any(|r| r.contains("^["))
        }),
        act("the palette", || press("cmd+/")),
        until("it is open", || front().palette.is_some()),
        act("Cmd+Option+→", || press("cmd+alt+right")),
        until("closed, the second tab", || front().palette.is_none() && active() == tabs()[1]),
    ]);
    steps
}

/// `f` while fermad stands still: it answers after all of it.
fn before_fermad_answers(f: impl FnOnce()) {
    let fermad = |signal: &str| {
        let socket = ferma_client::socket_path();
        let sent = Command::new("/usr/bin/pkill").arg(signal).arg("-f").arg(socket.as_os_str()).status();
        assert!(sent.unwrap().success(), "fermad was not sent {signal}");
    };
    fermad("-STOP");
    f();
    fermad("-CONT");
}

fn commands_pressed_right_after_a_switch_are_about_that_tab() -> Vec<Step> {
    // FR-TAB-3, FR-TAB-4, review: keys come before fermad has answered the first of them: both
    // steps went to the same tab, and Cmd+W closed the tab just left.
    let mut steps = three_tabs();
    steps.extend([
        act("Cmd+Option+→ twice", at_once(&["cmd+alt+right", "cmd+alt+right"])),
        until("two steps, the last tab", || active() == 3),
        act("Cmd+Option+← and Cmd+W", at_once(&["cmd+alt+left", "cmd+w"])),
        until("the second tab is gone, not the last", || tabs() == [1, 3] && !modal_open()),
        act("Cmd+T", || press("cmd+t")),
        until("three again", || tabs() == [1, 3, 4] && active() == 4),
        act("Cmd+1, Cmd+W and Cmd+Option+→", at_once(&["cmd+1", "cmd+w", "cmd+alt+right"])),
        until("one to the right of the tab that came in front", || tabs() == [3, 4] && active() == 4),
        act("Cmd+T and Cmd+W", at_once(&["cmd+t", "cmd+w"])),
        until("the new tab in front", || tabs().len() == 3 && active() == tabs()[2]),
        pause(300),
        check("nothing was closed in its stead", || tabs().len() == 3 && tabs()[..2] == [3, 4]),
        act("Cmd+T and Cmd+Option+← twice", at_once(&["cmd+t", "cmd+alt+left", "cmd+alt+left"])),
        until("two to the left of the new one", || tabs().len() == 4 && active() == 4),
    ]);
    steps
}

/// Pressed one after another before fermad has answered the first.
fn at_once(keys: &'static [&'static str]) -> impl Fn() {
    move || before_fermad_answers(|| keys.iter().for_each(|k| press(k)))
}

fn typing_right_after_a_switch_goes_to_the_tab_switched_to() -> Vec<Step> {
    // FR-TAB-4: what was typed, Cmd+V and Cmd+F went to the tab just left. Digits: a made-up press of
    // a letter is read by the layout the Mac has now.
    let says = |text: &'static str| move || screen().iter().any(|l| l.contains(text));
    let find = || shown().first().and_then(|w| w.find.clone());
    let mut steps = three_tabs();
    steps.extend([
        act("Cmd+Option+→ and typing", at_once(&["cmd+alt+right", "4", "2"])),
        until("typed into the second tab", move || active() == 2 && says("$ 42")()),
        act("back, and Cmd+V", || {
            set_clipboard("pasted");
            at_once(&["cmd+1", "1", "cmd+2", "cmd+v", "2"])();
        }),
        until("the paste in its place among the keys", move || active() == 2 && says("$ 42pasted2")()),
        act("the first tab", || press("cmd+1")),
        until("only what was typed for it", move || active() == 1 && says("$ 1")()),
        check("nothing else", move || !says("42")() && !says("pasted")() && !says("$ 12")()),
        act("Cmd+2 and Cmd+V", at_once(&["cmd+2", "cmd+v"])),
        until("the paste with nothing typed before it", move || active() == 2 && says("$ 42pasted2pasted")()),
        act("Cmd+3, Cmd+F and typing", at_once(&["cmd+3", "cmd+f", "7", "8"])),
        until("into the find bar of the third tab", move || active() == 3 && find().is_some_and(|f| f.0 == "78")),
        act("Esc, and a program with its own arrows", || {
            press("esc");
            type_text("printf '\\033[?1h'; cat -v\n");
        }),
        until("it runs", || screen().iter().any(|l| l.contains("cat -v")) && !prompt()),
        act("the second tab", || press("cmd+2")),
        until("in front", move || active() == 2 && says("$ 42pasted2")()),
        act("Cmd+3 and an arrow", at_once(&["cmd+3", "up", "9"])),
        until("as the program of the third tab asked for it", says("^[OA9")),
        act("Cmd+T and typing", at_once(&["cmd+t", "5", "6"])),
        until("into the new tab", move || tabs().len() == 4 && active() == tabs()[3] && says("56")()),
        act("Cmd+W and typing", at_once(&["cmd+w", "3"])),
        until("into the one that came in front", move || tabs().len() == 3 && active() == 3 && says("^[OA93")()),
        act("Cmd+T, typing, a step and typing", at_once(&["cmd+t", "8", "cmd+1", "0"])),
        until("each in its tab", move || tabs().len() == 4 && active() == 1 && says("$ 10")()),
        act("the new one", || press("cmd+4")),
        until("has its own", move || active() == tabs()[3] && says("$ 8")()),
        check("and no more", move || !says("80")()),
    ]);
    steps
}

fn what_waits_goes_on_when_another_window_has_the_keyboard() -> Vec<Step> {
    // FR-TAB-4, review: Cmd+T that waited was dropped, and what was typed after it, for the new tab, ran
    // in the one before.
    let says = |text: &'static str| move || screen().iter().any(|l| l.contains(text));
    let has_keys = || {
        let mtm = objc2::MainThreadMarker::new().unwrap();
        let key = objc2_app_kit::NSApplication::sharedApplication(mtm).keyWindow();
        key.is_some_and(|w| w.title().to_string() != "Settings")
    };
    let mut steps = three_tabs();
    steps.extend([
        act("Cmd+Option+→, typing, Cmd+T, typing, and Settings comes in front", move || {
            before_fermad_answers(|| {
                ["cmd+alt+right", "4", "cmd+t", "5"].iter().for_each(|k| press(k));
                app::with(|a| a.show_settings(None));
                assert!(!has_keys(), "the keyboard is not the terminal's");
            });
        }),
        until("the new tab has its own", move || tabs().len() == 4 && active() == tabs()[3] && says("$ 5")()),
        act("the second tab", || press("cmd+2")),
        until("has its own", move || active() == 2 && says("$ 4")()),
        check("and no more", move || !says("$ 45")()),
        act("a name for tab 3", || {
            let ctl = std::env::var_os("FERMA_FERMACTL").unwrap();
            assert!(Command::new(ctl).args(["rename", "3", "zebra"]).status().unwrap().success());
        }),
        until("so it is", || front().titles.iter().any(|t| t == "zebra")),
        act("Cmd+1, typing, it is chosen in Quick Open, Cmd+W, and Settings comes in front", || {
            before_fermad_answers(|| {
                ["cmd+1", "7", "cmd+p"].iter().for_each(|k| press(k));
                type_text("zebra\n");
                press("cmd+w");
                app::with(|a| a.show_settings(None));
            });
        }),
        until("the one chosen is closed", || tabs().len() == 3 && tabs()[..2] == [1, 2] && !modal_open()),
        act("Cmd+1, typing and New Window, and Settings comes in front", move || {
            before_fermad_answers(|| {
                ["cmd+1", "6", "cmd+n"].iter().for_each(|k| press(k));
                app::with(|a| a.show_settings(None));
            });
        }),
        until("a shortcut of the app, not of the tab, goes on too", || shown().len() == 2),
    ]);
    steps
}

fn news_that_came_to_busy_windows_are_heard() -> Vec<Step> {
    // FR-TAB-4, review: the news of the tab came while the windows were busy, and nobody looked at them
    // later: what was typed waited for the next ones, 5 s and more.
    use ferma_app::platform::testing::turn_the_loop;
    let mut steps = three_tabs();
    steps.extend([
        act("Cmd+Option+→, the windows busy as fermad answers, and typing", || {
            press("cmd+alt+right");
            app::with(|a| turn_the_loop(|| a.told_while_busy()));
            press("4");
            assert!(!front().waits, "the key waits for news that have come");
        }),
        until("typed into the second tab", || active() == 2 && screen().iter().any(|l| l.contains("$ 4"))),
    ]);
    steps
}

fn cmd_9_right_after_merge_all_is_the_last_of_all_tabs() -> Vec<Step> {
    // FR-TAB-4, FR-WIN-4: the tabs came through the connections of the windows that went, and Cmd+9
    // counted those the window had before.
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("New Window", || app::open_new_window(0)),
        until("two windows with a tab each", || shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1)),
        act("Merge All Windows and Cmd+9", || {
            before_fermad_answers(|| {
                app::merge_all();
                press("cmd+9");
            });
        }),
        until("one window with both tabs", || shown().len() == 1 && tabs().len() == 2),
        until("the last of them in front", || active() == tabs()[1]),
    ]
}

fn a_tab_that_comes_or_goes_leaves_the_others_alone() -> Vec<Step> {
    // FR-TAB-3, FR-TAB-4, FR-TAB-10, review: a tab leaves or comes through the connection of the
    // other window. Cmd+W right after closed the tab to be kept, or the one just left.
    let palette = |row: &'static str| {
        let chosen =
            move || shown().first().and_then(|w| w.palette.clone()).is_some_and(|p| p.1.as_deref() == Some(row));
        [
            act("the palette", move || {
                app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
                type_text(row);
            }),
            until(row, chosen),
            act("Enter and Cmd+W, one after the other in the queue", || {
                start::press_later("enter");
                start::press_later("cmd+w");
            }),
        ]
    };
    let mut steps = three_tabs();
    steps.extend(palette("Keep Tab in Background"));
    steps.extend([
        until("it is in the background", || tabs() == [2, 3] && hidden_session() == 1),
        pause(500),
        check("no tab was closed", || tabs() == [2, 3] && hidden_session() == 1 && !modal_open()),
        act("it is chosen in the list of sessions, and Cmd+W", || {
            before_fermad_answers(|| {
                app::bring_or_focus(wid(), 1);
                press("cmd+w");
            });
        }),
        until("it is closed", || app::seen().iter().all(|w| !w.tabs.contains(&1))),
        pause(500),
        check("and the tab just left is not", || tabs() == [2, 3] && !modal_open()),
        act("a name for tab 2, and tab 3 in front", || {
            let ctl = std::env::var_os("FERMA_FERMACTL").unwrap();
            assert!(Command::new(ctl).args(["rename", "2", "zebra"]).status().unwrap().success());
            press("cmd+2");
        }),
        until("so it is", || front().titles.iter().any(|t| t == "zebra") && active() == 3),
    ]);
    steps.extend(palette("zebra"));
    steps.extend([
        until("one is closed", || tabs().len() == 1),
        check("the one chosen", || tabs() == [3] && !modal_open()),
    ]);
    steps
}

/// The first shown window.
fn front() -> app::Seen {
    shown().into_iter().next().unwrap()
}

fn pinned() -> Vec<u32> {
    shown().first().map(|w| w.pinned.clone()).unwrap_or_default()
}

/// A press of the right button on tab number `i`, as AppKit delivers it.
fn right_click_tab(i: usize) {
    let (mid, _) = tab_px(i);
    let none = objc2_app_kit::NSEventModifierFlags::empty();
    let right = objc2_app_kit::NSEventType::RightMouseDown;
    ferma_app::platform::testing::mouse(wid(), mid.0, mid.1, right, 1, none);
}

/// The item `title` of the menu that would have opened, chosen as a click does.
fn choose_item(title: &str) {
    use ferma_app::platform::overview;
    let at = overview::last_menu().iter().position(|t| t == title).unwrap_or_else(|| {
        panic!("no {title:?} in {:?}", overview::last_menu());
    });
    overview::choose(at as isize);
}

fn three_tabs() -> Vec<Step> {
    vec![
        until("the shell", prompt),
        act("two more tabs, the first in front", || {
            press("cmd+t");
            press("cmd+t");
            press("cmd+1");
        }),
        until("three, drawn, the first in front", || {
            tabs().len() == 3 && front().bar_drawn == 3 && active() == tabs()[0]
        }),
    ]
}

fn the_menu_of_a_tab_acts_on_that_tab() -> Vec<Step> {
    // FR-TAB-16: a right click and Ctrl+click; it acts on the tab clicked and leaves the one in
    // front there. FR-TAB-15: pinned, the tab goes first, as wide as its name.
    use ferma_app::platform::overview;
    thread_local! {
        static T: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
        static FRAMES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    fn t(i: usize) -> u32 {
        T.with(|t| t.borrow()[i])
    }
    let mut steps = three_tabs();
    steps.extend(vec![
        pause(700),
        act("a right click on the third", || {
            T.with(|t| *t.borrow_mut() = tabs());
            FRAMES.set(front().frames);
            app::WHY_FRAME_ARMED.store(true, std::sync::atomic::Ordering::Relaxed);
            overview::forget_menu();
            right_click_tab(2);
        }),
        until("its menu", || {
            overview::last_menu()
                == [
                    "Pin Tab",
                    "Rename…",
                    "Mute Tab",
                    "",
                    "Save History to File…",
                    "Show Folder in Finder",
                    "Copy Folder Path",
                    "",
                    "Move Tab to New Window",
                    "Keep Tab in Background",
                    "",
                    "Close Other Tabs",
                    "Close Tab",
                ]
        }),
        check("the first is still in front", || active() == t(0)),
        act("Pin Tab", || choose_item("Pin Tab")),
        until("it is first, with a pin, the one in front stays in front", || {
            tabs() == [t(2), t(0), t(1)]
                && pinned() == [t(2)]
                && active() == t(0)
                && front().pins.first() == Some(&(t(2), Some(true)))
        }),
        check("as wide as its name, a gap after it", || {
            let w = front();
            let width = |i: usize| w.bar[i].2 - w.bar[i].1;
            width(0) < width(1) && w.bar[1].1 - w.bar[0].2 > 4.0 && (w.bar[2].1 - w.bar[1].2).abs() < 0.5
        }),
        pause(600),
        check("no frame of the terminal was drawn for it", || {
            let same = front().frames == FRAMES.get();
            if !same && let Some(why) = app::WHY_FRAME.lock().unwrap().take() {
                eprintln!("the frame came from:\n{why}");
            }
            same
        }),
        act("Ctrl+click on the second of the others", || {
            overview::forget_menu();
            let (mid, _) = tab_px(2);
            let ctrl = objc2_app_kit::NSEventModifierFlags::Control;
            let down = objc2_app_kit::NSEventType::LeftMouseDown;
            ferma_app::platform::testing::mouse(wid(), mid.0, mid.1, down, 1, ctrl);
        }),
        until("the same menu", || overview::last_menu().first().is_some_and(|t| t == "Pin Tab")),
        check("a Ctrl+click does not switch either", || active() == t(0)),
        act("Mute Tab", || choose_item("Mute Tab")),
        until("that one is muted", || front().bar_titles.get(2).is_some_and(|t| t.starts_with("🔕 "))),
        act("the menu of the pinned one", || {
            overview::forget_menu();
            right_click_tab(0);
        }),
        until("it offers to unpin", || overview::last_menu().first().is_some_and(|t| t == "Unpin Tab")),
        act("Rename…", || choose_item("Rename…")),
        until("its name is typed in its place, with room for it", || {
            let w = front();
            w.renaming == Some(t(2)) && w.bar[0].2 - w.bar[0].1 > w.bar_h * 4.0
        }),
        act("a name", || type_text("logs\n")),
        until("it is named", || front().bar_titles.first().is_some_and(|t| t == "logs") && active() == t(0)),
        act("Close Other Tabs of the last one", || {
            overview::forget_menu();
            right_click_tab(2);
        }),
        until("its menu", || !overview::last_menu().is_empty()),
        act("chosen", || choose_item("Close Other Tabs")),
        until("the pinned one stays, the last came in front", || tabs() == [t(2), t(1)] && active() == t(1)),
    ]);
    steps
}

fn a_pinned_tab_has_a_pin_and_asks() -> Vec<Step> {
    // FR-TAB-15: ⌃⌘P and the Shell menu pin; a click on the pin unpins, with a way back; Cmd+W
    // asks, because the history goes with the tab.
    fn pin_px() -> (f32, f32) {
        tab_px(0).1
    }
    vec![
        until("the shell", prompt),
        act("a second tab, then the first again", || {
            press("cmd+t");
            press("cmd+1");
        }),
        until("two tabs", || tabs().len() == 2 && active() == tabs()[0]),
        check("the Shell menu has it", || menu_items("Shell").contains(&"Pin Tab".to_string())),
        act("⌃⌘P", || press("cmd+ctrl+p")),
        until("pinned", || pinned() == [tabs()[0]] && front().pins[0].1 == Some(true)),
        until("told once what it means", || {
            front().banner.is_some_and(|b| b.contains("is pinned") && b.contains("comes back with its history"))
        }),
        act("Cmd+W", || press("cmd+w")),
        until("the question", modal_open),
        act("Cancel", || answer_modal_button(1)),
        until("no question", || !modal_open()),
        pause(400),
        check("the tab stays", || tabs().len() == 2 && pinned().len() == 1),
        act("a click on the pin", || {
            let p = pin_px();
            hover(wid(), p.0, p.1);
            click(wid(), p.0, p.1, 1);
        }),
        until("unpinned, nothing closed", || pinned().is_empty() && tabs().len() == 2),
        until("told, with a way back", || {
            front().banner.is_some_and(|b| b.contains("is unpinned")) && buttons() == ["Pin Again"]
        }),
        act("Pin Again", || {
            let (_, x, y) = front().banner_buttons[0].clone();
            click(wid(), x, y, 1);
        }),
        until("pinned again", || pinned().len() == 1),
        act("a double click on the pin", || {
            let p = pin_px();
            hover(wid(), p.0, p.1);
            click(wid(), p.0, p.1, 1);
        }),
        until("unpinned by the first click", || pinned().is_empty()),
        act("the second, where the close button came under the pointer", || {
            let p = pin_px();
            click(wid(), p.0, p.1, 2);
        }),
        pause(500),
        check("closes nothing", || tabs().len() == 2 && !modal_open()),
        act("pinned once more", || press("cmd+ctrl+p")),
        until("pinned", || pinned().len() == 1),
        act("Cmd+W, and yes", || press("cmd+w")),
        until("the question", modal_open),
        act("Close and Delete History", || answer_modal_button(0)),
        until("the tab is gone", || tabs().len() == 1 && pinned().is_empty()),
        // The question may leave another app in front, and whoever opens a menu has this one there.
        act("Ferma in front", come_forward),
        until("its window has the keyboard", has_keyboard),
        act("Shell → Pin Tab", || choose_menu("Shell", "Pin Tab")),
        until("pinned from the menu", || pinned().len() == 1),
    ]
}

fn pinned_tabs_are_dragged_among_themselves() -> Vec<Step> {
    // FR-TAB-15: the order inside a part changes by a drag, its border is not crossed.
    use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
    fn at(x: f32, kind: T) {
        ferma_app::platform::testing::mouse(wid(), x, front().bar_h / 2.0, kind, 1, F::empty());
    }
    fn mid(i: usize) -> f32 {
        let (_, x0, x1, _) = front().bar[i];
        (x0 + x1) / 2.0
    }
    thread_local! {
        static T0: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn t(i: usize) -> u32 {
        T0.with(|t| t.borrow()[i])
    }
    let mut steps = three_tabs();
    steps.extend(vec![
        act("a fourth, two of them pinned", || {
            press("cmd+t");
            app::later(|a| {
                let ids = a.tab_ids();
                a.set_pinned(ids[0], true);
                a.set_pinned(ids[1], true);
            });
        }),
        until("two and two", || pinned().len() == 2 && tabs().len() == 4 && front().bar.len() == 4),
        pause(400),
        act("the first dragged over the last", || {
            T0.with(|t| *t.borrow_mut() = tabs());
            at(mid(0), T::LeftMouseDown);
            at(mid(0) + 30.0, T::LeftMouseDragged);
            at(mid(3), T::LeftMouseDragged);
        }),
        until("it stops at the end of its part", || tabs() == [t(1), t(0), t(2), t(3)]),
        check("and is not carried over the border under the pointer", || {
            let w = front();
            // The gap before the first of the others ends the part.
            w.dragged.is_some_and(|(f, lifted)| lifted && f.0 + f.2 <= w.bar[2].1)
        }),
        act("let go", || at(mid(3), T::LeftMouseUp)),
        until("settled, still pinned", || front().dragged.is_none() && pinned() == [t(1), t(0)]),
        pause(400),
        act("the last dragged to the start of the window", || {
            at(mid(3), T::LeftMouseDown);
            at(mid(3) - 30.0, T::LeftMouseDragged);
            at(mid(0), T::LeftMouseDragged);
        }),
        until("it stops at the start of the others", || tabs() == [t(1), t(0), t(3), t(2)]),
        check("not carried over the border either", || {
            let w = front();
            w.dragged.is_some_and(|(f, lifted)| lifted && f.0 >= w.bar[1].2)
        }),
        act("let go", || at(mid(0), T::LeftMouseUp)),
        until("settled, not pinned", || front().dragged.is_none() && pinned() == [t(1), t(0)]),
    ]);
    steps
}

fn fermad_knows_the_size_a_window_was_given() -> Vec<Step> {
    // FR-TAB-15: AppKit tells of a resize, not of a move, also when the corner moves with it.
    fn resize(by: (f64, f64)) {
        let w = app::window_point(wid(), 0.0, 0.0).unwrap().0;
        let mut f = w.frame();
        (f.origin.x, f.origin.y) = (f.origin.x + by.0, f.origin.y + by.1);
        (f.size.width, f.size.height) = (f.size.width - by.0, f.size.height - by.1);
        w.setFrame_display(f, true);
    }
    let told = || front().place.is_some() && front().place_told == front().place;
    thread_local! {
        static OLD: std::cell::Cell<Option<(i32, i32, i32, i32)>> = const { std::cell::Cell::new(None) };
    }
    let changed = || front().place_told != OLD.get();
    vec![
        until("the shell", prompt),
        until("the first place is told", told),
        act("its left edge dragged in", || {
            OLD.set(front().place);
            resize((60.0, 0.0));
        }),
        until("told", move || told() && changed()),
        act("its lower edge too, and back", || {
            OLD.set(front().place);
            resize((-60.0, 40.0));
        }),
        until("told again", move || told() && changed()),
        act("as it was", || resize((0.0, -40.0))),
        until("told", told),
    ]
}

fn pinned_tabs_come_back_asleep_after_a_quit() -> Vec<Step> {
    // FR-TAB-15, FR-SES-12, the main way through: pinned, Cmd+Q, Ferma opened again.
    thread_local! {
        static OLD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let mut steps = three_tabs();
    steps.extend(vec![
        act("two pinned, text in the one in front", || {
            app::later(|a| {
                let ids = a.tab_ids();
                a.set_pinned(ids[0], true);
                a.set_pinned(ids[1], true);
            });
            type_text("echo kept-$((40+2))\n");
        }),
        until("printed", || row_of("kept-42").is_some() && pinned().len() == 2),
        pause(500),
        act("Cmd+Q", quit),
        until("no question: Ferma quits", || app::quitting() && !modal_open()),
        act("opened again", || {
            OLD.set(shown().len());
            app::open_new_window(0);
        }),
        until("the pinned tabs, the other one not", || {
            shown().last().is_some_and(|w| shown().len() > OLD.get() && w.tabs.len() == 2 && w.pinned == w.tabs)
        }),
        until("what was on the screen, a new shell under it", || {
            let w = shown().pop().unwrap();
            let row = |t: &str| w.screen.iter().position(|r| r.contains(t));
            matches!((row("kept-42"), row("new shell")), (Some(a), Some(b)) if a < b)
        }),
        until("only the one in front woke", || {
            let w = shown().pop().unwrap();
            w.asleep == [w.tabs[1]] && w.tab_marks.get(1) == Some(&"◌") && w.active == w.tabs[0]
        }),
    ]);
    steps
}

fn a_pinned_tab_near_its_limit_says_so() -> Vec<Step> {
    // FR-HIS-9: a card, once, with a way to the settings and to a file.
    vec![
        until("the shell", prompt),
        act("pinned", || app::later(|a| a.perform(ferma_config::KeyAction::PinTab))),
        until("it is", || pinned().len() == 1),
        act("more than its megabyte", || type_text("head -c 1500000 /dev/urandom | base64; echo all-$((1+1))\n")),
        until("the card", || front().banner.is_some_and(|b| b.contains("History of “") && b.contains("full"))),
        until("its buttons", || buttons() == ["History Settings…", "Save to File…"]),
        until("all printed", || row_of("all-2").is_some()),
        act("History Settings…", || {
            let (_, x, y) = front().banner_buttons[0].clone();
            click(wid(), x, y, 1);
        }),
        until("the settings, with the room it takes", || {
            front().settings_open && app::pinned_room().is_some_and(|r| r.starts_with("1 tab, "))
        }),
        check("the card went", || front().banner.is_none()),
    ]
}

fn a_busy_tab_asks_before_it_closes() -> Vec<Step> {
    // FR-TAB-3: a tab with a running program asks; Cancel keeps it, Close ends it.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+T", || press("cmd+t")),
        until("two tabs", || tabs().len() == 2 && active() == tabs()[1]),
        act("start sleep in the new tab", || {
            app::with(|a| a.insert_text(&format!("{WORK_RUNS}\r")));
        }),
        until("it runs", work_runs),
        act("Cmd+W", || press("cmd+w")),
        until("the question", modal_open),
        // Close, Keep in Background, Cancel.
        act("Cancel", || answer_modal_button(2)),
        until("the question is gone", || !modal_open()),
        pause(500),
        check("the tab stays", || tabs().len() == 2),
        act("Cmd+W again", || press("cmd+w")),
        until("the question", modal_open),
        act("Close", || answer_modal(true)),
        until("the tab is gone", || tabs() == [1]),
    ]
}

fn a_busy_tab_can_go_on_in_the_background() -> Vec<Step> {
    // FR-TAB-3, FR-TAB-13, the owner: Cmd+W on a tab with work offers what closing the window
    // does: Keep in Background. The tab leaves the window, its program goes on, the chip
    // says so and Open Here brings it back.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+T", || press("cmd+t")),
        until("two tabs", || tabs().len() == 2 && active() == tabs()[1]),
        act("start sleep in the new tab", || {
            app::with(|a| a.insert_text(&format!("{WORK_RUNS}\r")));
        }),
        until("it runs", work_runs),
        act("Cmd+W", || press("cmd+w")),
        until("the question", modal_open),
        act("Keep in Background", || answer_modal_button(1)),
        until("the tab left the window, the chip says it goes on", || {
            tabs().len() == 1 && chip().is_some_and(|c| c.0.contains("1 in background"))
        }),
        check("no window shown for it", || shown().len() == 1),
        act("the chip, Open Here", || {
            ferma_app::platform::overview::hold_menus();
            ferma_app::platform::overview::forget_menu();
            let (_, x0, x1) = chip().unwrap();
            click(wid(), (x0 + x1) / 2.0, shown()[0].bar_h / 2.0, 1);
        }),
        until("its menu", || ferma_app::platform::overview::last_menu().len() >= 2),
        act("the session", || ferma_app::platform::overview::choose(1)),
        until("back in the window, its program still there", || {
            tabs().len() == 2 && chip().is_none() && screen().iter().any(|l| l.contains("sleep 100"))
        }),
    ]
}

fn a_dragged_tab_follows_the_pointer_and_can_leave_the_window() -> Vec<Step> {
    // ADR-0020, FR-TAB-7, FR-WIN-4, the owner: tabs moved with no sign of it, and a tab taken
    // out of the window showed nothing under the pointer. A dragged tab is lifted and follows
    // the pointer, the others make room; out of the window a copy of it follows the pointer.
    use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
    fn w() -> app::Seen {
        shown().into_iter().next().unwrap()
    }
    fn at(x: f32, kind: T) {
        let y = w().bar_h / 2.0;
        ferma_app::platform::testing::mouse(wid(), x, y, kind, 1, F::empty());
    }
    thread_local! {
        static FIRST: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static X0: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    }
    vec![
        until("the shell", prompt),
        // The owner: the window's only tab stays where it is.
        act("the only tab pressed and dragged", || {
            let (_, x0, x1, _) = w().bar[0];
            at((x0 + x1) / 2.0, T::LeftMouseDown);
            at((x0 + x1) / 2.0 + 120.0, T::LeftMouseDragged);
        }),
        pause(300),
        check("not lifted, not moved", || w().dragged.is_some_and(|(_, lifted)| !lifted) || w().dragged.is_none()),
        act("let go", || {
            let (_, x0, x1, _) = w().bar[0];
            at((x0 + x1) / 2.0 + 120.0, T::LeftMouseUp);
        }),
        act("two more tabs, the first in front", || {
            press("cmd+t");
            press("cmd+t");
            press("cmd+1");
        }),
        until("three, drawn, the first in front", || tabs().len() == 3 && w().bar_drawn == 3 && active() == tabs()[0]),
        act("the first tab pressed and moved a little", || {
            FIRST.set(tabs()[0]);
            let (_, x0, x1, _) = w().bar[0];
            X0.set(x0);
            let mid = (x0 + x1) / 2.0;
            at(mid, T::LeftMouseDown);
            at(mid + 40.0, T::LeftMouseDragged);
        }),
        until("lifted, under the pointer", || {
            w().dragged.is_some_and(|(f, lifted)| lifted && (f.0 - (X0.get() + 40.0)).abs() <= 2.0)
        }),
        check("still the first in the list", || tabs()[0] == FIRST.get()),
        act("over the third tab", || {
            let (_, x0, x1, _) = w().bar[2];
            at((x0 + x1) / 2.0 + 20.0, T::LeftMouseDragged);
        }),
        until("it went past the others: last in the list, still lifted", || {
            tabs()[2] == FIRST.get() && w().dragged.is_some_and(|d| d.1)
        }),
        act("let go", || {
            let (_, x0, x1, _) = w().bar[2];
            at((x0 + x1) / 2.0, T::LeftMouseUp);
        }),
        until("it settles in its place, not lifted", || {
            let s = w();
            let (_, x0, _, _) = s.bar[2];
            s.dragged.is_none() && s.tab_grounds.len() == 3 && s.bar[2].0 == FIRST.get() && x0 > 0.0
        }),
        // Review round 3: a tab could not be dragged to the first place.
        act("it pressed again and held at the left end", || {
            let (_, x0, x1, _) = w().bar[2];
            at((x0 + x1) / 2.0, T::LeftMouseDown);
            at((x0 + x1) / 2.0 - 40.0, T::LeftMouseDragged);
            at(1.0, T::LeftMouseDragged);
        }),
        until("first in the list", || tabs()[0] == FIRST.get()),
        act("let go there", || at(1.0, T::LeftMouseUp)),
        until("settled first", || w().dragged.is_none() && w().bar[0].0 == FIRST.get()),
        // Review: the release went to a question (Cmd+W on a busy tab), never here: the tab stayed
        // lifted and the next drag in the terminal moved it instead of selecting.
        act("a tab pressed and moved, its release lost, then a move with no button", || {
            let (_, x0, x1, _) = w().bar[0];
            at((x0 + x1) / 2.0, T::LeftMouseDown);
            at((x0 + x1) / 2.0 + 40.0, T::LeftMouseDragged);
            hover(wid(), 600.0, 600.0);
        }),
        until("it settled, not lifted", || w().dragged.is_none() && w().ghost.is_none()),
        // Review: the dragged tab ended while carried out of the window: its copy stayed.
        act("the first tab carried out of the window", || {
            let (_, x0, x1, _) = w().bar[0];
            at((x0 + x1) / 2.0, T::LeftMouseDown);
            at((x0 + x1) / 2.0 + 10.0, T::LeftMouseDragged);
            let width = w().frame.0;
            ferma_app::platform::testing::mouse(
                wid(),
                width + 300.0,
                w().bar_h + 200.0,
                T::LeftMouseDragged,
                1,
                F::empty(),
            );
        }),
        until("its copy", || w().ghost.is_some()),
        act("its shell ends", || send_to(tabs()[0], b"exit\n")),
        until("two tabs, no copy, nothing lifted", || {
            tabs().len() == 2 && w().ghost.is_none() && w().dragged.is_none()
        }),
        act("the release out of the window", || {
            let width = w().frame.0;
            ferma_app::platform::testing::mouse(wid(), width + 300.0, w().bar_h + 200.0, T::LeftMouseUp, 1, F::empty());
        }),
        pause(500),
        check("no new window for a tab that is gone", || shown().len() == 1 && tabs().len() == 2),
        act("the last tab pressed and taken out of the window", || {
            let last = w().bar.len() - 1;
            let (_, x0, x1, _) = w().bar[last];
            at((x0 + x1) / 2.0, T::LeftMouseDown);
            at((x0 + x1) / 2.0 + 10.0, T::LeftMouseDragged);
            let width = w().frame.0;
            ferma_app::platform::testing::mouse(
                wid(),
                width + 300.0,
                w().bar_h + 200.0,
                T::LeftMouseDragged,
                1,
                F::empty(),
            );
        }),
        until("its copy follows the pointer, the tab pales in the bar", || w().ghost.is_some()),
        act("let go out of the window", || {
            let width = w().frame.0;
            ferma_app::platform::testing::mouse(wid(), width + 300.0, w().bar_h + 200.0, T::LeftMouseUp, 1, F::empty());
        }),
        until("a new window with the tab, the copy gone", || {
            shown().len() == 2
                && shown().iter().all(|s| s.ghost.is_none())
                && shown().iter().map(|s| s.tabs.len()).sum::<usize>() == 2
        }),
    ]
}

fn the_only_tab_stays_in_its_window() -> Vec<Step> {
    // ADR-0020, review: the window's only tab, not lifted, still went to another window when
    // let go over it. Two windows of one tab each side by side; A's tab pressed, taken over B,
    // let go: it stays. The windows go back where they were (their place is saved).
    use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
    thread_local! {
        static PLACES: std::cell::RefCell<Vec<objc2_foundation::NSRect>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn win(i: usize) -> objc2::rc::Retained<objc2_app_kit::NSWindow> {
        app::window_point(shown()[i].wid, 0.0, 0.0).unwrap().0
    }
    vec![
        until("the shell", prompt),
        act("New Window", || app::open_new_window(0)),
        until("two windows of one tab each", || {
            shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1 && w.bar_drawn == 1)
        }),
        act("side by side", || {
            let (a, b) = (win(0), win(1));
            PLACES.with(|p| *p.borrow_mut() = vec![a.frame(), b.frame()]);
            let vis = a.screen().unwrap().visibleFrame();
            let (fa, fb) = (a.frame(), b.frame());
            a.setFrameOrigin(objc2_foundation::NSPoint::new(
                vis.origin.x,
                vis.origin.y + vis.size.height - fa.size.height,
            ));
            b.setFrameOrigin(objc2_foundation::NSPoint::new(
                vis.origin.x + vis.size.width - fb.size.width,
                vis.origin.y + vis.size.height - fb.size.height - 40.0,
            ));
        }),
        pause(500),
        act("A's only tab pressed, taken over B, let go", || {
            let a = &shown()[0];
            let (_, x0, x1, _) = a.bar[0];
            let y = a.bar_h / 2.0;
            let m = |x: f32, y: f32, k: T| ferma_app::platform::testing::mouse(a.wid, x, y, k, 1, F::empty());
            m((x0 + x1) / 2.0, y, T::LeftMouseDown);
            m((x0 + x1) / 2.0 + 10.0, y, T::LeftMouseDragged);
            let (aw, bw) = (win(0), win(1));
            let (fa, fb) = (aw.frame(), bw.frame());
            let at = objc2_foundation::NSPoint::new(
                (fa.origin.x + fa.size.width).max(fb.origin.x) + 30.0,
                fb.origin.y + fb.size.height - 15.0,
            );
            // Screen points to A's view, in pixels from its top left.
            let p = aw.convertPointFromScreen(at);
            let s = aw.backingScaleFactor() as f32;
            let (vx, vy) = (p.x as f32 * s, (fa.size.height - p.y) as f32 * s);
            m(vx, vy, T::LeftMouseDragged);
            m(vx, vy, T::LeftMouseUp);
        }),
        pause(1500),
        check("it stayed in its window", || shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1)),
        act("the windows back where they were", || {
            let places = PLACES.with(|p| p.borrow().clone());
            for (i, f) in places.iter().enumerate() {
                win(i).setFrame_display(*f, true);
            }
        }),
    ]
}

fn windows_take_and_merge_tabs() -> Vec<Step> {
    // FR-WIN-4: tabs move between windows, no session ends or starts on the way; FR-WIN-3:
    // a window closed goes with its tabs.
    let total = || shown().iter().map(|w| w.tabs.len()).sum::<usize>();
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("New Window", || app::open_new_window(0)),
        until("two windows with a tab each", move || shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1)),
        act("Merge All Windows", app::merge_all),
        until("one window with both tabs", move || shown().len() == 1 && tabs().len() == 2),
        act("Move Tab to New Window", || app::later(|a| a.move_tab_to_new_window())),
        until("two windows again", move || shown().len() == 2 && total() == 2),
        act("close the second window", || {
            let second = shown().iter().map(|w| w.wid).max().unwrap();
            app::request_close(second);
        }),
        until("it goes with its tab, the first keeps its own", move || shown().len() == 1 && total() == 1),
        check("Ferma stays: a session is left", || !app::quitting() && !modal_open()),
    ]
}

fn key_bindings_come_before_the_menu() -> Vec<Step> {
    // FR-CFG-5.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+K bound to new_tab", || press("cmd+k")),
        until("a new tab", || tabs().len() == 2),
        act("Cmd+T bound to none", || press("cmd+t")),
        pause(800),
        check("the menu did not get Cmd+T", || tabs().len() == 2),
    ]
}

fn settings_window_writes_only_the_changed_line() -> Vec<Step> {
    // FR-CFG-6, ADR-0012.
    let before = std::cell::RefCell::new(String::new());
    let before = std::rc::Rc::new(before);
    let (b1, b2) = (before.clone(), before.clone());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings", move || {
            *b1.borrow_mut() = config_text();
            app::with(|a| a.show_settings(None));
        }),
        until("the settings window", || shown().first().is_some_and(|w| w.settings_open)),
        act("font size 15", || app::later_settings(|a| a.settings_debug_set("font_size", "15"))),
        until("the window uses 15 pt", || shown().first().is_some_and(|w| w.font_size == 15.0)),
        check("only that line changed in the file", move || {
            config_text() == b2.borrow().replace("font_size = 13", "font_size = 15")
        }),
        act("hot rows: lots", || app::later_settings(|a| a.settings_debug_set("hot_rows", "lots"))),
        pause(600),
        check("a wrong value leaves the file", || !config_text().contains("hot_rows")),
    ]
}

fn esc_closes_the_settings() -> Vec<Step> {
    // FR-CFG-6: from any place in the window; what Esc already means in the window comes first.
    let none = objc2_app_kit::NSEventModifierFlags::empty();
    let esc = move || ferma_app::platform::testing::press_in_settings(53, "\u{1b}", none);
    let open = |pane: usize| {
        [
            act("open Settings", move || app::later_settings(move |a| a.show_settings(Some(pane)))),
            until("the settings window", || shown().first().is_some_and(|w| w.settings_open)),
            pause(200),
        ]
    };
    let before = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let file = before.clone();
    let closed = || {
        let before = before.clone();
        [
            until("closed, the terminal has the keyboard", || {
                shown().first().is_some_and(|w| w.shown && !w.settings_open && w.keys)
            }),
            check("its tab and the file are as they were", move || {
                tabs().len() == 1 && config_text() == *before.borrow()
            }),
        ]
    };
    let mut steps = vec![until("the first tab", prompt), act("the file", move || *file.borrow_mut() = config_text())];
    // Appearance: the keyboard at the controls; Keyboard: in a text field.
    for pane in [0, 2] {
        steps.extend(open(pane));
        steps.push(act("Esc", esc));
        steps.extend(closed());
    }
    steps.extend(open(2));
    steps.extend([
        act("9 typed in a field, not entered", move || {
            ferma_app::platform::testing::press_in_settings(25, "9", none);
        }),
        act("Esc", esc),
    ]);
    steps.extend(closed());
    steps.extend(open(2));
    steps.extend([
        act("the shortcut field waits for keys", || {
            app::later_settings(|a| a.settings_debug_set("quick_shortcut", ""))
        }),
        pause(200),
        act("Esc", esc),
        pause(300),
        check("only the field gives up", || shown()[0].settings_open),
        act("Esc again", esc),
    ]);
    steps.extend(closed());
    steps
}

fn a_folder_for_new_tabs_that_is_gone_is_told_once_with_its_setting() -> Vec<Step> {
    // FR-TAB-14: the tab opens in the home folder, the window says why and offers the setting;
    // Home Folder chosen there goes into the file.
    let gone = || banner().is_some_and(|b| b.contains("Can't open the folder from Settings") && b.contains("~/gone"));
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+T", || app::later(|a| a.new_tab())),
        until("the second tab", || tabs().len() == 2),
        until("the message with Settings…", move || gone() && banner_button("Settings…").is_some()),
        act("×", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
        }),
        until("the message gone", move || !gone()),
        act("another tab", || app::later(|a| a.new_tab())),
        until("the third tab", || tabs().len() == 3),
        pause(600),
        check("told once, not for every tab", move || !gone()),
        act("the folder comes, a tab", || {
            std::fs::create_dir_all(PathBuf::from(std::env::var_os("HOME").unwrap()).join("gone")).unwrap();
            app::later(|a| a.new_tab());
        }),
        until("the fourth tab", || tabs().len() == 4),
        act("the folder goes again, a tab", || {
            std::fs::remove_dir_all(PathBuf::from(std::env::var_os("HOME").unwrap()).join("gone")).unwrap();
            app::later(|a| a.new_tab());
        }),
        until("told again: it had opened since", move || gone() && banner_button("Settings…").is_some()),
        act("Settings…", || {
            let (x, y) = banner_button("Settings…").unwrap();
            click(wid(), x, y, 1);
        }),
        until("the settings window, the message gone", move || {
            shown().first().is_some_and(|w| w.settings_open) && !gone()
        }),
        act("New tabs open in: Home Folder", || app::later_settings(|a| a.settings_debug_set("new_tab_dir", "home"))),
        until("the file says so", || config_text().contains("new_tab_dir = \"home\"")),
    ]
}

fn the_palette_finds_and_runs_without_a_terminal_frame() -> Vec<Step> {
    // FR-WIN-7: Cmd+/ lists the commands without a shortcut and the tabs; typing finds the
    // others; Enter runs the chosen one; Cmd+P lists the tabs; a press outside closes it. The
    // palette is a layer of its own: typing into it draws no frame of the terminal.
    let palette = || shown().first().and_then(|w| w.palette.clone());
    let frames = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let (f1, f2) = (frames.clone(), frames.clone());
    vec![
        until("the prompt", prompt),
        act("Cmd+/", || app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette))),
        until("the empty list: no shortcut, the settings in one row, the tabs", move || {
            palette().is_some_and(|(q, sel, rows)| {
                q.is_empty()
                    && sel.as_deref() == Some("New Claude Code Tab Here")
                    && rows.contains(&"Settings: …".to_string())
                    && rows.contains(&"# Open tabs".to_string())
                    && !rows.contains(&"New Tab".to_string())
            })
        }),
        pause(400),
        act("typing", move || {
            f1.set(shown()[0].frames);
            type_text("set");
        }),
        until("the settings found, Settings… first", move || {
            palette().is_some_and(|(q, sel, rows)| {
                q == "set" && sel.as_deref() == Some("Settings…") && rows.contains(&"Settings: Shell".to_string())
            })
        }),
        pause(300),
        check("typing drew no frame of the terminal", move || shown()[0].frames == f2.get()),
        act("↓, then Enter", || {
            app::later(|a| a.command("moveDown:"));
            app::later(|a| a.command("insertNewline:"));
        }),
        until("the settings window, the palette gone", move || {
            shown().first().is_some_and(|w| w.settings_open) && palette().is_none()
        }),
        act("close the settings; Cmd+/, new tab, Enter", || {
            app::later_settings(|a| a.settings_close());
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        }),
        until("the palette again", move || palette().is_some()),
        act("new tab, Enter", || {
            type_text("new tab");
            app::later(|a| a.command("insertNewline:"));
        }),
        until("a second tab", || tabs().len() == 2),
        act("Cmd+P", || app::later(|a| a.perform(ferma_config::KeyAction::QuickOpen))),
        until("the tabs only", move || {
            palette().is_some_and(|(_, _, rows)| rows.len() == 2 && rows.iter().all(|r| !r.starts_with('#')))
        }),
        act("a press outside", || {
            let w = &shown()[0];
            click(wid(), 30.0, w.frame.1 * 0.8, 1);
        }),
        until("the palette gone", move || palette().is_none()),
        check("still two tabs", || tabs().len() == 2),
        // A program reading the mouse shows each report it gets.
        act("a program reading the mouse", || type_text("printf '\\033[?1002h'; cat -v\n")),
        pause(500),
        act("Cmd+/ again", || app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette))),
        until("open", move || palette().is_some()),
        act("press, drag, release in the terminal", || {
            use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
            let h = shown()[0].frame.1;
            ferma_app::platform::testing::mouse(wid(), 30.0, h * 0.6, T::LeftMouseDown, 1, F::empty());
            ferma_app::platform::testing::mouse(wid(), 400.0, h * 0.8, T::LeftMouseDragged, 1, F::empty());
            ferma_app::platform::testing::mouse(wid(), 400.0, h * 0.8, T::LeftMouseUp, 1, F::empty());
        }),
        until("closed", move || palette().is_none()),
        pause(400),
        check("its drag and release reached no program", || !screen().iter().any(|l| l.contains("^[[M"))),
        act("the program ends", || {
            press("ctrl+c");
            type_text("printf '\\033[?1002l'\n");
        }),
        // Review, round 2: a press the palette took whose release a question ate (Close Tab
        // with work, a modal alert) left its flag on, and the next drag in the terminal was lost.
        pause(400),
        act("Cmd+/, a press outside with no release", || {
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        }),
        until("open once more", move || palette().is_some()),
        act("the press, its release eaten", || {
            use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
            let h = shown()[0].frame.1;
            ferma_app::platform::testing::mouse(wid(), 30.0, h * 0.6, T::LeftMouseDown, 1, F::empty());
        }),
        until("closed by it", move || palette().is_none()),
        act("a selection dragged in the terminal", || {
            let (from, to) = (cell_px(0, 0), cell_px(4, 0));
            drag(wid(), from, to);
        }),
        until("it is made and ended", || shown()[0].selected && !shown()[0].selecting),
        act("Commands… from the menu beside +", || {
            ferma_app::platform::overview::hold_menus();
            ferma_app::platform::overview::forget_menu();
            let w = &shown()[0];
            let (_, x, y) = *w.bar_buttons.iter().find(|b| b.0 == "menu").unwrap();
            click(wid(), x, y, 1);
        }),
        until("the menu", || ferma_app::platform::overview::last_menu().first().is_some_and(|t| t == "Commands…")),
        act("Commands…", || ferma_app::platform::overview::choose(0)),
        until("the palette from the menu", move || palette().is_some_and(|(q, _, _)| q.is_empty())),
    ]
}

fn system_theme_follows_the_appearance() -> Vec<Step> {
    // FR-CFG-4.
    let (config, _) = ferma_config::load();
    let dark = Theme::from_config(&config.resolved(true)).background.0;
    let light = Theme::from_config(&config.resolved(false)).background.0;
    assert_ne!(dark, light);
    let bg = || shown().first().map(|w| w.background);
    vec![
        until("the first tab", || tabs().len() == 1),
        act("the system goes dark", || start::set_appearance(true)),
        until("the dark background", move || bg() == Some(dark)),
        act("the system goes light", || start::set_appearance(false)),
        until("the light background", move || bg() == Some(light)),
    ]
}

fn system_theme_takes_the_chosen_pair() -> Vec<Step> {
    // FR-CFG-2, FR-CFG-4: with theme = "system" the appearance picks dark_theme or light_theme.
    let bg = || shown().first().map(|w| w.background);
    vec![
        until("the first tab", || tabs().len() == 1),
        act("the system goes dark", || start::set_appearance(true)),
        until("Nord", move || bg() == Some([0x2e, 0x34, 0x40, 255])),
        act("the system goes light", || start::set_appearance(false)),
        until("Solarized Light", move || bg() == Some([0xfd, 0xf6, 0xe3, 255])),
    ]
}

fn a_theme_of_the_gallery_applies_at_once() -> Vec<Step> {
    // Roadmap, section 4: a theme chosen in Settings applies without a restart, and the file
    // gets that one line (FR-CFG-6); Classic paints colour 4 dark blue for mc.
    let before = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let (b1, b2) = (before.clone(), before.clone());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings", move || {
            *b1.borrow_mut() = config_text();
            app::with(|a| a.show_settings(None));
        }),
        until("the settings window", || shown().first().is_some_and(|w| w.settings_open)),
        act("Theme: Classic", || app::later_settings(|a| a.settings_debug_set("theme", "Classic"))),
        until("a black background", || shown().first().is_some_and(|w| w.background == [0, 0, 0, 255])),
        check("only the theme line in the file", move || {
            let now = config_text();
            let added: Vec<&str> = now.lines().filter(|l| !b2.borrow().lines().any(|o| o == *l)).collect();
            let kept: Vec<&str> = now.lines().filter(|l| *l != "theme = \"classic\"").collect();
            added == ["theme = \"classic\""] && kept == b2.borrow().lines().collect::<Vec<_>>()
        }),
        check("blue is dark blue", || {
            let (c, _) = ferma_config::load();
            Theme::from_config(&c).palette[4].0 == [0, 0, 0xee, 255]
        }),
    ]
}

fn an_imported_theme_becomes_the_theme() -> Vec<Step> {
    // Roadmap, section 4: an Alacritty theme picked in Settings → Import Theme… goes into
    // the themes folder and is the theme in force at once.
    let dir = config_file().parent().unwrap().to_path_buf();
    let file = dir.join("Downloads/Night Owl.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "[colors.primary]\nbackground = '#011627'\nforeground = '#d6deeb'\n[colors.normal]\nblack = '#011627'\n\
         red = '#ef5350'\ngreen = '#22da6e'\nyellow = '#addb67'\nblue = '#82aaff'\nmagenta = '#c792ea'\n\
         cyan = '#21c7a8'\nwhite = '#ffffff'\n",
    )
    .unwrap();
    let path = file.display().to_string();
    let again = file.clone();
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings", || {
            app::with(|a| a.show_settings(None));
        }),
        until("the settings window", || shown().first().is_some_and(|w| w.settings_open)),
        act("import the theme", move || {
            let path = path.clone();
            app::later_settings(move |a| a.settings_theme_imported(&path));
        }),
        until("its background", || shown().first().is_some_and(|w| w.background == [0x01, 0x16, 0x27, 255])),
        check("the file names it", || config_text().contains("theme = \"Night Owl\"")),
        check("it is in the themes folder", {
            let dir = dir.clone();
            move || dir.join("themes/Night Owl.toml").exists()
        }),
        act("the theme changed and imported again", move || {
            let text = std::fs::read_to_string(&again).unwrap().replace("#011627", "#102030");
            std::fs::write(&again, text).unwrap();
            let path = again.display().to_string();
            app::later_settings(move |a| a.settings_theme_imported(&path));
        }),
        until("the new background", || shown().first().is_some_and(|w| w.background == [0x10, 0x20, 0x30, 255])),
    ]
}

fn a_theme_whose_file_broke_stays_the_theme() -> Vec<Step> {
    // Review, round 3: with the file of the theme in force no longer a theme, a change of the
    // font size in Settings wrote theme = "dark"; only what the user changed is written.
    let dir = config_file().parent().unwrap().to_path_buf();
    let file = dir.join("Gone.toml");
    std::fs::write(
        &file,
        "[colors.primary]\nbackground = '#203040'\nforeground = '#f0f0f0'\n[colors.normal]\nblack = '#000000'\n\
         red = '#aa0000'\ngreen = '#00aa00'\nyellow = '#aaaa00'\nblue = '#0000aa'\nmagenta = '#aa00aa'\n\
         cyan = '#00aaaa'\nwhite = '#aaaaaa'\n",
    )
    .unwrap();
    let path = file.display().to_string();
    let themes = dir.join("themes/Gone.toml");
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings and import the theme", move || {
            app::with(|a| a.show_settings(None));
            let path = path.clone();
            app::later_settings(move |a| a.settings_theme_imported(&path));
        }),
        until("the theme in force", || config_text().contains("theme = \"Gone\"")),
        act("its file breaks, Settings shows again", move || {
            std::fs::write(&themes, "[window]\nopacity = 0.9\n").unwrap();
            app::with(|a| a.show_settings(None));
        }),
        act("font size 15", || app::later_settings(|a| a.settings_debug_set("font_size", "15"))),
        until("the size is written", || config_text().contains("font_size = 15")),
        check("the theme stays", || config_text().contains("theme = \"Gone\"")),
    ]
}

fn a_missing_theme_gives_way_to_a_chosen_one() -> Vec<Step> {
    // Review, round 4: theme = "Gone" without a file draws Ferma Dark, shows "(not found)" in
    // Settings, and choosing Ferma Dark there writes it.
    vec![
        until("the first tab", || tabs().len() == 1),
        check("Ferma Dark is drawn", || shown().first().is_some_and(|w| w.background == [0x1e, 0x1e, 0x1e, 255])),
        act("open Settings", || {
            app::with(|a| a.show_settings(None));
        }),
        until("the settings window", || shown().first().is_some_and(|w| w.settings_open)),
        act("Theme: Ferma Dark", || app::later_settings(|a| a.settings_debug_set("theme", "Ferma Dark"))),
        until("the file says dark", || config_text().contains("theme = \"dark\"")),
    ]
}

fn a_reimport_in_another_case_keeps_the_appearance_pair() -> Vec<Step> {
    // Review, round 4: "Night Owl.toml" replaces "night owl.toml"; dark_theme, which named the
    // old file, names the new one.
    let dir = config_file().parent().unwrap().to_path_buf();
    let theme = "[colors.primary]\nbackground = '#011627'\nforeground = '#d6deeb'\n[colors.normal]\n\
                 black = '#011627'\nred = '#ef5350'\ngreen = '#22da6e'\nyellow = '#addb67'\nblue = '#82aaff'\n\
                 magenta = '#c792ea'\ncyan = '#21c7a8'\nwhite = '#ffffff'\n";
    let (lower, upper) = (dir.join("a/night owl.toml"), dir.join("b/Night Owl.toml"));
    for p in [&lower, &upper] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, theme).unwrap();
    }
    let (lower, upper) = (lower.display().to_string(), upper.display().to_string());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings and import night owl", move || {
            app::with(|a| a.show_settings(None));
            let p = lower.clone();
            app::later_settings(move |a| a.settings_theme_imported(&p));
        }),
        until("night owl in force", || config_text().contains("theme = \"night owl\"")),
        act("import Night Owl", move || {
            let p = upper.clone();
            app::later_settings(move |a| a.settings_theme_imported(&p));
        }),
        until("the pair follows", || config_text().contains("dark_theme = \"Night Owl\"")),
    ]
}

fn a_theme_deleted_while_settings_are_open_keeps_its_name() -> Vec<Step> {
    // Review, round 5: a theme still in the list whose file went was written as "dark".
    let dir = config_file().parent().unwrap().to_path_buf();
    let src = dir.join("Downloads/Night Owl.toml");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(
        &src,
        "[colors.primary]\nbackground = '#011627'\nforeground = '#d6deeb'\n[colors.normal]\nblack = '#011627'\n\
         red = '#ef5350'\ngreen = '#22da6e'\nyellow = '#addb67'\nblue = '#82aaff'\nmagenta = '#c792ea'\n\
         cyan = '#21c7a8'\nwhite = '#ffffff'\n",
    )
    .unwrap();
    let path = src.display().to_string();
    let installed = dir.join("themes/Night Owl.toml");
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings and import Night Owl", move || {
            app::with(|a| a.show_settings(None));
            let p = path.clone();
            app::later_settings(move |a| a.settings_theme_imported(&p));
        }),
        until("Night Owl in force", || config_text().contains("theme = \"Night Owl\"")),
        act("Theme: Ferma Dark", || app::later_settings(|a| a.settings_debug_set("theme", "Ferma Dark"))),
        until("dark in force", || config_text().contains("theme = \"dark\"")),
        act("its file deleted, then Night Owl picked from the open list", move || {
            std::fs::remove_file(&installed).unwrap();
            app::later_settings(|a| a.settings_debug_set("theme", "Night Owl"));
        }),
        until("the file names Night Owl", || config_text().contains("theme = \"Night Owl\"")),
    ]
}

fn importing_a_missing_theme_takes_the_warning_down() -> Vec<Step> {
    // Review, round 6: theme = "Gone" without a file warns; importing Gone.toml brings the
    // theme and takes the warning down, though the settings file does not change.
    let dir = config_file().parent().unwrap().to_path_buf();
    let src = dir.join("Downloads/Gone.toml");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(
        &src,
        "[colors.primary]\nbackground = '#203040'\nforeground = '#f0f0f0'\n[colors.normal]\nblack = '#000000'\n\
         red = '#aa0000'\ngreen = '#00aa00'\nyellow = '#aaaa00'\nblue = '#0000aa'\nmagenta = '#aa00aa'\n\
         cyan = '#00aaaa'\nwhite = '#aaaaaa'\n",
    )
    .unwrap();
    let path = src.display().to_string();
    vec![
        until("the first tab", || tabs().len() == 1),
        until("the warning", || banner().is_some_and(|b| b.contains("no theme"))),
        act("open Settings and import Gone.toml", move || {
            app::with(|a| a.show_settings(None));
            let p = path.clone();
            app::later_settings(move |a| a.settings_theme_imported(&p));
        }),
        until("its colours", || shown().first().is_some_and(|w| w.background == [0x20, 0x30, 0x40, 255])),
        until("no warning", || banner().is_none()),
    ]
}

fn theme_text(bg: &str) -> String {
    format!(
        "[colors.primary]\nbackground = '{bg}'\nforeground = '#f0f0f0'\n[colors.normal]\nblack = '#000000'\n\
         red = '#aa0000'\ngreen = '#00aa00'\nyellow = '#aaaa00'\nblue = '#0000aa'\nmagenta = '#aa00aa'\n\
         cyan = '#00aaaa'\nwhite = '#aaaaaa'\n"
    )
}

fn a_theme_file_put_back_or_edited_applies() -> Vec<Step> {
    // Review, round 7: a theme file put back by hand, or edited, applies when Ferma comes to
    // the front, as the settings file does.
    let file = config_file().parent().unwrap().join("themes/Gone.toml");
    let edit = file.clone();
    let bg = || shown().first().map(|w| w.background);
    vec![
        until("the first tab", || tabs().len() == 1),
        until("the warning", || banner().is_some_and(|b| b.contains("no theme"))),
        act("Gone.toml put back, Ferma to the front", move || {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, theme_text("#203040")).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        until("its colours", move || bg() == Some([0x20, 0x30, 0x40, 255])),
        until("no warning", || banner().is_none()),
        act("Gone.toml edited, Ferma to the front", move || {
            std::fs::write(&edit, theme_text("#405060")).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        until("the edited colours", move || bg() == Some([0x40, 0x50, 0x60, 255])),
    ]
}

fn an_import_wins_over_an_edit_of_the_file_made_meanwhile() -> Vec<Step> {
    // Review, round 7: the theme in force set to another one in the file by hand, then the
    // theme in force imported again: the import is what applies and what the file says.
    let dir = config_file().parent().unwrap().to_path_buf();
    let src = dir.join("Downloads/Foo.toml");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, theme_text("#102030")).unwrap();
    let (p1, p2) = (src.display().to_string(), src.display().to_string());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("open Settings and import Foo", move || {
            app::with(|a| a.show_settings(None));
            app::later_settings(move |a| a.settings_theme_imported(&p1));
        }),
        until("Foo in force", || config_text().contains("theme = \"Foo\"")),
        act("theme = nord written by hand", || {
            std::fs::write(config_file(), config_text().replace("theme = \"Foo\"", "theme = \"nord\"")).unwrap();
        }),
        act("Foo imported again", move || {
            let p = p2.clone();
            app::later_settings(move |a| a.settings_theme_imported(&p));
        }),
        until("the file says Foo", || config_text().contains("theme = \"Foo\"")),
        until("Foo's colours", || shown().first().is_some_and(|w| w.background == [0x10, 0x20, 0x30, 255])),
    ]
}

fn home_file(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(name)
}

/// A command that gives its tab work and tells by a file that it runs. A tab closed before the
/// shell had started it is a free one and asks nothing: a pause was too short on a busy Mac.
const WORK_RUNS: &str = "sh -c 'touch ~/runs; exec sleep 100'";

fn work_runs() -> bool {
    home_file("runs").exists()
}

fn updater_calls() -> String {
    std::fs::read_to_string(home_file("updater-calls")).unwrap_or_default()
}

/// The buttons of the message in front, in order, without its close box.
fn buttons() -> Vec<String> {
    let mut b: Vec<String> = shown()
        .first()
        .map(|w| w.banner_buttons.iter().map(|b| b.0.clone()).filter(|l| l != "×").collect())
        .unwrap_or_default();
    b.sort();
    b
}

fn a_new_release_is_offered_and_can_be_skipped() -> Vec<Step> {
    // FR-UPD-1: a newer release is offered with Update and Skip This Version; skipped, it is
    // not offered again, and a later one is.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("the offer", || banner().is_some_and(|b| b.contains("Ferma 9.9.9 is out"))),
        until("with Update, What's New and Skip This Version", || {
            buttons() == ["Skip This Version", "Update", "What's New"]
        }),
        act("Skip This Version", update::skip),
        until("the offer goes", || banner().is_none()),
        check("the skipped version is kept", || {
            std::fs::read_to_string(home_file("Library/Application Support/Ferma/update-state"))
                .is_ok_and(|s| s.contains("skipped=9.9.9"))
        }),
        act("another check", || {
            update::reset();
            update::check();
        }),
        until("it ran", || updater_calls().matches("check").count() >= 2),
        pause(500),
        check("the skipped version is not offered", || banner().is_none()),
        act("a later release, a check", || {
            std::fs::write(home_file("updater-version"), "9.9.10").unwrap();
            update::check();
        }),
        until("the later one is offered", || banner().is_some_and(|b| b.contains("Ferma 9.9.10 is out"))),
        act("the release is taken back, a check", || {
            std::fs::write(home_file("updater-mode"), "current").unwrap();
            update::check();
        }),
        until("the offer goes", || banner().is_none()),
    ]
}

fn updater_mode(mode: &str) {
    std::fs::write(home_file("updater-mode"), mode).unwrap();
}

fn said(what: &'static str) -> impl Fn() -> bool {
    move || banner().is_some_and(|b| b.contains(what))
}

fn check_for_updates_in_the_menu_tells_every_outcome() -> Vec<Step> {
    // FR-UPD-2: the item under About Ferma; whatever the check finds is said, unlike the
    // checks Ferma makes by itself.
    use ferma_app::platform::update;
    let ask = || choose_menu("Ferma", "Check for Updates…");
    vec![
        until("the first tab", || tabs().len() == 1),
        check("under About Ferma", || menu_items("Ferma")[..3] == ["About Ferma", "Check for Updates…", "-"]),
        act("a slow check: the latest version runs", move || {
            updater_mode("current");
            std::fs::write(home_file("updater-slow"), "").unwrap();
            ask();
        }),
        until("it says it checks", said("Checking for updates…")),
        until("the latest version", said(concat!("Ferma ", env!("CARGO_PKG_VERSION"), " is the latest version"))),
        until("its card", || banner_button("×").is_some()),
        check("nothing to press", || buttons().is_empty()),
        act("no longer slow", || std::fs::remove_file(home_file("updater-slow")).unwrap()),
        until("it goes by itself", || banner().is_none()),
        act("New Window", || app::open_new_window(0)),
        until("two windows", || shown().len() == 2),
        pause(300),
        check("a window opened later does not say it", || shown().iter().all(|w| w.banner.is_none())),
        act("no network", move || {
            updater_mode("offline");
            ask();
        }),
        until("why it failed", said("Could not check for updates: could not resolve the host")),
        until("with the release page", || buttons() == ["Release Page"]),
        // It stays until a later check, Ferma's own too, knows better.
        act("the network is back, Ferma's own check", || {
            updater_mode("current");
            update::check();
        }),
        until("the failure goes", || banner().is_none()),
        act("no network again", move || {
            updater_mode("offline");
            ask();
        }),
        until("it failed", said("Could not check for updates")),
        act("a newer release, Ferma's own check", || {
            updater_mode("newer");
            update::check();
        }),
        until("the offer", said("Ferma 9.9.9 is out")),
        act("Skip This Version", update::skip),
        until("the offer goes", || banner().is_none()),
        act("asked again", ask),
        until("the skipped version is offered", said("Ferma 9.9.9 is out")),
        until("with Update, What's New and Skip This Version", || {
            buttons() == ["Skip This Version", "Update", "What's New"]
        }),
        act("a build of one's own", move || {
            updater_mode("unsigned");
            ask();
        }),
        until("it says so", said("the releases do not update it")),
        until("with the release page again", || buttons() == ["Release Page"]),
    ]
}

fn an_offer_asked_for_stays_until_answered() -> Vec<Step> {
    // FR-UPD-2, review: an offer asked for, of a version skipped before: Ferma's own check
    // (10 s after the start, once an hour) took it down, or made it one of its own, which
    // updates.check = false takes down. Closed, it is a skipped version again.
    use ferma_app::platform::update;
    fn own_check() {
        CHECKS_AT.set(updater_calls().lines().count());
        update::check();
    }
    thread_local! {
        static CHECKS_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let ran = || updater_calls().lines().count() == CHECKS_AT.get() + 1;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, skipped before", || {
            let p = home_file("Library/Application Support/Ferma/update-state");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "skipped=9.9.9\nlast_check=0\n").unwrap();
            updater_mode("newer");
            choose_menu("Ferma", "Check for Updates…");
        }),
        until("the offer", said("Ferma 9.9.9 is out")),
        act("Ferma's own check", own_check),
        until("it ran", ran),
        pause(500),
        check("the offer stays", || buttons() == ["Skip This Version", "Update", "What's New"]),
        act("updates.check = false written by hand, Ferma in front", || {
            let text = config_text();
            std::fs::write(config_file(), format!("updates.check = false\n{text}")).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        pause(500),
        check("and stays", said("Ferma 9.9.9 is out")),
        act("on again, ×, Ferma's own check", || {
            let text = config_text().replace("updates.check = false\n", "");
            std::fs::write(config_file(), text).unwrap();
            app::later_all(|a| a.check_settings_file());
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
            own_check();
        }),
        until("it ran again", ran),
        pause(500),
        check("closed, the skipped version is not offered by itself", || banner().is_none()),
    ]
}

fn check_for_updates_is_answered_where_it_is_seen() -> Vec<Step> {
    // FR-UPD-2, review: the answer goes in front of a warning that waits, which comes back
    // after it; with every window hidden one comes back; and "Checking…" that had to wait for
    // busy windows does not cover the outcome that overtook it.
    use ferma_app::platform::update;
    let ask = || choose_menu("Ferma", "Check for Updates…");
    vec![
        until("the first tab", || tabs().len() == 1),
        until("a warning of the settings file", || buttons().contains(&"Open the file".to_string())),
        act("asked, the latest version runs", move || {
            updater_mode("current");
            ask();
        }),
        until("the answer in front of it", said("is the latest version")),
        until("the warning is back", || buttons().contains(&"Open the file".to_string())),
        act("× on it, the window hidden, asked", move || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
            app::with(|a| a.hide_window());
            assert!(shown().iter().all(|w| !w.shown), "hidden");
            ask();
        }),
        until("the window is back with the answer", || {
            shown().iter().any(|w| w.shown && w.banner.as_deref().is_some_and(|b| b.contains("is the latest version")))
        }),
        until("it goes", || banner().is_none()),
        // Review: the Settings window, centred as the terminal's is, covered half of the answer.
        act("Settings", || app::later_settings(|a| a.show_settings(None))),
        until("in front", || shown()[0].settings_open && front_title().as_ref() != shown()[0].titles.first()),
        act("asked from there", ask),
        until("the terminal in front of it, with the answer", || {
            front_title().as_ref() == shown()[0].titles.first()
                && banner().is_some_and(|b| b.contains("is the latest version"))
        }),
        check("Settings still open", || shown()[0].settings_open),
        until("the answer goes", || banner().is_none()),
        act("Ferma's own check ends while the windows are busy, asked meanwhile", || {
            update::check();
            app::with(|_| {
                std::thread::sleep(Duration::from_millis(1500));
                update::check_now();
            });
        }),
        until("the answer", said("is the latest version")),
        until("it goes too, nothing left under it", || banner().is_none()),
    ]
}

fn check_for_updates_works_with_the_daily_check_off() -> Vec<Step> {
    // FR-UPD-2, NFR-SEC-5: updates.check = false is about the checks Ferma makes by itself;
    // what was asked for is said, and stays when the settings are read again.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Ferma's own check", || {
            updater_mode("newer");
            update::check();
        }),
        pause(500),
        check("does not run", || updater_calls().is_empty() && banner().is_none()),
        act("Check for Updates…", || choose_menu("Ferma", "Check for Updates…")),
        until("the offer", said("Ferma 9.9.9 is out")),
        act("the settings file changed, Ferma in front", || {
            std::fs::write(config_file(), format!("{}# a line\n", config_text())).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        pause(500),
        check("the offer stays", said("Ferma 9.9.9 is out")),
        act("from the palette: the release is taken back", || {
            updater_mode("current");
            app::with(|a| a.palette_toggle(ferma_app::palette::Mode::Commands));
            type_text("check for updates\n");
        }),
        until("the latest version", said("is the latest version")),
    ]
}

fn check_for_updates_joins_a_check_or_an_install_that_runs() -> Vec<Step> {
    // FR-UPD-2: one check at a time: asked while Ferma's own runs, its outcome is told; asked
    // during an install whose message was closed, the install shows again.
    use ferma_app::platform::update;
    fn checks() -> usize {
        updater_calls().lines().filter(|l| l.starts_with("check")).count()
    }
    let ask = || choose_menu("Ferma", "Check for Updates…");
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a slow check of Ferma's own, and one asked for", move || {
            updater_mode("current");
            std::fs::write(home_file("updater-slow"), "").unwrap();
            update::check();
            ask();
            ask();
        }),
        until("the outcome", said("is the latest version")),
        check("one check", || checks() == 1),
        act("a newer release", move || {
            std::fs::remove_file(home_file("updater-slow")).unwrap();
            updater_mode("slow");
            ask();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("Update", update::install),
        until("downloading", said("Downloading")),
        until("its button", || banner_button("×").is_some()),
        act("×", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
        }),
        until("closed", || banner().is_none()),
        act("Check for Updates…", ask),
        until("the install shows again", said("Downloading Ferma 9.9.9")),
        act("the next step", || std::fs::write(home_file("go-verify"), "").unwrap()),
        until("and goes on", said("Checking the signature")),
        check("no check meanwhile", || checks() == 2),
        act("the outcome", || std::fs::write(home_file("go-end"), "").unwrap()),
        until("the outcome is shown", said("slow and broken")),
    ]
}

fn update_quits_for_the_swap_and_keeps_the_sessions() -> Vec<Step> {
    // FR-UPD-1: Update installs, starts the swap with this app's pid and quits without a
    // question and without ending a session; the new Ferma takes them over (FR-SES-10).
    use ferma_app::platform::update;
    let sessions = || {
        let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
        c.hello(ferma_proto::ClientKind::Ctl).unwrap();
        c.send(&ferma_proto::Msg::List).unwrap();
        loop {
            if let ferma_proto::Msg::Sessions(l) = c.recv().unwrap() {
                return l.sessions().count();
            }
        }
    };
    vec![
        until("the prompt", prompt),
        act("an idle shell, a newer release", || {
            // Nothing runs: an End sent on the way out would end the session without asking.
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("Update", update::install),
        until("Ferma quits for the swap", app::quitting),
        check("no question", || !modal_open()),
        check("the swap waits for this app", || {
            let calls = updater_calls();
            calls.contains("install --version 9.9.9")
                && calls.contains(&format!(
                    "swap --staged {} --wait-pid {}",
                    home_file(".Ferma-9.9.9.app").display(),
                    std::process::id()
                ))
        }),
        pause(500),
        check("the session lives on", move || sessions() == 1),
        act("the system terminates the app", quit),
        pause(500),
        check("asked nothing, ended nothing", move || !modal_open() && sessions() == 1),
    ]
}

fn an_update_quits_with_a_sheet_open() -> Vec<Step> {
    // FR-UPD-1, review: `terminate:` does nothing while a sheet is open, and says nothing: the
    // download was in place, Ferma went on, and the button did nothing until it was started again.
    use ferma_app::platform::update;
    vec![
        until("the prompt", prompt),
        act("a newer release", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            std::fs::write(home_file("swap-gives-up"), "").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("Install Agent Hooks…", || {
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later(|a| a.insert_text("install agent hooks"));
            app::later(|a| a.command("insertNewline:"));
        }),
        until("the sheet", || app::seen().first().is_some_and(|w| w.sheet)),
        act("Update", update::install),
        until("AppKit asks whether Ferma may end", app::asked_to_end),
        // The scenario goes on, as a Ferma that could not quit: the swap gives up on it.
        until("it says so", || banner().is_some_and(|b| b.contains("did not quit in time"))),
        check("the next Cmd+Q is a new one", || !app::quitting()),
        act("Check for Updates…", update::check_now),
        until("the offer again", || buttons().contains(&"Update".to_string())),
    ]
}

fn a_key_with_shift_names_the_key_in_the_kitty_protocol() -> Vec<Step> {
    // FR-VT-8, review: Ctrl+Shift+1 told the "!" (33) and not the key
    // (49). A digit: it is the same key in the layouts of this Mac.
    vec![
        until("the prompt", prompt),
        act("a program that asks for the protocol", || type_text("printf '\\033[>1u'; cat -v\n")),
        pause(600),
        act("Ctrl+Shift+1", || press("ctrl+shift+1")),
        until("the key, not its sign", || screen().iter().any(|l| l.contains("[49;6u"))),
    ]
}

fn a_question_does_not_stop_the_window() -> Vec<Step> {
    // FR-TAB-3, FR-REN-5, review: while "Close this tab?" was open nothing else of the window
    // ran: no output drew, no title changed, no notification came.
    fn last() -> u32 {
        screen().iter().filter_map(|l| l.strip_prefix("tick ")?.parse().ok()).max().unwrap_or(0)
    }
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let then = seen.clone();
    vec![
        until("the prompt", prompt),
        act("Cmd+T", || press("cmd+t")),
        until("two tabs", || tabs().len() == 2 && active() == tabs()[1] && prompt()),
        act("a program that prints", || {
            type_text("i=0; while :; do i=$((i+1)); echo tick $i; sleep 0.1; done\n");
        }),
        until("it prints", || last() > 2),
        act("Cmd+W", || press("cmd+w")),
        until("the question", modal_open),
        act("what it shows now", move || seen.set(last())),
        until("it goes on under the question", move || modal_open() && last() > then.get() + 5),
        act("Cancel", || answer_modal_button(2)),
        until("the question is gone", || !modal_open()),
        check("the tab stays", || tabs().len() == 2),
    ]
}

fn a_failed_update_says_why_and_gives_the_release_page() -> Vec<Step> {
    // FR-UPD-1: an install that fails says why and offers the release page; Ferma stays.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a release that will not install", || {
            std::fs::write(home_file("updater-mode"), "broken").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("Update", update::install),
        until("why it failed", || {
            banner().is_some_and(|b| b.contains("could not be installed") && b.contains("checksum"))
        }),
        until("the release page offered", || buttons() == ["Release Page"]),
        check("Ferma stays", || !app::quitting()),
    ]
}

fn updates_turn_off_in_the_file() -> Vec<Step> {
    // FR-UPD-1, NFR-SEC-5: updates.check is set in the file only (no box in Settings). Written
    // there by hand it applies when Ferma comes to the front: the offer goes and no check runs.
    use ferma_app::platform::update;
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let (c1, c2) = (calls.clone(), calls.clone());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("What's New", card("What's New")),
        until("its window", || text_said().contains("- **One** change")),
        act("updates.check = false written by hand, Ferma in front", || {
            let text = config_text();
            // At the top: below a [table] the line would belong to it.
            std::fs::write(config_file(), format!("updates.check = false\n{text}")).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        until("the offer goes", || banner().is_none()),
        // Review: it stayed, and Update in it did nothing.
        check("and the window of What's New", || !text_open()),
        act("a check", move || {
            c1.set(updater_calls().lines().count());
            update::check();
        }),
        pause(800),
        check("ferma-update not run", move || updater_calls().lines().count() == c2.get()),
    ]
}

fn coming_to_the_front_reads_the_file_then_checks_once() -> Vec<Step> {
    // FR-UPD-1, NFR-SEC-5, review: Ferma comes to the front (as macOS tells it): the settings
    // file is read first, then the hourly check. No check before the first one (10 s after the
    // start); off in the file — none; on — exactly one for two comings in a row; while the
    // app is busy as it comes to the front, the check waits for it, it is not lost.
    use ferma_app::platform::testing::become_active;
    fn checks() -> usize {
        updater_calls().lines().filter(|l| l.starts_with("check")).count()
    }
    // The last check long ago.
    fn stale() {
        last_check(0);
    }
    // The last check `minutes` ago.
    fn ago(minutes: u64) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        last_check(now - minutes * 60);
    }
    fn updates(on: bool) {
        let text = config_text();
        let text = text.strip_prefix("updates.check = false\n").unwrap_or(&text).to_string();
        let text = if on { text } else { format!("updates.check = false\n{text}") };
        std::fs::write(config_file(), text).unwrap();
    }
    vec![
        until("the first tab", || tabs().len() == 1),
        act("in front before the first check", || {
            stale();
            become_active();
        }),
        pause(800),
        check("no check before the first one", || checks() == 0),
        Step::Until(
            "the first check, 10 s after the start".into(),
            Box::new(|| checks() == 1),
            Duration::from_secs(14),
        ),
        pause(500),
        act("off in the file, in front", || {
            updates(false);
            stale();
            become_active();
        }),
        pause(800),
        check("the file read first: no check", || checks() == 1),
        act("on again, in front twice", || {
            updates(true);
            stale();
            become_active();
            become_active();
        }),
        pause(1200),
        check("exactly one check", || checks() == 2),
        act("in front while the app is busy", || {
            stale();
            app::with(|_| become_active());
        }),
        pause(1200),
        check("the check waited for it, not lost", || checks() == 3),
        // The owner: once an hour.
        act("in front 50 minutes after the last one", || {
            ago(50);
            become_active();
        }),
        pause(800),
        check("too early", || checks() == 3),
        act("in front an hour after it", || {
            ago(61);
            become_active();
        }),
        until("a check", || checks() == 4),
    ]
}

/// The file the last check is noted in.
fn update_state() -> std::path::PathBuf {
    home_file("Library/Application Support/Ferma/update-state")
}

fn last_check(at: u64) {
    let p = update_state();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, format!("skipped=\nlast_check={at}\n")).unwrap();
}

fn calls_put_off_wait_for_busy_windows() -> Vec<Step> {
    // Found by the scenario below: a call put off while the windows are busy was wrapped anew at
    // every try, with no pause between them, and Ferma ran out of its stack.
    use ferma_app::platform::testing::turn_the_loop;
    thread_local! {
        static CAME: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let came = || CAME.with(|c| c.borrow().clone());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("two calls put off, the windows busy for a second", move || {
            app::with(|_| {
                for n in [1, 2] {
                    app::later(move |_| CAME.with(|c| c.borrow_mut().push(n)));
                }
                let end = Instant::now() + Duration::from_secs(1);
                turn_the_loop(move || Instant::now() >= end);
                assert!(came().is_empty(), "not while the windows are busy");
            });
        }),
        until("both came, in their order", move || came() == [1, 2]),
        pause(200),
        check("once", move || came() == [1, 2]),
    ]
}

fn a_check_beside_busy_windows_is_not_lost() -> Vec<Step> {
    // FR-UPD-1: busy windows did not say whether updates are on, which read as "off": a check
    // asked for then did not run, and what one found was thrown away until the next, with the
    // time of the last check already noted.
    use ferma_app::platform::{testing::turn_the_loop, update};
    let offer = || buttons().contains(&"Update".to_string());
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check while the windows are busy", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            app::with(|_| update::check());
        }),
        until("the offer", offer),
        act("the offer forgotten, the answer to the next check comes while they are busy", || {
            update::dismissed();
            update::reset();
            last_check(0);
            app::with(|_| {
                update::check();
                turn_the_loop(|| std::fs::read_to_string(update_state()).is_ok_and(|s| !s.contains("last_check=0\n")));
            });
        }),
        until("it came", || std::fs::read_to_string(update_state()).is_ok_and(|s| !s.contains("last_check=0\n"))),
        until("the offer again", offer),
    ]
}

fn update_works_while_a_check_runs() -> Vec<Step> {
    // FR-UPD-1: Update pressed while a check runs (coming to the front once an hour) installs.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check", || {
            std::fs::write(home_file("updater-mode"), "broken").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("a slow check, Update during it", || {
            std::fs::write(home_file("updater-slow"), "").unwrap();
            update::check();
            update::install();
        }),
        until("the install ran", || updater_calls().contains("install --version 9.9.9")),
        until("its outcome is shown", || banner().is_some_and(|b| b.contains("could not be installed"))),
        pause(2500),
        check("the check that ends later leaves it", || banner().is_some_and(|b| b.contains("could not be installed"))),
    ]
}

fn a_check_during_an_install_does_not_stop_later_ones() -> Vec<Step> {
    // FR-UPD-1: coming to the front during a download asks for a check; it waits for the
    // install, and checks go on after it.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a release that will not install, a check", || {
            std::fs::write(home_file("updater-mode"), "broken").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("Update, and a check during it", || {
            update::install();
            update::check();
        }),
        until("why it failed", || banner().is_some_and(|b| b.contains("could not be installed"))),
        until("its button", || banner_button("×").is_some()),
        act("×", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
        }),
        until("closed", || banner().is_none()),
        act("a check", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("offered again", || buttons().contains(&"Update".to_string())),
    ]
}

fn an_install_killed_midway_says_so() -> Vec<Step> {
    // FR-UPD-1: ferma-update killed after a step (Activity Monitor, out of memory): the
    // window says so and is not left installing for good.
    use ferma_app::platform::update;
    thread_local! {
        /// Notifications sent before the check.
        static POSTS_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    fn posts() -> usize {
        ferma_app::platform::notify::POSTS.load(std::sync::atomic::Ordering::Relaxed)
    }
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check", || {
            POSTS_AT.set(posts());
            std::fs::write(home_file("updater-mode"), "dies").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        // The owner: a new release is told in the window only, not by a notification of macOS.
        check("no notification for it", || posts() == POSTS_AT.get()),
        act("Update", update::install),
        until("said", || banner().is_some_and(|b| b.contains("ended without an outcome"))),
        until("its button", || banner_button("×").is_some()),
        act("×, a check", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("offered again", || buttons().contains(&"Update".to_string())),
        // Nor later (one sent after the offer, as a delayed one would be).
        check("still none", || posts() == POSTS_AT.get()),
    ]
}

fn closed_during_an_install_stays_closed_until_its_outcome() -> Vec<Step> {
    // FR-UPD-1: × on the steps of an install: the next step does not bring them back; its
    // outcome is shown.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check", || {
            std::fs::write(home_file("updater-mode"), "slow").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("Update", update::install),
        until("downloading", || banner().is_some_and(|b| b.contains("Downloading"))),
        until("its button", || banner_button("×").is_some()),
        act("×", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
        }),
        until("closed", || banner().is_none()),
        act("the next step", || std::fs::write(home_file("go-verify"), "").unwrap()),
        until("it was sent", || home_file("verify-sent").exists()),
        pause(300),
        check("the next step stays quiet", || banner().is_none()),
        act("the outcome", || std::fs::write(home_file("go-end"), "").unwrap()),
        until("the outcome is shown", || banner().is_some_and(|b| b.contains("slow and broken"))),
    ]
}

fn a_new_window_shows_the_offer() -> Vec<Step> {
    // FR-UPD-1: the offer is at the bottom of every window, one opened later too.
    use ferma_app::platform::update;
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("a newer release, a check", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("the offer", || buttons().contains(&"Update".to_string())),
        act("New Window", || app::open_new_window(0)),
        until("both windows offer it", || {
            let s = shown();
            s.len() == 2 && s.iter().all(|w| w.banner.as_deref().is_some_and(|b| b.contains("Ferma 9.9.9 is out")))
        }),
        until("its button", || banner_button("×").is_some()),
        act("× in one window", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
        }),
        until("closed in both", || shown().iter().all(|w| w.banner.is_none())),
        act("another New Window", || app::open_new_window(0)),
        until("three windows", || shown().len() == 3),
        pause(300),
        check("the new one has no message", || shown().iter().all(|w| w.banner.is_none())),
    ]
}

/// What was said to the window for text so far.
fn text_said() -> String {
    std::fs::read_to_string(home_file("text-said")).unwrap_or_default()
}

/// A click in the window for text, which is another program.
fn text_press(what: &str) {
    use ferma_app::platform::text_window::say;
    assert!(say("what's new", vec![ferma_text::Say::Press(what.into())]), "the window is there");
}

fn text_open() -> bool {
    ferma_app::platform::text_window::say("what's new", vec![])
}

/// The programs of the window for text of this scenario.
fn text_programs() -> usize {
    let out = Command::new("pgrep").args(["-g", "0", "ferma-text"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count()
}

fn card(label: &'static str) -> impl Fn() {
    move || {
        let (x, y) = banner_button(label).unwrap();
        click(wid(), x, y, 1);
    }
}

fn offered() -> Vec<Step> {
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a newer release, a check", || {
            updater_mode("newer");
            ferma_app::platform::update::check();
        }),
        until("the offer, with What's New", || buttons() == ["Skip This Version", "Update", "What's New"]),
    ]
}

fn whats_new_shows_the_changes_and_updates() -> Vec<Step> {
    // FR-UPD-3, FR-WIN-10: the window of its own program; asked again, it comes to the front; closed
    // by the user, it opens anew; Update in it is the Update of the card.
    let mut steps = offered();
    steps.extend([
        check("nothing runs before it is asked for", || text_programs() == 0 && !updater_calls().contains("notes")),
        act("What's New", card("What's New")),
        until("the changes are in it", || text_said().contains("## **Ferma 9.9.9** today\n\n- **One** change")),
        check("under its title, after Loading…", || {
            let said = text_said();
            let title = concat!("title What's New in Ferma — since ", env!("CARGO_PKG_VERSION"), "\n");
            let code = concat!(
                "link https://github.com/efureev/rust-ferma/compare/v",
                env!("CARGO_PKG_VERSION"),
                "...v9.9.9 "
            );
            // Ferma's own dark theme, whatever the system has.
            said.starts_with("theme dark 1e1e1e ")
                && said.lines().nth(1) == Some(title.trim_end())
                && said.contains(code)
                && said.contains("status Loading…\nshow\nclear\nlink ")
        }),
        check("asked for this version to that one", || {
            updater_calls().contains(concat!("notes --from ", env!("CARGO_PKG_VERSION"), " --to 9.9.9 --lang "))
        }),
        check("the card stays", || buttons() == ["Skip This Version", "Update", "What's New"]),
        until("one program", || text_programs() == 1),
        act("What's New again", card("What's New")),
        until("the same window, in front", || text_said().contains("- **One** changefront\n")),
        pause(300),
        check("and no other", || text_programs() == 1 && updater_calls().matches("notes").count() == 1),
        act("Esc in it", || text_press("esc")),
        until("it is gone", || !text_open() && text_programs() == 0),
        act("What's New once more", card("What's New")),
        until("a new one", || text_said().matches("title What's New").count() == 2 && text_programs() == 1),
        pause(600),
        act("no signature in time, then Update in it", || {
            updater_mode("broken");
            text_press("Update");
        }),
        until("installed as from the card", || updater_calls().contains("install --version 9.9.9")),
        until("the window is gone", || !text_open() && text_programs() == 0),
        until("the card says how it went", said("Ferma 9.9.9 could not be installed")),
    ]);
    steps
}

fn whats_new_has_the_colours_of_the_window() -> Vec<Step> {
    // FR-WIN-10, the owner: the theme of Ferma's window, not of the system; open, it changes with it.
    let mut steps = offered();
    steps.extend([
        act("the system goes dark", || start::set_appearance(true)),
        until("Nord, and the card in it", || {
            shown().first().is_some_and(|w| w.background == [0x2e, 0x34, 0x40, 255])
                && banner_button("What's New").is_some()
        }),
        act("What's New", card("What's New")),
        until("in the colours of Nord", || text_said().starts_with("theme dark 2e3440 d8dee9 ")),
        until("with its text", || text_said().contains("- **One** change")),
        act("the system goes light", || start::set_appearance(false)),
        // Right after the text, which has no line end of its own.
        until("the open window too", || text_said().contains("- **One** changetheme light fdf6e3 ")),
        act("another theme in the settings file", || {
            std::fs::write(config_file(), config_text().replace("theme = \"system\"", "theme = \"nord\"")).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        until("and that one", || text_said().matches("theme dark 2e3440 ").count() == 2),
        check("the same window", || text_programs() == 1 && text_said().matches("title ").count() == 1),
        act("it is closed", || text_press("esc")),
        until("it is gone", || text_programs() == 0),
    ]);
    steps
}

fn whats_new_takes_the_last_answer_only() -> Vec<Step> {
    // Review: closed while it loaded and opened again, the window lost its text to the late error of
    // the first load.
    let mut steps = offered();
    steps.extend([
        act("a slow network; What's New", || {
            std::fs::write(home_file("slow-notes"), "").unwrap();
            card("What's New")();
        }),
        until("it loads", || text_said().contains("status Loading…\nshow\n") && !home_file("slow-notes").exists()),
        act("Esc", || text_press("esc")),
        until("it is gone", || !text_open()),
        act("What's New again, the network is back", card("What's New")),
        until("its text, over Close and Update", || {
            text_said().ends_with("- **One** change")
                && text_said().contains("button close Close\nbutton update! Update\ntext ")
        }),
        act("the first one answers", || std::fs::write(home_file("go-notes"), "").unwrap()),
        until("it has", || home_file("notes-sent").exists()),
        pause(500),
        check("nothing of it is seen", || text_said().ends_with("- **One** change") && text_open()),
    ]);
    steps
}

fn whats_new_goes_with_the_offer_and_not_while_read() -> Vec<Step> {
    // Review: with updates turned off the window stayed and its Update did nothing; a version skipped
    // once, found again by hand and read about, lost its window to the next check of Ferma's own.
    use ferma_app::platform::update;
    let mut steps = offered();
    steps.extend([
        act("skipped, found again by hand", || {
            update::skip();
            update::check_now();
        }),
        until("offered again", || banner_button("What's New").is_some()),
        act("What's New", card("What's New")),
        until("its text", || text_said().contains("- **One** change")),
        act("× on the card", card("×")),
        until("the card is gone", || banner().is_none()),
        act("a check of Ferma's own", || {
            let _ = std::fs::remove_file(home_file("updater-calls"));
            update::check();
        }),
        until("it ran", || updater_calls().contains("check")),
        pause(500),
        check("the window stays, and says nothing new", || text_open() && banner().is_none()),
        act("updates are turned off in the settings file", || {
            std::fs::write(config_file(), format!("{}\n[updates]\ncheck = false\n", config_text())).unwrap();
            app::later_all(|a| a.check_settings_file());
        }),
        pause(500),
        check("what was asked for stays", text_open),
        act("Update in it", || {
            updater_mode("broken");
            text_press("Update");
        }),
        until("installed", || updater_calls().contains("install --version 9.9.9")),
        until("the window is gone", || text_programs() == 0),
    ]);
    steps
}

fn whats_new_without_an_answer_says_so() -> Vec<Step> {
    // FR-UPD-3: no network, then a changelog without these versions, then the version is skipped.
    let mut steps = offered();
    steps.extend([
        act("no network; What's New", || {
            std::fs::write(home_file("no-network"), "").unwrap();
            card("What's New")();
        }),
        until("it says why", || {
            text_said().contains("status Could not load the changes: could not resolve the host.\n")
        }),
        check("with Try Again", || text_said().contains("button close Close\nbutton again! Try Again\n")),
        pause(600),
        act("nothing about these versions; a double click on Try Again", || {
            std::fs::remove_file(home_file("no-network")).unwrap();
            std::fs::write(home_file("no-notes"), "").unwrap();
            text_press("Try Again");
            text_press("Try Again");
            text_press("Update");
        }),
        until("it names the release page", || {
            let said = text_said();
            said.contains("link https://example.com/p Release Page\n")
                && said.contains("status What changed in Ferma 9.9.9 is on its release page.\n")
        }),
        check("in the same window", || text_programs() == 1 && text_said().matches("title").count() == 1),
        // Review, round 2: Update had come in the place of Try Again, and the second click pressed it.
        pause(300),
        check("nothing is installed", || !updater_calls().contains("install")),
        check("no Update while it loads again", || {
            let said = text_said();
            let again = said.rfind("status Loading…").unwrap();
            let bottom = said[..again].rfind("clear\n").unwrap();
            said[bottom..again].contains("button close Close\n") && !said[bottom..again].contains("Update")
        }),
        act("Skip This Version", card("Skip This Version")),
        until("the offer goes", || banner().is_none()),
        // At once: the first check of Ferma's own, 10 s after the start, would close it too.
        check("and the window with it", || !text_open()),
        until("its program too", || text_programs() == 0),
    ]);
    steps
}

fn a_failed_swap_is_told_at_the_next_start() -> Vec<Step> {
    // FR-UPD-1: ferma-update swap failed after the window quit; the next start says so.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("the note of a failed swap, the start reads it", || {
            let dir = home_file("Library/Application Support/Ferma");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("update-failed"), "9.9.9\ncannot put it in place: denied\n").unwrap();
            update::launched();
        }),
        until("told", || banner().is_some_and(|b| b.contains("Ferma 9.9.9 could not be put in place: cannot put"))),
        until("with the release page", || buttons() == ["Release Page"]),
        check("told once", || !home_file("Library/Application Support/Ferma/update-failed").exists()),
        act("a newer release, a check", || {
            std::fs::write(home_file("updater-mode"), "newer").unwrap();
            update::check();
        }),
        until("the offer takes its place", || buttons().contains(&"Update".to_string())),
    ]
}

/// The tab of the hidden window.
fn hidden_session() -> u32 {
    app::seen().iter().find(|w| !w.shown).and_then(|w| w.tabs.first().copied()).unwrap_or(0)
}

fn chip() -> Option<(String, f32, f32)> {
    shown().first().and_then(|w| w.chip.clone())
}

fn background_sessions_show_in_a_chip_and_open_here() -> Vec<Step> {
    // FR-TAB-13: a window kept in the background shows in the other window's tab bar; its
    // menu lists the session, and Open Here brings it into this window.
    use ferma_app::platform::overview;
    thread_local! {
        static FRAMES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        static CHIP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }
    let second = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let (s0, s1, s2) = (second.clone(), second.clone(), second.clone());
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        check("no chip with nothing in the background", || chip().is_none()),
        act("a second tab", || app::later(|a| a.new_tab())),
        until("two tabs", || tabs().len() == 2),
        act("into a window of its own", move || {
            s1.set(tabs()[1]);
            app::later(|a| a.move_tab_to_new_window());
        }),
        until("two windows, each with its tabs", two_windows_with_tabs),
        act("that window kept in the background", || {
            let w = shown().iter().find(|w| w.tabs.len() == 1 && w.wid != 0).map(|w| w.wid).unwrap();
            app::with_window(w, |a| a.hide_window());
        }),
        until("the chip says so", || shown().len() == 1 && chip().is_some_and(|c| c.0 == "○ 1 in background")),
        check("its layer at the right end of the bar, inside it", || {
            let w = &shown()[0];
            let last_tab = w.bar.last().map_or(0.0, |b| b.2);
            w.chip_layer.is_some_and(|(x, y, lw, lh)| {
                x > last_tab
                    && x + lw <= w.frame.0
                    && y >= 0.0
                    && y + lh <= w.bar_h
                    && chip().is_some_and(|c| (c.1 - x).abs() < 1.0)
            })
        }),
        pause(600),
        act("the hidden session gets to work", move || {
            FRAMES.set(shown()[0].frames);
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            let bytes = b"while true; do echo x; sleep 0.2; done\n";
            c.send(&ferma_proto::Msg::Input { session: s0.get(), bytes }).unwrap();
        }),
        until("the chip says it works", || chip().is_some_and(|c| c.0 == "● 1 in background")),
        check("and this window drew no frame for it: the chip is a layer of its own", || {
            shown()[0].frames == FRAMES.get()
        }),
        act("it stops and rings twice, nothing else between", || {
            // Both BELs in one command: no prompt between them to set the status back.
            send_to(hidden_session(), b"\x03sleep 1; printf '\\a'; sleep 3; printf '\\a'; sleep 100\n");
        }),
        // The first BEL (at 1 s) makes the session wait: the chip's text grows and moves
        // the tabs (one frame). The second (at 4 s) rings in the same state.
        until("the first BEL heard: it waits", || chip().is_some_and(|c| c.0.contains("1 waiting"))),
        pause(300),
        act("as it is before the second BEL", || {
            FRAMES.set(shown()[0].frames);
            CHIP.with(|c| *c.borrow_mut() = chip().map(|c| c.0));
        }),
        pause(3500),
        check("the second BEL drew no frame here", || {
            shown()[0].frames == FRAMES.get() && CHIP.with(|c| c.borrow().clone()) == chip().map(|c| c.0)
        }),
        act("and it works again", || send_to(hidden_session(), b"\x03while true; do echo x; sleep 0.2; done\n")),
        until("working again", || chip().is_some_and(|c| c.0 == "● 1 in background")),
        act("a click on the chip", || {
            let (_, x0, x1) = chip().unwrap();
            let y = shown()[0].bar_h / 2.0;
            click(wid(), (x0 + x1) / 2.0, y, 1);
        }),
        until("its menu lists the session, under the chip", move || {
            let m = overview::last_menu();
            overview::last_anchor()
                && m.first().is_some_and(|h| h == "In Background — 1")
                && m.get(1).is_some_and(|i| i.starts_with("●  ") && i.ends_with("· working"))
                && m.last().is_some_and(|l| l == "Show Background Windows")
                && overview::last_sessions().contains(&s2.get())
        }),
        act("Open Here", || overview::choose(1)),
        until("the session is here, in front, and the chip gone", move || {
            let w = &shown()[0];
            shown().len() == 1 && w.tabs.len() == 2 && w.active == second.get() && w.chip.is_none()
        }),
    ]
}

fn the_dock_and_the_menu_bar_list_what_works() -> Vec<Step> {
    // FR-AG-9: a session at work is in the Dock menu, and in the menu bar item when the
    // setting asks for it; with nothing at work neither lists anything.
    use ferma_app::platform::overview;
    vec![
        until("the prompt", prompt),
        act("output that goes on", || type_text("while true; do echo x; sleep 0.2; done\n")),
        until("the menu bar item counts it", || overview::status_title().as_deref() == Some(" 1")),
        act("the Dock menu opens", || {
            let _ = overview::dock_menu();
        }),
        check("it lists the session under Working", || {
            let m = overview::last_menu();
            m.first().is_some_and(|h| h == "Working") && m.get(1).is_some_and(|i| i.starts_with("●  "))
        }),
    ]
}

fn the_dock_menu_shows_a_hidden_session() -> Vec<Step> {
    // FR-AG-9: a session at work in a window kept in the background is in the Dock menu;
    // choosing it brings its window back with it in front.
    use ferma_app::platform::overview;
    thread_local! {
        static S: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("a second tab", || app::later(|a| a.new_tab())),
        until("two tabs", || tabs().len() == 2),
        act("into a window of its own", || {
            S.set(tabs()[1]);
            app::later(|a| a.move_tab_to_new_window());
        }),
        until("two windows, each with its tabs", two_windows_with_tabs),
        act("kept in the background, at work", || {
            let w = shown().iter().find(|w| w.tabs == vec![S.get()]).map(|w| w.wid).unwrap();
            app::with_window(w, |a| a.hide_window());
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            let bytes = b"while true; do echo x; sleep 0.2; done\n";
            c.send(&ferma_proto::Msg::Input { session: S.get(), bytes }).unwrap();
        }),
        until("the Dock menu lists it", || {
            let _ = overview::dock_menu();
            overview::last_sessions().contains(&S.get())
        }),
        act("choose it", || {
            let at = overview::last_sessions().iter().position(|&s| s == S.get()).unwrap();
            overview::choose(at as isize);
        }),
        until("its window is back with it in front", || {
            shown().iter().any(|w| w.tabs == vec![S.get()] && w.active == S.get())
        }),
    ]
}

fn the_chip_follows_the_appearance() -> Vec<Step> {
    // FR-TAB-13, FR-CFG-4: the chip takes the colours of the light and the dark appearance.
    thread_local! {
        static G: std::cell::Cell<[u8; 4]> = const { std::cell::Cell::new([0; 4]) };
        static P: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let ground = || shown().first().and_then(|w| w.chip_ground);
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("dark", || start::set_appearance(true)),
        until("dark", || {
            let (config, _) = ferma_config::load();
            let dark = Theme::from_config(&config.resolved(true)).background.0;
            shown().first().is_some_and(|w| w.background == dark)
        }),
        act("a second tab", || app::later(|a| a.new_tab())),
        until("two tabs", || tabs().len() == 2),
        act("into a window of its own", || app::later(|a| a.move_tab_to_new_window())),
        until("two windows", || shown().len() == 2),
        act("that window kept in the background", || {
            let w = shown().iter().find(|w| w.wid != 0).map(|w| w.wid).unwrap();
            app::with_window(w, |a| a.hide_window());
        }),
        // At rest: no status change is left to make the chip again on its own.
        until("the chip, its session at rest", move || {
            shown().len() == 1 && ground().is_some() && chip().is_some_and(|c| c.0 == "○ 1 in background")
        }),
        act("light", move || {
            G.set(ground().unwrap());
            P.set(shown()[0].chip_picture);
            start::set_appearance(false);
        }),
        pause(800),
        check("the chip in the light colours, a new picture in its layer", move || {
            ground().is_some_and(|g| g != G.get()) && shown()[0].chip_picture != P.get() && shown()[0].chip_picture != 0
        }),
    ]
}

/// Steps that leave the second tab alone in a window kept in the background.
fn one_hidden_window() -> Vec<Step> {
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("a second tab", || app::later(|a| a.new_tab())),
        until("two tabs", || tabs().len() == 2),
        act("into a window of its own", || app::later(|a| a.move_tab_to_new_window())),
        until("two windows", || shown().len() == 2),
        act("that window kept in the background", || {
            let w = shown().iter().find(|w| w.wid != 0).map(|w| w.wid).unwrap();
            app::with_window(w, |a| a.hide_window());
        }),
        until("one window shown, the chip", || shown().len() == 1 && chip().is_some()),
    ]
}

fn send_to(session: u32, bytes: &[u8]) {
    let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
    c.hello(ferma_proto::ClientKind::Ctl).unwrap();
    c.send(&ferma_proto::Msg::Input { session, bytes }).unwrap();
}

fn a_hidden_window_keeps_its_tabs_told_after_a_reconnect() -> Vec<Step> {
    // FR-TAB-13, FR-SES-10: after fermad hands over (every window connects again), the
    // hidden window still hears what its tab does, and the chip says so.
    let mut steps = one_hidden_window();
    steps.extend([
        until("its session at rest", || chip().is_some_and(|c| c.0 == "○ 1 in background")),
        act("fermad hands over to itself", || {
            let path = std::env::var("FERMA_DAEMON").unwrap();
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.send(&ferma_proto::Msg::Upgrade { path: &path }).unwrap();
        }),
        pause(3000),
        act("the hidden session gets to work", || {
            send_to(hidden_session(), b"while true; do echo x; sleep 0.2; done\n")
        }),
        until("the chip says it works", || chip().is_some_and(|c| c.0 == "● 1 in background")),
    ]);
    steps
}

fn top_row() -> String {
    screen().first().cloned().unwrap_or_default()
}

fn commands_are_marked_and_cmd_up_walks_them() -> Vec<Step> {
    // FR-HIS-8: two commands with OSC 133 marks, as a shell with integration prints them;
    // the first failed with code 2, the second still runs. Cmd+↑ shows each prompt on the
    // top row, Cmd+↓ comes back to the live screen, the mark's tooltip tells the result.
    use ferma_core::RowFlags;
    let failed = RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw();
    vec![
        until("the shell", prompt),
        act("two commands", || {
            type_text(
                "printf '\\033]133;A\\007one\\n\\033]133;C\\007'; seq 1 60; \
                 printf '\\033]133;D;2\\007\\033]133;A\\007two\\n\\033]133;C\\007'; seq 101 160\n",
            )
        }),
        until("both ran", || prompt_below("160")),
        act("Cmd+Up", || press("cmd+up")),
        until("the running command on top", || top_row() == "two" && shown()[0].offset > 0),
        check("its mark: running", || shown()[0].marks[0] == RowFlags::PROMPT.union(RowFlags::RUNNING).raw()),
        act("Cmd+Up", || press("cmd+up")),
        until("the failed command on top", || top_row() == "one"),
        check("its mark: failed", move || shown()[0].marks[0] == failed),
        act("the pointer over the mark", || {
            let (_, y) = cell_px(0, 0);
            hover(wid(), shown()[0].grid.0 / 2.0, y);
        }),
        until("the tooltip tells the code", || {
            shown()[0].tip.as_deref().is_some_and(|t| t.starts_with("Exit code 2 · "))
        }),
        act("the pointer over the text", || {
            let (x, y) = cell_px(2, 0);
            hover(wid(), x, y);
        }),
        until("no tooltip there", || shown()[0].tip.is_none()),
        act("Cmd+Up past the oldest", || press("cmd+up")),
        pause(300),
        check("stays on the oldest prompt", || top_row() == "one"),
        act("Cmd+Down", || press("cmd+down")),
        until("the next one", || top_row() == "two"),
        act("Cmd+Down", || press("cmd+down")),
        until("the live screen again", || shown()[0].offset == 0 && prompt_below("160")),
        // Review: the tooltip stayed for another view of the same place.
        act("Cmd+Up twice", || {
            press("cmd+up");
            press("cmd+up");
        }),
        until("the failed command on top again", || top_row() == "one"),
        act("the pointer over its mark", || {
            let (_, y) = cell_px(0, 0);
            hover(wid(), shown()[0].grid.0 / 2.0, y);
        }),
        until("its tooltip", || shown()[0].tip.is_some()),
        act("Cmd+Down", || press("cmd+down")),
        // The pointer has not moved: now it rests on the mark of two, and the tooltip is two's.
        until("the view moved: the tooltip of two", || {
            top_row() == "two" && shown()[0].tip.as_deref().is_some_and(|t| t.starts_with("Running"))
        }),
        act("a new tab", || press("cmd+t")),
        until("another tab: no tooltip", || tabs().len() == 2 && shown()[0].tip.is_none()),
    ]
}

fn a_mark_tooltip_goes_when_output_moves_its_row() -> Vec<Step> {
    // Review: the tooltip was kept while the view did not scroll, so output that moved the
    // marked row from under a resting pointer left another command's code on the screen.
    vec![
        until("the shell", prompt),
        act("a failed command", || type_text("printf '\\033]133;A\\007one\\n\\033]133;C\\007\\033]133;D;2\\007'\n")),
        until("its row", || row_of("one").is_some()),
        act("the pointer over its mark", || {
            let (_, y) = cell_px(0, row_of("one").unwrap());
            hover(wid(), shown()[0].grid.0 / 2.0, y);
        }),
        until("its tooltip", || shown()[0].tip.as_deref().is_some_and(|t| t.starts_with("Exit code 2"))),
        act("output", || type_text("seq 1 100\n")),
        until("the row moved away: no tooltip", || prompt_below("100") && shown()[0].tip.is_none()),
    ]
}

fn show_ferma_brings_a_window_back() -> Vec<Step> {
    // FR-AG-9: Show Ferma of the menu bar item: with every window hidden, one comes back.
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("kept in the background", || app::later(|a| a.hide_window())),
        until("no window shown", || shown().is_empty()),
        act("Show Ferma", app::show_ferma),
        until("a window shown", || shown().len() == 1),
    ]
}

fn a_session_gone_from_a_menu_touches_no_window() -> Vec<Step> {
    // FR-AG-9: a Dock menu built before its session ended: choosing it leaves the window in
    // front as it is (its selection, its tab).
    use ferma_app::platform::overview;
    thread_local! {
        static S: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let mut steps = one_hidden_window();
    steps.extend([
        act("the hidden session at work", || {
            S.set(hidden_session());
            send_to(S.get(), b"while true; do echo x; sleep 0.2; done\n");
        }),
        until("the Dock menu lists it", || {
            let _ = overview::dock_menu();
            overview::last_sessions().contains(&S.get())
        }),
        act("it is closed", || {
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            c.send(&ferma_proto::Msg::TabClose { session: S.get(), force: true }).unwrap();
        }),
        until("gone", || !app::seen().iter().any(|w| w.tabs.contains(&S.get()))),
        act("everything selected here", || app::later(|a| a.select_all())),
        until("selected", || shown()[0].selected),
        act("the stale item chosen", || {
            let at = overview::last_sessions().iter().position(|&s| s == S.get()).unwrap();
            overview::choose(at as isize);
        }),
        pause(500),
        check("the selection stays", || shown()[0].selected),
    ]);
    steps
}

fn the_chip_keeps_its_picture_with_a_new_terminal_font() -> Vec<Step> {
    // FR-TAB-13, ADR-0020: the chip is in the system font, as the whole tab bar: another font
    // of the terminal (one with the same cell size too: Courier New and PT Mono at 13 pt on
    // Retina, 16 x 30 pixels) leaves its picture as it was, nothing drawn for it.
    thread_local! {
        static P: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static CELL: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
    }
    let mut steps = one_hidden_window();
    steps.extend([
        until("its picture, its session at rest", || {
            shown()[0].chip_picture != 0 && chip().is_some_and(|c| c.0 == "○ 1 in background")
        }),
        act("PT Mono", || {
            P.set(shown()[0].chip_picture);
            CELL.set(shown()[0].cell);
            app::with(|a| a.show_settings(None));
            app::later_settings(|a| a.settings_debug_set("font", "PT Mono"));
        }),
        pause(800),
        check("the same picture, the terminal's font has nothing to do with it", || {
            let w = &shown()[0];
            w.chip_picture == P.get() && w.chip_picture != 0 && w.cell == CELL.get()
        }),
    ]);
    steps
}

fn a_hidden_window_whose_sessions_are_lost_goes() -> Vec<Step> {
    // FR-TAB-13: fermad stops and a new one starts with none of the sessions: the hidden
    // window hears its group is gone and goes; the chip says nothing of lost sessions.
    let mut steps = one_hidden_window();
    steps.extend([
        act("fermad crashes, its sessions with it", || {
            let socket = ferma_client::socket_path();
            let pattern = format!("fermad --socket {}", socket.display());
            let ok = std::process::Command::new("/usr/bin/pkill").args(["-9", "-f", &pattern]).status().unwrap();
            assert!(ok.success(), "no fermad to stop");
        }),
        Step::Until(
            "no chip once they gave up: of a window without fermad nothing true is known".into(),
            Box::new(|| chip().is_none()),
            Duration::from_secs(20),
        ),
        Step::Until(
            "both windows gave up on fermad, the front one offers to start it".into(),
            Box::new(|| {
                banner_button("Start fermad").is_some()
                    && app::seen().iter().all(|w| w.banner.as_deref().is_some_and(|b| b.contains("has stopped")))
            }),
            Duration::from_secs(20),
        ),
        act("Start fermad, clicked twice", || {
            let (x, y) = banner_button("Start fermad").unwrap();
            click(wid(), x, y, 1);
            click(wid(), x, y, 1);
        }),
        Step::Until(
            "the hidden window heard its tabs are gone and went; still no chip".into(),
            Box::new(|| app::seen().len() == 1 && shown().len() == 1 && shown()[0].tabs.len() == 1 && chip().is_none()),
            Duration::from_secs(20),
        ),
        pause(1000),
        check("one connection: the second click started no second shell", || daemon_counter("daemon.sessions") == 1),
    ]);
    steps
}

fn two_windows_start_fermad_at_once() -> Vec<Step> {
    // After a crash Start fermad in two windows at once: each window connects once (one
    // shell each), none twice.
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("New Window", || app::open_new_window(0)),
        until("two windows", || shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1)),
        act("fermad crashes", || {
            let pattern = format!("fermad --socket {}", ferma_client::socket_path().display());
            assert!(
                std::process::Command::new("/usr/bin/pkill").args(["-9", "-f", &pattern]).status().unwrap().success()
            );
        }),
        Step::Until(
            "both offer to start it".into(),
            Box::new(|| {
                shown().len() == 2 && shown().iter().all(|w| w.banner_buttons.iter().any(|b| b.0 == "Start fermad"))
            }),
            Duration::from_secs(20),
        ),
        act("Start fermad in both at once", || {
            for w in shown() {
                app::with_window(w.wid, |a| a.banner_action(ferma_app::draw::BannerAction::StartFermad));
            }
        }),
        Step::Until(
            "both connected again".into(),
            Box::new(|| shown().iter().all(|w| w.banner.is_none() && w.tabs.len() == 1)),
            Duration::from_secs(20),
        ),
        pause(1000),
        check("one shell a window: none connected twice", || daemon_counter("daemon.sessions") == 2),
    ]
}

fn daemon_counter(name: &str) -> u64 {
    let Ok(mut c) = ferma_client::Conn::connect(&ferma_client::socket_path()) else { return u64::MAX };
    if c.hello(ferma_proto::ClientKind::Ctl).is_err() || c.send(&ferma_proto::Msg::Stats).is_err() {
        return u64::MAX;
    }
    loop {
        match c.recv() {
            Ok(ferma_proto::Msg::Counters(l)) => {
                return l.counters().flatten().find(|(k, _)| *k == name).map_or(u64::MAX, |(_, v)| v);
            }
            Ok(_) => {}
            Err(_) => return u64::MAX,
        }
    }
}

fn no_menu_bar_item_unless_asked() -> Vec<Step> {
    // FR-AG-9: menu_bar_icon is off by default: work shows in the Dock menu only.
    use ferma_app::platform::overview;
    vec![
        until("the prompt", prompt),
        act("output that goes on", || type_text("while true; do echo x; sleep 0.2; done\n")),
        until("the Dock menu has it", || overview::dock_menu().is_some()),
        pause(300),
        check("no menu bar item", || overview::status_title().is_none()),
    ]
}

fn no_check_when_updates_are_off() -> Vec<Step> {
    // FR-UPD-1, NFR-SEC-5: updates.check = false asks nothing of the network. It is set in the
    // file only (no box in Settings): Settings saving something else leaves it as written.
    use ferma_app::platform::update;
    vec![
        until("the first tab", || tabs().len() == 1),
        act("a check", update::check),
        pause(800),
        check("ferma-update not run", || updater_calls().is_empty()),
        act("Settings, another font", || {
            app::with(|a| a.show_settings(None));
            app::later_settings(|a| a.settings_debug_set("font", "PT Mono"));
        }),
        until("written to the file", || config_text().contains("PT Mono")),
        check("updates.check stays off in it", || {
            config_text().contains("updates.check = false") && !ferma_config::load().0.update_check
        }),
        act("a check", update::check),
        pause(800),
        check("still no ferma-update", || updater_calls().is_empty()),
    ]
}

fn the_cursor_blinks_as_a_layer() -> Vec<Step> {
    // FR-VT-11, NFR-IDLE-2: blinking hides and shows the cursor layer.
    let hidden = || shown().first().and_then(|w| w.cursor_hidden);
    vec![
        until("the first tab", || tabs().len() == 1),
        act("the window takes the focus", || app::later(|a| a.make_key())),
        until("the cursor layer hides", move || hidden() == Some(true)),
        until("and shows again", move || hidden() == Some(false)),
    ]
}

fn find_label() -> String {
    shown().first().and_then(|w| w.find.as_ref().map(|f| f.1.clone())).unwrap_or_default()
}

/// The text of the current match's first row on the screen, if one is marked.
fn current_row() -> Option<String> {
    let w = shown().into_iter().next()?;
    let y = w.found.iter().find(|s| s.3)?.0;
    w.screen.get(y).cloned()
}

fn cmd_f_finds_and_steps_through_the_history() -> Vec<Step> {
    // FR-HIS-6: three matches, the oldest 3000 rows up (past the hot tier of 2000). Cmd+F and
    // typing find them all and show the nearest; Cmd+G steps to older ones, Shift+Cmd+G back;
    // Esc closes the bar, Cmd+F opens it again with the last query; another tab ends it.
    vec![
        until("the shell", prompt),
        act("output with three matches", || {
            // The word is put together by printf: the command line itself holds none.
            type_text(
                "printf 'nee%s A\\n' dle; seq 1 3000; printf 'Nee%s B\\n' dle; seq 1 40; \
                 printf 'NEE%s C\\n' DLE; seq 1 40\n",
            )
        }),
        until("it ran", || prompt_below("40")),
        act("Cmd+F", || press("cmd+f")),
        until("the bar is open, typing into it", || {
            shown().first().and_then(|w| w.find.clone()).is_some_and(|f| f.0.is_empty() && f.2)
        }),
        act("type needle", || type_text("needle")),
        until("three found, the nearest shown", || {
            find_label() == "1 of 3" && current_row().is_some_and(|r| r == "NEEDLE C")
        }),
        check("every mark on the screen covers the word, in any case", || {
            let w = &shown()[0];
            !w.found.is_empty()
                && w.found.iter().all(|&(y, from, to, _)| {
                    let row: Vec<char> = w.screen[y].chars().collect();
                    to <= row.len() && row[from..to].iter().collect::<String>().to_lowercase() == "needle"
                })
        }),
        act("Cmd+G", || press("cmd+g")),
        until("the next older one", || find_label() == "2 of 3" && current_row().as_deref() == Some("Needle B")),
        act("Cmd+G", || press("cmd+g")),
        until("the oldest, in the warm tier", || {
            find_label() == "3 of 3" && current_row().as_deref() == Some("needle A") && shown()[0].offset > 2000
        }),
        act("Cmd+G past the oldest", || press("cmd+g")),
        pause(300),
        check("stays on the oldest", || find_label() == "3 of 3"),
        act("Shift+Cmd+G", || press("cmd+shift+g")),
        until("back to the newer one", || find_label() == "2 of 3"),
        act("type ' b'", || type_text(" b")),
        until("one match for 'needle b'", || find_label() == "1 of 1"),
        act("Esc", || press("escape")),
        until("the bar and its marks go", || shown().first().is_some_and(|w| w.find.is_none() && w.found.is_empty())),
        act("Cmd+F again", || press("cmd+f")),
        until("the last query again, found", || {
            shown().first().and_then(|w| w.find.clone()).is_some_and(|f| f.0 == "needle b") && find_label() == "1 of 1"
        }),
        act("a new tab", || press("cmd+t")),
        until("the search went with its tab", || tabs().len() == 2 && shown()[0].find.is_none()),
    ]
}

fn the_find_bar_draws_no_frames_while_idle() -> Vec<Step> {
    // NFR-IDLE-3, review: with a blinking cursor and typing in the find bar, the window drew a
    // Metal frame twice a second for ever (the hollow cursor blinked in the frame).
    static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let frames = || shown().first().map_or(0, |w| w.frames);
    vec![
        until("the shell", prompt),
        act("the window focused", || {
            app::with_window(wid(), |a| a.focus_changed(true));
        }),
        act("Cmd+F", || press("cmd+f")),
        until("typing goes into the bar", || shown().first().and_then(|w| w.find.clone()).is_some_and(|f| f.2)),
        act("type zzz", || type_text("zzz")),
        until("nothing found", || find_label() == "No matches"),
        pause(1500),
        act("count the frames", move || FRAMES.store(frames(), std::sync::atomic::Ordering::SeqCst)),
        pause(2000),
        check("no frame in 2 s", move || frames() == FRAMES.load(std::sync::atomic::Ordering::SeqCst)),
        act("Esc", || press("escape")),
        pause(1500),
        check("the cursor blinks again: a layer", || shown()[0].cursor_hidden.is_some()),
    ]
}

fn enter_before_the_first_match_goes_to_it() -> Vec<Step> {
    // Review: Enter typed right after the query, before anything was found, got "none" and used
    // up the first step: the view stayed at the bottom until a second Enter.
    vec![
        until("the shell", prompt),
        act("an old match under 300,000 rows", || type_text("printf 'nee%s A\\n' dle; seq 1 300000\n")),
        Step::Until("it ran".into(), Box::new(|| prompt_below("300000")), Duration::from_secs(60)),
        act("Cmd+F", || press("cmd+f")),
        until("the bar", || shown().first().and_then(|w| w.find.clone()).is_some_and(|f| f.2)),
        act("type needle and Enter at once", || {
            type_text("needle");
            press("enter");
        }),
        Step::Until(
            "the view at the match".into(),
            Box::new(|| find_label() == "1 of 1" && current_row().as_deref() == Some("needle A")),
            Duration::from_secs(10),
        ),
    ]
}

fn typing_in_the_find_bar_stays_in_the_bar() -> Vec<Step> {
    // Review: a [keys] binding fired while typing went into the find bar (Shift+Enter gave the
    // program its text instead of a step back), and an input method's text ended by unmarkText
    // went to the program, not to the bar.
    vec![
        until("the shell", prompt),
        act("two matches", || type_text("printf 'nee%s A\\n' dle; seq 1 5; printf 'nee%s B\\n' dle; seq 1 5\n")),
        until("it ran", || prompt_below("5")),
        act("Cmd+F", || press("cmd+f")),
        until("the bar", || shown().first().and_then(|w| w.find.clone()).is_some_and(|f| f.2)),
        act("type needle", || type_text("needle")),
        until("two found, the nearest current", || find_label() == "1 of 2"),
        act("Enter", || press("enter")),
        until("the older one", || find_label() == "2 of 2"),
        act("Shift+Enter, bound in [keys] to a command", || press("shift+enter")),
        until("back to the newer one", || find_label() == "1 of 2"),
        act("an input method composes and AppKit ends it (unmarkText)", || {
            app::with_window(wid(), |a| a.set_marked("Ж".into()));
            app::with_window(wid(), |a| a.commit_marked());
        }),
        until("the text is the bar's", || shown()[0].find.as_ref().is_some_and(|f| f.0 == "needleЖ")),
        pause(500),
        check("the program got none of it", || {
            let s = screen();
            !s.iter().any(|r| r.contains("LEAK-42") || r.ends_with("$ Ж"))
        }),
    ]
}

fn a_drag_released_over_the_find_bar_ends_where_it_began() -> Vec<Step> {
    // Review: a drag or release over the find bar was dropped: a selection stayed "selecting"
    // after the button was up, and a program that reports the mouse got the press alone.
    vec![
        until("the shell", prompt),
        act("lines", || type_text("seq 1 5\n")),
        until("ran", || prompt_below("5")),
        act("Cmd+F and a query", || {
            press("cmd+f");
            type_text("zzz");
        }),
        until("nothing found", || find_label() == "No matches"),
        act("drag from row 3 to the bar and release there", || {
            let cols = shown()[0].cols;
            drag(wid(), cell_px(0, 3), cell_px(cols - 12, 0));
        }),
        until("a selection, ended", || {
            let w = &shown()[0];
            w.selected && !w.selecting
        }),
        act("mouse reports on, cat -v", || {
            press("escape");
            press("ctrl+c");
            type_text("printf '\\033[?1000h'; cat -v\n");
        }),
        pause(800),
        act("Cmd+F, then a drag from row 5 released over the bar", || {
            press("cmd+f");
            let cols = shown()[0].cols;
            drag(wid(), cell_px(0, 5), cell_px(cols - 12, 0));
        }),
        pause(300),
        act("Enter to cat", || press("enter")),
        until("the program got the press and the release", || screen().iter().any(|r| r.matches("^[[M").count() >= 2)),
    ]
}

/// FR-WIN-6: the session line's two sides as the window shows them.
fn line() -> (String, String) {
    shown().first().and_then(|w| w.line.clone()).unwrap_or_default()
}

fn the_session_line_shows_the_folder_the_branch_and_the_commands() -> Vec<Step> {
    // FR-WIN-6: the folder and its git branch after a prompt, the command running with its
    // time and then how it ended, as the shell's marks tell them (here printed by printf, as
    // a shell with integration does). The running time changes the line's layer, not the
    // frame. A click on the folder shows it in Finder; nothing of it reaches the program.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").expect("HOME"))
    }
    vec![
        until("the shell", prompt),
        act("a repository on branch feat/line, cd into it, a prompt", || {
            let repo = home().join("proj-line");
            std::fs::create_dir_all(repo.join(".git")).unwrap();
            std::fs::create_dir_all(repo.join("sub")).unwrap();
            std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/line\n").unwrap();
            type_text("cd ~/proj-line/sub; printf '\\033]133;A\\007'\n");
        }),
        // At once: fermad tells the window at the prompt, not at its next news.
        Step::Until(
            "the folder and the branch".into(),
            Box::new(|| line().0 == " ~/proj-line/sub   ⎇ feat/line"),
            Duration::from_secs(2),
        ),
        check("the line's layers sit under the grid, the folder on the left", || {
            let w = &shown()[0];
            let Some(l) = w.line_frames[0] else { return false };
            let grid_bottom = w.grid.1 + w.screen.len() as f32 * w.cell.1;
            // From the bottom (an unflipped layer) or the top: either way below the grid.
            let top_from_top = if l.1 < w.frame.1 / 2.0 { w.frame.1 - l.1 - l.3 } else { l.1 };
            top_from_top >= grid_bottom && l.0 < w.grid.0 + 1.0
        }),
        // Another program does a checkout: nothing is typed and no prompt comes. Only the line's
        // layer changes.
        act("the branch changed by another program", || {
            FRAMES_AT.with(|f| f.set(shown()[0].frames));
            let git = home().join("proj-line/.git");
            std::fs::write(git.join("HEAD.lock"), "ref: refs/heads/elsewhere\n").unwrap();
            std::fs::rename(git.join("HEAD.lock"), git.join("HEAD")).unwrap();
        }),
        Step::Until(
            "the line tells it by itself".into(),
            Box::new(|| line().0 == " ~/proj-line/sub   ⎇ elsewhere"),
            Duration::from_secs(2),
        ),
        check("it drew no frame", || FRAMES_AT.with(|f| f.get()) == shown()[0].frames),
        act("a command that runs 6 s, then fails with 3", || {
            type_text("printf '\\033]133;C\\007'; sleep 6; printf '\\033]133;D;3\\007\\033]133;A\\007'\n");
        }),
        until("it runs, by its name", || line().1.starts_with("● sleep")),
        until("its time after 3 s", || line().1 == "● sleep 3 s "),
        act("frames so far", || FRAMES_AT.with(|f| f.set(shown()[0].frames))),
        until("a second later", || line().1 == "● sleep 4 s "),
        check("the time drew no frame", || FRAMES_AT.with(|f| f.get()) == shown()[0].frames),
        // Six seconds and a tenth or two of a busy machine: the tenths are not the point.
        Step::Until(
            "how it ended".into(),
            Box::new(|| line().1.starts_with("✗ 3 sleep 6.") && line().1.ends_with(" s ")),
            Duration::from_secs(4),
        ),
        act("the pointer on the folder, then on the terminal", || {
            let w = &shown()[0];
            let (a, b) = w.line_path.unwrap();
            let h = w.line_frames[0].unwrap().3;
            hover(wid(), (a + b) / 2.0, w.frame.1 - h / 2.0);
        }),
        until("a hand over the folder", app::cursor_is_hand),
        act("then on the terminal", || hover(wid(), cell_px(5, 5).0, cell_px(5, 5).1)),
        until("no hand over the terminal", || !app::cursor_is_hand()),
        act("a drag from the folder to the terminal", || {
            app::OPENED.lock().unwrap().clear();
            let w = &shown()[0];
            let (a, b) = w.line_path.unwrap();
            let h = w.line_frames[0].unwrap().3;
            drag(wid(), ((a + b) / 2.0, w.frame.1 - h / 2.0), cell_px(5, 3));
        }),
        pause(300),
        check("opens nothing: a folder opens on a release over it", || app::OPENED.lock().unwrap().is_empty()),
        act("a click on the folder", || {
            let w = &shown()[0];
            let (a, b) = w.line_path.unwrap();
            let h = w.line_frames[0].unwrap().3;
            click(wid(), (a + b) / 2.0, w.frame.1 - h / 2.0, 1);
        }),
        until("Finder shows it", || {
            let want = home().join("proj-line/sub");
            app::OPENED.lock().unwrap().iter().any(|a| {
                a.len() == 4
                    && a[1] == "-a"
                    && a[2] == "Finder"
                    && std::fs::canonicalize(&a[3]).ok() == std::fs::canonicalize(&want).ok()
            })
        }),
        act("a right click on the line: its menu", || {
            ferma_app::platform::overview::hold_menus();
            let w = &shown()[0];
            let h = w.line_frames[0].unwrap().3;
            let none = objc2_app_kit::NSEventModifierFlags::empty();
            let right = objc2_app_kit::NSEventType::RightMouseDown;
            ferma_app::platform::testing::mouse(wid(), w.frame.0 / 2.0, w.frame.1 - h / 2.0, right, 1, none);
        }),
        until("Copy Path and Show in Finder", || {
            ferma_app::platform::overview::last_menu() == ["Copy Path", "Show in Finder"]
        }),
        act("Copy Path", || ferma_app::platform::overview::choose(0)),
        until("the folder on the pasteboard", || {
            clipboard().is_some_and(|t| {
                std::fs::canonicalize(t).ok() == std::fs::canonicalize(home().join("proj-line/sub")).ok()
            })
        }),
        act("Control+click on the line", || {
            ferma_app::platform::overview::forget_menu();
            let w = &shown()[0];
            let h = w.line_frames[0].unwrap().3;
            let ctrl = objc2_app_kit::NSEventModifierFlags::Control;
            let down = objc2_app_kit::NSEventType::LeftMouseDown;
            ferma_app::platform::testing::mouse(wid(), w.frame.0 / 2.0, w.frame.1 - h / 2.0, down, 1, ctrl);
        }),
        until("the same menu, as a right click gives", || {
            ferma_app::platform::overview::last_menu() == ["Copy Path", "Show in Finder"]
        }),
        // Review: the menu keeps the right release; the next drag in the terminal selected
        // nothing and stayed "selecting" with the button up.
        act("a drag over the output after the menu", || drag(wid(), cell_px(0, 0), cell_px(6, 0))),
        until("a selection, ended", || {
            let w = &shown()[0];
            w.selected && !w.selecting
        }),
        // Review: a prompt with no end before it (exec zsh, a lost D) left "●" running for ever,
        // and the window's timer ticking in idle.
        act("a command whose end is never told, then a prompt", || {
            type_text("cd ~/proj-line/sub; printf '\\033]133;C\\007'; sleep 4; printf '\\033]133;A\\007'\n");
        }),
        until("it runs", || line().1.starts_with("● sleep")),
        Step::Until("the prompt ends it".into(), Box::new(|| !line().1.contains('●')), Duration::from_secs(8)),
        // Review: Finder makes folders in decomposed form (й as и and a breve).
        act("a folder named in decomposed form", || {
            std::fs::create_dir_all(home().join("Мои\u{306} проект")).unwrap();
            type_text("cd ~/Мои*; printf '\\033]133;A\\007'\n");
        }),
        until("its name as the grid shows it", || line().0.contains("~/Мой проект")),
        // Security review: a program's output names the folder (OSC 7); a click must not start
        // an app or a script it names.
        act("output says the folder is a script, then an app", || {
            std::fs::write(home().join("run.command"), "#!/bin/sh\n").unwrap();
            std::fs::create_dir_all(home().join("Evil.app/Contents")).unwrap();
            app::OPENED.lock().unwrap().clear();
            type_text("printf '\\033]7;file://localhost%s/run.command\\007\\033]133;A\\007' \"$HOME\"\n");
        }),
        until("the line names it", || line().0.contains("run.command")),
        act("a click on it", || {
            let w = &shown()[0];
            let (a, b) = w.line_path.unwrap();
            let h = w.line_frames[0].unwrap().3;
            click(wid(), (a + b) / 2.0, w.frame.1 - h / 2.0, 1);
        }),
        until("it is only shown in its folder", || {
            app::OPENED.lock().unwrap().iter().any(|a| a.len() == 3 && a[1] == "-R" && a[2].ends_with("/run.command"))
        }),
        act("an app", || {
            app::OPENED.lock().unwrap().clear();
            type_text("printf '\\033]7;file://localhost%s/Evil.app\\007\\033]133;A\\007' \"$HOME\"\n");
        }),
        until("the line names the app", || line().0.contains("Evil.app")),
        act("a click on the app", || {
            let w = &shown()[0];
            let (a, b) = w.line_path.unwrap();
            let h = w.line_frames[0].unwrap().3;
            click(wid(), (a + b) / 2.0, w.frame.1 - h / 2.0, 1);
        }),
        until("the app is only shown, not opened", || {
            let o = app::OPENED.lock().unwrap();
            o.iter().any(|a| a.len() == 3 && a[1] == "-R" && a[2].ends_with("/Evil.app"))
                && !o.iter().any(|a| a.iter().any(|s| s == "Finder"))
        }),
    ]
}

thread_local! {
    static FRAMES_AT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn the_session_line_can_be_turned_off() -> Vec<Step> {
    // FR-WIN-6: status_line = false: no line, and its rows go to the grid.
    vec![
        until("the shell", prompt),
        check("no line, and its rows are the grid's", || {
            let w = &shown()[0];
            // What is left under the grid is less than a row and the padding: no line there.
            let left = w.frame.1 - w.bar_h - w.screen.len() as f32 * w.cell.1;
            w.line.is_none() && w.line_frames == [None, None] && left < w.cell.1 + 2.0 * w.grid.0
        }),
    ]
}

fn cmd_and_option_arrows_move_along_the_line_typed() -> Vec<Step> {
    // FR-IN-12: Option+← / Option+→ go word by word (parted by spaces) whichever Option is
    // Meta; Cmd+← / Cmd+→ to the start and the end of the line, not while the find bar has the
    // keys; on the alternate screen Cmd+← and Cmd+→ are Home and End, Option+← and Option+→
    // Alt+arrows. zsh with the shell integration of Ferma.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("zsh with the integration, a new tab", || {
            let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../ferma-daemon/shell/ferma.zsh");
            std::fs::write(home_file(".zshrc"), format!("PS1='$ '\nsource {script}\n")).unwrap();
            press("cmd+t");
        }),
        Step::Until("its prompt".into(), Box::new(|| tabs().len() == 2 && prompt()), Duration::from_secs(10)),
        act("Option+← twice, a letter", || {
            type_text("echo aaa bbb/ccc.d ddd");
            press("alt+left");
            press("alt+left");
            type_text("X\n");
        }),
        until("before the word", || row_of("aaa Xbbb/ccc.d ddd").is_some()),
        act("Cmd+←, Option+→ twice, a letter", || {
            type_text("echo one two");
            press("cmd+left");
            press("alt+right");
            press("alt+right");
            type_text("Z\n");
        }),
        until("after the second word", || row_of("oneZ two").is_some()),
        act("Option+←, Cmd+→, a letter", || {
            type_text("echo a b");
            press("alt+left");
            press("cmd+right");
            type_text("c\n");
        }),
        until("at the end", || row_of("a bc").is_some()),
        act("Cmd+← in the find bar", || {
            type_text("echo xy");
            press("cmd+f");
            press("cmd+left");
            press("escape");
        }),
        pause(300),
        act("a letter, Enter", || type_text("Z\n")),
        until("the line kept its cursor", || row_of("xyZ").is_some()),
        act("the alternate screen", || type_text("printf '\\033[?1049h'; cat -v\n")),
        until("it is there", || screen().iter().all(|r| r.is_empty())),
        act("Cmd+←, Cmd+→, Option+←, Option+→ there", || {
            press("cmd+left");
            press("cmd+right");
            press("alt+left");
            press("alt+right");
            press("enter");
        }),
        until("Home, End and Alt+arrows", || screen().iter().any(|r| r.contains("^[[H^[[F^[[1;3D^[[1;3C"))),
        act("back", || {
            press("ctrl+c");
            type_text("printf '\\033[?1049l'\n");
        }),
    ]
}

fn the_session_line_keeps_the_folder_of_a_pipeline_whose_first_command_ended() -> Vec<Step> {
    // Review: in an interactive shell a pipeline runs as a group named after its first
    // process; when that one ended first (true | sleep, echo x | fzf) its folder and name were
    // gone, and the line showed the folder the session started in, with no branch or name.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").expect("HOME"))
    }
    vec![
        Step::Until("zsh".into(), Box::new(|| screen().iter().any(|r| !r.trim().is_empty())), Duration::from_secs(10)),
        pause(500),
        act("a repository, cd into it, a prompt", || {
            let repo = home().join("pipe-repo");
            std::fs::create_dir_all(repo.join(".git")).unwrap();
            std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/piped\n").unwrap();
            type_text("cd ~/pipe-repo; printf '\\033]133;A\\007'\n");
        }),
        until("the folder and the branch", || line().0.contains("pipe-repo") && line().0.contains("piped")),
        act("a pipeline whose first command ends at once", || {
            type_text("printf '\\033]133;C\\007'; true | sleep 7; printf '\\033]133;D;0\\007\\033]133;A\\007'\n");
        }),
        until("it runs, by the name of a process still running", || line().1.starts_with("● sleep")),
        // A window state comes when the tab goes idle (5 s without output): the folder told then.
        pause(5800),
        check("still the folder and the branch", || {
            eprintln!("line {:?}", line());
            line().0.contains("pipe-repo") && line().0.contains("piped") && line().1.starts_with("● sleep")
        }),
    ]
}

fn a_message_is_a_card_that_draws_no_frame_and_goes_by_itself() -> Vec<Step> {
    // ADR-0019: a message is a card on layers of its own over the terminal: it comes in and
    // goes with no frame of the terminal drawn; something to read once goes by itself; one
    // that waits for a decision stays, and Cmd+. closes it.
    use ferma_app::draw::{Banner, BannerAction, Topic};
    fn frames() -> u64 {
        shown()[0].frames
    }
    vec![
        until("the shell", prompt),
        pause(300),
        act("frames so far", || FRAMES_AT.with(|f| f.set(frames()))),
        act("something to read once", || {
            app::with_window(wid(), |a| a.say(Banner::text("Copied: 12 lines of the last command.")));
        }),
        until("its card, with its close button", || {
            banner().is_some_and(|b| b.contains("12 lines")) && banner_button("×").is_some()
        }),
        check("no frame of the terminal for it", || frames() == FRAMES_AT.with(|f| f.get())),
        Step::Until("it goes by itself".into(), Box::new(|| banner().is_none()), Duration::from_secs(9)),
        act("one that waits for a decision", || {
            let b = Banner::with(
                Topic::History,
                "The disk is full: tab 1 keeps its history in memory.",
                &[BannerAction::RetryDisk],
            );
            app::with_window(wid(), |a| a.say(b));
        }),
        until("its card and button", || banner_button("Try the disk again").is_some()),
        pause(7000),
        check("it stays", || banner().is_some()),
        // The tab went idle meanwhile (its mark in the bar is a frame of its own): count anew.
        act("frames now", || FRAMES_AT.with(|f| f.set(frames()))),
        act("its ×", || {
            let (x, y) = banner_button("×").unwrap();
            click(wid(), x, y, 1);
        }),
        until("closed", || banner().is_none()),
        check("still no frame of the terminal", || frames() == FRAMES_AT.with(|f| f.get())),
        act("another, then Cmd+.", || {
            let b =
                Banner::with(Topic::Settings, "Some settings are not used: line 1.", &[BannerAction::OpenSettingsFile]);
            app::with_window(wid(), |a| a.say(b));
        }),
        until("its card", || banner_button("Open the file").is_some()),
        act("Cmd+.", || press("cmd+.")),
        until("closed by it", || banner().is_none()),
    ]
}

fn a_card_lights_its_button_and_turns_its_spinner_where_they_are() -> Vec<Step> {
    // ADR-0019, the owner: the light of the button under the pointer showed elsewhere, the
    // spinner turned on another circle. Where Core Animation has them (its own geometry,
    // flips and all) against the button's centre and the icon's round (12 points in, 28 across).
    use ferma_app::draw::{Banner, BannerAction, Topic};
    fn rects() -> [Option<(f32, f32, f32, f32)>; 3] {
        shown()[0].notice_rects
    }
    vec![
        until("the shell", prompt),
        act("something going on", || {
            // With a text under its title: the card is taller than its icon, which sits at its top.
            let b = Banner::with(Topic::Update, "Downloading Ferma 9.9.9: 12 of 19 MB, about 5 s left.", &[]);
            app::with_window(wid(), |a| a.say(b));
        }),
        until("its card and spinner", || rects()[0].is_some() && rects()[2].is_some()),
        check("the spinner on the icon's round", || {
            let [Some(card), _, Some(spin)] = rects() else { return false };
            // Pixels a point: the card is 380 points wide.
            let pt = card.2 / 380.0;
            let want = (card.0 + 12.0 * pt + 14.0 * pt, card.1 + 12.0 * pt + 14.0 * pt);
            let got = (spin.0 + spin.2 / 2.0, spin.1 + spin.3 / 2.0);
            eprintln!("spinner centre {got:?}, icon centre {want:?}");
            (got.0 - want.0).abs() <= 1.0 && (got.1 - want.1).abs() <= 1.0 && (spin.2 - 28.0 * pt).abs() <= 1.0
        }),
        act("one with a button, the pointer on it", || {
            let b = Banner::with(
                Topic::History,
                "The disk is full: tab 1 keeps its history in memory.",
                &[BannerAction::RetryDisk],
            );
            app::with_window(wid(), |a| a.say(b));
        }),
        until("its button", || banner_button("Try the disk again").is_some()),
        act("the pointer on the button", || {
            let (x, y) = banner_button("Try the disk again").unwrap();
            hover(wid(), x, y);
        }),
        until("the light, around the button's centre", || {
            let Some(light) = rects()[1] else { return false };
            let (x, y) = banner_button("Try the disk again").unwrap();
            let c = (light.0 + light.2 / 2.0, light.1 + light.3 / 2.0);
            eprintln!("light centre {c:?}, button centre {:?}", (x, y));
            (c.0 - x).abs() <= 1.0 && (c.1 - y).abs() <= 1.0
        }),
    ]
}

fn a_card_follows_the_window_keeps_its_time_and_leaves_keys_to_the_program() -> Vec<Step> {
    // ADR-0019, review round 1: the card stays in the window when it is resized; a card that
    // goes by itself still goes after another message has come and gone; keys (Esc too) are
    // the program's and close no card; the light of a button goes with the pointer.
    use ferma_app::draw::{Banner, BannerAction, Kind, Topic};
    fn card() -> Option<(f32, f32, f32, f32)> {
        shown()[0].notice_rects[0]
    }
    vec![
        until("the shell", prompt),
        act("a big window", || app::set_content_size(wid(), 1000.0, 640.0)),
        until("big", || shown()[0].frame.0 > 1500.0),
        act("something done", || {
            let b =
                Banner::with(Topic::Connection, "Connected to fermad again: the tabs went on.", &[]).kind(Kind::Done);
            app::with_window(wid(), |a| a.say(b));
        }),
        until("its card", || card().is_some()),
        act("Esc and a letter", || {
            press("escape");
            press("x");
        }),
        pause(300),
        check("the keys closed no card", || banner().is_some()),
        act("a more important one in front, taken back at once", || {
            let b =
                Banner::with(Topic::Settings, "Some settings are not used: line 1.", &[BannerAction::OpenSettingsFile]);
            app::with_window(wid(), |a| a.say(b));
            app::with_window(wid(), |a| a.unsay(Topic::Settings));
        }),
        Step::Until("the first still goes by itself".into(), Box::new(|| banner().is_none()), Duration::from_secs(9)),
        act("one that waits", || {
            let b = Banner::with(
                Topic::History,
                "The disk is full: tab 1 keeps its history in memory.",
                &[BannerAction::RetryDisk],
            );
            app::with_window(wid(), |a| a.say(b));
        }),
        until("its button", || banner_button("Try the disk again").is_some()),
        act("the pointer on the button, then away", || {
            let (x, y) = banner_button("Try the disk again").unwrap();
            hover(wid(), x, y);
        }),
        until("lit", || shown()[0].notice_rects[1].is_some()),
        act("another message, the pointer on the terminal", || {
            app::with_window(wid(), |a| a.say(Banner::text("Copied: 3 lines.")));
            hover(wid(), 60.0, 120.0);
        }),
        until("the light is off", || shown()[0].notice_rects[1].is_none()),
        act("the window smaller", || app::set_content_size(wid(), 640.0, 400.0)),
        until("the card inside the window", || {
            let (Some(c), (w, h)) = (card(), shown()[0].frame) else { return false };
            c.0 >= 0.0 && c.0 + c.2 <= w && c.1 + c.3 <= h && c.1 >= 0.0
        }),
        check("its button where the card is (a click lands on it)", || {
            let (Some(c), Some((x, y))) = (card(), banner_button("Try the disk again")) else { return false };
            x > c.0 && x < c.0 + c.2 && y > c.1 && y < c.1 + c.3
        }),
        // Narrower than a card (review round 2): the card is drawn anew to fit, none of it out.
        act("the window narrowest", || app::set_content_size(wid(), 330.0, 400.0)),
        until("the card inside it, its button too", || {
            let (Some(c), (w, _)) = (card(), shown()[0].frame) else { return false };
            let button = banner_button("Try the disk again").is_some_and(|(x, _)| x > c.0 && x < c.0 + c.2);
            c.0 >= 0.0 && c.0 + c.2 <= w && button
        }),
        // The window's frame is saved for the next run: the size the others expect.
        act("the usual size again", || app::set_content_size(wid(), 960.0, 620.0)),
    ]
}

fn a_tab_with_an_agent_has_its_sign() -> Vec<Step> {
    // FR-TAB-18: the sign of the agent while it runs, its own sign in the title gone: while that
    // one turns, the bar draws no picture and the terminal no frame.
    thread_local! {
        static MARK: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
    }
    /// Built here, as the programs of fermad's tests are: a link or a copy has another name.
    fn program() -> PathBuf {
        config_file().with_file_name("claude")
    }
    const SOURCE: &str = r#"#include <stdio.h>
#include <unistd.h>
static void title(const char *s) { printf("\033]2;%s\007", s); fflush(stdout); usleep(50000); }
int main(void) {
    title("✳ Claude Code");
    while (getchar() != EOF) {
        for (int i = 0; i < 20; i++) title(i % 2 ? "◑ Fix the build" : "◐ Fix the build");
        title("✳ Fix the build");
    }
    return 0;
}
"#;
    fn bar(title: &str, sign: bool) -> bool {
        let w = front();
        let crab = sign.then_some(ferma_render::tabbar::AgentSign::Claude);
        w.bar_agents.first() == Some(&crab) && w.bar_titles.first().is_some_and(|t| t == title)
    }
    vec![
        until("the prompt", prompt),
        check("no sign", || front().bar_agents == [None]),
        act("an agent", || {
            use std::io::Write as _;
            use std::process::{Command, Stdio};
            let mut cc = Command::new("cc")
                .args(["-x", "c", "-o"])
                .arg(program())
                .arg("-")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            cc.stdin.take().unwrap().write_all(SOURCE.as_bytes()).unwrap();
            assert!(cc.wait().unwrap().success(), "cc did not build it");
            type_text(&format!("'{}'\n", program().display()));
        }),
        until("its sign, its title bare", || bar("Claude Code", true)),
        act("work", || type_text("\n")),
        until("the title of its work", || bar("Fix the build", true)),
        pause(300),
        act("frames and pictures so far", || MARK.set((front().frames, front().bar_jobs))),
        pause(500),
        check("its sign turned and nothing was drawn", || MARK.get() == (front().frames, front().bar_jobs)),
        // FR-TAB-5: the name of the user in its place, and its own title under it.
        check("one line", || front().bar_doing == [""]),
        act("a double click on the tab", || {
            let ((x, y), _) = tab_px(0);
            click(wid(), x, y, 2);
        }),
        until("the name is edited", || shown()[0].renaming.is_some()),
        act("type api, Enter", || type_text("api\n")),
        until("the name, and the title of the agent under it", || {
            bar("api", true) && front().bar_doing == ["Fix the build"]
        }),
        act("a double click again", || {
            let ((x, y), _) = tab_px(0);
            click(wid(), x, y, 2);
        }),
        until("the name is edited", || shown()[0].renaming.is_some()),
        act("no name, Enter", || {
            press("backspace");
            type_text("\n");
        }),
        until("the title of the agent is back, one line", || bar("Fix the build", true) && front().bar_doing == [""]),
        act("Ctrl+C", || press("ctrl+c")),
        until("the agent gone, and its sign", || front().bar_agents == [None]),
    ]
}

/// Two tabs, an agent in the second, the first in front: what the agent tells comes as a
/// notification. It writes all it reads to `agent-got`, and ends when `agent-ends` is there.
fn an_agent_behind() -> Vec<Step> {
    const SOURCE: &str = r#"#include <fcntl.h>
#include <poll.h>
#include <stdio.h>
#include <termios.h>
#include <unistd.h>
int main(int argc, char **argv) {
    struct termios was, raw;
    if (argc < 2 || chdir(argv[1]) || tcgetattr(0, &was)) return 1;
    raw = was;
    cfmakeraw(&raw);
    tcsetattr(0, TCSANOW, &raw);
    int got = open("agent-got", O_WRONLY | O_CREAT | O_APPEND, 0600);
    printf("\033[?2004h\033]2;✳ Fix the build\007");
    fflush(stdout);
    while (access("agent-ends", F_OK)) {
        struct pollfd in = {0, POLLIN, 0};
        char b[4096];
        if (poll(&in, 1, 50) <= 0) continue;
        ssize_t n = read(0, b, sizeof b);
        if (n <= 0) break;
        write(got, b, n);
    }
    printf("\033[?2004l");
    fflush(stdout);
    tcsetattr(0, TCSANOW, &was);
    return 0;
}
"#;
    vec![
        until("the prompt", prompt),
        act("Cmd+T", || press("cmd+t")),
        until("the prompt of the second tab", || tabs().len() == 2 && active() == tabs()[1] && prompt()),
        act("an agent in it", || {
            use std::io::Write as _;
            let program = config_file().with_file_name("claude");
            let mut cc = Command::new("cc")
                .args(["-x", "c", "-o"])
                .arg(&program)
                .arg("-")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            cc.stdin.take().unwrap().write_all(SOURCE.as_bytes()).unwrap();
            assert!(cc.wait().unwrap().success(), "cc did not build it");
            type_text(&format!("'{}' '{}'\n", program.display(), home_file("").display()));
        }),
        until("its sign on the tab", || front().bar_agents.get(1).is_some_and(Option::is_some)),
        act("the first tab in front", || press("cmd+1")),
        until("in front", || active() == tabs()[0]),
    ]
}

/// A hook of the agent in the second tab.
fn agent_says(status: ferma_proto::Status, message: &str) {
    let session = tabs()[1];
    let parts = if message.starts_with("Allow ") { ferma_proto::ALLOW } else { 1 };
    app::with(|a| a.send(&ferma_proto::Msg::SetStatus { session, status, message, parts, who: "", agents: "?" }));
}

/// What the agent read from its terminal.
fn agent_got() -> String {
    std::fs::read_to_string(home_file("agent-got")).unwrap_or_default()
}

/// The notifications so far, and a press of a button on number `i`.
fn posted() -> Vec<ferma_app::platform::notify::Posted> {
    ferma_app::platform::notify::POSTED.lock().unwrap().clone()
}

fn press_on_notification(i: usize, button: &str, text: &str) {
    ferma_app::platform::notify::press(&posted()[i].id, button, text);
}

fn a_reply_in_a_notification_reaches_the_agent() -> Vec<Step> {
    // FR-AG-14: the next task is written in the notification; no tab changes, Ferma stays behind.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("the turn ends", || agent_says(ferma_proto::Status::TurnDone, "")),
        until("a notification", || posted().len() == 1),
        check("with Reply", || posted()[0].buttons == ["Reply", "Open Tab"]),
        // Claude Code reminds of itself a minute later: it still waits for the same.
        act("its reminder", || agent_says(ferma_proto::Status::Waiting, "")),
        act("a reply", || press_on_notification(0, "Reply", "fix the tests\nthen push")),
        // A paste and Enter: a new line in it sends nothing by itself.
        until("the agent has it", || agent_got() == "\x1b[200~fix the tests\nthen push\x1b[201~\r"),
        pause(300),
        check("the first tab stays in front", || active() == tabs()[0] && banner().is_none()),
        act("the same notification again", || press_on_notification(0, "Reply", "once more")),
        until("one notification, one reply: its tab opens", || active() == tabs()[1]),
        check("nothing more was sent", || !agent_got().contains("once more")),
    ]);
    steps
}

/// A hook of the agent in the second tab, as Claude Code 2.1.355 runs it: its input on stdin.
fn agent_hook(event: &'static str, more: &str) {
    use std::io::Write as _;
    let args: &[&str] = match event {
        "UserPromptSubmit" => &["status", "working", "--hook"],
        "PermissionRequest" => &["status", "asking", "--hook"],
        "Stop" => &["status", "turn-done", "--hook"],
        _ => &["doing", "--hook"],
    };
    let mut c = Command::new(std::env::var_os("FERMA_FERMACTL").unwrap())
        .args(args)
        .env("FERMA_SESSION", tabs()[1].to_string())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let input = format!(r#"{{"hook_event_name":"{event}"{more}}}"#);
    c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    assert!(c.wait().unwrap().success(), "{event}");
}

/// The end of a turn with these agents still at work: number and what each does.
fn turn_ends_with(agents: &[(&str, &str)]) {
    let tasks: Vec<String> = agents
        .iter()
        .map(|(id, what)| {
            format!(r#"{{"id":"{id}","type":"subagent","status":"running","description":"{what}","agent_type":"x"}}"#)
        })
        .collect();
    agent_hook("Stop", &format!(r#","last_assistant_message":"ok","background_tasks":[{}]"#, tasks.join(",")));
}

/// The report of an agent, which begins a turn by itself.
fn agent_reports(id: &str) {
    agent_hook(
        "UserPromptSubmit",
        &format!(r#","prompt":"<task-notification>\n<task-id>{id}</task-id>\n<status>completed</status>""#),
    );
}

/// The second tab: its mark, the line under its title, and how many notifications there were.
fn behind(mark: &str, line: &str, notifications: usize) -> bool {
    let w = front();
    w.tab_marks.get(1) == Some(&mark)
        && w.bar_doing.get(1).is_some_and(|l| l == line)
        && posted().len() == notifications
}

const TESTS: (&str, &str) = ("a01", "Fix the tests");
const DOCS: (&str, &str) = ("a02", "Read the docs");

fn agents_in_the_back_hold_the_tab_until_the_last_is_done() -> Vec<Step> {
    // FR-AG-15: the agent answers and waits, its agents work on for an hour: the tab said "done".
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("a task", || agent_hook("UserPromptSubmit", r#","prompt":"fix it""#)),
        until("it works", || behind("●", "", 0)),
        act("it answers, two agents work on", || turn_ends_with(&[TESTS, DOCS])),
        until("the tab works, and tells of them", || behind("●", "2 agents", 1)),
        check("the notification: the turn, and who works on", || {
            posted()[0].body == "finished its turn, 2 agents still working"
                && posted()[0].buttons == ["Reply", "Open Tab"]
        }),
        act("a call of one of them", || {
            agent_hook("PreToolUse", r#","tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"ls"},"agent_id":"a01","agent_type":"x""#);
        }),
        pause(400),
        check("the line stays: the agent itself is free", || behind("●", "2 agents", 1)),
        act("the first reports", || agent_reports("a01")),
        act("its report is taken", || turn_ends_with(&[DOCS])),
        until("what the other does", || behind("●", "Read the docs", 1)),
        pause(400),
        check("and no notification", || behind("●", "Read the docs", 1)),
        act("a message to the agent meanwhile", || press_on_notification(0, "Reply", "hi")),
        until("it has it", || agent_got() == "\x1b[200~hi\x1b[201~\r"),
        act("it takes it", || agent_hook("UserPromptSubmit", r#","prompt":"hi""#)),
        until("it is at work itself", || behind("●", "", 1)),
        act("it answers", || turn_ends_with(&[DOCS])),
        until("an answer to the user: told at once", || behind("●", "Read the docs", 2)),
        check("of one agent", || posted()[1].body == "finished its turn, 1 agent still working"),
        act("the last one reports", || agent_reports("a02")),
        act("the agent sums up", || turn_ends_with(&[])),
        until("done, and told however soon", || behind("✓", "", 3)),
        check("that it is all", || {
            posted()[2].body == "all its agents have finished" && posted()[2].buttons == ["Reply", "Open Tab"]
        }),
        // Two reports that came together make two turns, a second apart.
        act("one more end of a turn", || {
            agent_reports("a02");
            turn_ends_with(&[]);
        }),
        pause(400),
        check("one notification of the end", || behind("✓", "", 3)),
    ]);
    steps
}

fn a_request_of_an_agent_in_the_back_is_answered_and_the_agents_go_on() -> Vec<Step> {
    // FR-AG-15, FR-AG-1.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("it answers, two agents work on", || {
            agent_hook("UserPromptSubmit", r#","prompt":"fix it""#);
            turn_ends_with(&[TESTS, DOCS]);
        }),
        until("the tab works", || behind("●", "2 agents", 1)),
        act("one of them asks", || {
            agent_hook(
                "PermissionRequest",
                r#","tool_name":"Bash","tool_input":{"command":"make"},"agent_id":"a01","agent_type":"x""#,
            );
        }),
        until("the tab asks", || behind("?", "Allow Bash: make", 2)),
        act("Decline", || press_on_notification(1, "Decline", "")),
        until("they work on", || behind("●", "2 agents", 2)),
        // The silence of an agent that waits is no end of its agents.
        pause(6500),
        check("still", || behind("●", "2 agents", 2)),
    ]);
    steps
}

fn a_command_in_the_back_holds_no_tab() -> Vec<Step> {
    // FR-AG-15: a server started for the work runs until somebody stops it.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("it answers, a server runs on", || {
            agent_hook("UserPromptSubmit", r#","prompt":"start it""#);
            agent_hook("Stop", r#","background_tasks":[{"id":"b01","type":"shell","status":"running","description":"Dev server","command":"npm run dev"}]"#);
        }),
        until("done", || behind("✓", "", 1)),
        check("told as any turn", || posted()[0].body == "finished its turn"),
    ]);
    steps
}

fn agents_stopped_by_hand_let_the_tab_go() -> Vec<Step> {
    // FR-AG-15: Ctrl+X Ctrl+K twice: both reports at once, then one turn (Claude Code 2.1.355).
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("it answers, two agents work on", || {
            agent_hook("UserPromptSubmit", r#","prompt":"fix it""#);
            turn_ends_with(&[TESTS, DOCS]);
        }),
        until("a notification", || posted().len() == 1),
        act("both stopped", || {
            agent_reports("a01");
            agent_reports("a02");
            turn_ends_with(&[]);
        }),
        until("done", || behind("✓", "", 2)),
    ]);
    steps
}

fn decline_in_a_notification_refuses_the_request() -> Vec<Step> {
    // FR-AG-14, FR-AG-1: the command is not shown there, so it can be refused and not allowed.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("a request", || agent_says(ferma_proto::Status::Asking, "Allow Bash: rm -rf secret-dir")),
        until("a notification", || posted().len() == 1),
        check("the tool alone, no Allow", || {
            posted()[0].body == "Allow Bash" && posted()[0].buttons == ["Decline", "Open Tab"]
        }),
        act("Decline", || press_on_notification(0, "Decline", "")),
        until("the agent got Esc", || agent_got() == "\x1b"),
        pause(300),
        check("the first tab stays in front", || active() == tabs()[0]),
        // A question with choices or a plan: what to answer is only in the tab.
        act("a question", || agent_says(ferma_proto::Status::Asking, "Which database?")),
        until("its notification", || posted().len() == 2),
        check("only to open", || posted()[1].buttons == ["Open Tab"]),
        act("Open Tab", || press_on_notification(1, "Open Tab", "")),
        until("its tab", || active() == tabs()[1]),
        check("nothing was sent", || agent_got() == "\x1b"),
    ]);
    steps
}

fn an_old_notification_answers_no_new_question() -> Vec<Step> {
    // FR-AG-14: Decline of a request that was answered meanwhile must not refuse the next one.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("a request", || agent_says(ferma_proto::Status::Asking, "Allow Bash: ls")),
        until("a notification", || posted().len() == 1),
        act("answered elsewhere, and the next request", || {
            let session = tabs()[1];
            app::with(|a| a.send(&ferma_proto::Msg::Input { session, bytes: b"1" }));
            agent_says(ferma_proto::Status::Asking, "Allow Bash: ls");
        }),
        until("the second notification", || posted().len() == 2),
        act("Decline on the first", || press_on_notification(0, "Decline", "")),
        until("the tab opens, to see what it asks now", || active() == tabs()[1]),
        pause(300),
        check("the new request was not refused", || agent_got() == "1"),
        act("back, Decline on the second", || {
            press("cmd+1");
            press_on_notification(1, "Decline", "");
        }),
        until("that one is refused", || agent_got() == "1\x1b"),
    ]);
    steps
}

/// A reply that was not sent: its tab opens, the window says so and gives the text back.
fn reply_given_back(text: &'static str) -> Vec<Step> {
    vec![
        until("its tab opens", || active() == tabs()[1]),
        until("the window says so", || banner().is_some_and(|b| b.contains("Your reply was not sent"))),
        until("its button", || banner_button("Copy Reply").is_some()),
        act("Copy Reply", || {
            let (x, y) = banner_button("Copy Reply").unwrap();
            click(wid(), x, y, 1);
        }),
        until("the text is not lost", move || clipboard().as_deref() == Some(text)),
    ]
}

fn a_reply_spares_a_draft() -> Vec<Step> {
    // FR-AG-14: a text begun in the agent's prompt and not sent: Claude Code 2.1.355 joined the
    // reply to it and sent both as one.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("a draft in the agent's tab", || {
            let session = tabs()[1];
            app::with(|a| a.send(&ferma_proto::Msg::Input { session, bytes: b"my draft" }));
        }),
        until("typed", || agent_got() == "my draft"),
        act("the turn ends", || agent_says(ferma_proto::Status::TurnDone, "")),
        until("a notification", || posted().len() == 1),
        act("a reply", || press_on_notification(0, "Reply", "fix the tests")),
    ]);
    steps.extend(reply_given_back("fix the tests"));
    steps.push(check("the draft is as it was", || agent_got() == "my draft"));
    steps
}

fn a_reply_never_reaches_the_shell() -> Vec<Step> {
    // FR-AG-14: the agent ended after its notification: the shell would run the reply.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("the turn ends", || agent_says(ferma_proto::Status::TurnDone, "")),
        until("a notification", || posted().len() == 1),
        act("the agent ends", || std::fs::write(home_file("agent-ends"), "").unwrap()),
        until("no sign on the tab", || front().bar_agents.get(1).is_some_and(Option::is_none)),
        act("a reply", || press_on_notification(0, "Reply", "echo it-ran")),
    ]);
    steps.extend(reply_given_back("echo it-ran"));
    steps.push(check("nothing was typed in the shell", || !screen().iter().any(|l| l.contains("it-ran"))));
    steps
}

fn what_comes_of_a_reply_is_told_at_once() -> Vec<Step> {
    // FR-AG-14, FR-AG-5: the next turn ended within the 30 seconds between two notifications, and
    // whoever talks to the agent from them heard nothing of it.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("the turn ends", || agent_says(ferma_proto::Status::TurnDone, "")),
        until("a notification", || posted().len() == 1),
        act("a reply", || press_on_notification(0, "Reply", "go on")),
        until("the agent has it", || agent_got().ends_with("go on\x1b[201~\r")),
        act("a short turn", || {
            agent_says(ferma_proto::Status::Working, "");
            agent_says(ferma_proto::Status::TurnDone, "");
        }),
        until("told too", || posted().len() == 2),
        act("one more, not answered between", || {
            agent_says(ferma_proto::Status::Working, "");
            agent_says(ferma_proto::Status::TurnDone, "");
        }),
        pause(500),
        check("not a flood", || posted().len() == 2),
    ]);
    steps
}

fn replies_that_did_not_go_are_all_kept() -> Vec<Step> {
    // FR-AG-14: the second took the place of the first, whose text was gone. An empty one is only
    // a way to the tab, and a notification of a fermad that is gone still gives its text back.
    let mut steps = an_agent_behind();
    steps.extend(vec![
        act("the turn ends", || agent_says(ferma_proto::Status::TurnDone, "")),
        until("a notification", || posted().len() == 1),
        act("nothing written", || press_on_notification(0, "Reply", " ")),
        until("its tab opens", || active() == tabs()[1]),
        check("nothing was sent, nothing to give back", || agent_got().is_empty() && banner().is_none()),
        act("something is typed there", || type_text("a")),
        until("typed", || agent_got() == "a"),
        act("a reply", || press_on_notification(0, "Reply", "one")),
        until("the window says so", || banner().is_some_and(|b| b.contains("not sent"))),
        act("another, to a fermad of before", || {
            let id = posted()[0].id.rsplit_once('-').unwrap().0.to_string() + "-1";
            ferma_app::platform::notify::press(&id, "Reply", "two");
        }),
        until("and why", || banner().is_some_and(|b| b.contains("not open any more"))),
        until("its button", || banner_button("Copy Reply").is_some()),
        act("Copy Reply", || {
            let (x, y) = banner_button("Copy Reply").unwrap();
            click(wid(), x, y, 1);
        }),
        until("both", || clipboard().as_deref() == Some("one\ntwo")),
        until("the message goes", || banner().is_none()),
        check("nothing was sent", || agent_got() == "a"),
    ]);
    steps
}

fn an_agent_tells_its_model_context_and_limits() -> Vec<Step> {
    // FR-AG-13: what Claude Code gives its status line, as the status line of Install writes it
    // beside the socket, read by fermad at a hook of the tab: the share of context on the tab from
    // 70%, the account's limit at the end of the bar from 50%, the session line of the agent's tab,
    // the list of tabs, which a click on the limit opens.
    thread_local! {
        static TAB: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        /// When the last was told, and when its seven days reset.
        static AT: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
    }
    fn program() -> PathBuf {
        config_file().with_file_name("claude")
    }
    /// The run of Ferma the agent's tab has (`FERMA_RUN`), as the agent wrote it here.
    fn run_file() -> PathBuf {
        config_file().with_file_name("run")
    }
    const SOURCE: &str = "#include <stdio.h>\n#include <stdlib.h>\nint main(int argc, char **argv) { FILE *f = fopen(argv[1], \"w\"); fputs(getenv(\"FERMA_RUN\"), f); fclose(f); printf(\"\\033]2;Claude Code\\007\"); fflush(stdout); while (getchar() != EOF) {} return 0; }\n";
    /// The turn of the agent of the first tab ended, and its status line told this after it, as
    /// Claude Code runs it: 300 ms after its message.
    fn told(context: u32, five_hours: u32) -> impl Fn() {
        told_of_the_week(context, five_hours, 31, 0)
    }
    /// The same with the share of the seven days, told `ago` seconds ago.
    fn told_of_the_week(context: u32, five_hours: u32, week: u32, ago: u64) -> impl Fn() {
        move || {
            use std::io::Write as _;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            let soon = now + 3600;
            AT.set((now - ago, soon + 86_400));
            let json = format!(
                r#"{{"session_id":"x","model":{{"display_name":"Opus 5.5"}},"effort":{{"level":"xhigh"}},"context_window":{{"used_percentage":{context}}},"rate_limits":{{"five_hour":{{"used_percentage":{five_hours},"resets_at":{soon}}},"seven_day":{{"used_percentage":{week},"resets_at":{}}}}}}}"#,
                soon + 86_400
            );
            let run = std::fs::read_to_string(run_file()).unwrap();
            let mut c = Command::new(std::env::var_os("FERMA_FERMACTL").unwrap())
                .args(["status", "turn-done", "--hook"])
                .env("FERMA_SESSION", TAB.get().to_string())
                .env("FERMA_RUN", &run)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(br#"{"hook_event_name":"Stop","last_assistant_message":"ok"}"#).unwrap();
            assert!(c.wait().unwrap().success());
            std::thread::sleep(std::time::Duration::from_millis(300));
            let socket = PathBuf::from(std::env::var_os("FERMA_SOCKET").unwrap());
            let file = socket.with_file_name(format!("agent-{run}-{}.json", TAB.get()));
            std::fs::write(&file, json + "\n").unwrap();
            let written = std::time::SystemTime::now() - std::time::Duration::from_secs(ago);
            std::fs::File::options().write(true).open(file).unwrap().set_modified(written).unwrap();
        }
    }
    /// A time as the bar (`ferma_pty::when_short`) or the session line (`when`) says it now.
    fn says(when: fn(u64, u64) -> String, at: u64) -> String {
        when(at, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs())
    }
    let line = || front().line.unwrap_or_default();
    let meters = || front().bar_meters;
    let limit = || front().bar_limit;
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
            type_text(&format!("'{}' '{}'\n", program().display(), run_file().display()));
        }),
        until("its sign", || front().bar_agents.first() == Some(&Some(ferma_render::tabbar::AgentSign::Claude))),
        until("its run told", || std::fs::read_to_string(run_file()).is_ok_and(|r| !r.is_empty())),
        act("the tab", || TAB.set(active())),
        // The owner: at 15:00 the week was at 91% and was reset early; a session begun at 16:30 said "7d 91%
        // until 15:00" in red, and that 15:00 was another day's.
        act("91% of the week, told 90 minutes ago", told_of_the_week(40, 38, 91, 5400)),
        until("the bar says when", move || {
            limit() == Some(format!("7d 91% as of {}", says(ferma_pty::when_short, AT.get().0)))
        }),
        until("the session line too, for both limits", move || {
            line().1.trim_end().ends_with(&format!("7d 91% as of {}", says(ferma_pty::when, AT.get().0)))
                && line().1.contains("5h 38%")
                && !line().1.contains("until")
        }),
        act("the first answer, 92%", told_of_the_week(41, 38, 92, 0)),
        until("the bar says the day it resets", move || {
            limit() == Some(format!("7d 92% \u{b7} {}", says(ferma_pty::when_short, AT.get().1)))
        }),
        until("the session line the day and the time", move || {
            line().1.trim_end().ends_with(&format!("7d 92% until {}", says(ferma_pty::when, AT.get().1)))
        }),
        act("43% of its context, 38% of the five hours", told(43, 38)),
        until("the session line tells it", move || line().0.contains("Opus 5.5 · xhigh · context 43%")),
        check("no share on the tab, no limit in the bar", move || meters() == [""] && limit().is_none()),
        act("81% and 74%", told(81, 74)),
        until("the share in place of its number, the limit at the end", move || {
            meters() == ["81%"] && limit().as_deref() == Some("5h 74%")
        }),
        check("the session line tells the limits", move || {
            line().1.contains("5h 74% until ") && line().1.contains("7d 31%")
        }),
        act("a shell in a tab of its own", || press("cmd+t")),
        until("two tabs, the shell in front", || tabs().len() == 2 && active() == tabs()[1]),
        check("its session line tells no agent", move || !line().0.contains("Opus") && line().1.is_empty()),
        check("the agent's tab behind keeps its share", move || meters() == ["81%", ""]),
        act("93% and 94%, the agent behind", told(93, 94)),
        until("its share, and the limit with when it resets", move || {
            meters() == ["93%", ""] && limit().is_some_and(|l| l.starts_with("5h 94% · "))
        }),
        act("a click on the limit", || {
            let w = front();
            let &(_, x, y) = w.bar_buttons.iter().find(|b| b.0 == "limit").expect("the limit in the bar");
            click(w.wid, x, y, 1);
        }),
        until("the agent in the list of tabs", || {
            front().overview.is_some_and(|rows| rows.iter().any(|r| r.contains("| Opus 5.5 · xhigh | 93% |")))
        }),
    ]
}

fn a_tab_shows_what_its_agent_does() -> Vec<Step> {
    // FR-AG-12: the agent's latest action as a line under the title of its tab, of a tab in the
    // back too; while it asks, what it asks; the end of the turn takes it away. The line is a
    // picture of the bar: no frame of the terminal, and a hook that changes nothing draws nothing.
    thread_local! {
        static TAB: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static MARK: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
    }
    /// A hook of the agent in the first tab, as Claude Code runs it: its input on stdin.
    fn hook(args: &'static [&'static str], input: &'static str) -> impl Fn() {
        move || {
            use std::io::Write as _;
            let mut c = Command::new(std::env::var_os("FERMA_FERMACTL").unwrap())
                .args(args)
                .env("FERMA_SESSION", TAB.get().to_string())
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
            assert!(c.wait().unwrap().success(), "{args:?}");
        }
    }
    fn line(want: &str) -> bool {
        front().bar_doing.first().is_some_and(|l| l == want)
    }
    const PRE: &[&str] = &["doing", "--hook"];
    vec![
        until("the prompt", prompt),
        act("the first tab", || TAB.set(active())),
        check("no line", || line("")),
        act(
            "a command starts",
            hook(
                PRE,
                r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"cargo test"}}"#,
            ),
        ),
        until("the line under its title", || line("cargo test")),
        act("another tab in front", || press("cmd+t")),
        until("two tabs, the agent in the back", || tabs().len() == 2 && active() == tabs()[1] && line("cargo test")),
        pause(1500),
        act("frames and pictures so far", || MARK.set((front().frames, front().bar_jobs))),
        act(
            "the command ends: nothing to show of it before a minute",
            hook(
                PRE,
                r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_use_id":"t1","tool_input":{},"duration_ms":900}"#,
            ),
        ),
        pause(500),
        check("nothing drawn", || MARK.get() == (front().frames, front().bar_jobs)),
        act(
            "an edit",
            hook(
                PRE,
                r#"{"hook_event_name":"PreToolUse","tool_name":"Edit","tool_use_id":"t2","tool_input":{"file_path":"/w/term.rs"}}"#,
            ),
        ),
        until("its line", || line("Editing term.rs")),
        check("one picture of the bar, no frame", || {
            let (frames, jobs) = MARK.get();
            front().frames == frames && front().bar_jobs - jobs <= 2
        }),
        act(
            "it asks",
            hook(
                &["status", "asking", "--hook"],
                r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm -rf x"}}"#,
            ),
        ),
        until("what it asks, in the line", || line("Allow Bash: rm -rf x")),
        act(
            "the turn ends",
            hook(&["status", "turn-done", "--hook"], r#"{"hook_event_name":"Stop","last_assistant_message":"done"}"#),
        ),
        until("no line", || line("")),
    ]
}

fn the_progress_of_a_program_is_a_strip_of_its_tab() -> Vec<Step> {
    // FR-TAB-17, NFR-IDLE-4: OSC 9;4 as a strip at the bottom of the tab, of a tab in the back
    // too; a step of it draws no frame of the terminal and no picture of the bar.
    use ferma_app::platform::app::SeenStrip;
    use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
    thread_local! {
        static MARK: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
    }
    fn file() -> PathBuf {
        config_file().with_file_name("progress")
    }
    /// The program in the first tab says each line of the file once, as it comes.
    fn say(what: &'static str) -> Step {
        act(what, move || {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new().append(true).create(true).open(file()).unwrap();
            writeln!(f, "{what}").unwrap();
        })
    }
    fn strip() -> Option<SeenStrip> {
        let s = shown().first()?.strips.clone();
        assert!(s.len() <= 1, "one tab has a program that tells: {s:?}");
        s.into_iter().next()
    }
    /// The strip of the first tab along its bottom edge, this share of it done.
    fn at(share: f32) -> bool {
        let w = &shown()[0];
        let Some(s) = strip() else { return false };
        let (_, x0, x1, _) = w.bar[0];
        let (x, y, width, h) = s.frame;
        let scale = w.bar_h / 38.0;
        s.tab == w.tabs[0]
            && (x - x0).abs() <= 1.0
            && (x + width - x1).abs() <= 2.0
            && (y + h - w.bar_h).abs() <= 1.0
            && (h - 2.0 * scale).abs() < 0.1
            && (s.done - width * share).abs() <= 1.0
    }
    /// The mouse in the first tab, `dx` points from where its place begins.
    fn mouse_at(dx: f32, kind: T) {
        let y = shown()[0].bar_h / 2.0;
        // The tab moves with the pointer: from the window's buttons on, not from the tab.
        let x = 112.0 + dx;
        ferma_app::platform::testing::mouse(wid(), x * shown()[0].bar_h / 38.0, y, kind, 1, F::empty());
    }
    fn colour(of: ferma_app::draw::Kind) -> bool {
        let theme = Theme::from_config(&ferma_config::Config::default());
        strip().is_some_and(|s| s.color == theme.notice_kinds[of as usize].0)
    }
    use ferma_app::draw::Kind;
    vec![
        until("the prompt", prompt),
        check("no strip", || strip().is_none()),
        act("a program that tells its progress", || {
            std::fs::write(file(), "").unwrap();
            type_text(&format!(
                "tail -n +1 -f '{}' | while read -r l; do printf '\\033]9;4;%s\\007' \"$l\"; done\n",
                file().display()
            ));
        }),
        say("1;40"),
        until("two fifths of the tab", || at(0.4) && colour(Kind::Progress)),
        act("another tab in front", || press("cmd+t")),
        until("two tabs, the program in the back", || tabs().len() == 2 && active() == tabs()[1]),
        until("the strip is that of the first", || at(0.4) && shown()[0].bar_drawn == 2),
        // The first output of a tab in the back lights its title (one picture): before the count,
        // and not so soon after the keys that fermad takes it for their echo.
        pause(400),
        say("1;50"),
        until("half", || at(0.5)),
        pause(1500),
        act("frames and pictures so far", || MARK.set((shown()[0].frames, shown()[0].bar_jobs))),
        say("1;60"),
        until("three fifths", || at(0.6)),
        say("2"),
        until("failed there", || at(0.6) && colour(Kind::Error)),
        say("4;80"),
        until("paused", || at(0.8) && colour(Kind::Warning)),
        say("3"),
        until("busy: all of it, pale", || at(1.0) && colour(Kind::Progress)),
        say("1;100"),
        until("all of it, still", || at(1.0) && colour(Kind::Progress)),
        say("0"),
        until("gone", || strip().is_none()),
        check("no frame for any of it", || MARK.get().0 == shown()[0].frames),
        check("no picture for any of it", || MARK.get().1 == shown()[0].bar_jobs),
        // Review: a run that begins while its tab is dragged showed its strip on the lifted tab.
        act("its tab lifted", || {
            mouse_at(60.0, T::LeftMouseDown);
            mouse_at(100.0, T::LeftMouseDragged);
        }),
        until("lifted", || shown()[0].dragged.is_some_and(|d| d.1)),
        say("1;30"),
        pause(600),
        check("no strip on a lifted tab", || strip().is_none()),
        act("let go", || mouse_at(100.0, T::LeftMouseUp)),
        until("another run", || at(0.3)),
        act("its tab in front", || press("cmd+1")),
        until("in front, with its strip", || active() == tabs()[0] && at(0.3)),
        act("Ctrl+C", || press("ctrl+c")),
        until("the prompt again", || screen().iter().rev().find(|l| !l.is_empty()).is_some_and(|l| l.ends_with('$'))),
        act("exit", || type_text("exit 3\n")),
        until("the strip goes with the program", || strip().is_none()),
    ]
}

fn a_right_click_on_the_text_opens_its_menu() -> Vec<Step> {
    // FR-IN-13: the word under the pointer, the selection, a link; a program that reads the mouse
    // keeps the click, with Shift it is the menu's.
    use ferma_app::platform::overview::{choose, forget_menu, hold_menus, last_menu};
    use objc2_app_kit::{NSEventModifierFlags as F, NSEventType as T};
    thread_local! {
        static SAVED: std::cell::RefCell<Option<SavedPasteboard>> = const { std::cell::RefCell::new(None) };
    }
    /// A press on the text `on` of the screen, where its row begins with `row`.
    fn press_on(row: &str, on: &str, kind: T, flags: F) {
        let s = screen();
        let y = s.iter().position(|r| r.starts_with(row)).unwrap();
        let (x, y) = cell_px(s[y].find(on).unwrap() + 1, y);
        ferma_app::platform::testing::mouse(wid(), x, y, kind, 1, flags);
    }
    fn right(row: &str, on: &str) {
        forget_menu();
        press_on(row, on, T::RightMouseDown, F::empty());
    }
    fn item(title: &str) -> isize {
        last_menu().iter().position(|t| t == title).unwrap_or_else(|| panic!("{title} in {:?}", last_menu())) as isize
    }
    vec![
        until("the prompt", prompt),
        act("some text", || {
            hold_menus();
            SAVED.set(Some(SavedPasteboard::save()));
            type_text("clear; echo alpha beta-1 gamma; echo at https://example.com/a?b=1 now; echo in /etc/hosts\n");
        }),
        until("printed", || row_of("alpha beta-1 gamma").is_some() && row_of("in /etc/hosts").is_some()),
        check("nothing selected", || !shown()[0].selected),
        act("a right click on a word", || right("alpha", "beta-1")),
        until("its menu", || {
            last_menu()
                == ["Copy", "Paste", "", "Find “beta-1”", "Copy Last Command Output", "Select All", "", "Commands…"]
        }),
        check("the word is selected", || shown()[0].selected),
        act("Copy", || choose(item("Copy"))),
        until("the word is on the clipboard", || clipboard().as_deref() == Some("beta-1")),
        act("the menu again, on the selection", || right("alpha", "beta-1")),
        until("the same", || last_menu().iter().any(|t| t == "Find “beta-1”")),
        act("Find", || choose(item("Find “beta-1”"))),
        until("the find bar has it", || {
            shown()[0].find.as_ref().is_some_and(|f| f.0 == "beta-1" && f.1.starts_with("1 of"))
        }),
        act("the bar closed, a right click on the link", || {
            press("escape");
            right("at https", "example.com");
        }),
        until("the link", || last_menu().iter().any(|t| t == "Open Link")),
        act("Copy Link", || choose(item("Copy Link"))),
        until("all of it on the clipboard", || clipboard().as_deref() == Some("https://example.com/a?b=1")),
        act("on a file", || right("in /etc", "/etc/hosts")),
        until("the file", || last_menu().iter().any(|t| t == "Open File")),
        act("Copy Path", || choose(item("Copy Path"))),
        // As Ferma looked it up: /etc is a link.
        until("its path", || clipboard().as_deref() == Some("/private/etc/hosts")),
        // Review: a plain name may lead to one that is a command once it is pasted into a shell.
        act("a link to a file with a name of that kind", || {
            let dir = config_file().with_file_name("odd");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("a;echo b"), "").unwrap();
            std::os::unix::fs::symlink(dir.join("a;echo b"), dir.join("plain")).unwrap();
            type_text(&format!("clear; echo alpha beta-1 gamma; cd '{}'; echo by ./plain\n", dir.display()));
        }),
        until("printed", || row_of("by ./plain").is_some() && row_of("alpha beta-1 gamma").is_some()),
        act("a right click on it", || right("by ./plain", "plain")),
        until("the file", || last_menu().iter().any(|t| t == "Open File")),
        act("Copy Path", || choose(item("Copy Path"))),
        until("quoted, as a file dropped on the window", || {
            clipboard().is_some_and(|c| c.starts_with("'/") && c.ends_with("/odd/a;echo b'"))
        }),
        // As a right click, on the selection there is: it stays.
        act("a word by a double click, Control+click on it", || {
            let y = row_of("alpha beta-1 gamma").unwrap();
            let (x, y) = cell_px(7, y);
            click(wid(), x, y, 2);
            forget_menu();
            press_on("alpha", "beta-1", T::LeftMouseDown, F::Control);
            press_on("alpha", "beta-1", T::LeftMouseUp, F::Control);
        }),
        until("the menu with it", || last_menu().first().is_some_and(|t| t == "Copy") && shown()[0].selected),
        act("Commands…", || choose(item("Commands…"))),
        until("the palette", || shown()[0].palette.is_some()),
        act("closed, a program that reads the mouse", || {
            press("escape");
            type_text("clear; printf '\\033[?1000h'; echo mouse; cat >/dev/null\n");
        }),
        until("it runs", || row_of("mouse").is_some()),
        act("a right click", || right("mouse", "mouse")),
        pause(300),
        check("it is the program's", || last_menu().is_empty()),
        act("with Shift", || press_on("mouse", "mouse", T::RightMouseDown, F::Shift)),
        until("the menu", || last_menu().iter().any(|t| t == "Paste")),
        act("the clipboard as it was", || SAVED.set(None)),
    ]
}

fn the_tab_bar_is_the_title_bar() -> Vec<Step> {
    // ADR-0020: no title bar of the system: the tab bar takes its place, the window buttons in
    // its middle; its tabs, buttons and hovers are layers of their own, with no frame of the
    // terminal for them.
    fn w() -> app::Seen {
        shown().into_iter().next().unwrap()
    }
    fn button(name: &str) -> Option<(f32, f32)> {
        w().bar_buttons.iter().find(|b| b.0 == name).map(|b| (b.1, b.2))
    }
    vec![
        until("the shell", prompt),
        until("the bar at the top, its tab drawn", || {
            let s = w();
            eprintln!(
                "bar {:?} drawn {} h {} lights {:?} buttons {:?}",
                s.bar_layer, s.bar_drawn, s.bar_h, s.lights, s.bar_buttons
            );
            s.bar_layer.is_some_and(|(x, y, bw, bh)| x == 0.0 && y == 0.0 && bw == s.frame.0 && bh == s.bar_h)
                && s.bar_drawn == 1
        }),
        check("the grid under it", || w().grid.1 >= w().bar_h),
        // The owner: a drag of a tab moved the window (AppKit moves it by a view under the title
        // bar's place that lets it).
        check("a drag on the view never moves the window by itself", || !w().view_moves_window),
        check("the window buttons in its middle, left of the tabs", || {
            let s = w();
            let Some((x, y, bw, bh)) = s.lights else { return false };
            let first = s.bar.first().map_or(0.0, |b| b.1);
            ((y + bh / 2.0) - s.bar_h / 2.0).abs() <= 2.0 && x + bw < first
        }),
        act("frames so far", || FRAMES_AT.with(|f| f.set(w().frames))),
        act("the pointer over the tab", || {
            let (_, x0, x1, _) = w().bar[0];
            hover(wid(), (x0 + x1) / 2.0, w().bar_h / 2.0);
        }),
        until("its close button shows", || w().tab_grounds.first().is_some_and(|g| g.1)),
        check("no frame of the terminal for the hover", || w().frames == FRAMES_AT.with(|f| f.get())),
        act("+", || {
            let (x, y) = button("plus").unwrap();
            click(wid(), x, y, 1);
        }),
        until("two tabs, the new one in front", || tabs().len() == 2 && active() == tabs()[1] && w().bar_drawn == 2),
        // The owner: the light of the close button of a tab in the back was a wide rectangle, not
        // the round one of the tab in front.
        act("the pointer on the close button of the tab in the back", || {
            let (_, _, x1, close) = w().bar[0];
            hover(wid(), (close + x1) / 2.0, w().bar_h / 2.0);
        }),
        until("its button as the front tab's, lit", || {
            let g = w().tab_grounds;
            g.len() == 2 && g[0].1 && g[1].1 && g[0].2 == g[1].2
        }),
        check("the tab in front in the terminal's ground", || {
            let s = w();
            let bg = s.background;
            s.tab_grounds.get(1).is_some_and(|g| g.0[..3] == bg[..3]) && s.tab_grounds[0].0[..3] != bg[..3]
        }),
        // The owner: closed one after another under a pointer standing still, the tab that slid
        // under it showed no close button.
        act("a third tab, then the first in front", || {
            press("cmd+t");
            press("cmd+1");
        }),
        until("three, the first in front", || tabs().len() == 3 && w().bar_drawn == 3 && active() == tabs()[0]),
        act("the pointer on the close button of the second tab, a click", || {
            let (_, _, x1, close) = w().bar[1];
            hover(wid(), (close + x1) / 2.0, w().bar_h / 2.0);
            click(wid(), (close + x1) / 2.0, w().bar_h / 2.0, 1);
        }),
        until("two tabs, the one now under the pointer shows its close button", || {
            tabs().len() == 2 && w().tab_grounds.get(1).is_some_and(|g| g.1)
        }),
        act("its close button", || {
            let (_, _, x1, close) = w().bar[1];
            click(wid(), (close + x1) / 2.0, w().bar_h / 2.0, 1);
        }),
        until("one tab again", || tabs().len() == 1),
        act("the menu beside +", || {
            ferma_app::platform::overview::hold_menus();
            ferma_app::platform::overview::forget_menu();
            let (x, y) = button("menu").unwrap();
            click(wid(), x, y, 1);
        }),
        // FR-WIN-7: Commands… first, over a separator.
        until("Commands…, New Tab, New Window", || {
            ferma_app::platform::overview::last_menu() == ["Commands…", "", "New Tab", "New Window"]
        }),
        act("New Tab from it", || ferma_app::platform::overview::choose(2)),
        until("two tabs", || tabs().len() == 2),
        act("the button of all sessions", || {
            ferma_app::platform::overview::forget_menu();
            let (x, y) = button("sessions").unwrap();
            click(wid(), x, y, 1);
        }),
        until("this window's sessions, by their names", || {
            let m = ferma_app::platform::overview::last_menu();
            m.first().is_some_and(|h| h == "This Window") && m.len() == 3
        }),
        act("the first one chosen", || ferma_app::platform::overview::choose(1)),
        until("in front", || active() == tabs()[0]),
        // Review round 2: the first of two tabs of the same title closed, the other one slid into
        // its place and showed nothing: its picture was taken away and none asked for.
        act("both named alike", || {
            for id in tabs() {
                send_to(id, b"printf '\\033]0;same\\007'\n");
            }
        }),
        until("they are", || shown()[0].titles.iter().all(|t| t == "same") && w().bar_drawn == 2),
        act("Cmd+1, Cmd+W", || {
            press("cmd+1");
            press("cmd+w");
        }),
        Step::Until(
            "one tab, its picture there at once".into(),
            Box::new(|| tabs().len() == 1 && w().bar_drawn == 1),
            Duration::from_millis(1500),
        ),
        act("Cmd+T", || press("cmd+t")),
        until("two again, both drawn", || tabs().len() == 2 && w().bar_drawn == 2),
        act("the first in front again", || press("cmd+1")),
        until("it is", || active() == tabs()[0]),
        pause(800),
        // Review rounds 3, 4: in a window that is not key a click on the number of a tab in the
        // back, where its close button would be, closed it (AppKit makes the window key before
        // the press reaches it). Clicked as AppKit delivers a real click.
        act("another window key", ferma_app::platform::testing::other_window_key),
        pause(500),
        act("a click where the second tab's close button would be", || {
            let (_, _, x1, close) = w().bar[1];
            ferma_app::platform::testing::app_click(wid(), (close + x1) / 2.0, w().bar_h / 2.0);
        }),
        until("it is in front, not closed", || tabs().len() == 2 && active() == tabs()[1]),
        act("the other window gone, the first in front", || {
            ferma_app::platform::testing::close_other_window();
            press("cmd+1");
        }),
        until("first", || active() == tabs()[0]),
        pause(800),
        // Review: a bell in the tab in the back lit it with a frame of the terminal.
        act("frames now", || FRAMES_AT.with(|f| f.set(w().frames))),
        act("a bell in the tab in the back", || send_to(tabs()[1], b"printf '\\a'\n")),
        until("it flashes", || w().flashing.contains(&tabs()[1])),
        until("and stops", || w().flashing.is_empty()),
        check("no frame of the terminal for it", || w().frames == FRAMES_AT.with(|f| f.get())),
        // Review: AppKit lays the title bar out again for a new appearance: the window buttons
        // stayed at the top until the next resize.
        act("the system goes dark", || start::set_appearance(true)),
        pause(600),
        check("the window buttons still in the middle of the bar", || {
            let s = w();
            s.lights.is_some_and(|(_, y, _, bh)| ((y + bh / 2.0) - s.bar_h / 2.0).abs() <= 2.0)
        }),
        act("the system goes light", || start::set_appearance(false)),
        pause(600),
        check("and again", || {
            let s = w();
            s.lights.is_some_and(|(_, y, _, bh)| ((y + bh / 2.0) - s.bar_h / 2.0).abs() <= 2.0)
        }),
        // Review round 3: a window no one sees went on drawing pictures of its bar.
        act("the window hidden, its tab renamed by its program", || {
            FRAMES_AT.with(|f| f.set(app::seen()[0].bar_jobs));
            let first = tabs()[0];
            app::with_window(wid(), |a| a.hide_window());
            send_to(first, b"printf '\\033]0;hidden\\007'\n");
        }),
        until("the title is known", || app::seen()[0].titles.first().is_some_and(|t| t == "hidden")),
        pause(500),
        check("no picture asked for it", || app::seen()[0].bar_jobs == FRAMES_AT.with(|f| f.get())),
    ]
}

fn typing_reaches_the_program() -> Vec<Step> {
    // FR-IN-1: keys reach the program as typed; Backspace erases.
    vec![
        until("the prompt", prompt),
        act("type echo abx, Backspace, c, Enter", || {
            type_text("echo abx");
            press("backspace");
            type_text("c\n");
        }),
        until("the program printed abc", || row_of("abc").is_some()),
    ]
}

fn mouse_selection_and_copy() -> Vec<Step> {
    // FR-IN-8: double click takes a word, a drag takes what it covers, Cmd+A all; Cmd+C copies.
    vec![
        until("the prompt", prompt),
        act("echo sel-me", || type_text("echo sel-me\n")),
        until("the output", || row_of("sel-me").is_some()),
        act("double click on the word, Cmd+C", || {
            let (x, y) = cell_px(1, row_of("sel-me").unwrap());
            click(wid(), x, y, 2);
            press("cmd+c");
        }),
        until("the word on the pasteboard", || clipboard().as_deref() == Some("sel-me")),
        act("drag over three cells, Cmd+C", || {
            let r = row_of("sel-me").unwrap();
            drag(wid(), cell_px(0, r), cell_px(2, r));
            press("cmd+c");
        }),
        until("those three on the pasteboard", || clipboard().as_deref() == Some("sel")),
        act("Cmd+A, Cmd+C", || {
            press("cmd+a");
            press("cmd+c");
        }),
        until("the whole screen on the pasteboard", || {
            clipboard().is_some_and(|t| t.contains("echo sel-me") && t.lines().any(|l| l == "sel-me"))
        }),
    ]
}

fn paste_reaches_the_program() -> Vec<Step> {
    // FR-IN-4: text is pasted with Cmd+V.
    vec![
        until("the prompt", prompt),
        act("Cmd+V of a command, Enter", || {
            set_clipboard("echo pasted-ok");
            press("cmd+v");
            press("enter");
        }),
        until("the program ran it", || row_of("pasted-ok").is_some()),
    ]
}

fn tab_bar_click_rename_and_close() -> Vec<Step> {
    // FR-TAB-4 (a click switches), FR-TAB-6 (renaming), FR-TAB-3 (the close button).
    let titles = || shown().first().map(|w| w.titles.clone()).unwrap_or_default();
    vec![
        until("the prompt in the first tab", prompt),
        act("a command to recall later", || type_text("echo one\n")),
        until("its output", || row_of("one").is_some()),
        act("Cmd+T", || press("cmd+t")),
        until("two tabs in the bar", || shown()[0].bar.len() == 2 && active() == tabs()[1]),
        act("click the first tab", || {
            let ((x, y), _) = tab_px(0);
            click(wid(), x, y, 1);
        }),
        until("the first tab is active", || active() == tabs()[0]),
        act("double click it", || {
            let ((x, y), _) = tab_px(0);
            click(wid(), x, y, 2);
        }),
        until("the name is edited", || shown()[0].renaming == Some(tabs()[0])),
        act("Up while renaming", || press("up")),
        pause(400),
        check("the shell did not get Up: no recalled command", || {
            screen().iter().filter(|l| l.contains("echo one")).count() == 1 && shown()[0].renaming.is_some()
        }),
        act("Escape, double click again", || {
            press("escape");
            let ((x, y), _) = tab_px(0);
            click(wid(), x, y, 2);
        }),
        until("the name is edited", || shown()[0].renaming == Some(tabs()[0])),
        act("type build, Enter", || type_text("build\n")),
        until("the tab is called build", move || shown()[0].renaming.is_none() && titles()[0] == "build"),
        act("the mouse over the second tab", || {
            let (_, (x, y)) = tab_px(1);
            hover(wid(), x, y);
        }),
        act("click its close button", || {
            let (_, (x, y)) = tab_px(1);
            click(wid(), x, y, 1);
        }),
        until("one tab left", || tabs().len() == 1),
    ]
}

fn font_size_keys() -> Vec<Step> {
    // FR-WIN-2: Cmd+= and Cmd+- step the font, Cmd+0 sets it back.
    let size = || shown().first().map_or(0.0, |w| w.font_size);
    vec![
        until("the first tab at 13 pt", move || tabs().len() == 1 && size() == 13.0),
        act("Cmd+=", || press("cmd+=")),
        until("bigger", move || size() > 13.0),
        act("Cmd+0", || press("cmd+0")),
        until("13 pt again", move || size() == 13.0),
        act("Cmd+-", || press("cmd+-")),
        until("smaller", move || size() < 13.0 && size() > 0.0),
    ]
}

fn the_last_window_closed_with_nothing_running_quits() -> Vec<Step> {
    // FR-WIN-3: the close button ends the window's idle shell without a question, and with
    // no session left Ferma quits.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("close the window", || app::request_close(wid())),
        until("Ferma quits", app::quitting),
        check("without a question", || !modal_open()),
    ]
}

fn a_window_with_work_asks_and_can_keep_it_running() -> Vec<Step> {
    // FR-WIN-3: work in the window asks first: Cancel keeps all, Keep in Background hides
    // the window with the work going on and the Dock icon brings it back, End and Close
    // ends it, and with no session left Ferma quits.
    vec![
        until("the prompt", prompt),
        act("start sleep", || type_text(&format!("{WORK_RUNS}\n"))),
        until("it runs", work_runs),
        act("close the window, two clicks", || {
            app::request_close(wid());
            app::request_close(wid());
        }),
        until("the question", modal_open),
        act("Cancel", || answer_modal_button(2)),
        until("the question is gone", || !modal_open()),
        pause(600),
        check("one question for two clicks", || !modal_open()),
        check("the window stays with its tab", || shown().len() == 1 && tabs().len() == 1),
        act("close the window again", || app::request_close(wid())),
        until("the question", modal_open),
        act("Keep in Background", || answer_modal_button(1)),
        until("no window shown, the tab kept", || shown().is_empty() && app::seen()[0].tabs.len() == 1),
        check("Ferma stays in the Dock", || !app::quitting()),
        act("click the Dock icon", || {
            app::with(|a| a.show_window());
        }),
        until("the window is back with its tab", || shown().len() == 1 && tabs().len() == 1),
        act("close the window once more", || app::request_close(wid())),
        until("the question", modal_open),
        act("End and Close", || answer_modal_button(0)),
        until("Ferma quits", app::quitting),
    ]
}

fn cmd_w_on_the_last_tab_quits() -> Vec<Step> {
    // FR-TAB-3, FR-WIN-3: the last tab with nothing running closes without a question, and
    // with no session left Ferma quits instead of keeping an empty window.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+W", || press("cmd+w")),
        until("Ferma quits", app::quitting),
        check("without a question", || !modal_open()),
    ]
}

fn exit_in_the_last_tab_quits() -> Vec<Step> {
    // FR-SES-5, FR-WIN-3: exit in the last shell closes its tab, and Ferma quits.
    vec![until("the prompt", prompt), act("exit", || type_text("exit\n")), until("Ferma quits", app::quitting)]
}

fn cmd_q_with_nothing_running_quits() -> Vec<Step> {
    // FR-WIN-3: Cmd+Q with idle shells only ends them all without a question.
    vec![
        until("the first tab", || tabs().len() == 1),
        act("Cmd+T", || press("cmd+t")),
        until("two tabs", || tabs().len() == 2),
        act("Cmd+Q", quit),
        until("Ferma quits", app::quitting),
        check("without a question", || !modal_open()),
    ]
}

fn the_dock_icon_brings_back_the_window_with_the_work() -> Vec<Step> {
    // ADR-0014 (review): Cmd+Q, Keep in Background with an idle window and a window with work:
    // the idle one goes for good, and the Dock icon shows the one with the work.
    thread_local! {
        static WORK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    vec![
        until("the first window", || shown().len() == 1 && tabs().len() == 1),
        act("New Window", || app::open_new_window(0)),
        until("two windows", || shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1)),
        pause(1100),
        act("a job in the background in the new window's tab", || {
            let second = shown().into_iter().max_by_key(|w| w.wid).unwrap();
            WORK.set(second.tabs[0]);
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            c.send(&ferma_proto::Msg::Input { session: WORK.get(), bytes: b"sleep 100 &\n" }).unwrap();
        }),
        pause(800),
        act("Cmd+Q", quit),
        until("the question", modal_open),
        act("Keep in Background", || answer_modal_button(1)),
        until("no window shown, one window left with the work", || {
            shown().is_empty() && app::seen().len() == 1 && app::seen()[0].tabs == vec![WORK.get()]
        }),
        check("Ferma stays in the Dock", || !app::quitting()),
        act("click the Dock icon", || app::reopen(false)),
        until("the window with the work is back", || shown().len() == 1 && tabs() == vec![WORK.get()]),
    ]
}

fn cmd_q_with_a_job_in_the_background_asks() -> Vec<Step> {
    // FR-WIN-3, FR-TAB-3: a job in the background is work: Cmd+Q asks; Keep in Background
    // ends the idle tab, hides the window and keeps Ferma in the Dock; End and Quit quits.
    vec![
        until("the prompt", prompt),
        act("Cmd+T", || press("cmd+t")),
        until("two tabs", || tabs().len() == 2),
        until("the prompt in the new tab", prompt),
        act("a job in the background", || type_text(&format!("{WORK_RUNS} &\n"))),
        until("it runs", work_runs),
        act("Cmd+Q", quit),
        until("the question", modal_open),
        act("Keep in Background", || answer_modal_button(1)),
        until("the window hides, only the tab with the job left", || {
            shown().is_empty() && app::seen()[0].tabs.len() == 1
        }),
        check("Ferma stays in the Dock", || !app::quitting()),
        act("click the Dock icon", || {
            app::with(|a| a.show_window());
        }),
        until("the window is back", || shown().len() == 1),
        act("Cmd+Q again", quit),
        until("the question", modal_open),
        act("End and Quit", || answer_modal_button(0)),
        until("Ferma quits", app::quitting),
    ]
}

fn cmd_j_goes_to_waiting_tabs() -> Vec<Step> {
    // FR-AG-7.
    fn set(session: u32, status: ferma_proto::Status, message: &str) {
        app::with(|a| {
            a.send(&ferma_proto::Msg::SetStatus { session, status, message, parts: 1, who: "", agents: "?" })
        });
    }
    let set_waiting = |session: u32| set(session, ferma_proto::Status::Waiting, "");
    vec![
        until("the first tab", || tabs().len() == 1),
        act("two more tabs", || {
            press("cmd+t");
            press("cmd+t");
        }),
        until("three tabs", || tabs().len() == 3),
        act("the first and the last wait for input", move || {
            let t = tabs();
            set_waiting(t[0]);
            set_waiting(t[2]);
            press("cmd+2");
        }),
        until("the second tab is active", || active() == tabs()[1]),
        act("Cmd+J", || press("cmd+j")),
        until("the third tab", || active() == tabs()[2]),
        act("Cmd+J", || press("cmd+j")),
        until("around to the first", || active() == tabs()[0]),
        // FR-AG-1: an agent that asks comes before one that waits, wherever it is.
        act("the third waits, the second asks, the first in front", || {
            set(tabs()[1], ferma_proto::Status::Asking, "Allow Bash: rm -rf node_modules");
            press("cmd+3");
        }),
        until("the mark of a question", || shown()[0].tab_marks.get(1) == Some(&"?") && active() == tabs()[2]),
        act("the palette of the tabs", || press("cmd+p")),
        until("it leads, with what it asks", || {
            let p = shown()[0].palette_lines.clone().unwrap_or_default();
            p.first().is_some_and(|l| l.contains("Allow Bash: rm -rf node_modules"))
        }),
        act("closed", || press("escape")),
        act("Cmd+J", || press("cmd+j")),
        until("the one that asks", || active() == tabs()[1]),
        act("an answer", || type_text("1")),
        until("no question any more", || shown()[0].tab_marks.get(1).is_some_and(|m| *m != "?")),
    ]
}

fn the_wheel_scrolls_through_history() -> Vec<Step> {
    // FR-HIS-1: the wheel shows older rows; back at the bottom the screen is live again.
    vec![
        until("the prompt", prompt),
        act("print 300 numbered rows", || type_text("seq 1 300\n")),
        until("the last row", || row_of("300").is_some()),
        act("wheel up", || scroll(wid(), 40)),
        until("older rows, the last one out of sight", || {
            row_of("300").is_none() && screen().iter().any(|l| l.parse::<u32>().is_ok())
        }),
        act("wheel down far", || scroll(wid(), -400)),
        until("the last row again", || row_of("300").is_some()),
    ]
}

fn the_window_rests_and_wakes_up() -> Vec<Step> {
    // NFR-MEM-5: a while after the last frame the window rests (its drawables shrink to
    // a pixel, so the spare one is freed); the next frame is drawn at the full size.
    let drawable = || shown().first().map(|w| w.drawable).unwrap_or_default();
    let full = || shown().first().is_some_and(|w| w.drawable == (f64::from(w.frame.0), f64::from(w.frame.1)));
    vec![
        until("the prompt", prompt),
        act("the window takes the focus", || app::later(|a| a.make_key())),
        act("echo rest-1", || type_text("echo rest-1\n")),
        until("the program printed rest-1", || row_of("rest-1").is_some()),
        // The tab turns idle after 5 s of silence and its icon is drawn: the rest comes
        // 5 s after that frame.
        pause(6000),
        until("the window rests: drawables of one pixel", move || drawable() == (1.0, 1.0)),
        act("echo woke-2", || type_text("echo woke-2\n")),
        until("the program printed woke-2", || row_of("woke-2").is_some()),
        until("frames are full size again", full),
        until("and the window rests again", move || drawable() == (1.0, 1.0)),
        act("echo woke-3", || type_text("echo woke-3\n")),
        until("the program printed woke-3", || row_of("woke-3").is_some()),
        until("frames are full size once more", full),
    ]
}

fn a_narrower_window_wraps_lines_anew() -> Vec<Step> {
    // FR-VT-13: a narrower window lays a long line out on more rows, and wide again on
    // one; a selection made at the old width is dropped (its rows hold other text now).
    // The window's frame is kept across starts: it ends at the size it starts at.
    const WIDE: (f64, f64) = (960.0, 620.0);
    let cols = || shown().first().map_or(0, |w| w.cols);
    let line = "0123456789".repeat(9);
    // The rows the output takes: those above the last prompt, read upwards until the line
    // is whole; 0 when the digits there are not the line.
    let rows_of = |line: &str| {
        let s = screen();
        let Some(prompt) = s.iter().rposition(|r| r.ends_with('$')) else { return 0 };
        let mut n = 0;
        let mut got = String::new();
        while n < prompt && got.len() < line.len() {
            n += 1;
            got = s[prompt - n].clone() + &got;
        }
        if got == line { n } else { 0 }
    };
    let (l1, l2, l3) = (line.clone(), line.clone(), line.clone());
    vec![
        until("the prompt", prompt),
        act("a wide window", || app::set_content_size(wid(), WIDE.0, WIDE.1)),
        until("more than 90 columns", move || cols() > 90),
        act("print a line of 90 digits", move || type_text(&format!("printf '%s\\n' {line}\n"))),
        until("the line on one row", move || rows_of(&l1) == 1),
        act("select a word of it", || {
            let r = screen().iter().rposition(|r| r.starts_with("0123456789")).unwrap();
            let (x, y) = cell_px(1, r);
            click(wid(), x, y, 2);
        }),
        until("a selection", || shown().first().is_some_and(|w| w.selected)),
        act("a window of about 40 columns", || {
            let (cw, _) = shown().first().map(|w| w.cell).unwrap();
            app::set_content_size(wid(), f64::from(cw) / 2.0 * 40.5 + 30.0, WIDE.1);
        }),
        until("fewer columns", move || (20..60).contains(&cols())),
        until("the selection dropped", || shown().first().is_some_and(|w| !w.selected)),
        until("the line on three rows, every digit in order", move || rows_of(&l2) == 3),
        act("the wide window again", || app::set_content_size(wid(), WIDE.0, WIDE.1)),
        until("the line on one row again", move || cols() > 90 && rows_of(&l3) == 1),
    ]
}

/// The message at the bottom of the first shown window, and the centre of one of its buttons.
fn banner() -> Option<String> {
    shown().first().and_then(|w| w.banner.clone())
}

/// Where the button of the message in front is; None until its card is drawn, on a thread of its
/// own, which is later than [`banner`] tells its text: a click waits for it.
fn banner_button(label: &str) -> Option<(f32, f32)> {
    shown().first()?.banner_buttons.iter().find(|(l, ..)| l == label).map(|&(_, x, y)| (x, y))
}

fn a_failed_disk_says_what_to_do() -> Vec<Step> {
    // NFR-REL-5, clear messages: the history cannot go to disk; the window says so with
    // the system's words and offers to try again, and after that the disk is used again.
    use std::os::unix::fs::PermissionsExt;
    fn cache() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches/Ferma/history")
    }
    fn lock(mode: u32) {
        std::fs::create_dir_all(cache()).unwrap();
        for e in std::fs::read_dir(cache()).unwrap().flatten() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::fs::set_permissions(cache(), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    fn cold() -> u64 {
        let Ok(mut c) = ferma_client::Conn::connect(&ferma_client::socket_path()) else { return 0 };
        if c.hello(ferma_proto::ClientKind::Ctl).is_err() || c.send(&ferma_proto::Msg::Stats).is_err() {
            return 0;
        }
        loop {
            match c.recv() {
                Ok(ferma_proto::Msg::Counters(l)) => {
                    return l.counters().flatten().find(|(k, _)| *k == "disk.cold_bytes").map_or(0, |(_, v)| v);
                }
                Ok(_) => {}
                Err(_) => return 0,
            }
        }
    }
    vec![
        until("the prompt", prompt),
        act("the history folder cannot be written", || lock(0o500)),
        act("output over the memory budget", || {
            type_text("head -c 1500000 /dev/urandom | od -vAn -tx1; echo done-1\n")
        }),
        Step::Until(
            "the message, with the reason and what to do".into(),
            Box::new(|| {
                banner().is_some_and(|b| b.contains("can't be written to disk") && b.contains("ermission"))
                    && banner_button("Try the disk again").is_some()
            }),
            Duration::from_secs(40),
        ),
        check("typing does not close it", || {
            press("x");
            press("backspace");
            banner().is_some()
        }),
        act("the folder fixed, then Try the disk again", || {
            lock(0o700);
            let (x, y) = banner_button("Try the disk again").unwrap();
            click(wid(), x, y, 1);
        }),
        until("the message gone", || banner().is_none()),
        act("more output", || type_text("head -c 1500000 /dev/urandom | od -vAn -tx1; echo done-2\n")),
        Step::Until("history on disk again".into(), Box::new(|| cold() > 0), Duration::from_secs(40)),
    ]
}

fn a_stopped_fermad_can_be_started_again() -> Vec<Step> {
    // Clear messages: fermad is gone for good (killed); after the window gave up waiting
    // for it, the message says so and its button starts a new one.
    vec![
        until("the prompt", prompt),
        act("fermad killed", || {
            let socket = ferma_client::socket_path();
            let _ = Command::new("/usr/bin/pkill").arg("-9").arg("-f").arg(socket.as_os_str()).status();
        }),
        Step::Until(
            "the message with Start fermad".into(),
            Box::new(|| {
                banner().is_some_and(|b| b.contains("fermad has stopped")) && banner_button("Start fermad").is_some()
            }),
            Duration::from_secs(20),
        ),
        act("Start fermad", || {
            let (x, y) = banner_button("Start fermad").unwrap();
            click(wid(), x, y, 1);
        }),
        Step::Until(
            "connected again, with a prompt".into(),
            Box::new(|| banner().is_none() && prompt()),
            Duration::from_secs(20),
        ),
    ]
}

fn new_window_and_new_tab_while_fermad_stops_say_so() -> Vec<Step> {
    // FR-SES-7: `fermactl shutdown` with a program that takes no SIGHUP: for some seconds fermad
    // is still there, and a tab it starts ends with it. The window keeps its pinned tab.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").expect("HOME"))
    }
    fn fermactl(args: &[&str]) {
        let program = std::env::var_os("FERMA_FERMACTL").unwrap();
        assert!(Command::new(program).args(args).stdout(Stdio::null()).status().unwrap().success(), "{args:?}");
    }
    thread_local! {
        static ASKED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    }
    let says = |what: &'static str| move || banner().is_some_and(|b| b.contains(what) && b.contains("is stopping"));
    vec![
        until("the prompt", prompt),
        act("the stop takes as long as it does for the user", || {
            std::fs::write(config_file(), config_text().replace("kill_grace = 0.2", "kill_grace = 3")).unwrap();
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            c.send(&ferma_proto::Msg::ReloadSettings).unwrap();
        }),
        act("the tab pinned, and a program that does not end", || {
            fermactl(&["pin", &active().to_string()]);
            let ready = home().join("ready");
            let script = format!("trap '' HUP TERM; touch '{}'; sleep 30; sleep 30", ready.display());
            fermactl(&["new", "--", "/bin/sh", "-c", &script]);
        }),
        until("the program, in a tab of its own", || home().join("ready").exists() && tabs().len() == 2),
        act("fermactl shutdown, which waits until fermad has left", || {
            let program = std::env::var_os("FERMA_FERMACTL").unwrap();
            let mut c = Command::new(program);
            c.arg("shutdown").stdout(Stdio::null()).stderr(Stdio::null());
            std::thread::spawn(move || c.status());
        }),
        until("the stop has begun", || tabs().len() == 1),
        act("New Window", || {
            ASKED.set(Some(Instant::now()));
            app::open_new_window(0);
        }),
        until("the reason", says("A new window could not reach fermad")),
        check("at once, and no second window", || {
            ASKED.get().unwrap().elapsed() < Duration::from_secs(2) && shown().len() == 1
        }),
        act("New Tab", || app::later(|a| a.new_tab())),
        until("the reason again", says("cannot start the shell")),
        check("no tab that would end with fermad", || tabs().len() == 1),
    ]
}

fn one_bell_one_sound_in_two_windows() -> Vec<Step> {
    // FR-VT-12, review: every window hears every BEL; only the one with the tab answers it.
    use std::sync::atomic::Ordering::Relaxed;
    thread_local! {
        static MARK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let first_tab = || app::seen().first().and_then(|w| w.tabs.first().copied()).unwrap_or(0);
    vec![
        until("the prompt", prompt),
        act("a second window", || app::open_new_window(0)),
        until("two windows with a tab each", || shown().len() == 2 && shown().iter().all(|w| w.tabs.len() == 1)),
        pause(1100),
        act("a BEL in the first window's tab", move || {
            MARK.set(app::BEEPS.load(Relaxed));
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            c.send(&ferma_proto::Msg::Input { session: first_tab(), bytes: b"printf '\\a'\n" }).unwrap();
        }),
        // The second window may cover the first, which then lights nothing (no frames for a
        // window nobody sees): the sound is what is counted.
        until("the sound", || app::BEEPS.load(Relaxed) > MARK.get()),
        pause(300),
        check("one sound, not one per window", || app::BEEPS.load(Relaxed) == MARK.get() + 1),
    ]
}

fn a_selection_dragged_onto_the_message_ends() -> Vec<Step> {
    // Review: with a message at the bottom, the release of a drag that ended on its row was
    // lost, and the selection went on with the button up.
    vec![
        until("the prompt and the message about the settings", || prompt() && banner().is_some()),
        act("echo drag-me", || type_text("echo drag-me\n")),
        until("the output", || row_of("drag-me").is_some()),
        act("a drag from the output to below the window's grid", || {
            let r = row_of("drag-me").unwrap();
            let rows = shown()[0].screen.len();
            drag(wid(), cell_px(0, r), cell_px(3, rows + 2));
        }),
        check("text selected, and the selection over", || shown().first().is_some_and(|w| w.selected && !w.selecting)),
        check("the message still there", || banner().is_some()),
    ]
}

fn a_press_on_the_message_let_go_over_the_tabs() -> Vec<Step> {
    // Review round 2: a press on the message let go over the tab bar kept the message's hold
    // on the mouse, and the next drag selected nothing.
    vec![
        until("the prompt and the message about the settings", || prompt() && banner().is_some()),
        act("echo drag-me", || type_text("echo drag-me\n")),
        until("the output", || row_of("drag-me").is_some()),
        act("a press on the message's text, let go over the tab bar", || {
            let rows = shown()[0].screen.len();
            let (_, tab) = tab_px(0);
            drag(wid(), cell_px(2, rows - 1), tab);
        }),
        act("a drag over the output", || {
            let r = row_of("drag-me").unwrap();
            drag(wid(), cell_px(0, r), cell_px(3, r));
        }),
        check("it selects, and the selection is over", || shown().first().is_some_and(|w| w.selected && !w.selecting)),
    ]
}

fn a_right_click_on_the_message_stays_with_it() -> Vec<Step> {
    // Review round 3: a right click on the message went to a program that reads the mouse.
    fn right_click(x: f32, y: f32) {
        let none = objc2_app_kit::NSEventModifierFlags::empty();
        ferma_app::platform::testing::mouse(wid(), x, y, objc2_app_kit::NSEventType::RightMouseDown, 1, none);
        ferma_app::platform::testing::mouse(wid(), x, y, objc2_app_kit::NSEventType::RightMouseUp, 1, none);
    }
    let reports = || screen().iter().filter(|r| r.contains("^[[M")).count();
    vec![
        until("the prompt and the message about the settings", || prompt() && banner().is_some()),
        act("a program that reads the mouse and shows what it gets", || {
            type_text("printf '\\033[?1000h'; cat -v\n");
        }),
        pause(500),
        // ADR-0019: the message is a card over the terminal (its button is on it).
        until("its button", || banner_button("Open the file").is_some()),
        act("a right click on the message", || {
            let (x, y) = banner_button("Open the file").unwrap();
            right_click(x, y);
        }),
        pause(400),
        check("the program got nothing", move || reports() == 0),
        act("a right click on the grid, to show the program would see one", || {
            let (x, y) = cell_px(5, 2);
            right_click(x, y);
            type_text("\n");
        }),
        until("the program got that one", move || reports() > 0),
        act("Ctrl+C, mouse reports off", || {
            press("ctrl+c");
            type_text("printf '\\033[?1000l'\n");
        }),
    ]
}

fn a_copy_of_ones_own_is_quiet_and_one_out_of_the_blue_names_its_tab() -> Vec<Step> {
    // NFR-SEC-3, FR-VT-7 (owner's review): a program's copy right after the user's key in the
    // tab is a word in the session line for a moment, no card; one with no such action gets a
    // card that names the tab and goes by itself; copies in a row make one card.
    let quiet = || line().1.contains("Copied 2 characters");
    vec![
        until("the prompt", prompt),
        act("a copy right after Enter", || type_text("printf '\\033]52;c;aGkK\\a'\n")),
        until("a word in the line", quiet),
        check("no card", || banner().is_none()),
        check("on the clipboard", || clipboard().as_deref() == Some("hi\n")),
        Step::Until("the word goes".into(), Box::new(move || !quiet()), Duration::from_secs(4)),
        act("a copy 3 s after the last key", || type_text("sleep 3; printf '\\033]52;c;YQpiCmMK\\a'\n")),
        Step::Until(
            "a card naming the tab".into(),
            Box::new(|| banner().is_some_and(|b| b.contains("in tab 1") && b.contains("copied 3 lines"))),
            Duration::from_secs(8),
        ),
        check("no word in the line", || !line().1.contains("Copied")),
        check("on the clipboard", || clipboard().as_deref() == Some("a\nb\nc\n")),
        Step::Until("it goes by itself".into(), Box::new(|| banner().is_none()), Duration::from_secs(10)),
        act("two copies in a row, out of the blue", || {
            type_text("sleep 3; printf '\\033]52;c;eA==\\a'; sleep 0.3; printf '\\033]52;c;eXk=\\a'\n")
        }),
        Step::Until(
            "one card for both".into(),
            Box::new(|| banner().is_some_and(|b| b.contains("copied 2 times") && b.contains("2 characters"))),
            Duration::from_secs(8),
        ),
        check("the last one on the clipboard", || clipboard().as_deref() == Some("yy")),
        act("the card closed", || press("cmd+.")),
        until("no card", || banner().is_none()),
        // Security review: the wheel is no request to copy. A program that reports the mouse
        // gets the wheel as its input; its copy right after is still out of the blue.
        act("a program that reports the mouse, a copy later", || {
            type_text("printf '\\033[?1000h'; sleep 3; printf '\\033]52;c;d2hlZWw=\\a'; printf '\\033[?1000l'\n")
        }),
        pause(2500),
        act("the wheel just before the copy", || {
            scroll(wid(), 3);
            scroll(wid(), -3);
        }),
        Step::Until(
            "a card all the same".into(),
            Box::new(|| banner().is_some_and(|b| b.contains("copied 5 characters"))),
            Duration::from_secs(6),
        ),
    ]
}

fn a_copys_card_waits_behind_a_warning_and_for_the_window_to_be_seen() -> Vec<Step> {
    // NFR-SEC-3, review: a card of a copy out of the blue went by its timer while a warning
    // stood in front of it (lost unseen), and in a window that could not be seen its timer woke
    // the app every 6 s. Now only the card in front goes by itself, and a hidden window holds
    // the card with no timer until it is shown, then gives it its whole time.
    let copy_card = || banner().is_some_and(|b| b.contains("copied 2 characters"));
    vec![
        until("the prompt", prompt),
        act("a copy out of the blue", || type_text("sleep 3; printf '\\033]52;c;aGkK\\a'\n")),
        Step::Until("its card".into(), Box::new(copy_card), Duration::from_secs(8)),
        act("a warning in front of it", || {
            std::fs::write(config_file(), format!("no_such_key = 1\n{}", config_text())).unwrap();
            app::with(|a| a.check_settings_file());
        }),
        until("the warning", || banner().is_some_and(|b| b.contains("not used"))),
        pause(7000),
        act("the warning closed", || press("cmd+.")),
        until("the copy's card is back", copy_card),
        act("the window hidden", || {
            app::with(|a| a.hide_window());
        }),
        pause(7000),
        act("shown again", || {
            app::with(|a| a.show_window());
        }),
        until("the card is still there", copy_card),
        pause(3000),
        check("for its whole time again", copy_card),
        Step::Until("then it goes".into(), Box::new(|| banner().is_none()), Duration::from_secs(6)),
    ]
}

fn a_copy_is_told_every_time_or_never_as_set() -> Vec<Step> {
    // NFR-SEC-3: clipboard_notice = "always" gives a card even right after a key; "never" says
    // nothing (the copy is still made). Changed by hand in the file, as the window applies it.
    fn set(v: &str) {
        let text = config_text();
        let text = text.lines().filter(|l| !l.starts_with("clipboard_notice")).collect::<Vec<_>>().join("\n");
        std::fs::write(config_file(), format!("clipboard_notice = \"{v}\"\n{text}\n")).unwrap();
        app::with(|a| a.check_settings_file());
    }
    vec![
        until("the prompt", prompt),
        act("always", || set("always")),
        act("a copy right after Enter", || type_text("printf '\\033]52;c;aGkK\\a'\n")),
        until("a card all the same", || banner().is_some_and(|b| b.contains("copied 2 characters"))),
        check("no word in the line", || !line().1.contains("Copied")),
        act("never; the card closed", || {
            set("never");
            press("cmd+.");
        }),
        until("no card", || banner().is_none()),
        act("a copy out of the blue", || type_text("sleep 3; printf '\\033]52;c;eHl6\\a'\n")),
        Step::Until(
            "on the clipboard".into(),
            Box::new(|| clipboard().as_deref() == Some("xyz")),
            Duration::from_secs(8),
        ),
        pause(500),
        check("nothing said", || banner().is_none() && !line().1.contains("Copied")),
    ]
}

fn a_message_with_a_button_outlasts_others() -> Vec<Step> {
    // Review round 4: the disk message and its retry were replaced by a later message (a
    // copy to the clipboard) and then closed by a key; history stayed in memory for good.
    use std::os::unix::fs::PermissionsExt;
    fn lock(mode: u32) {
        let cache = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches/Ferma/history");
        std::fs::create_dir_all(&cache).unwrap();
        for e in std::fs::read_dir(&cache).unwrap().flatten() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let disk_message = || banner().is_some_and(|b| b.contains("can't be written to disk"));
    vec![
        until("the prompt", prompt),
        act("the history folder cannot be written", || lock(0o500)),
        act("output over the memory budget", || {
            type_text("head -c 1500000 /dev/urandom | od -vAn -tx1; echo done-1\n")
        }),
        Step::Until("the disk message".into(), Box::new(disk_message), Duration::from_secs(40)),
        act("a program copies to the clipboard, then keys are typed", || {
            type_text("printf '\\033]52;c;aGk=\\a'\n");
        }),
        pause(500),
        act("keys", || {
            press("x");
            press("backspace");
        }),
        check("the disk message and its button are still there", move || {
            disk_message() && banner_button("Try the disk again").is_some()
        }),
        act("the folder fixed", || lock(0o700)),
    ]
}

fn a_fermad_of_another_version_is_named() -> Vec<Step> {
    // Review round 4, NFR-REL-7: a fermad that answers with another protocol version was
    // reported as stopped with its sessions ended; the sessions are alive.
    fn fake_fermad() {
        let socket = ferma_client::socket_path();
        let _ = std::fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                use std::io::{Read, Write};
                let mut b = [0u8; 64];
                let _ = s.read(&mut b);
                // Not at once, as on a busy Mac: the last try, begun when the ten seconds are over,
                // must wait for it too.
                std::thread::sleep(Duration::from_millis(5));
                let mut out = Vec::new();
                ferma_proto::Msg::Error {
                    text: "protocol version 9 is not supported by fermad 9.9.9 (version 99); restart Ferma",
                }
                .encode(&mut out);
                let _ = s.write_all(&out);
            }
        });
    }
    vec![
        until("the prompt", prompt),
        act("fermad replaced by one of another version", || {
            let socket = ferma_client::socket_path();
            let _ = Command::new("/usr/bin/pkill").arg("-9").arg("-f").arg(socket.as_os_str()).status();
            std::thread::sleep(Duration::from_millis(200));
            fake_fermad();
        }),
        Step::Until(
            "a message that names the version".into(),
            Box::new(|| banner().is_some_and(|b| b.contains("another version") && b.contains("version 99"))),
            Duration::from_secs(20),
        ),
        until("its card", || front().notice_rects[0].is_some()),
        check("no Start fermad: one runs already", || banner_button("Start fermad").is_none()),
    ]
}

fn a_retry_from_elsewhere_takes_the_message_down() -> Vec<Step> {
    // Review round 8: after a retry from another window this one kept its disk message.
    use std::os::unix::fs::PermissionsExt;
    fn lock(mode: u32) {
        let cache = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches/Ferma/history");
        std::fs::create_dir_all(&cache).unwrap();
        for e in std::fs::read_dir(&cache).unwrap().flatten() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    vec![
        until("the prompt", prompt),
        act("the history folder cannot be written", || lock(0o500)),
        act("output over the memory budget", || {
            type_text("head -c 1500000 /dev/urandom | od -vAn -tx1; echo done-1\n")
        }),
        Step::Until(
            "the disk message".into(),
            Box::new(|| banner().is_some_and(|b| b.contains("can't be written to disk"))),
            Duration::from_secs(40),
        ),
        act("the folder fixed, and a retry from another client", || {
            lock(0o700);
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            c.send(&ferma_proto::Msg::RetryDisk).unwrap();
        }),
        until("the message gone here too", || banner().is_none()),
    ]
}

fn a_retry_takes_the_message_down_in_a_window_without_the_tab() -> Vec<Step> {
    // Review round 9: a window that showed the disk message and then gave its tab away kept
    // the message after the retry.
    use std::os::unix::fs::PermissionsExt;
    fn lock(mode: u32) {
        let cache = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches/Ferma/history");
        std::fs::create_dir_all(&cache).unwrap();
        for e in std::fs::read_dir(&cache).unwrap().flatten() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let banners = || app::seen().iter().filter(|w| w.shown).map(|w| w.banner.clone()).collect::<Vec<_>>();
    vec![
        until("the prompt", prompt),
        act("a second tab", || press("cmd+t")),
        until("two tabs", || tabs().len() == 2),
        act("the history folder cannot be written", || lock(0o500)),
        act("output over the memory budget", || {
            type_text("head -c 1500000 /dev/urandom | od -vAn -tx1; echo done-1\n")
        }),
        Step::Until(
            "the disk message".into(),
            Box::new(|| banner().is_some_and(|b| b.contains("can't be written to disk"))),
            Duration::from_secs(40),
        ),
        act("the tab moved to a new window", || app::later(|a| a.move_tab_to_new_window())),
        until("two windows", || shown().len() == 2),
        act("the folder fixed, and a retry", || {
            lock(0o700);
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            c.send(&ferma_proto::Msg::RetryDisk).unwrap();
        }),
        until("no window keeps a message", move || banners().iter().all(Option::is_none)),
    ]
}

fn the_overview_samples_only_while_open() -> Vec<Step> {
    // FR-TAB-12: the list of tabs has the CPU and memory of every session's processes; the
    // numbers come again every 2 s; Enter goes to the session; ⌫ in an empty field goes back to
    // the commands it was opened from; a closed list samples nothing. The words of the Session
    // Overview it was once still find it.
    let overview = || shown().first().and_then(|w| w.overview.clone());
    let palette = || shown().first().and_then(|w| w.palette.clone());
    let samples = || shown().first().map_or(0, |w| w.overview_samples);
    let open = || {
        app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later(|a| a.insert_text("session overview"));
        app::later(|a| a.command("insertNewline:"));
    };
    // Of the busy tab's row (`TabItem::told`).
    let cpu = |row: &str| -> Option<u32> { row.split(" | ").nth(5)?.strip_suffix('%')?.parse().ok() };
    let measured = |row: &String| row.contains(" MB") || row.contains(" KB");
    let first = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let (f1, f2) = (first.clone(), first.clone());
    let count = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let (c1, c2, c3, c4) = (count.clone(), count.clone(), count.clone(), count.clone());
    let (c5, c6, c7) = (count.clone(), count.clone(), count.clone());
    let (c8, c9, c10, c11) = (count.clone(), count.clone(), count.clone(), count.clone());
    // A hidden window too.
    let all_samples = || app::seen().first().map_or(0, |w| w.overview_samples);
    vec![
        until("the prompt", prompt),
        act("a busy loop and a sleep in the first tab", || type_text("(while :; do :; done) & sleep 300 &\n")),
        pause(300),
        act("a second tab", move || {
            f1.set(tabs()[0]);
            app::later(|a| a.perform(ferma_config::KeyAction::NewTab));
        }),
        until("two tabs, the second in front", move || tabs().len() == 2 && active() == tabs()[1]),
        act("the list of tabs", open),
        until("both sessions, with their memory", move || {
            overview().is_some_and(|rows| rows.len() == 2 && rows.iter().all(measured))
        }),
        until("a second sample: the loop takes a core", move || {
            overview().is_some_and(|rows| cpu(&rows[0]).is_some_and(|c| c >= 50))
        }),
        act("count the samples while open", move || c8.set(samples())),
        pause(4500),
        check("one sample every 2 s: one chain", move || (2..=3).contains(&(samples() - c9.get()))),
        act("Enter on it", || app::later(|a| a.command("insertNewline:"))),
        until("the first tab in front, the overview gone", move || active() == f2.get() && palette().is_none()),
        act("count the samples", move || c3.set(samples())),
        pause(4500),
        check("no sample once it went to the session", move || samples() == c4.get()),
        act("the list again", open),
        until("open", move || overview().is_some()),
        // A covered window samples nothing, its overview still open (it keeps the keyboard);
        // seen again, it samples again.
        act("the window covered", || ferma_app::platform::testing::cover(wid())),
        until("not seen", || !shown()[0].on_screen),
        pause(300),
        act("count the samples", move || c5.set(samples())),
        pause(4500),
        check("no sample while covered", move || overview().is_some() && samples() == c6.get()),
        act("the cover gone", ferma_app::platform::testing::close_other_window),
        until("samples again", move || samples() > c7.get()),
        act("⌫ in the empty field", || app::later(|a| a.command("deleteBackward:"))),
        until("the commands again", move || {
            overview().is_none() && palette().is_some_and(|(_, _, rows)| rows.contains(&"Rename Tab".to_string()))
        }),
        act("Esc", move || {
            app::later(|a| a.command("cancelOperation:"));
        }),
        until("closed", move || palette().is_none()),
        act("count the samples", move || c1.set(samples())),
        pause(4500),
        check("no sample once closed", move || samples() == c2.get()),
        // Hidden, the window loses the keyboard, and the overview closes with it (FR-WIN-7).
        act("the list once more", open),
        until("open once more", move || overview().is_some()),
        act("the window hidden", || app::later(|a| a.hide_window())),
        until("the overview gone", move || shown().is_empty() && app::seen()[0].overview.is_none()),
        pause(300),
        act("count the samples", move || c10.set(all_samples())),
        pause(4500),
        check("no sample while hidden", move || all_samples() == c11.get()),
        act("the window shown", || app::later(|a| a.show_window())),
        until("on the screen", || shown().first().is_some_and(|w| w.on_screen)),
        check("and the overview does not come back", move || overview().is_none()),
        // It is the list of Cmd+P: the same keys close it.
        act("the list, then Cmd+P", open),
        until("the list with its numbers", move || overview().is_some_and(|rows| rows.iter().all(measured))),
        act("Cmd+P", || app::later(|a| a.perform(ferma_config::KeyAction::QuickOpen))),
        until("closed again", move || palette().is_none()),
        // The sessions of a hidden window are in the list too.
        act("a third tab", || app::later(|a| a.new_tab())),
        until("three tabs", || tabs().len() == 3),
        act("into a window of its own", || app::later(|a| a.move_tab_to_new_window())),
        until("two windows, each with its tabs", two_windows_with_tabs),
        act("that window hidden", || {
            let w = shown().iter().find(|w| w.tabs.len() == 1).map(|w| w.wid).unwrap();
            app::with_window(w, |a| a.hide_window());
        }),
        until("one shown", || shown().len() == 1),
        act("the list in the shown one", || {
            let w = wid();
            app::later_window(w, |a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later_window(w, |a| a.insert_text("session overview"));
            app::later_window(w, |a| a.command("insertNewline:"));
        }),
        until("all three sessions", move || overview().is_some_and(|rows| rows.len() == 3)),
        act("Esc", || {
            let w = wid();
            app::later_window(w, |a| a.command("cancelOperation:"));
        }),
        act("the loop ends", || type_text("kill %1 %2\n")),
    ]
}

fn a_tab_kept_in_background_comes_back() -> Vec<Step> {
    // FR-TAB-10: Keep Tab in Background takes the tab in front out of the window; the session
    // runs on in a hidden window; Go to Tab… marks it and Enter brings it into this window. With
    // the last tab the window closes and Ferma (the Dock icon) brings back the background tabs.
    let kept = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let (k1, k2, k3, k4) = (kept.clone(), kept.clone(), kept.clone(), kept.clone());
    let keep = || {
        let w = wid();
        app::later_window(w, |a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later_window(w, |a| a.insert_text("keep tab in background"));
        app::later_window(w, |a| a.command("insertNewline:"));
    };
    let hidden_with = |id: u32| app::seen().iter().any(|w| !w.shown && w.tabs.contains(&id));
    vec![
        until("the prompt", prompt),
        act("a second tab", || app::later(|a| a.new_tab())),
        until("two tabs", || tabs().len() == 2),
        act("Keep Tab in Background", move || {
            k1.set(active());
            keep();
        }),
        until("one tab here, the other in a hidden window", move || {
            tabs().len() == 1 && !tabs().contains(&k2.get()) && hidden_with(k2.get()) && shown().len() == 1
        }),
        until("the chip says so", || chip().is_some_and(|c| c.0.contains("1 in background"))),
        act("Go to Tab…", || app::later(|a| a.perform(ferma_config::KeyAction::QuickOpen))),
        until("it is marked", || {
            shown().first().and_then(|w| w.palette_lines.clone()).is_some_and(|rows| {
                rows.len() == 2 && rows[1].contains("in background") && !rows[0].contains("in background")
            })
        }),
        act("↓, Enter", || {
            app::later(|a| a.command("moveDown:"));
            app::later(|a| a.command("insertNewline:"));
        }),
        until("back in this window, in front, no hidden window shown", move || {
            tabs().len() == 2 && active() == k3.get() && shown().len() == 1 && !hidden_with(k3.get())
        }),
        act("Keep Tab in Background, twice: the last tab too", keep),
        until("one tab", || tabs().len() == 1),
        act("the last one", keep),
        until("no window shown, both sessions hidden", move || {
            shown().is_empty() && app::seen().iter().any(|w| !w.shown && w.tabs.len() == 2)
        }),
        act("the Dock icon", app::show_ferma),
        until("the window with both", move || shown().len() == 1 && tabs().len() == 2 && tabs().contains(&k4.get())),
    ]
}

fn new_tab_in_folder_opens_a_tab_the_agent_and_a_window() -> Vec<Step> {
    // FR-WIN-7: New Tab in Folder… lists the folders of the open tabs; Enter opens a tab there,
    // Cmd+Enter the agent, Option+Enter a window; Choose in Finder… is a sheet, Cancel opens
    // nothing.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap())
    }
    let folders = || {
        app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later(|a| a.insert_text("new tab in folder"));
        app::later(|a| a.command("insertNewline:"));
    };
    let lines = || shown().first().and_then(|w| w.palette_lines.clone()).unwrap_or_default();
    let here = |w: &app::Seen| w.line.as_ref().is_some_and(|l| l.0.contains("proj a"));
    vec![
        until("the prompt", prompt),
        act("a folder, the agent's script, cd into it", || {
            std::fs::create_dir_all(home().join("proj a")).unwrap();
            let agent = home().join("agent.sh");
            std::fs::write(&agent, "#!/bin/sh\necho \"agent in $PWD\"\nsleep 30\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
            type_text("cd ~/'proj a'\n");
        }),
        until("the tab is there", move || shown().first().is_some_and(here)),
        act("New Tab in Folder…", folders),
        until("its folder, with one tab", move || lines().iter().any(|l| l.starts_with("~/proj a | 1 tab"))),
        check("home and Choose in Finder…", move || {
            let l = lines();
            l.iter().any(|r| r.starts_with("~ | Home Folder")) && l.iter().any(|r| r.starts_with("Choose in Finder…"))
        }),
        // Review: Cmd+/ from the folders lost the commands.
        act("Cmd+/ from the folders", || app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette))),
        until("the commands, not the folders", move || {
            shown().first().and_then(|w| w.palette.clone()).is_some_and(|(_, _, rows)| {
                rows.contains(&"Rename Tab".to_string()) && !rows.contains(&"Choose in Finder…".to_string())
            })
        }),
        // From here the tab in front is elsewhere: what opens in the folder opens there because
        // it was chosen.
        act("Esc, a new tab at home", || {
            app::later(|a| a.command("cancelOperation:"));
            app::later(|a| a.new_tab());
        }),
        until("the tab at home", move || {
            tabs().len() == 2 && shown().first().is_some_and(|w| w.line.as_ref().is_some_and(|l| l.0.trim() == "~"))
        }),
        act("New Tab in Folder… again", folders),
        until("the folders again, from the tab at home", move || {
            lines().iter().any(|l| l.starts_with("~/proj a | 1 tab"))
        }),
        act("Enter on it", || {
            app::later(|a| a.insert_text("proj a"));
        }),
        until("typed: enter", move || shown().first().and_then(|w| w.palette.clone()).is_some_and(|p| p.0 == "proj a")),
        act("enter", || press("enter")),
        until("a third tab, in that folder", move || {
            tabs().len() == 3 && active() == tabs()[2] && shown().first().is_some_and(here)
        }),
        act("a new tab at home again", || app::later(|a| a.new_tab())),
        until("at home", move || {
            tabs().len() == 4 && shown().first().is_some_and(|w| w.line.as_ref().is_some_and(|l| l.0.trim() == "~"))
        }),
        act("again, Cmd+Enter", folders),
        until("the folders", move || lines().iter().any(|l| l.starts_with("~/proj a | "))),
        act("Cmd+Enter", || {
            app::later(|a| a.insert_text("proj a"));
        }),
        until("typed: cmd+enter", move || {
            shown().first().and_then(|w| w.palette.clone()).is_some_and(|p| p.0 == "proj a")
        }),
        act("cmd+enter", || press("cmd+enter")),
        until("the agent, in that folder", || {
            tabs().len() == 5 && screen().iter().any(|l| l.starts_with("agent in ") && l.ends_with("/proj a"))
        }),
        act("again, Option+Enter", folders),
        until("the folders again", move || lines().iter().any(|l| l.starts_with("~/proj a | "))),
        act("Option+Enter", || {
            app::later(|a| a.insert_text("proj a"));
        }),
        until("typed: alt+enter", move || {
            shown().first().and_then(|w| w.palette.clone()).is_some_and(|p| p.0 == "proj a")
        }),
        act("alt+enter", || press("alt+enter")),
        until("a new window, its tab in that folder", move || {
            shown().len() == 2 && shown().iter().any(|w| w.tabs.len() == 1 && here(w))
        }),
        act("Choose in Finder…", move || {
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later(|a| a.insert_text("new tab in folder"));
            app::later(|a| a.command("insertNewline:"));
            app::later(|a| a.insert_text("choose in finder"));
            app::later(|a| a.command("insertNewline:"));
        }),
        until("a sheet", || app::seen().iter().any(|w| w.sheet)),
        act("Cancel", || {
            let w = app::seen().iter().find(|w| w.sheet).map(|w| w.wid).unwrap();
            ferma_app::platform::testing::answer_sheet(w, false);
        }),
        until("no sheet", || !app::seen().iter().any(|w| w.sheet)),
        pause(500),
        check("nothing opened", || shown().len() == 2 && shown().iter().map(|w| w.tabs.len()).sum::<usize>() == 6),
    ]
}

fn the_last_output_goes_to_the_clipboard() -> Vec<Step> {
    // FR-HIS-8: ⇧⌘C (through the menu) puts the output of the last command that ended on the
    // clipboard, from its OSC 133;C to its D; without marks, a message and the clipboard as
    // it was.
    vec![
        until("the prompt", prompt),
        act("a command with its marks", || {
            type_text(concat!(
                "printf '\\033]133;A\\007'; echo; printf '\\033]133;C\\007'; ",
                "printf 'one\\ntwo   \\nthree\\n'; printf '\\033]133;D;0\\007'\n"
            ));
        }),
        until("it ran", || screen().iter().any(|l| l == "three")),
        pause(300),
        act("⇧⌘C", || press("cmd+shift+c")),
        until("its output on the clipboard", || clipboard().as_deref() == Some("one\ntwo\nthree")),
        until("it says so", || banner().is_some_and(|b| b.contains("3 lines"))),
        act("a new tab without marks, a known clipboard", || {
            set_clipboard("kept");
            app::later(|a| a.new_tab());
        }),
        until("two tabs", || tabs().len() == 2),
        until("its prompt", prompt),
        act("⇧⌘C there", || press("cmd+shift+c")),
        until("why not", || banner().is_some_and(|b| b.contains("Nothing copied"))),
        check("the clipboard as it was", || clipboard().as_deref() == Some("kept")),
    ]
}

fn the_first_start_says_where_things_are() -> Vec<Step> {
    // FR-WIN-9: once, the card of the first start: the shortcuts (as [keys] has them: the
    // unit test `the_first_start_names_the_shortcuts_as_they_are`), Commands… opens the
    // palette; a second window shows none.
    let buttons = || {
        shown().first().map(|w| w.banner_buttons.iter().map(|b| b.0.clone()).collect::<Vec<_>>()).unwrap_or_default()
    };
    vec![
        until("the prompt", prompt),
        until("the card", || banner().is_some_and(|b| b.contains("Welcome to Ferma"))),
        check("its shortcuts", || {
            banner()
                .is_some_and(|b| b.contains("⌘T new tab") && b.contains("⌘/ all commands") && b.contains("⌘, settings"))
        }),
        until("its buttons, and its ×", move || buttons() == ["Commands…", "Install Agent Hooks…", "×"]),
        pause(1500),
        check("it stays", || banner().is_some_and(|b| b.contains("Welcome to Ferma"))),
        // Review: a message read once goes in front of it, and it comes back after.
        act("a message read once", || {
            app::with_window(wid(), |a| a.say(ferma_app::draw::Banner::text("Copied: 3 lines.")));
        }),
        until("the message in front", || banner().is_some_and(|b| b.contains("Copied"))),
        until("the card back after it", || banner().is_some_and(|b| b.contains("Welcome to Ferma"))),
        act("Commands…", || app::later(|a| a.banner_action(ferma_app::draw::BannerAction::Commands))),
        until("the palette, the card gone", || {
            shown().first().is_some_and(|w| w.palette.is_some()) && !banner().is_some_and(|b| b.contains("Welcome"))
        }),
        act("Esc, a second window", || {
            app::later(|a| a.command("cancelOperation:"));
            ferma_app::platform::app::open_new_window(0);
        }),
        until("two windows", || shown().len() == 2),
        pause(800),
        check("no card again", || {
            app::seen().iter().all(|w| !w.banner.as_deref().is_some_and(|b| b.contains("Welcome")))
        }),
    ]
}

fn ferma_opens_where_finder_says() -> Vec<Step> {
    // FR-WIN-8: the services of Finder's context menu and a folder dropped on the Dock icon: a
    // tab in that folder (a file: its folder) in the window in front, a window for the window
    // service.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap())
    }
    let line_is = |name: &'static str| {
        move || shown().first().is_some_and(|w| w.line.as_ref().is_some_and(|l| l.0.ends_with(name)))
    };
    vec![
        until("the prompt", prompt),
        act("a folder with a file", || {
            std::fs::create_dir_all(home().join("from finder")).unwrap();
            std::fs::create_dir_all(home().join("dropped")).unwrap();
            std::fs::write(home().join("from finder/notes.txt"), "x").unwrap();
            // Packages, as Finder shows them: an app and a project without Contents/.
            std::fs::create_dir_all(home().join("from finder/Tool.app/Contents")).unwrap();
            std::fs::create_dir_all(home().join("from finder/My.rtfd")).unwrap();
        }),
        act("New Ferma Tab Here on the folder", || {
            assert!(ferma_app::platform::testing::finder_service("newTabHere", &home().join("from finder")));
        }),
        until("a tab there", move || tabs().len() == 2 && active() == tabs()[1] && line_is("from finder")()),
        // A file: its folder. From another tab first, so that the line shows the new one's.
        act("Cmd+1, then New Ferma Tab Here on a file in it", || {
            app::later(|a| a.select_tab_number(1));
            assert!(ferma_app::platform::testing::finder_service("newTabHere", &home().join("from finder/notes.txt")));
        }),
        until("a tab in its folder, in front", move || {
            tabs().len() == 3 && active() == tabs()[2] && line_is("from finder")()
        }),
        // Review: a package is a file: its folder, not the inside.
        act("New Ferma Tab Here on a package", || {
            assert!(ferma_app::platform::testing::finder_service("newTabHere", &home().join("from finder/My.rtfd")));
        }),
        until("a tab in its folder, not in it", move || {
            tabs().len() == 4 && active() == tabs()[3] && line_is("from finder")()
        }),
        act("a folder dropped on the Dock icon", || {
            assert!(ferma_app::platform::testing::open_with_ferma(&home().join("dropped")));
        }),
        until("a tab there too", move || tabs().len() == 5 && line_is("dropped")()),
        act("New Ferma Window Here", || {
            assert!(ferma_app::platform::testing::finder_service("newWindowHere", &home().join("dropped")));
        }),
        until("a window there", || {
            shown().len() == 2
                && shown()
                    .iter()
                    .any(|w| w.tabs.len() == 1 && w.line.as_ref().is_some_and(|l| l.0.ends_with("dropped")))
        }),
        // Review: the tab goes to the window in front on the screen, not to the newest.
        act("the first window in front again", || ferma_app::platform::testing::order_front(0)),
        pause(300),
        act("New Ferma Tab Here", || {
            assert!(ferma_app::platform::testing::finder_service("newTabHere", &home().join("dropped")));
        }),
        until("into the first window", || {
            app::seen().iter().find(|w| w.wid == 0).is_some_and(|w| w.tabs.len() == 6)
                && app::seen().iter().any(|w| w.wid != 0 && w.tabs.len() == 1)
        }),
    ]
}

fn a_closed_tab_comes_back() -> Vec<Step> {
    // FR-TAB-3: ⇧⌘T (through the menu) brings back the tab Cmd+W closed, in its place, in
    // front; with nothing left to bring back, a message says so.
    let closed = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let (c1, c2) = (closed.clone(), closed.clone());
    vec![
        until("the prompt", prompt),
        act("two more tabs, the second in front", || {
            app::later(|a| a.new_tab());
            app::later(|a| a.new_tab());
        }),
        until("three tabs", || tabs().len() == 3),
        act("the second tab", || app::later(|a| a.select_tab_number(2))),
        until("it is in front", || tabs().len() == 3 && active() == tabs()[1]),
        act("Cmd+W", || app::later(|a| a.perform(ferma_config::KeyAction::CloseTab))),
        until("two tabs", move || {
            c1.set(tabs().len() as u32);
            tabs().len() == 2
        }),
        act("⇧⌘T", || press("cmd+shift+t")),
        until("three again, the new one second and in front", move || {
            let t = tabs();
            t.len() == 3 && active() == t[1] && c2.get() == 2
        }),
        act("⇧⌘T again", || press("cmd+shift+t")),
        until("nothing more to bring back", || banner().is_some_and(|b| b.contains("No closed tab"))),
        check("still three", || tabs().len() == 3),
    ]
}

fn other_tabs_close_after_a_question() -> Vec<Step> {
    // FR-TAB-3: Close Other Tabs asks once when work runs in them; Cancel closes nothing,
    // Close Tabs closes every other tab of this window and keeps the one in front.
    let close_others = || {
        app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later(|a| a.insert_text("close other tabs"));
        app::later(|a| a.command("insertNewline:"));
    };
    let kept = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let (k1, k2) = (kept.clone(), kept.clone());
    vec![
        until("the prompt", prompt),
        act("work in the first tab", || type_text(&format!("{WORK_RUNS}\n"))),
        until("it runs", work_runs),
        act("two more tabs", || {
            app::later(|a| a.new_tab());
            app::later(|a| a.new_tab());
        }),
        until("three tabs", || tabs().len() == 3),
        act("Close Other Tabs", move || {
            k1.set(active());
            close_others();
        }),
        until("the question", modal_open),
        act("Cancel", || answer_modal(false)),
        until("no question", || !modal_open()),
        pause(500),
        check("nothing closed", || tabs().len() == 3),
        act("again", close_others),
        until("the question again", modal_open),
        act("Close Tabs", || answer_modal(true)),
        until("only the tab in front", move || tabs() == [k2.get()] && active() == k2.get()),
    ]
}

fn an_ended_command_runs_again() -> Vec<Step> {
    // FR-SES-5: Restart Tab Command is there for an ended tab only, and runs its command again
    // in the tab's place.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap())
    }
    let palette = |q: &'static str| {
        move || {
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later(move |a| a.insert_text(q));
        }
    };
    let rows = || shown().first().and_then(|w| w.palette.clone()).map(|p| p.2).unwrap_or_default();
    let ran = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let (r1, r2) = (ran.clone(), ran.clone());
    vec![
        until("the prompt", prompt),
        act("the agent: a script that ends with 3", || {
            let agent = home().join("agent.sh");
            std::fs::write(&agent, "#!/bin/sh\necho \"agent ran in $PWD\"\nexit 3\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later(|a| a.insert_text("new claude code tab here"));
            app::later(|a| a.command("insertNewline:"));
        }),
        until("it ran and ended", || tabs().len() == 2 && screen().iter().any(|l| l.starts_with("agent ran in "))),
        pause(500),
        act("the palette on it", palette("restart tab")),
        until("Restart Tab Command is there", move || rows().contains(&"Restart Tab Command".to_string())),
        act("Enter", move || {
            r1.set(active());
            app::later(|a| a.command("insertNewline:"));
        }),
        until("a new session in its place, the command again", move || {
            tabs().len() == 2
                && active() != r2.get()
                && tabs()[1] == active()
                && screen().iter().any(|l| l.starts_with("agent ran in "))
        }),
        act("the shell's tab (Cmd+1)", || app::later(|a| a.select_tab_number(1))),
        until("the shell in front", || active() == tabs()[0]),
        act("the palette there", palette("restart tab")),
        pause(400),
        check("no restart for a tab that runs", move || !rows().contains(&"Restart Tab Command".to_string())),
    ]
}

fn a_conversation_cut_short_goes_on_from_the_palette() -> Vec<Step> {
    // FR-AG-11: the agent was killed and its conversation is whole. The menu of the tab is built
    // from the same flag (`tab_menu`).
    const TALK: &str = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";
    let rows = || shown().first().and_then(|w| w.palette.clone()).map(|p| p.2).unwrap_or_default();
    let palette = || {
        app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later(|a| a.insert_text("continue"));
    };
    let has = move || rows().contains(&"Continue Conversation".to_string());
    vec![
        until("the prompt", prompt),
        act("the palette", palette),
        pause(400),
        check("nothing to go on with", move || !has()),
        act("Esc", || app::later(|a| a.command("cancelOperation:"))),
        act("the agent's hook names its conversation", || {
            let mut c = ferma_client::Conn::connect(&ferma_client::socket_path()).unwrap();
            c.hello(ferma_proto::ClientKind::Ctl).unwrap();
            let m =
                ferma_proto::Msg::Conversation { session: tabs()[0], agent: "claude", id: TALK, pid: 0, started: 0 };
            c.send(&m).unwrap();
            assert!(matches!(c.recv().unwrap(), ferma_proto::Msg::Done));
        }),
        pause(400),
        act("the palette again", palette),
        until("Continue Conversation", has),
        act("Enter", || app::later(|a| a.command("insertNewline:"))),
        until("the command is on the line", || {
            screen().iter().any(|l| l.replace(' ', "").ends_with(&format!("claude--resume{TALK}")))
        }),
        pause(500),
        check("and not run", || !screen().iter().any(|l| l.contains("not found") || l.contains("No conversation"))),
    ]
}

fn the_history_goes_into_a_file() -> Vec<Step> {
    // FR-HIS-7: Save History to File… opens a save sheet; Save writes the whole history of the
    // tab as text, the screen last; a message says how many lines went where.
    // The sheet's own name ("<title> history.txt") in the scenario's folder.
    fn file() -> PathBuf {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        std::fs::read_dir(&home)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.to_string_lossy().ends_with(" history.txt"))
            .unwrap_or_else(|| home.join("none"))
    }
    vec![
        until("the prompt", prompt),
        act("5000 lines", || type_text("seq 1 5000; echo done-$((40+2))\n")),
        until("they ran", || screen().iter().any(|l| l == "done-42")),
        act("Save History to File…", || {
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later(|a| a.insert_text("save history"));
            app::later(|a| a.command("insertNewline:"));
        }),
        until("the save sheet", || app::seen().first().is_some_and(|w| w.sheet)),
        until("Save, once it shows the scenario's folder", || ferma_app::platform::testing::save_sheet(wid())),
        until("it says so", || banner().is_some_and(|b| b.contains("History saved") && b.contains(" history.txt"))),
        check("every line, in order, the screen last", || {
            let text = std::fs::read_to_string(file()).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let at = lines.iter().position(|l| *l == "1").unwrap_or(usize::MAX);
            at != usize::MAX
                && lines[at..at + 5000].iter().enumerate().all(|(i, l)| *l == (i + 1).to_string())
                && lines.contains(&"done-42")
                && !text.contains('\x1b')
        }),
        check("the user's only", || {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(file()).is_ok_and(|m| m.permissions().mode() & 0o777 == 0o600)
        }),
    ]
}

fn agent_hooks_go_in_after_a_yes() -> Vec<Step> {
    // FR-AG-3: Install Agent Hooks… shows what it adds on a sheet; Cancel writes nothing,
    // Install adds Ferma's hooks and leaves the user's own; a second time says they are there.
    // FR-AG-13, review: the user's own status line stays, and the sheet and the banner say that
    // the agent's model, context and limits need it gone.
    fn settings() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude/settings.json")
    }
    fn text() -> String {
        std::fs::read_to_string(settings()).unwrap_or_default()
    }
    let palette = || {
        app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later(|a| a.insert_text("install agent hooks"));
        app::later(|a| a.command("insertNewline:"));
    };
    let sheet = || app::seen().first().is_some_and(|w| w.sheet);
    vec![
        until("the prompt", prompt),
        act("the user's own settings", || {
            std::fs::create_dir_all(settings().parent().unwrap()).unwrap();
            std::fs::write(settings(), "{\"model\": \"opus\", \"statusLine\": {\"type\": \"command\", \"command\": \"my-line\"}, \"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"say done\"}]}]}}\n").unwrap();
        }),
        act("Install Agent Hooks…", palette),
        until("the sheet", sheet),
        check("it says the user's status line stays, and what for", || {
            let text = front().hooks_sheet;
            text.contains("Your own status line stays")
                && text.contains("model, context and limits")
                && !text.contains("statusLine:")
        }),
        act("Cancel", || {
            ferma_app::platform::testing::answer_sheet(wid(), false);
        }),
        pause(600),
        check("nothing written", || !text().contains("fermactl")),
        act("again, and Install", palette),
        until("the sheet again", sheet),
        act("Install", || {
            ferma_app::platform::testing::answer_sheet(wid(), true);
        }),
        until("Ferma's hooks in the file", || text().contains("|| exec fermactl status waiting --hook\"")),
        check("the user's own stay", || {
            text().contains("say done") && text().contains("\"model\": \"opus\"") && text().contains("\"my-line\"")
        }),
        until("it says so", || {
            banner().is_some_and(|b| b.contains("Agent hooks installed") && b.contains("your own status line stays"))
        }),
        act("a third time", palette),
        until("they are there already", || banner().is_some_and(|b| b.contains("already"))),
        check("no sheet for that", move || !sheet()),
    ]
}

fn a_new_line_under_a_title_sets_no_layer() -> Vec<Step> {
    // FR-AG-12, roadmap (cheaper hooks): a working agent changes the line under its title a few
    // times a second, in every tab of the bar. The bar set the layers of every tab and of itself
    // for each, a transaction each, about 1 ms of the window: now the tab's picture alone changes.
    thread_local! {
        static TAB: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static MARK: std::cell::Cell<(u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
    }
    fn hook(input: String) {
        use std::io::Write as _;
        let mut c = Command::new(std::env::var_os("FERMA_FERMACTL").unwrap())
            .args(["doing", "--hook"])
            .env("FERMA_SESSION", TAB.get().to_string())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        assert!(c.wait().unwrap().success());
    }
    fn start(id: &'static str, command: &'static str) -> impl Fn() {
        move || {
            hook(format!(
                r#"{{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"{id}","tool_input":{{"command":"{command}"}}}}"#
            ))
        }
    }
    fn line(want: &str) -> bool {
        front().bar_doing.first().is_some_and(|l| l == want)
    }
    let mark = || MARK.set((front().bar_layer_sets, front().bar_jobs, front().frames));
    vec![
        until("the prompt", prompt),
        act("the first tab", || TAB.set(active())),
        act("two more tabs", || press("cmd+t")),
        until("the second", || tabs().len() == 2),
        act("the third", || press("cmd+t")),
        until("three tabs, the agent's in the back", || tabs().len() == 3 && active() == tabs()[2]),
        pause(1500),
        act("what the bar has done so far", mark),
        act("a command starts", start("c1", "cargo build")),
        until("its line", || line("cargo build")),
        pause(300),
        check("no layer set, one picture, no frame", || {
            let (sets, jobs, frames) = MARK.get();
            let f = front();
            f.bar_layer_sets == sets && f.bar_jobs - jobs <= 2 && f.frames == frames
        }),
        act("and again", mark),
        act("another starts", start("c2", "cargo test")),
        until("its line", || line("cargo test")),
        pause(300),
        check("no layer set again", || front().bar_layer_sets == MARK.get().0),
        // The count is alive: a tab brought to the front sets the layers of two tabs.
        act("the agent's tab in front", || press("cmd+1")),
        until("in front", || active() == tabs()[0]),
        check("its layers set", || front().bar_layer_sets > MARK.get().0),
    ]
}

fn an_older_agent_gets_the_statuses_and_a_word_to_update() -> Vec<Step> {
    // FR-AG-12, review: a Claude Code older than 2.1.335 shows a dialog at each start for an event it
    // does not know: Install Agent Hooks… gives it the statuses only, says why, and takes out those
    // of what the agent is doing that it has; updated, it gets them.
    fn home(name: &str) -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap()).join(name)
    }
    fn text() -> String {
        std::fs::read_to_string(home(".claude/settings.json")).unwrap_or_default()
    }
    fn version(v: &'static str) -> impl Fn() {
        move || std::fs::write(home("claude-version"), format!("{v} (Claude Code)\n")).unwrap()
    }
    let palette = || {
        app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
        app::later(|a| a.insert_text("install agent hooks"));
        app::later(|a| a.command("insertNewline:"));
    };
    let sheet = || app::seen().first().is_some_and(|w| w.sheet);
    let install = || {
        ferma_app::platform::testing::answer_sheet(wid(), true);
    };
    vec![
        until("the prompt", prompt),
        act("Claude Code 2.1.334", version("2.1.334")),
        act("Install Agent Hooks…", palette),
        until("the sheet", sheet),
        act("Install", install),
        until("the statuses in the file", || text().contains("fermactl status waiting --hook")),
        check("none of what it is doing", || !text().contains("fermactl doing")),
        until("it says why", || {
            banner().is_some_and(|b| b.contains("needs Claude Code 2.1.335") && b.contains("2.1.334"))
        }),
        act("updated", version("2.1.353")),
        act("Install again", palette),
        until("the sheet again", sheet),
        act("Install", install),
        until("what it is doing in the file", || text().contains("fermactl doing --hook")),
        until("it says so", || banner().is_some_and(|b| b.contains("and what it is doing"))),
        act("an older one again", version("2.1.330")),
        act("Install once more", palette),
        until("the sheet of what goes out", sheet),
        act("Install", install),
        until("what it is doing taken out", || !text().contains("fermactl doing")),
        check("the statuses stay", || text().contains("fermactl status waiting --hook")),
    ]
}

fn a_muted_tab_flashes_without_a_sound() -> Vec<Step> {
    // FR-AG-10: Mute Tab from the palette; a BEL then lights the tab but plays no sound;
    // Unmute Tab brings the sound back. fermad keeps the flag.
    use std::sync::atomic::Ordering::Relaxed;
    fn muted() -> bool {
        let Ok(mut c) = ferma_client::Conn::connect(&ferma_client::socket_path()) else { return false };
        if c.hello(ferma_proto::ClientKind::Ctl).is_err() || c.send(&ferma_proto::Msg::List).is_err() {
            return false;
        }
        loop {
            match c.recv() {
                Ok(ferma_proto::Msg::Sessions(l)) => return l.sessions().flatten().any(|s| s.muted),
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }
    fn flashing() -> Vec<u32> {
        app::seen().first().map(|w| w.flashing.clone()).unwrap_or_default()
    }
    thread_local! {
        static BEEPS_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let palette = |q: &'static str| {
        move || {
            app::later(|a| a.perform(ferma_config::KeyAction::CommandPalette));
            app::later(move |a| a.insert_text(q));
            app::later(|a| a.command("insertNewline:"));
        }
    };
    vec![
        until("the prompt", prompt),
        act("Mute Tab from the palette", palette("mute tab")),
        until("fermad keeps it", muted),
        // Review: the bar drew again only when a title or a status changed.
        until("🔕 before the title in the bar", || {
            app::seen().first().is_some_and(|w| w.bar_titles.iter().any(|t| t.starts_with("🔕 ")))
        }),
        act("a BEL", || {
            BEEPS_AT.set(app::BEEPS.load(Relaxed));
            type_text("printf '\\a'\n");
        }),
        until("its tab is lit", || !flashing().is_empty()),
        pause(300),
        check("no sound", || app::BEEPS.load(Relaxed) == BEEPS_AT.get()),
        until("the light goes out", || flashing().is_empty()),
        act("Unmute Tab", palette("unmute tab")),
        until("unmuted", || !muted()),
        until("no 🔕 in the bar", || {
            app::seen().first().is_some_and(|w| w.bar_titles.iter().all(|t| !t.contains('🔕')))
        }),
        // A BEL every half second for two seconds: one of them comes after the sound's
        // one-second wait, however long the steps took.
        act("BEL again", || type_text("for i in 1 2 3 4; do printf '\\a'; sleep 0.5; done\n")),
        until("the sound again", || app::BEEPS.load(Relaxed) > BEEPS_AT.get()),
    ]
}

fn a_bell_flashes_its_tab() -> Vec<Step> {
    // FR-VT-12: a BEL lights its tab for a moment and plays the sound the settings ask for,
    // once a second at most; a window nobody sees draws nothing for it.
    use std::sync::atomic::Ordering::Relaxed;
    fn flashing() -> Vec<u32> {
        app::seen().first().map(|w| w.flashing.clone()).unwrap_or_default()
    }
    fn frames() -> u64 {
        app::seen().first().map_or(0, |w| w.frames)
    }
    fn beeps() -> usize {
        app::BEEPS.load(Relaxed)
    }
    thread_local! {
        static MARK: std::cell::Cell<(u64, usize)> = const { std::cell::Cell::new((0, 0)) };
        static PIPE: std::cell::RefCell<Option<std::fs::File>> = const { std::cell::RefCell::new(None) };
    }
    let pipe = || config_file().with_file_name("pipe");
    let mut steps = vec![
        until("the prompt", prompt),
        act("a BEL", || type_text("printf '\\a'\n")),
        until("its tab is lit", || flashing() == vec![active()]),
        check("and the sound asked for", || beeps() == 1),
        until("the light goes out", || flashing().is_empty()),
        pause(1100),
        act("ten BEL in a row", || {
            MARK.set((0, beeps()));
            type_text("for i in 1 2 3 4 5 6 7 8 9 10; do printf '\\a'; done\n");
        }),
        until("the tab is lit again", || !flashing().is_empty()),
        pause(400),
        check("one sound for all of them", || beeps() == MARK.get().1 + 1),
        until("the light goes out again", || flashing().is_empty()),
        // The next BEL may sound again.
        pause(1100),
        act("a program that waits, and a BEL after it", move || {
            assert!(Command::new("/usr/bin/mkfifo").arg(pipe()).status().unwrap().success());
            type_text(&format!("/bin/cat '{}'; printf '\\a'\n", pipe().display()));
        }),
        // A pipe opens for writing without waiting (O_NONBLOCK) only when somebody reads it: the
        // program runs. Closed before the shell had started it, the window did not ask.
        until("the program", move || {
            use std::os::unix::fs::OpenOptionsExt;
            let file = std::fs::OpenOptions::new().write(true).custom_flags(4).open(pipe());
            PIPE.set(file.ok());
            PIPE.with_borrow(Option::is_some)
        }),
        act("the window closed", || app::request_close(wid())),
        // FR-WIN-3: the program is work, so the window asks; the BEL comes to a window kept in
        // the background.
        until("the question", modal_open),
        act("Keep in Background", || answer_modal_button(1)),
        until("no window shown", || shown().is_empty()),
        act("note the frames, and the program ends", || {
            MARK.set((frames(), beeps()));
            PIPE.set(None);
        }),
    ];
    // Watched for two seconds: nothing lights up, not even for a moment.
    for _ in 0..18 {
        steps.push(pause(100));
        steps.push(check("nothing lit while nobody sees the window", || flashing().is_empty()));
    }
    steps.extend([
        check("the BEL drew no frame", || frames() == MARK.get().0),
        check("the sound still played", || beeps() == MARK.get().1 + 1),
        act("the window back", || {
            app::with(|a| a.show_window());
        }),
        until("shown again", || shown().len() == 1),
    ]);
    steps
}

fn cmd_click_opens_paths_and_urls() -> Vec<Step> {
    // FR-IN-10, FR-IN-11: with Cmd held a path or a URL under the pointer is underlined,
    // and Cmd+click opens it: a file in its default app, or, when that app would run it (a
    // .command file here, on any Mac), in the editor of the settings at its line and column;
    // the URL with `open`. Without Cmd nothing is underlined or opened.
    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").expect("HOME"))
    }
    let file = || std::fs::canonicalize(home().join("proj/src/run.command")).unwrap();
    let opened = || std::fs::read_to_string(home().join("opened.txt")).unwrap_or_default();
    let urls = || app::OPENED.lock().unwrap().iter().filter(|a| a[0] == "/usr/bin/open").count();
    let link = || shown().first().and_then(|w| w.link.clone());
    let line = "see src/run.command:12:5 and https://example.com/x_(y).";
    let at = move |word: &str| {
        let r = row_of(line).expect("the line on the screen");
        cell_px(line.find(word).unwrap(), r)
    };
    vec![
        act("a project and an editor that writes down what it got", move || {
            std::fs::create_dir_all(home().join("proj/src")).unwrap();
            std::fs::write(home().join("proj/src/run.command"), "echo hi\n").unwrap();
            let script = home().join("opened.sh");
            std::fs::write(&script, "#!/bin/sh\nprintf '%s|' \"$@\" > \"$HOME/opened.txt\"\n").unwrap();
            std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }),
        until("the prompt", prompt),
        act("print a path and a URL", move || type_text(&format!("cd proj && echo '{line}'\n"))),
        // The prompt after the output first: output that comes after a hover makes the window
        // look again, and Cmd is not held on the real keyboard, so the underline would go.
        until("the line and the prompt after it", move || prompt_below(line)),
        act("the pointer over the path without Cmd", move || {
            let (x, y) = at("run");
            hover(wid(), x, y);
        }),
        pause(200),
        check("nothing underlined", move || link().is_none()),
        act("the pointer over the path with Cmd", move || {
            let (x, y) = at("run");
            cmd_hover(wid(), x, y);
        }),
        until("the path underlined, place and all", move || {
            link().is_some_and(|(t, ((r0, c0), (r1, c1)))| {
                t == format!("{}:12:5", file().display()) && r0 == r1 && c1 - c0 + 1 == "src/run.command:12:5".len()
            })
        }),
        act("new output while the path is underlined", || type_text("echo next\n")),
        // New output makes the window look again; Cmd is not held on the real keyboard, so
        // nothing stays underlined over what the rows show next.
        until("the underline gone with it", move || link().is_none()),
        act("the pointer over the path with Cmd again", move || {
            let (x, y) = at("run");
            cmd_hover(wid(), x, y);
        }),
        until("underlined again", move || link().is_some()),
        act("Cmd let go", || modifiers(wid(), objc2_app_kit::NSEventModifierFlags::empty())),
        until("the underline gone", move || link().is_none()),
        act("Cmd+click on the path", move || {
            let (x, y) = at("src");
            cmd_click(wid(), x, y);
        }),
        until("the editor got the file, the line and the column", move || {
            opened() == format!("{}|12|5|", file().display())
        }),
        act("a click on the URL without Cmd", move || {
            let (x, y) = at("example");
            click(wid(), x, y, 1);
        }),
        pause(300),
        check("nothing opened", move || urls() == 0),
        act("Cmd+click on the URL", move || {
            let (x, y) = at("example");
            cmd_click(wid(), x, y);
        }),
        until("the URL opened without the dot after it", move || {
            app::OPENED.lock().unwrap().iter().any(|a| a == &["/usr/bin/open", "https://example.com/x_(y)"])
        }),
        act("a program that reads the mouse, and a path cut by the edge of the screen", || {
            let _ = std::fs::remove_file(home().join("opened.txt"));
            let pad = shown()[0].cols - 5;
            type_text(&format!("printf '\\033[?1000h%0{pad}d src/run.command:3\\n' 0\n"));
        }),
        until("the path on two rows, and the prompt after it", || prompt_below("run.command:3")),
        act("Cmd over the part on the second row", || {
            let r = screen().iter().position(|r| r.starts_with("run.command:3")).expect("the second row");
            let (x, y) = cell_px(1, r);
            cmd_hover(wid(), x, y);
        }),
        until("both rows underlined", move || {
            link().is_some_and(|(t, ((r0, c0), (r1, c1)))| {
                t == format!("{}:3", file().display()) && r1 == r0 + 1 && c0 == shown()[0].cols - 4 && c1 == 12
            })
        }),
        act("Cmd+click there", || {
            let r = screen().iter().position(|r| r.starts_with("run.command:3")).unwrap();
            let (x, y) = cell_px(1, r);
            cmd_click(wid(), x, y);
        }),
        until("the editor got it, though the program reads the mouse", move || {
            opened() == format!("{}|3|1|", file().display())
        }),
        act("mouse reports off", || type_text("printf '\\033[?1000l'\n")),
        act("a text file without a place in it", || {
            std::fs::write(home().join("proj/notes.txt"), "notes\n").unwrap();
            type_text("echo 'read notes.txt'\n");
        }),
        until("its line", || row_of("read notes.txt").is_some()),
        act("Cmd+click on it", || {
            let r = row_of("read notes.txt").unwrap();
            let (x, y) = cell_px(6, r);
            cmd_click(wid(), x, y);
        }),
        until("its default app opens it", || {
            let notes = std::fs::canonicalize(home().join("proj/notes.txt")).unwrap();
            app::OPENED.lock().unwrap().iter().any(|a| {
                a.len() == 4
                    && a[0] == "/usr/bin/open"
                    && a[1] == "-a"
                    && a[2].ends_with(".app")
                    && a[3] == notes.to_string_lossy()
            })
        }),
    ]
}

// ---- the runner ----

fn main() {
    if let Ok(name) = std::env::var("FERMA_APPKIT_SCENARIO") {
        let s = all().find(|s| s.name == name).expect("a known scenario");
        let (_mtm, app) = start::launch();
        drive((s.steps)());
        app.run();
        return;
    }
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
    let chosen: Vec<&Scenario> =
        all().filter(|s| filter.is_empty() || filter.iter().any(|f| s.name.contains(f.as_str()))).collect();
    println!("\nrunning {} AppKit scenarios", chosen.len());
    let daemon = fermad();
    let mut failed = Vec::new();
    clean_up_interrupted_runs();
    for (i, s) in chosen.iter().enumerate() {
        let started = Instant::now();
        // Scenarios copy and paste: the user's pasteboard, all of it, comes back after each
        // one, whatever became of it (a failure, a hang killed after 60 s).
        let pasteboard = SavedPasteboard::save();
        let (ok, log) = run_one(s, i, &daemon);
        pasteboard.restore();
        println!("test {} ... {} ({:.1} s)", s.name, if ok { "ok" } else { "FAILED" }, started.elapsed().as_secs_f32());
        if !ok {
            println!("{log}");
            failed.push(s.name);
        }
    }
    println!("\nAppKit result: {} passed; {} failed", chosen.len() - failed.len(), failed.len());
    if !failed.is_empty() {
        std::process::exit(1);
    }
}

const DIR_PREFIX: &str = "ferma-appkit-";

/// A run stopped with Ctrl+C leaves its scenario's fermad and folder: the next run ends
/// fermad of every folder whose run is gone and removes the folder.
fn clean_up_interrupted_runs() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix(DIR_PREFIX).and_then(|r| r.split('-').next()) else { continue };
        let alive =
            Command::new("/bin/kill").args(["-0", pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        if !alive {
            shutdown(&e.path().join("fermad.sock"));
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn run_one(s: &Scenario, i: usize, daemon: &Path) -> (bool, String) {
    let dir = std::env::temp_dir().join(format!("{DIR_PREFIX}{}-{i}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.toml");
    std::fs::write(&config, format!("{}{BASE}", s.config)).unwrap();
    let socket = dir.join("fermad.sock");
    // FR-UPD-1: ferma-update stands in as a script that answers as $HOME/updater-mode says
    // (newer, broken; anything else: no newer release) and notes every call.
    let updater = dir.join("ferma-update");
    std::fs::write(&updater, FAKE_UPDATER).unwrap();
    std::fs::set_permissions(&updater, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let text = dir.join("text-window");
    std::fs::write(&text, TEXT_WINDOW).unwrap();
    std::fs::set_permissions(&text, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // FR-AG-12: the Claude Code Install asks: its version as $HOME/claude-version says (new by
    // default), not the one of the machine.
    let claude = dir.join("claude-agent");
    std::fs::write(&claude, "#!/bin/sh\ncat \"$HOME/claude-version\" 2>/dev/null || echo '2.1.353 (Claude Code)'\n")
        .unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .env("FERMA_UPDATER", &updater)
        .env("FERMA_TEXT", &text)
        .env("FERMA_TEXT_REAL", daemon.with_file_name("ferma-text"))
        .env("FERMA_APPKIT_SCENARIO", s.name)
        .env("FERMA_SOCKET", &socket)
        // Run from a tab of Ferma (an agent runs these tests), the scenario would be that tab:
        // fermactl speaks for no tab of another run.
        .env_remove("FERMA_RUN")
        .env_remove("FERMA_SESSION")
        .env("FERMA_CONFIG", &config)
        .env("FERMA_DAEMON", daemon)
        .env("FERMA_FERMACTL", daemon.with_file_name("fermactl"))
        .env("FERMA_CLAUDE", &claude)
        // fermad, its log, its history and the shells live in the scenario folder, not in
        // the user's home (~/.sh_history, ~/Library/Logs/Ferma).
        .env("HOME", &dir)
        // No real agent from a test: New Tab in Folder… with Cmd runs this script.
        .env("FERMA_TEST_AGENT", dir.join("agent.sh"))
        // Nor a file saved into the user's folders: a save sheet opens in the scenario's.
        .env("FERMA_TEST_SAVE_DIR", &dir)
        // FR-WIN-9: the card of the first start only where a scenario is about it.
        .envs((s.name == "the_first_start_says_where_things_are").then_some(("FERMA_TEST_WELCOME", "1")))
        .envs((s.name == "the_first_call_says_how_it_goes_away").then_some(("FERMA_TEST_QUICK_CARD", "1")))
        .envs((s.name == "a_pinned_tab_has_a_pin_and_asks").then_some(("FERMA_TEST_FIRST_PIN", "1")))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break Some(st);
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut log = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut log);
    }
    if status.is_none() {
        log.push_str("\n(no result in 60 s)");
    }
    shutdown(&socket);
    let _ = std::fs::remove_dir_all(&dir);
    (status.is_some_and(|s| s.success()), log)
}

/// fermad of the scenario ends with it, and is waited for: it writes into its folder to the last.
fn shutdown(socket: &Path) {
    if let Ok(mut c) = ferma_client::Conn::connect(socket)
        && c.hello(ferma_proto::ClientKind::Ctl).is_ok()
        && c.set_read_timeout(Some(Duration::from_secs(10))).is_ok()
        && c.send(&ferma_proto::Msg::Shutdown).is_ok()
    {
        while c.recv().is_ok() {}
    }
}

/// fermad next to the ferma binary of this build, built anew: `cargo test -p ferma-app` does
/// not build it, and an old one would test old code (or refuse the protocol).
fn fermad() -> PathBuf {
    let profile = Path::new(env!("CARGO_BIN_EXE_ferma")).parent().expect("target/<profile>");
    let target = profile.parent().expect("target folder");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let ok = Command::new(&cargo)
        .args(["build", "-q", "-p", "ferma-daemon", "--bin", "fermad", "--target-dir"])
        .arg(target)
        .status()
        .is_ok_and(|s| s.success())
        // FR-AG-3: Install Agent Hooks… asks fermactl.
        && Command::new(&cargo)
            .args(["build", "-q", "-p", "fermactl", "--bin", "fermactl", "--target-dir"])
            .arg(target)
            .status()
            .is_ok_and(|s| s.success())
        // FR-WIN-10: What's New opens the window for text.
        && Command::new(&cargo)
            .args(["build", "-q", "-p", "ferma-text", "--bin", "ferma-text", "--target-dir"])
            .arg(target)
            .status()
            .is_ok_and(|s| s.success());
    let daemon = profile.join("fermad");
    assert!(ok && daemon.exists(), "fermad is needed next to the test");
    daemon
}
