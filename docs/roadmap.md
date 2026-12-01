# Roadmap

Known limitations of the firmware as it is, and possible next steps. The design is in [architecture.md](architecture.md); workarounds that can go with a dependency update are in [upgrades.md](upgrades.md).

## Known limitations

- **Hardware variants:** only the ST7123 panel variant is tested. The ST7121 shares its touch controller and has an init table, but has not run on a device; the ILI9881C variant is detected by its GT911 touch controller, which is not implemented ([hardware.md](hardware.md)).
- **Locale:** the screen speaks English or German (`language` in `config.json`; one file per language in `wakey-core/lang/`); the 24-hour time is fixed. The time zone is a POSIX rule in `config.json`, not a zone name (no zone database in the C library).
- **Power:** the chip never sleeps; only the display does (a single tap could not wake it from light sleep, see [pitfalls.md](pitfalls.md#touch-and-i2c)). The RTC's alarm, which could switch the board on from power-off, is not used. Running from the battery is detected (display sleep) but otherwise untested; the Pebble's current at its volume cap is not measured ([hardware.md](hardware.md#open-power-measurements)).
- **USB speaker:** switching USB-A off makes the Pebble click, as ESP-IDF 5.5.5's USB host has no suspend. Only UAC 1.0 speakers that take 48 kHz / 16 bit / stereo are supported.
- **Network:** 2.4 GHz Wi-Fi only (the C6); the station is configured for WPA2-Personal, or open without a password.
- **AirDrop:** TIDAL downloads pause while the Files tab is shown (the C6 runs either Wi-Fi or the receiver). The receiver uses 2.4 GHz channel 6 only, 14–136 kB/s, and accepts every sender while the Files tab is shown: its TLS key is public ([firmware/c6/airdrop](../firmware/c6/airdrop/README.md)). Several files at once are untested from an iPhone. A transfer is limited to 256 MiB. The protocols are Apple's, reverse-engineered: an iOS update can break them.
- **TIDAL:** needs a TIDAL API client that may use the device login (Wakey ships none). A track whose download failed is not tried again until the next start, a network failure included. The API is used without official support.
- **Photos:** JPEG only. The receiver's `/Discover` reply advertises media capabilities `{"Version":1}`, which lists no codecs; another AirDrop receiver measured that an iPhone then converts a photo to JPEG before sending, and sends the original HEIC once a Mac's full table is advertised instead (netmojo-systems/omdrop-plugin#20). Not measured with Wakey, as is AirDrop of photos from an iPhone at all; a HEIC that still arrives is refused with a note. The receiver accepts every `/Ask`: declining other types there (by each file's `FileType`) would need the C6 image changed, and whether a non-200 reply reads as "declined" on the iPhone is not known (tested: conversion, display and changes with photos copied by the `photo-demo` feature). Progressive JPEGs and photos over 52 MP are not shown. A 12 MP photo takes ~3 s to prepare, bound by the SD card (writing the 1.8 MB picture). A crossfade runs at ~7 frames per second (a full repaint each), and the half-transparent sky of the first fade-in is not dithered (faint bands for 1.5 s). Back from the alarm pages, the slide to the clock starts ~0.16 s later (the photo is loaded first).
- **Audio:** AAC sounds keep the encoder delay and padding, so a repeated AAC sound has a gap of ~0.1 s.
- **Toolchain:** the firmware builds only on one pinned nightly until rust-lang/libc#5662 is in a nightly ([upgrades.md](upgrades.md#rust-toolchain)).

## To check on a device

A code review (commit `0fdbf78`) found the problems below; they are fixed in the code but not yet tried on a Tab5. Each entry says what changed and how to see it work. The review's full list, including entries judged harmless, is in [walkthrough-site/NOTES.md](../walkthrough-site/NOTES.md).

- **`config.json` survives a power cut while saving.** If power failed between removing the old file and renaming the new one, the card held only `config.tmp` and the clock started on defaults, losing Wi-Fi, TIDAL and the alarms at the next save. `config::load` now renames a `config.tmp` that parses into place. Test: rename `config.json` to `config.tmp` on the card and boot; the log says "recovered" and the alarms are there.
- **A sound file of unknown length repeats.** ADTS AAC (and an MP3 without a usable header) played once and then the alarm rang in silence. Test: an `.aac` file as the alarm sound, rung for longer than the file.
- **A Wi-Fi job given back by a session interrupted for AirDrop runs before new ones are taken.** Before, a new job could replace it unrun, and TIDAL stayed "busy" until reboot. Test: open the Files tab during a TIDAL sync, leave it with the display going to sleep, then use the TIDAL tab.
- **A full touch queue drops only moves; a press or a release waits for room.** Before, a lost release left the UI thinking the finger was down. Test: drag a list during a page change; the log shows "moves dropped" at most, and nothing stays pressed.
- **`Player::start` waits at most 1 s for the previous decoder** instead of freezing the UI without limit; a decoder that does not stop keeps the ring and nothing new starts (logged).
- **The fade-in's frame count is in the shared ring**, so unplugging the USB speaker during an alarm continues the fade on the built-in one instead of restarting or skipping it. Test: an alarm with a 30 s fade-in, unplug the speaker after 10 s.
- **A failed write of the alarm state to NVS is tried again on the next tick** instead of waiting for the next change.
- **A PPA wait without progress for 2 s panics** (the reboot gives back a working clock, a ringing alarm resumes from NVS) instead of freezing the screen for good.
- **The alarm list shows "save failed"** in its header when a switch or delete cannot be saved. Test: remove the card, then toggle an alarm.
- **The `touch` thread is required:** a failed start panics like the other essential threads.
- **A thread whose core and priority cannot be set is not started** (an error) instead of running with the defaults.
- **The `cover` thread runs on core 1 at priority 1**, below the UI, like the `wifi` thread that starts it. Test: a TIDAL sync with new covers while scrolling a list.
- **The dimming factor is published before its change counter** (release/acquire), so list rows are not stamped with a stale brightness.
- **Smaller ones:** `Board` is taken apart without `..` in the app, so a new field cannot be dropped unnoticed; `Stage` and its list are generated from one macro, so the stuck-UI report cannot name a stage "start" by mistake; the eight comments the review found wrong are corrected.

## Possible next steps

- **Light sleep with double-tap wake:** the ST7123's Smart Wake Up reports a double tap from light sleep; with the display link rebuilt after waking this would save an estimated 0.1–0.2 W more than display sleep, at the cost of a single tap no longer waking the clock.
- **Other panel variants:** the GT911 touch controller for the ILI9881C variant, and a test on an ST7121 unit.
- **Upstreaming:** the vendored buoyant, esp-idf-svc and esp_lcd changes ([vendor/README.md](../firmware/vendor/README.md)), so the copies can go.
- **Development tools:** a `devtools` feature for working on the clock from a computer over the USB-C cable: screenshots on demand (QOI-compressed), touches injected through the same queue as the touch thread's, state as JSON, a fake clock for alarm tests, stay-awake; plus a host-side CLI.
