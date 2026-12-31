function fish_prompt
    if test "$TERM_PROGRAM" != NestTerm
        printf '%s@%s %s > ' $USER (hostname -s) (prompt_pwd)
    end
end
