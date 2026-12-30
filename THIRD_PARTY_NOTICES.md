# Third-party components

Cratelog uses the Rust packages pinned in [Cargo.lock](Cargo.lock), including GPUI Kit for the interface, RustFFT for spectral analysis, Lofty for audio tags, image for artwork, glow for graphics and reqwest for networking. Run `cargo metadata --locked --format-version 1` for resolved package sources and their declared licenses.

The optional web viewer uses [KaTeX](web/assets/katex/LICENSE). Keep its license with the bundled web assets.

[mpv](https://mpv.io/) and [FFmpeg](https://ffmpeg.org/) run as separate processes. Install them separately. Their licensing and source requirements depend on each build. See also [the Windows runtime notes](runtime/MPV_SOURCE.md).

The screenshot illustrates the interface. Artwork, recordings, trademarks and third-party data remain the property of their respective holders.
