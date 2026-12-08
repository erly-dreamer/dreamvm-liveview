# DreamVM LiveView

Write a Phoenix LiveView's state, callbacks, and HTML or SVG templates in
Rust. When a visitor submits a form, Rust handles the event on the LiveView's
own process and Phoenix sends the changed parts of the page to the browser.

## Use in a Phoenix application

Add the crates (Rust libraries) to the view's `Cargo.toml`, the file that
tells Cargo what to build. The LiveView crate includes the template macros
and the Elixir adapter that connects your view to Phoenix.

```toml
[dependencies]
dreamvm = "0.1"
dreamvm-liveview = "0.1"
```

- Follow the [LiveView book](docs/guides/liveview/README.md) to mount a Rust
  page, handle forms, render rows, and test the result.
- Run the [Pulse dashboard](examples/phoenix-rust-liveview/README.md) to
  filter live service measurements and watch a broadcast update a chart.
- Look up callback signatures, template syntax, and size limits in the
  [Rust SDK reference](docs/reference/rust-sdk/liveview.md).

## Develop from source

For this checkout, place the [DreamVM repository](https://github.com/erly-dreamer/dreamvm)
beside it as `../dreamvm` so Cargo can resolve the workspace dependencies.
Install the pinned tools with `mise install`, then run the checks from this
repository's root.

```sh
export CARGO_TARGET_DIR="$HOME/dream-liveview-disk"
export TMPDIR="$CARGO_TARGET_DIR/tmp"
export ERL_CRASH_DUMP=/dev/null CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4
mkdir -p "$TMPDIR"
mise exec -- just check
```

The [LiveView parity harness](acceptance/liveview_parity/README.md) compares
what the browser receives from Rust and Elixir views.
