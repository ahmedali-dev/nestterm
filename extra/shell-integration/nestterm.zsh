# NestTerm shell integration: OSC 133 + OSC 7 (only inside NestTerm)
if [[ "$TERM_PROGRAM" == "NestTerm" ]]; then
  __nestterm_precmd() { print -n "\e]133;D;$?;nestterm=$NESTTERM_TOKEN\a\e]133;A;nestterm=$NESTTERM_TOKEN\a\e]7;file://$HOST$PWD?nestterm=$NESTTERM_TOKEN\a"; }
  __nestterm_preexec() { print -n "\e]133;C;nestterm=$NESTTERM_TOKEN\a"; }
  precmd_functions+=(__nestterm_precmd)
  preexec_functions+=(__nestterm_preexec)
  [[ "$NESTTERM_PROMPT_STYLE" != shell ]] && { PROMPT=''; RPROMPT=''; }
fi
