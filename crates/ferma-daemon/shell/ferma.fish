# Ferma shell integration for fish: OSC 133 marks (FR-HIS-8). Not added by itself (fish 4
# marks its prompts on its own); in ~/.config/fish/config.fish:
#   fermactl shell-integration fish | source
status is-interactive; or exit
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
