# noxx-audio handover (2026-12-02)

State of `port/audio`: the engine compiles (`cargo check -p noxx-audio --all-targets` was green on Linux;
the Windows cross-check `--target x86_64-pc-windows-gnu` was NOT run on the last commits).

## Fixed (2026-12-02, after the handover)

1. **WSOLA stretch never ended.** At eof `Stretch::step` set `draining` and recursed, but the
   `!active && tempo != 1` branch treated that as a fresh start and re-initialised from the same tail
   forever. The restart now skips while draining. `stretch::tests::tempo_changes_length_not_pitch`
   passes; `voice::tests::ends_with_speed_changed` covers a track ending with Speed ≠ 1.
2. **Visualizer "bin off by one"** was the test: a full-scale sine clips bins 10 and 11 to 1.0 (as
   Chromium does) and `max_by` returns the last of a tie. The test now uses a −20 dBFS sine; the
   analyser was right.
3. **Gapless dip (`render::tests::gapless_handoff`).** rubato's `SincFixedOut` output is already
   aligned to its input; trimming `output_delay()` again started every track 64 frames late into the
   audio and cut its last 64 frames. The trim is gone; `voice::tests::resampler_output_is_aligned`
   checks the alignment at 48→48 and 44.1→48 kHz, fresh and after a reset.
4. Item 3 of the original list (biquad constant, crossfade snap, ring tail length): tests pass.

All 43 `noxx-audio` tests pass on Windows.

## Passing / added

- WAV file + stream decode, start offset, non-seekable skip, seek, garbage input, Ogg Opus → clean error
  (`decode::wav_tests`, `decode::opus_tests`), and the 36 older tests.
- `examples/play.rs` (see its header for flags).
- PARITY rows are filled in.

## Known gaps

- The cpal callback takes a `parking_lot::Mutex` on the renderer (the control thread only holds it
  briefly) instead of being fully lock-free.
- `position()` counts frames taken from the ring, so it runs a few ms ahead of what you hear.
- Only smoke-tested on Linux; WASAPI not run.
