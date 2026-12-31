# NestTerm shell integration: OSC 133 + OSC 7 (only inside NestTerm)
if [[ "$TERM_PROGRAM" == "NestTerm" ]]; then
  __nestterm_prompt() {
    local status=$?
    # Marks without this session's token are ignored.
    local t="nestterm=$NESTTERM_TOKEN"
    printf '\e]133;D;%s;%s\a\e]133;A;%s\a\e]7;file://%s%s?%s\a' "$status" "$t" "$t" "$HOSTNAME" "$PWD" "$t"
  }
  PROMPT_COMMAND="__nestterm_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
  PS0=$'\e]133;C;nestterm='"$NESTTERM_TOKEN"$'\a'
  [[ "$NESTTERM_PROMPT_STYLE" != shell ]] && PS1=''
fi
