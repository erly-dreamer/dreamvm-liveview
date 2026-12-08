# DreamVM LiveView

Write typed Phoenix LiveView callbacks and checked HTML and SVG templates in
Rust. [DreamVM](https://github.com/erly-dreamer/dreamvm) runs the Rust callbacks
on the Phoenix channel process, and Phoenix manages the socket and sends diffs
to the browser.

## Use in a Phoenix application

The 0.1 release uses `dreamvm-liveview = "0.1"` from crates.io once the DreamVM
SDK and LiveView crates are published. The crate re-exports its macros and
declares the BEAM companion fixtures that the DreamVM CLI loads.

- [Phoenix LiveView guide](docs/guides/phoenix-liveview.md)
- [Rust SDK reference](docs/reference/rust-sdk/liveview.md)
- [Runnable Phoenix and Rust dashboard](examples/phoenix-rust-liveview/)

## Develop from source

Place the DreamVM checkout alongside this repository as `../dreamvm`. Cargo
patches resolve the pre-release DreamVM SDK from that checkout. Install the
pinned toolchain with `mise install`. Run the checks from the repository root
with the shared build environment below.

```sh
export CARGO_TARGET_DIR="$HOME/dream-liveview-disk"
export TMPDIR="$CARGO_TARGET_DIR/tmp"
export ERL_CRASH_DUMP=/dev/null CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4
mkdir -p "$TMPDIR"
mise exec -- just check
```

For the wire, browser, flash, and stream checks, see the
[LiveView parity harness](acceptance/liveview_parity/README.md).
