# NestTerm shell integration: OSC 133 + OSC 7 (only inside NestTerm)
if [[ "$TERM_PROGRAM" == "NestTerm" ]]; then
  __nestterm_prompt() {
    local status=$?
    printf '\e]133;D;%s\a\e]133;A\a\e]7;file://%s%s\a' "$status" "$HOSTNAME" "$PWD"
  }
  PROMPT_COMMAND="__nestterm_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
  PS0=$'\e]133;C;nestterm='"$NESTTERM_TOKEN"$'\a'
  [[ "$NESTTERM_PROMPT_STYLE" != shell ]] && PS1=''
fi
