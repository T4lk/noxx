# noxx-audio handover (2026-12-02)

State of `port/audio`: the engine compiles (`cargo check -p noxx-audio --all-targets` was green on Linux;
the Windows cross-check `--target x86_64-pc-windows-gnu` was NOT run on the last commits).

## Open bugs

1. **WSOLA stretch never ends (pitch-preserving Speed ≠ 1).** `dsp::stretch::tests::tempo_changes_length_not_pitch`
   hangs. Instrumented run (tempo 0.5, 96000 input frames): all input is pushed, then `pull(.., eof=true)`
   keeps returning output forever (29 M frames and counting), `inp` stays at 4924 frames, `active=true`,
   `draining=false`, and `pos`/`nat` cycle between small values (552/1104, 1104/2208). So at eof the WSOLA
   branch keeps finding `len >= hi + n + 1` and emitting frames, but `pos` keeps getting pulled back instead
   of running past the buffered input, so the "not enough left → finish like a drain" path is never reached.
   Look at the `keep_from` / `pos -=` bookkeeping in `Stretch::step` and at what resets `pos` after the
   first drain. **In the engine this spins inside the cpal callback when a track ends with Speed ≠ 1.**
   Avoid `--speed` until it is fixed (tape speed / pitch use the resampler and are fine).
2. **Visualizer bin off by one.** `dsp::analyser::tests::sine_peaks_in_its_bin`: a sine exactly on bin 10
   (3750 Hz at 48 kHz) peaks in bin 11. Check the window / realfft output indexing.
3. Fixed in the last commit but not re-run: `biquad::known_coefficients` (test constant was wrong; the
   right alpha is 0.0725146), `voice::equal_power_crossfade_keeps_power` (f32 envelope never reached
   k = 1; now snaps), `voice::ring_to_output_keeps_length_and_ends` (≈70 frames lost at the end; the tail
   length is now tracked as expected-vs-produced output frames).

## Passing / added

- WAV file + stream decode, start offset, non-seekable skip, seek, garbage input, Ogg Opus → clean error
  (`decode::wav_tests`, `decode::opus_tests`), and the 36 older tests.
- `examples/play.rs` (see its header for flags).
- PARITY rows are filled in; Speed and Visualizer are marked ✅ too early (see 1 and 2).

## Known gaps

- The cpal callback takes a `parking_lot::Mutex` on the renderer (the control thread only holds it
  briefly) instead of being fully lock-free.
- `position()` counts frames taken from the ring, so it runs a few ms ahead of what you hear.
- Only smoke-tested on Linux; WASAPI not run.
