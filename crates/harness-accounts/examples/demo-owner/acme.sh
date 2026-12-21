#!/bin/sh
# A stand-in for a harness's CLI: `acme login` prints a page, `acme login
# --device` a page and a code, and either writes $ACME_HOME/auth.json.
# $ACME_PLAY is how it behaves. Nothing here reaches any provider.
#
# --device waits for the file $ACME_HOME/approved. The code to paste is
# demo-code; again-code asks for another, any other is refused.

page='https://accounts.acme.example/oauth/authorize?client_id=acme-cli&response_type=code&scope=profile%20usage&code_challenge=Zm9vYmFyYmF6&state=7hQk2mTn9wXy'

signed_in() {
    printf '{"email":"ana@studio.example","plan":"Pro"}\n' >"$ACME_HOME/auth.json"
    printf 'Successfully logged in\n'
    exit 0
}

mkdir -p "$ACME_HOME"
case "$ACME_PLAY" in
no-page)
    printf 'Connecting to Acme...\n'
    exec sleep 600
    ;;
dies)
    printf 'Connecting to Acme...\n\033[31mError: could not reach acme.example\033[0m\n'
    exit 3
    ;;
asks)
    printf 'Acme keeps your sign-in on this computer. Continue? [y/N] '
    read -r answer
    [ "$answer" = y ] || exit 1
    ;;
stubborn)
    # Ignores being asked to go, with a process of its own that does too.
    trap '' TERM HUP INT
    sleep 600 &
    printf '%s %s\n' "$$" "$!" >"$ACME_HOME/pids"
    ;;
opens)
    # What it opens here opens nothing.
    xdg-open "$page" && open "$page" && "$BROWSER" "$page" && printf 'Opened the browser\n'
    printf '%s\n' "$(command -v xdg-open)" "$(command -v open)" "$BROWSER" >"$ACME_HOME/openers"
    ;;
env)
    env >"$ACME_HOME/env"
    ;;
unreadable)
    # It signs in, and this version of the owner can't read what it wrote.
    signed_in() {
        printf 'acme2:' >"$ACME_HOME/auth.json"
        printf 'Successfully logged in\n'
        exit 0
    }
    ;;
half-dies)
    # It ends before its page, and its file is there already.
    printf '{"email":' >"$ACME_HOME/auth.json"
    printf 'Error: could not reach acme.example\n'
    exit 3
    ;;
dots)
    # A page on one line, and then it never falls silent nor ends a line.
    printf 'Open this link to sign in:\n%s\n' "$page"
    while :; do printf . && sleep 0.05; done
    ;;
half)
    # Not told yet, and its file is there already.
    printf '{"email":' >"$ACME_HOME/auth.json"
    ;;
esac

if [ "$2" = --device ]; then
    if [ "$ACME_PLAY" = device-off ]; then
        printf 'Error: device code login is turned off for this account\n'
        exit 1
    fi
    printf 'Welcome to \033[1mAcme\033[0m\n\n'
    printf '1. Open this link and sign in\n   \033[94mhttps://acme.example/device\033[0m\n\n'
    printf '2. Enter this one-time code \033[90m(expires in 15 minutes)\033[0m\n   \033[94mWXYZ-1234\033[0m\n'
    [ "$ACME_PLAY" = quick ] && sleep 3 && signed_in
    [ "$ACME_PLAY" = chatty ] && while :; do printf 'Waiting for you...\r'; done
    while [ ! -e "$ACME_HOME/approved" ]; do sleep 0.1; done
    signed_in
fi

# Its own wrapping, at 72 columns.
printf 'Open this link to sign in:\n\n'
printf '%s\n' "$page" | fold -w 72 | while read -r piece; do printf '\033[4m%s\033[0m\n' "$piece"; done
while :; do
    printf '\nPaste the code here: '
    read -r code || exit 1
    case "$code" in
    demo-code) signed_in ;;
    again-code) printf 'Invalid code: %s. Please try again.\n' "$code" ;;
    slow-code) exec sleep 600 ;;
    *)
        printf 'Login failed: %s was refused, see %s&code=%s\n' "$code" "$page" "$code"
        exit 1
        ;;
    esac
done
