# Handle forms, messages, and URLs

Let a visitor edit the note at `/notes`, choose a service by URL, and see a
new measurement when it arrives. The [notebook's Elixir module](01-first-rust-liveview.md#bind-the-name-to-a-url)
already forwards these callbacks, so the changes all go in `notebook.rs`.

## Decode a form and answer its sender

Replace `Notebook::render` with a form that sends the event `save`.
`phx-submit` and `phx-click` are Phoenix HTML attributes that bind a form
submission or a click to a named event. The input name `draft[body]` tells
Phoenix to nest the submitted text under `draft`.

```rust
fn render() -> &'static Template<Page> {
    heex!(Page, r#"<main>
      <h1>{@heading}</h1><p>{@note}</p>
      <form id="note-form" phx-submit="save">
        <label>Note <input name="draft[body]"/></label>
        <button>Save note</button>
      </form>
      <button phx-click="search">Show search</button>
      <button phx-click="dashboard">Dashboard</button>
    </main>"#)
}
```

Define the input types beside `Page`. By default, `#[derive(LiveEvent)]` maps
PascalCase Rust variants to `snake_case` event names, so `phx-submit="save"`
selects `Event::Save`. `#[derive(Field)]` decodes the nested form fields.

```rust
#[derive(Field)]
struct Draft {
    body: String,
}

#[derive(LiveEvent)]
enum Event {
    Save { draft: Draft },
    Search,
    Dashboard,
}

#[derive(Field)]
struct Saved { bytes: u64 }
```

Add `handle_event` to `impl Notebook`. Form controls send strings, so parse
any numeric input yourself. For this note, just check that it contains text.

```rust
async fn handle_event(
    event: Event,
    mut page: Page,
    ctx: &mut ViewCtx<'_>,
) -> Result<ViewReady<Page>, LiveViewError> {
    match event {
        Event::Save { draft } if draft.body.trim().is_empty() => {
            ctx.put_flash("error", "Enter a note")?;
            Ok(ctx.ready(page).reply(payload! { "saved" => false })?)
        }
        Event::Save { draft } => {
            page.note = draft.body;
            let saved = Saved { bytes: page.note.len() as u64 };
            ctx.clear_flash()?;
            ctx.put_flash("info", "Note updated")?;
            ctx.push_event_record("note-updated", &saved)?;
            Ok(ctx.ready(page).reply_record(&saved)?)
        }
        Event::Search => {
            let to = InternalRoute::parse("/notes?service=search")?;
            Ok(ctx.ready(page).push_patch(to, false)?)
        }
        Event::Dashboard => {
            Ok(ctx.ready(page).push_navigate(InternalRoute::parse("/")?, false)?)
        }
    }
}
```

Submit a note and its text appears in the paragraph above the form. The reply
acknowledges that submission. Phoenix's JavaScript client prepends `phx:`
to server-pushed event names, so browser listeners receive `phx:note-updated`
when Rust pushes `"note-updated"`.

Use `payload! { ... }` for a one-off map or a named record like `Saved` for a
shape you reuse. Only `handle_event` can reply to the browser. The adapter
applies queued flash changes before navigation. Pulse's minimal `layouts.ex`
omits flash banners, so inspect `put_flash` messages in `LiveViewTest` or
render a banner from `@flash` in your layout.

## Let the URL select the service

**Show search** patches the URL and keeps the notebook process and its note.
**Dashboard** redirects with live navigation and mounts the destination view.
Both targets use a checked `InternalRoute`. The final `false` adds a browser
history entry so the visitor can go back. Queue one navigation per callback.

Add `route_params = Query` to the existing `#[live_view(...)]` attribute
so Phoenix's route parameters decode into this record.

```rust
#[derive(Field)]
struct Query { service: Option<String> }
```

Place the following callback inside the impl. Phoenix calls it after mount
and when a patch changes the URL. The live action is the router's name for
this use of the view, such as `:index` in the notebook route.

```rust
fn handle_params(
    query: Query,
    _route: InternalRoute,
    mut page: Page,
    ctx: &MountCtx<'_>,
) -> Result<ViewReady<Page>, ViewError> {
    let action = ctx.live_action().unwrap_or("notes");
    let service = query.service.as_deref().unwrap_or("all services");
    page.heading = format!("{action} / {service}");
    Ok(ctx.view_ready(page))
}
```

Open `/notes?service=search` directly. The heading now agrees with the
bookmark even on the first HTTP render. When selecting a service requires
a lookup, use `async fn handle_params` with the same first three arguments,
`ctx: &mut ViewCtx<'_>`, and `Result<ViewReady<Page>, LiveViewError>`.
It can read `ctx.live_action()`, await `ctx.call(...)`, then return
`Ok(ctx.ready(page))` as in the collector-backed mount.

## Receive measurements from another process

PubSub delivers broadcasts to processes subscribed to a topic. Start with
chapter 1's [`async fn mount`](01-first-rust-liveview.md#read-connection-data-or-wait-for-a-service),
which takes `ctx: &mut ViewCtx<'_>` and returns
`Result<ViewReady<Page>, LiveViewError>`.
Keep `use dreamvm::prelude::atom;` in scope and subscribe to `"samples"`
before the collector call. Elixir module names are BEAM atoms prefixed with
`Elixir.`, so Rust names Pulse's PubSub server with `atom("Elixir.Pulse.PubSub")`.

```rust
if ctx.connected() {
    let server = atom("Elixir.Pulse.PubSub");
    dreamvm_liveview::pubsub::subscribe(ctx, server, "samples".into()).await?;
}
```

Define `Info` beside the view to decode messages delivered to the connected
process. For enum variants with named fields, `#[derive(Field)]` decodes a
`{:variant_name, %{...}}` tuple. The atom selects the variant and the map
supplies its fields, so `{:sample, %{...}}` becomes `Info::Sample { ... }`.

```rust
#[derive(Field)]
enum Info {
    Sample { service: String, latency_ms: i64 },
}
```

Handle that message in `impl Notebook` on the same process that subscribed.

```rust
async fn handle_info(
    Info::Sample { service, latency_ms }: Info,
    mut page: Page,
    ctx: &mut ViewCtx<'_>,
) -> Result<ViewReady<Page>, LiveViewError> {
    page.note = format!("{service} took {latency_ms} ms");
    Ok(ctx.ready(page))
}
```

With the notebook open in the browser, send a sample from the interactive
Elixir shell (IEx) that `dreamvm dev` opens in its terminal.

```elixir
Phoenix.PubSub.broadcast(Pulse.PubSub, "samples", {:sample, %{service: "search", latency_ms: 420}})
```

An Erlang producer can publish to the same topic using binaries for strings.

```erlang
'Elixir.Phoenix.PubSub':broadcast('Elixir.Pulse.PubSub', <<"samples">>,
    {sample, #{service => <<"search">>, latency_ms => 420}}).
```

The notebook now reads **search took 420 ms** without a form submission.
Next, [render measurements as rows or charts](03-streams-svg-and-components.md).
