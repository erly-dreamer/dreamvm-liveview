# dreamvm-liveview

Write a Phoenix LiveView in Rust and let Phoenix send its HTML updates to the
browser. A Rust struct holds the fields your page renders, and the compiler
checks that the template uses those fields in the right places.

Add the libraries to `Cargo.toml`, your Rust package manifest.

```toml
[dependencies]
dreamvm = "0.1"
dreamvm-liveview = "0.1"
```

```rust
use dreamvm_liveview::prelude::*;

#[derive(Assigns)]
struct Page {
    title: String,
}

struct Status;

#[live_view(name = "status")]
impl Status {
    fn render() -> &'static Template<Page> {
        heex!(Page, "<h1>{@title}</h1>")
    }

    // With no connect or route parameters declared, `_: ()` ignores the empty input.
    fn mount(_: (), ctx: &MountCtx<'_>) -> Result<ViewReady<Page>, ViewError> {
        Ok(ctx.view_ready(Page { title: "Service status".into() }))
    }
}
```

`#[derive(Assigns)]` maps the struct to assigns, the values Phoenix keeps on
the socket for rendering. Bind the registered name with
`use DreamVM.LiveView, view: "status"` in an Elixir LiveView module, then
mount that module in the Phoenix router. Follow the
[LiveView book](https://github.com/erly-dreamer/dreamvm-liveview/blob/main/docs/guides/liveview/README.md)
for the route and the [SDK reference](https://github.com/erly-dreamer/dreamvm-liveview/blob/main/docs/reference/rust-sdk/liveview.md)
for callback signatures and rendering limits.
