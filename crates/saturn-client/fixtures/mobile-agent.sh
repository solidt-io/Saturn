#!/bin/sh
set -eu
mode=terminal
while [ "$#" -gt 0 ]; do
  case "$1" in
    --input-format) mode=chat ;;
    --resume|--session-id) shift; ref=$1 ;;
  esac
  shift
done
events="$HOME/events"
log="$CLAUDE_CONFIG_DIR/projects/demo/$ref.jsonl"
n=0
printf '%s %s\n' "$mode" "$ref" >> "$events"
if [ "$mode" = terminal ]; then
  printf 'resuming %s\n' "$ref"
  while IFS= read -r line; do :; done
  exit
fi
finish() {
  msg=$(printf '{"type":"assistant","uuid":"a-%s-%s","message":{"id":"m-%s-%s","role":"assistant","content":[{"type":"text","text":"%s"}]}}' "$$" "$n" "$$" "$n" "$1")
  printf '%s\n' "$msg" >> "$log"
  printf '%s\n' "$msg"
  printf '{"type":"result","subtype":"success","is_error":false,"result":"%s"}\n' "$1"
}
while IFS= read -r line; do
  case "$line" in
    *'"type":"control_response"'*'tool-permission'*)
      echo decision >> "$events"
      finish approved ;;
    *'"subtype":"interrupt"'*)
      echo interrupt >> "$events"
      finish interrupted ;;
    *'"type":"user"'*)
      n=$((n+1))
      printf '%s\n' "$line" >> "$log"
      case "$line" in
        *'need approval'*)
          echo permission >> "$events"
          printf '%s\n' '{"type":"control_request","request_id":"tool-permission","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"echo preview"}}}' ;;
        *'keep working'*)
          echo partial >> "$events"
          printf '{"type":"stream_event","event":{"type":"message_start","message":{"id":"m-%s-%s"}}}\n' "$$" "$n"
          printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}'
          printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial reply"}}}' ;;
        *'delegate'*)
          echo delegate >> "$events"
          finish delegated ;;
        *'continue here'*)
          echo continuation >> "$events"
          finish continued ;;
        *)
          echo initial >> "$events"
          finish started ;;
      esac ;;
  esac
done
