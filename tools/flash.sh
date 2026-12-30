#!/usr/bin/env bash
# Run after Menu -> System -> Download, or after manually entering ROM download mode.
set -euo pipefail
tools="$(cd "$(dirname "$0")" && pwd)"
port="${ESPFLASH_PORT:-}"
if [[ -z "$port" ]]; then
    shopt -s nullglob
    ports=(/dev/serial/by-id/usb-Espressif_*)
    if (( ${#ports[@]} != 1 )); then
        echo "Use Menu > System > Download, then set ESPFLASH_PORT to the CoreS3 ROM port." >&2
        exit 1
    fi
    port="${ports[0]}"
fi
espflash flash --chip esp32s3 --port "$port" --after no-reset "$1"
python3 "$tools/clear-download-boot.py" "$port"
