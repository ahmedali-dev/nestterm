# NestTerm fish integration. Generated file; edits are overwritten.
# With a prompt of its own, the shell's prompt is shown in the command input.
set -g __nestterm_capture ''
set -l mode $NESTTERM_PROMPT
test -n "$mode"; or set mode shell
switch $mode
    case starship
        if set -q STARSHIP_SHELL
            set -g __nestterm_capture 1
        else if command -q starship
            set -l config_home $XDG_CONFIG_HOME
            test -n "$config_home"; or set config_home $HOME/.config
            if not set -q STARSHIP_CONFIG; and not test -f $config_home/starship.toml
                set -gx STARSHIP_CONFIG $NESTTERM_STARSHIP_PRESET
            end
            starship init fish | source
            set -g __nestterm_capture 1
        end
    case shell
        set -g __nestterm_capture 1
end

# Tell the terminal which functions and programs exist here.
set -g __nestterm_seen ''
function __nestterm_info
    set -l names (functions -n | string split ', ')
    set -l abbrs
    functions -q abbr; or builtin -q abbr; and set abbrs (abbr --show 2>/dev/null)
    set -l now "$PATH|$names|$abbrs"
    test "$now" = "$__nestterm_seen"; and return
    set -g __nestterm_seen "$now"
    set -l old (umask)
    umask 077
    begin
        printf 'P\t%s\n' (string join : -- $PATH)
        printf 'F\t%s\n' $names
        for dir in $fish_complete_path
            printf 'C\t%s\n' $dir
        end
        for line in $abbrs
            # `abbr -a -- name value`
            set -l parts (string match -r '^abbr -a(?: --position command)? -- (\S+) (.*)$' -- $line)
            and printf 'B\t%s\t%s\n' $parts[2] (string unescape -- $parts[3])
        end
    end >$HOME/.cache/nestterm/shell-$fish_pid 2>/dev/null
    umask $old
end

function __nestterm_status
    return $argv[1]
end
function __nestterm_prompt --on-event fish_prompt
    set -l s $status
    __nestterm_info
    printf '\e]133;A;nestterm=%s\a' $NESTTERM_TOKEN
    printf '\e]7;file://%s%s?nestterm=%s&sh=%s\a' (hostname) (pwd) $NESTTERM_TOKEN $fish_pid
    set -g __nestterm_last $s
    set -g __nestterm_waiting 1
    __nestterm_send
end
# Send the prompt to the input, as it looks after the last exit status.
function __nestterm_send
    if test -n "$__nestterm_capture"; and functions -q __nestterm_user_prompt
        __nestterm_status $__nestterm_last
        set -l p (__nestterm_user_prompt | string collect)
        set p (string replace -a \a '' -- $p | string replace -a \r '' | string replace -a \e \x1f | string join \x1e)
        printf '\e]133;P;%s;nestterm=%s\a' (string sub -l 1800 -- "$p") $NESTTERM_TOKEN
    end
end
# A prompt drawn for the old width is made again, but only while it is waiting.
function __nestterm_resized --on-variable COLUMNS
    test "$__nestterm_waiting" = 1; and __nestterm_send
end
function __nestterm_preexec --on-event fish_preexec
    set -g __nestterm_waiting 0
    printf '\e]133;C;nestterm=%s\a' $NESTTERM_TOKEN
end
function __nestterm_postexec --on-event fish_postexec
    printf '\e]133;D;%s;nestterm=%s\a' $status $NESTTERM_TOKEN
end

# The prompt is kept off the output; the input shows it.
if functions -q fish_prompt; and not functions -q __nestterm_user_prompt
    functions -c fish_prompt __nestterm_user_prompt
end
function fish_prompt; end
function fish_right_prompt; end
