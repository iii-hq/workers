#!/bin/sh
while [ "$#" -gt 0 ]; do
    case "$1" in
        --model)
            case "$2" in */slow.bin) exec /bin/sleep 20 ;; esac
            shift
            ;;
        --output-file)
            printf '%s\n' '{"transcription":[{"text":"Bom dia."}]}' > "$2.json"
            exit
            ;;
    esac
    shift
done
exit 1
