# Benchmarks

`readme/` measures everything in the main README's table and claims. It needs mutter, Alacritty and
Ghostty, runs on a hidden screen and takes about four minutes. Leave the computer alone meanwhile.

    bench/readme/speed.sh    # text speed and start-up
    bench/readme/rest.sh     # memory, and what is done while idle
    bench/readme/claims.sh   # output modes, pictures in text, 4K video

`RUTTY=target/release/rutty` tests another build. On a processor with fast and slow cores, set `FAST`
to two fast ones and `SPARE` to some others; the defaults are for a Ryzen AI 9 HX 370.

`term/compare/` times the emulator without a window, against Alacritty's.

The rest is raw material, saved from a temporary folder: it expects that folder in `$S`.

- `pty/`: how fast Linux hands over output, whatever the terminal does.
- `scripts/`: hidden-display runs. `env.sh` starts one; `cmpx.sh` and `eq.sh` compare terminals.
