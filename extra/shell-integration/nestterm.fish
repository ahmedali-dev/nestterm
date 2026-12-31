# NestTerm shell integration: OSC 133 + OSC 7 (only inside NestTerm)
if test "$TERM_PROGRAM" = NestTerm
    function __nestterm_prompt --on-event fish_prompt
        printf '\e]133;A;nestterm=%s\a' $NESTTERM_TOKEN
        printf '\e]7;file://%s%s?nestterm=%s\a' (hostname) (pwd) $NESTTERM_TOKEN
    end
    function __nestterm_preexec --on-event fish_preexec
        printf '\e]133;C;nestterm=%s\a' $NESTTERM_TOKEN
    end
    function __nestterm_postexec --on-event fish_postexec
        printf '\e]133;D;%s;nestterm=%s\a' $status $NESTTERM_TOKEN
    end
    if test "$NESTTERM_PROMPT_STYLE" != shell
        function fish_prompt
        end
        function fish_right_prompt
        end
    end
end
