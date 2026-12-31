#!/bin/sh
# Opt-in, billable Gemini Developer API checks. Only synthesized speech is sent.
set -eu
cd "$(dirname "$0")"
if [ -z "${GEMINI_API_KEY:-}" ] && [ -f .env ]; then
    # Read only the literal key assignment. Never execute project .env files.
    GEMINI_API_KEY=$(awk -F= '/^GEMINI_API_KEY=[[:alnum:]_-]+$/ { print $2; exit }' .env)
fi
: "${GEMINI_API_KEY:?Set GEMINI_API_KEY in the environment or .env}"
export GEMINI_API_KEY

mkdir -p target
say -v Samantha -o target/gemini-speech.wav --file-format=WAVE --data-format=LEI16@16000 \
    'Testing voice recognition. One two three.'
python3 - <<'PY'
import wave
from pathlib import Path

with wave.open("target/gemini-speech.wav", "rb") as audio:
    if (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) != (1, 2, 16000):
        raise SystemExit("Unexpected synthetic audio format")
    data = audio.readframes(audio.getnframes())
    if not any(data) or len(data) > 6 * 32000:
        raise SystemExit("Expected nonempty synthetic speech up to six seconds")
    Path("target/gemini-speech.pcm").write_bytes(data)
PY
export CUE_TEST_PCM=target/gemini-speech.pcm
for test in gemini_baseline gemini_resumption; do
    cargo test --locked --no-default-features --test gemini_resumption -- --ignored --nocapture --exact "$test"
done
