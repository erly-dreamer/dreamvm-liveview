# dreamvm-liveview-macro

Compile HTML and SVG templates against Rust struct fields and decode Phoenix
browser events into Rust enum variants. The `dreamvm-liveview` library
re-exports the macros, so application code can import them from its prelude
(convenience import module).

In the view crate's `Cargo.toml` (its package manifest), use the published
libraries together.

```toml
[dependencies]
dreamvm = "0.1"
dreamvm-liveview = "0.1"
```

```rust
use dreamvm_liveview::prelude::*;

#[derive(Assigns)]
struct Page {
    label: String,
}

#[derive(LiveEvent)]
enum Event {
    Refresh,
}

const BUTTON: &Template<Page> =
    heex!(Page, r#"<button phx-click="refresh">{@label}</button>"#);
const _: () = BUTTON.assert_events_valid::<Event>();
```

Renaming `label` breaks the field lookup at compile time. Renaming
`Refresh` also breaks this build because the constant checks the button's
literal event name against the enum.

Use `#[live_view]` to register the callbacks under the name Phoenix uses,
`#[derive(Field)]` to decode nested records, and `heex_svg!` for components
inside an SVG. The [LiveView book](https://github.com/erly-dreamer/dreamvm-liveview/blob/main/docs/guides/liveview/README.md)
shows how the macros fit together in a routed page.
