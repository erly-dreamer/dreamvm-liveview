# Mount your first Rust LiveView

Add a service notebook at `/notes` beside the Pulse dashboard. You'll see
one heading in the initial HTTP response and another when the socket
connects, both rendered from the same Rust template.

Start in the [Pulse example](../../../examples/phoenix-rust-liveview/README.md#run-and-test)
with a release build of the DreamVM CLI on your path. On the Phoenix side,
you'll add a view module and a route. On the Rust side, you'll build a library
whose callbacks run on the LiveView process.

## Give the page a state and a name

A crate is a unit of Rust code that Cargo builds. Pulse already has a view
crate at `native/pulse_views`. In your own application, add the same
libraries to `Cargo.toml`, Cargo's package manifest.

```toml
[dependencies]
dreamvm = "0.1"
dreamvm-liveview = "0.1"
```

The example already points DreamVM at that crate from its
[dreamvm.toml](../../../examples/phoenix-rust-liveview/dreamvm.toml).
To use the same layout in another Mix application (an Elixir project built
with Mix), select the Rust manifest alongside the Elixir project.

```toml
[project]
name = "pulse"
runtime = "elixir"
beam = { kind = "mix" }

[rust]
manifest = "native/pulse_views/Cargo.toml"
```

Add `mod notebook;` to `native/pulse_views/src/lib.rs` so Cargo includes the
new module. Define the view in `native/pulse_views/src/notebook.rs`.

```rust
use dreamvm_liveview::prelude::*;

#[derive(Assigns)]
struct Page {
    heading: String,
    note: String,
}

#[derive(Field)]
struct Connect {
    label: Option<String>,
}

struct Notebook;

#[live_view(name = "notebook", connect_params = Connect)]
impl Notebook {
    fn render() -> &'static Template<Page> {
        heex!(Page, "<main><h1>{@heading}</h1><p>{@note}</p></main>")
    }

    fn mount(
        connect: Option<Connect>,
        ctx: &MountCtx<'_>,
    ) -> Result<ViewReady<Page>, ViewError> {
        let heading = match connect {
            None => "Service notebook".into(),
            Some(client) => client.label.unwrap_or_else(|| "Live notebook".into()),
        };
        Ok(ctx.view_ready(Page { heading, note: "No notes yet".into() }))
    }
}
```

`#[derive(Assigns)]` describes the page state that `heex!` renders, while
`#[derive(Field)]` lets Rust decode an input or message record such as `Connect`.
Phoenix keeps the values it needs for rendering on the socket as **assigns**.
HEEx is Phoenix's HTML-aware template language. The Rust macro `heex!` checks
markup and field names at compile time, so changing `{@note}` to `{@notes}`
points you back to the template during the build.

`#[live_view]` implements the callback interface and registers the name that
Phoenix will look up. A synchronous `mount` returns the initial page directly,
so the runtime doesn't allocate an async task for it. `Result<..., ViewError>`
means the callback returns either its prepared page or a view error.

### Register views from another Rust crate

In a multi-crate workspace, a view may live in a Rust library crate compiled
to an `.rlib` (a compiled Rust static library archive). The linker can discard
the object file that `#[live_view]` uses for automatic registration. With
`dreamvm-liveview = "0.1"`, the Rust executable that starts DreamVM can
reference the view directly.

1. Make `Notebook` public and re-export it from the view crate's `lib.rs`
   with `pub use notebook::Notebook;`. Keep its `#[live_view]` implementation
   and `MountCtx` callback as shown above.
2. In the executable crate, define the list of views and call `register_views`
   before starting DreamVM.

```rust
use dreamvm_liveview::prelude::{LiveViewRegistration, RegistrationError, register_views};
use pulse_views::Notebook;

static VIEWS: &[LiveViewRegistration] = &[LiveViewRegistration::of::<Notebook>()];

fn main() -> Result<(), RegistrationError> {
    register_views(VIEWS)?;
    // Start DreamVM here.
    Ok(())
}
```

If the linker also keeps the attribute's registration for `Notebook`,
registering the same type succeeds. If two different view types use the same
name, the entire list is rejected.

## Bind the name to a URL

Create `lib/pulse_web/notebook_live.ex`. The string in this module must match
the Rust registration, even if you rename the Rust type or the Elixir module.

```elixir
defmodule PulseWeb.NotebookLive do
  use DreamVM.LiveView, view: "notebook"
end
```

Elixir's `use DreamVM.LiveView, view: "notebook"` invokes a macro that
generates the Phoenix LiveView callbacks and forwards them to the Rust view.

The Phoenix router maps incoming URLs to handlers. In
[Pulse's router](../../../examples/phoenix-rust-liveview/lib/pulse_web/router.ex),
add the second route inside the existing browser scope. A `live_session`
groups routes that can navigate between LiveViews over the same connection.

```elixir
live_session :default do
  live "/", PulseWeb.DashboardLive, :index
  live "/notes", PulseWeb.NotebookLive, :index
end
```

`:index` is a Phoenix live-action atom, a name the router gives this use of
the view.

From the Pulse example directory, run `dreamvm dev` and visit
<http://127.0.0.1:4000/notes>. View the page source to find
`<h1>Service notebook</h1>`, then inspect the heading on the connected page.
It now reads **Live notebook**. The first mount supplied a complete HTTP
document, and the second mount started the process that will handle your
clicks.

If a request misses the notebook, ask the router which path it matched.
The terminal running `dreamvm dev` is the interactive Elixir shell (IEx).
Enter this expression there to check the route.

```elixir
%{route: "/notes"} = Phoenix.Router.route_info(PulseWeb.Router, "GET", "/notes", "127.0.0.1")
```

An Erlang shell on the same node can match the same route. Elixir module
names are atoms beginning with `Elixir.` when called from Erlang.

```erlang
#{route := <<"/notes">>} = 'Elixir.Phoenix.Router':route_info(
    'Elixir.PulseWeb.Router', <<"GET">>, <<"/notes">>, <<"127.0.0.1">>).
```

## Read connection data or wait for a service

`connect_params = Connect` asks the adapter to decode the client's socket
parameters. `Option<C>` means a value of type `C` may be present. The
disconnected mount gets `None`, and the connected mount gets `Some(Connect)`.
Inside that record, `label` is optional so the example's existing JavaScript
client can omit it. A required string field must be sent on connection.

When the initial page depends on another process, replace the synchronous
mount with an `async fn mount` to read the current round from Pulse's collector.
Change `&MountCtx<'_>` to `&mut ViewCtx<'_>`, build the result with
`ctx.ready(...)` in place of `ctx.view_ready(...)`, and change the error type
from `ViewError` to `LiveViewError`.

```rust
async fn mount(
    _connect: Option<Connect>,
    ctx: &mut ViewCtx<'_>,
) -> Result<ViewReady<Page>, LiveViewError> {
    use crate::telemetry_service::CollectorRequest;
    use dreamvm::prelude::atom;
    use std::time::Duration;

    let report = ctx.call(
        atom("telemetry_collector"),
        CollectorRequest::Current,
        Duration::from_millis(500),
    ).await?;
    Ok(ctx.ready(Page {
        heading: "Service notebook".into(),
        note: format!("Measurement round {}", report.round),
    }))
}
```

`atom("telemetry_collector")` names the registered BEAM process that
receives the request. Like Elixir's `GenServer.call/3`, `ctx.call` takes the
process name, request, and timeout. In Rust, `.await?` waits for the reply
and returns early from `mount` on error. Both mounts need the round to render
this page. To subscribe to measurements only in the process that stays
connected, check `ctx.connected()` first.

Continue with [forms, messages, and URLs](02-events-forms-flash-and-urls.md)
to let a visitor change the note.
