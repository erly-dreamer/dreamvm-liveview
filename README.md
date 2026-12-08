# DreamVM LiveView

Write a Phoenix LiveView's state, callbacks, and HTML or SVG templates in
safe Rust (`#![forbid(unsafe_code)]`) on Phoenix's own LiveView process.
Phoenix keeps ownership of assigns, lifecycle, navigation, and DOM diffs,
while Rust validates events, updates state, and renders compile-time-checked
templates directly on the calling BEAM process.

## Quick look

Add both crates under `[dependencies]` in your view crate's `Cargo.toml`:

```toml
[dependencies]
dreamvm = "0.1"
dreamvm-liveview = "0.1"
```

Define the view and its compile-time-checked `heex!` template in Rust:

```rust
use dreamvm_liveview::prelude::*;

#[derive(Assigns)]
struct Page {
    heading: String,
    note: String,
}

struct Notebook;

#[live_view(name = "notebook")]
impl Notebook {
    fn render() -> &'static Template<Page> {
        heex!(Page, "<main><h1>{@heading}</h1><p>{@note}</p></main>")
    }

    fn mount(_input: (), ctx: &MountCtx<'_>) -> Result<ViewReady<Page>, ViewError> {
        Ok(ctx.view_ready(Page {
            heading: "Service notebook".into(),
            note: "Ready".into(),
        }))
    }
}
```

Bind it to a Phoenix route with `use DreamVM.LiveView`:

```elixir
defmodule MyAppWeb.NotebookLive do
  use DreamVM.LiveView, view: "notebook"
end
```

## Learn and explore

- Follow the [LiveView guide](docs/guides/liveview/README.md) to mount a Rust
  page, handle events and forms, render keyed rows and Phoenix streams, and
  test your views.
- Run the [Pulse dashboard example](examples/phoenix-rust-liveview/README.md)
  to filter live service measurements and watch broadcasts update an SVG chart.
- Look up callback signatures, template syntax, registration, and size limits
  in the [Rust SDK reference](docs/reference/rust-sdk/liveview.md).
- See [CHANGELOG.md](CHANGELOG.md) for release notes and [SECURITY.md](SECURITY.md)
  for reporting security issues.

## Develop from source

Until `dreamvm 0.1.0` is published on crates.io, place the
[DREAM repository](https://github.com/erly-dreamer/dreamvm) beside this
checkout as `../dreamvm` so Cargo can resolve the `[patch.crates-io]`
overrides. Install the pinned tools with `mise install`, then run the checks
from this repository's root (set `CARGO_TARGET_DIR` to an absolute path
outside the checkout if overriding the default):

```sh
mise exec -- just check
```

The [LiveView parity harness](acceptance/liveview_parity/README.md) compares
wire diffs, flashes, and streams between Rust and Elixir views across Phoenix
LiveView `1.1.30` and `1.2.14`.

## License

`dreamvm-liveview` ships under the [Apache 2.0 license](LICENSE) with
accompanying [notices](NOTICE).
