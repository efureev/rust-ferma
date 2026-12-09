# Ferma shell integration for fish: OSC 133 marks (FR-HIS-8). fish 4 marks prompts, commands
# and their ends by itself, so this is for fish 3, or for fish 4 with its marks turned off
# (no-mark-prompt); in ~/.config/fish/config.fish:
#   fermactl shell-integration fish | source
status is-interactive; or exit
# fish 4 marks by itself unless no-mark-prompt is set (status 1; 2: a fish 4 without the flag,
# which always marks). Ours too would mark every command twice.
if test (string replace -r '\..*' '' -- $version) -ge 4
    status test-feature mark-prompt
    if test $status -ne 1
        exit
    end
end
if set -q __ferma_marks
    exit
end
set -g __ferma_marks 1
function __ferma_prompt --on-event fish_prompt
    if set -q __ferma_ran
        printf '\e]133;D;%s\a' $__ferma_status
        set -e __ferma_ran
    end
    printf '\e]133;A\a'
end
function __ferma_preexec --on-event fish_preexec
    set -g __ferma_ran 1
    printf '\e]133;C\a'
end
function __ferma_postexec --on-event fish_postexec
    set -g __ferma_status $status
end
