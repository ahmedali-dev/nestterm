# NestTerm: command blocks on the other side of an `ssh` login, where the login
# shell is bash. Read by bash and zsh. Generated file; edits are overwritten.
#
# The script travels inside the ssh command and is read from a pipe there, so
# nothing is written on the other computer.

# Print where a plain login goes. Fails for anything else, such as a command.
__nestterm_ssh_to() {
    local to='' arg rest letter
    while [ $# -gt 0 ]; do
        arg=$1
        shift
        case $arg in
            --) continue ;;
            -?*) ;;
            *)
                [ -n "$to" ] && return 1
                to=$arg
                continue ;;
        esac
        rest=${arg#-}
        while [ -n "$rest" ]; do
            letter=${rest%"${rest#?}"}
            rest=${rest#?}
            case $letter in
                [NfTGVsWQO]) return 1 ;;
                [BbcDEeFIiJLlmoPpRSw])
                    if [ -z "$rest" ]; then
                        [ $# -gt 0 ] || return 1
                        rest=$1
                        shift
                    fi
                    case $letter$rest in
                        o[Rr]emote[Cc]ommand*|o[Ss]ession[Tt]ype*|o[Rr]equest[Tt][Tt][Yy]*) return 1 ;;
                    esac
                    rest= ;;
            esac
        done
    done
    [ -n "$to" ] && printf '%s\n' "$to"
}

# Whether to do so there. Asks once for each place.
__nestterm_ssh_wanted() {
    local file="${XDG_CONFIG_HOME:-$HOME/.config}/nestterm/ssh-hosts" answer
    if [ -f "$file" ]; then
        grep -qxF -e 'no *' -e "no $1" "$file" && return 1
        grep -qxF -e "yes $1" "$file" && return 0
    fi
    printf 'NestTerm can show command blocks on %s too. Nothing is saved there.\n' "$1"
    printf '[y] yes   [n] no   [N] never, on any computer: '
    if [ -n "${ZSH_VERSION-}" ]; then read -r -k 1 answer; else read -r -n 1 answer; fi
    printf '\n'
    case $answer in
        y|Y) answer="yes $1" ;;
        n) answer="no $1" ;;
        N) answer='no *' ;;
        *) return 1 ;;
    esac
    mkdir -p "${file%/*}" && printf '%s\n' "$answer" >> "$file"
    [ "$answer" = "yes $1" ]
}

__nestterm_ssh() {
    local to script
    if [ -t 0 ] && [ -t 1 ] && to=$(__nestterm_ssh_to "$@") && __nestterm_ssh_wanted "$to" &&
        script=$(base64 < "$HOME/.cache/nestterm/bashrc" | tr -d '\n') && [ -n "$script" ] &&
        ! command ssh -G "$@" 2>/dev/null | grep -i '^remotecommand ' | grep -qvi ' none$'; then
        command ssh -t "$@" "exec sh -c 'case \${SHELL##*/} in bash) if command -v base64 >/dev/null; then NESTTERM_REMOTE=1 NESTTERM_SCRIPT=\$1 NESTTERM_TOKEN=\$2 exec bash -c \"exec bash --rcfile <(printf %s \\\"\\\$NESTTERM_SCRIPT\\\" | base64 -d) -i\"; fi ;; esac; exec \"\${SHELL:-sh}\" -l' nestterm $script $NESTTERM_TOKEN"
    else
        command ssh "$@"
    fi
}
