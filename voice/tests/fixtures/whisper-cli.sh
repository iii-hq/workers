#!/bin/sh
sounds='{"text":"Bom dia."}'
while [ "$#" -gt 0 ]; do
    case "$1" in
        --model)
            case "$2" in
                */slow.bin) exec /bin/sleep 20 ;;
                */order.bin) sounds='{"text":"The order goes out today at nine."}' ;;
                */sounds.bin) sounds='{"text":"[Music]"},{"text":"Go ahead."},{"text":"(door closes)"}' ;;
            esac
            shift
            ;;
        --output-file)
            printf '{"transcription":[%s]}\n' "$sounds" > "$2.json"
            exit
            ;;
    esac
    shift
done
exit 1
