# Upgrades

What can go, or must be re-checked, when a dependency is updated: workarounds and vendored patches that exist because of an upstream bug or a missing feature, with the upstream ticket or fix. Check this list before and after bumping a version; remove an entry once its change is done. The details of each workaround are in [pitfalls.md](pitfalls.md) and [vendor/README.md](../firmware/vendor/README.md).

## Rust toolchain

- **The nightly pin** (`rust-toolchain.toml`, nightly-2026-10-17). Later nightlies cannot build `std` for `riscv32imafc-esp-espidf` (libc 0.2.191 renamed newlib's `stat` fields; rust-lang/rust#164555, fix pending in rust-lang/libc#5662). Once a nightly has the fix: move the pin, `cargo build --release --bins`, run on the device.
- **`missing_const_for_thread_local = "allow"`** (`[lints.clippy]` in `firmware/Cargo.toml`): a false positive on targets without `#[thread_local]` (rust-lang/rust-clippy#17566, fix PR #17905). Remove the line once a nightly's clippy has the fix.

## ESP-IDF (5.5.5)

- **`Display::stop_stream_dma`** (`firmware/src/display/mod.rs`): `esp_lcd_panel_del` leaves the DPI panel's DW-GDMA channel running. Fixed in v6.1.1 and on `release/v6.0`; backport to 5.5 requested (espressif/esp-idf#19437). Drop with either.
- **PPA strip padding** (`MIN_LINES` in `firmware/src/display/ppa.rs`): the stall on rotated blocks narrower than 8 pixels is an ESP-IDF bug (espressif/esp-idf#19023), fixed on `release/v5.5` after v5.5.6. The fix covers blocks of ≤ 5 lines: with that release, test 1280×6 and 1280×7 strips under DSI load before dropping the padding. The 640 px width split (`MAX_BLOCK_W`) is probably the same bug; test it too.
- **ChaCha20-Poly1305 first** (`firmware/sdkconfig.defaults`): AES-GCM with mbedTLS buffers in PSRAM takes ~60 % of a core because any PSRAM buffer disqualifies the hardware GCM path. Fixed on ESP-IDF's master (commit f53e7995a5), in no release yet. With a release that has it: re-measure a TIDAL download with AES-GCM forced; keep ChaCha20 first if it is still cheaper.
- **USB host: root port powered once, never down** (`firmware/src/audio/uac/host.rs`, `device.rs`): powering the root port down during enumeration aborts in `hub.c` (espressif/esp-idf#18366). Fixed only in the esp-usb `usb_host` managed component (1.4.1), not in the in-tree `components/usb` of 5.5. Keep the workaround unless Wakey moves to the managed component.
- **ISP overflow interrupts masked, sensor at 5 fps** (`firmware/src/ambient.rs`): ESP-IDF's ISP driver logs FIFO overflows from its ISR. Not reported upstream: the overflow storm could not be reproduced on demand (30 fps, idle or under a TLS download, a PSRAM copy at 52 MB/s or a download written to the card). Nothing to drop: 5 fps is all a light meter needs, and the mask costs nothing.
- **Vendored `esp_lcd`** (`firmware/vendor/esp-idf-components/esp_lcd`): the DPI panel allocates its frame buffers through replaceable functions, so display sleep keeps them (`display::FB_POOL`). ESP-IDF has no way to pass frame buffers in. With every ESP-IDF update: copy its `esp_lcd` again, re-apply the hunks marked "wakey", `cargo clean -p esp-idf-sys --release`. Drop the copy once the driver takes buffers from outside.
- **The C6 images** (`firmware/c6/`): esp_hosted 2.13.1-wakey2 and the AirDrop receiver are built with ESP-IDF 5.5.5. With an esp_hosted host update, rebuild the slave with `c6/hosted/build.sh` and bump its version suffix, which lives in `firmware/c6/hosted/wakey.patch` (procedure in [firmware/c6/README.md](../firmware/c6/README.md#building)).

## esp_hosted (2.13.1)

- **`hosted_task_buffers` / `free_task_buffers`** (`firmware/src/c6/mod.rs`): esp_hosted's static task buffers leak per init/deinit. Fixed on esp_hosted's `release/v2.x` (commit 03d438a4, after 2.13.1). Drop with the next 2.x host component; check that the free heap in the `wifi: session took …` log lines stays flat from session to session.
- **`CONFIG_ESP_HOSTED_SDIO_RESET_ACTIVE_HIGH=y`** (`firmware/sdkconfig.defaults`): the Tab5 board preset defaults to the wrong reset polarity (espressif/esp-hosted-mcu#258, against `release/v2.x`). Once a release has the fix the line is redundant; keeping it does no harm.

## esp-idf-svc (0.53.0, vendored)

- **The HTTP client hunks** (`firmware/vendor/esp-idf-svc`): deleting the previous request's headers (esp-rs/esp-idf#632), `Configuration::save_client_session` and `EspHttpConnection::close` (esp-rs/esp-idf#633). esp-idf-svc now lives in the esp-rs/esp-idf monorepo. Drop the vendored copy and the `[patch.crates-io]` entry once a release has both; upstream's `close()` returns `Result`, so `http::close_all` then needs `let _ =` or a log.
- **The embassy time driver hunk** (`src/timer.rs`, the 24 h freeze): reported as esp-rs/esp-idf#616, fixed upstream by esp-rs/esp-idf#618 on `master` after 0.53.0. A release containing it lets the hunk go; check its `CHANGELOG.md` for #616.

## buoyant (main at 9045151, vendored)

- **Updating:** copy a newer `src/` from upstream into `firmware/vendor/buoyant` and apply the "wakey patch" changes again ([vendor/README.md](../firmware/vendor/README.md)). The API changes with every minor release (0.8 is an alpha): expect `wakey-ui`'s views to need edits. Then compare the pages (`tools/ui-preview --by-line`: the still scenes at 0 pixels, the known differences as listed in its output), run `cargo test` in `wakey-ui`, and run the `ui-bench` build on the device.
- **The stack:** buoyant builds layouts and render trees by value on the render loop's stack (64 KiB; internal RAM has no room for more). Watch the stats line's `stack left` (35 KiB at the last check) and `wakey-ui/tests/sizes.rs` (each page's tree sizes); box what grows (`wakey_ui::boxed`).
- **Hunks that can go:** when a release has an open `FontRender`, a custom operation on the `RenderTarget` and buttons that act on press, those hunks go. The clipped content shape is worth offering upstream. The centring hunks stay while the pages are compared with Slint.

## wakey-ui's build dependencies

- **swash 0.2.10, skrifa 0.44, lyon_extra 1.1.0, lyon_path 1.0.19, zeno 0.3.3** are pinned to the versions Slint 1.18 used, so the pre-rendered glyphs and icons come out as Slint drew them. Another version may move pixels: compare the pages in `tools/ui-preview` before keeping it.

## Slint (1.18.1, ui-preview only)

- `tools/ui-preview` keeps Slint 1.18, vendored with the renderer and core patches the firmware had, as the reference the pages are compared with ([its vendor README](../tools/ui-preview/vendor/README.md)). No updates: it goes with the preview's Slint mode.

## espflash (4.7.0)

- **Passive monitoring** ([pitfalls.md](pitfalls.md#tools)): `espflash monitor -c esp32p4 --non-interactive --no-reset --before no-reset-no-sync`, with a 9 s pause and a false "Secure Download Mode" warning (esp-rs/espflash#1130). Update the pitfalls entry when espflash changes this.
